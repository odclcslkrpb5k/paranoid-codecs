//! One frame's sections put together, and what frames leave for later ones.

use crate::bits::Bits;
use crate::colour;
use crate::draw::{self, Layers, Patches, Reference, References, Splines};
use crate::header::{Frame, Grid, Image as Header, Ink, Kind, Sections};
use crate::missing::Missing;
use crate::modular::{Channel, Image, Tree};
use crate::num::{at, real, real_size, set, size};
use crate::render::{self, Plane, Samples, Strength};
use crate::show::Out;
use crate::vardct::{Area, Lossy, Room, times};
use crate::{Error, Work, many, push};
use std::ops::RangeInclusive;

const fn bad(what: &'static str) -> Error {
    Error::Corrupt(what)
}

/// What frames leave for later ones.
#[derive(Debug, Default)]
pub(crate) struct Kept {
    /// Smaller pictures, that are the means of blocks: 8 times smaller, 64 times...
    pub(crate) lows: [Option<[Plane; 3]>; 4],
    /// Which of them came last, if any did since the picture before was whole: it is of the next.
    pub(crate) fresh: Option<usize>,
    frames: References,
    /// Frames shown so far, and those not shown since: noise begins from them.
    seen: (u32, u32),
}

/// Sections, each to be read by itself; or all one after the other, in the only one.
struct Parts<'a> {
    data: &'a [u8],
    sections: &'a Sections,
    only: Option<Bits<'a>>,
    /// The only one cannot be read further.
    broken: bool,
    work: Work,
}

impl<'a> Parts<'a> {
    fn new(data: &'a [u8], sections: &'a Sections, work: Work) -> Self {
        let only = sections.is_one().then(|| Bits::new(sections.get(data, 0), work));
        Self { data, sections, only, broken: false, work }
    }

    fn with<T>(
        &mut self,
        which: usize,
        read: impl FnOnce(&mut Bits<'a>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if self.broken {
            return Err(Error::Truncated);
        }
        let Some(only) = &mut self.only else {
            let mut bits = Bits::new(self.sections.get(self.data, which), self.work);
            let own = read(&mut bits);
            self.work = bits.work;
            return own;
        };
        only.work = self.work;
        let own = read(only);
        self.work = only.work;
        self.broken = own.is_err();
        own
    }
}

/// Notes that something could not be read, unless nothing may go on.
fn note(own: Result<(), Error>, missing: &mut Missing) -> Result<bool, Error> {
    match own {
        Ok(()) => Ok(true),
        Err(why) if why.is_limit() => Err(why),
        Err(why) => {
            missing.unread(why);
            Ok(false)
        }
    }
}

/// Reads a frame: its samples, if there are any but what is kept for later ones. What of it cannot be read is as smooth
/// as what is known makes it, or black.
pub(crate) fn decode(
    data: &[u8],
    sections: &Sections,
    f: &Frame,
    image: &Header,
    kept: &mut Kept,
    work: &mut Work,
    missing: &mut Missing,
) -> Result<Option<Layers>, Error> {
    let mut parts = Parts::new(data, sections, *work);
    let own = read(&mut parts, f, image, kept, missing);
    *work = parts.work;
    shape(own?, f, image, kept, work)
}

/// A lossy frame that is all of a picture, or one a half, a quarter or an eighth as wide and high (`by` 2, 4 or 8): the means
/// of so many samples across and down. Those of eight are in the file; others are given some rows at a time, so that there is
/// never room for all samples but in what is shown.
pub(crate) fn decode_plain(
    (data, sections): (&[u8], &Sections),
    f: &Frame,
    image: &Header,
    kept: &mut Kept,
    work: &mut Work,
    missing: &mut Missing,
    (by, out): (usize, &mut dyn Out),
) -> Result<(), Error> {
    let mut parts = Parts::new(data, sections, *work);
    let own = if by == 8 {
        means(&mut parts, f, image, kept, missing, out)
    } else {
        bands(&mut parts, f, image, kept, missing, by, out)
    };
    *work = parts.work;
    own
}

/// An eighth of a frame.
fn means(
    parts: &mut Parts<'_>,
    f: &Frame,
    image: &Header,
    kept: &mut Kept,
    missing: &mut Missing,
    out: &mut dyn Out,
) -> Result<(), Error> {
    let grid = f.grid();
    let mut own = parts.with(0, |bits| global(bits, f, image, &grid, kept, missing))?;
    read_lows(parts, f, &grid, &mut own, missing)?;
    let mut lossy = own.lossy.ok_or(NO_FREQUENCIES)?;
    finish_lows(&mut lossy, f, kept, &mut parts.work)?;
    let mut layers = Layers { colours: lossy.means, ..Layers::default() };
    let work = &mut parts.work;
    whole_colours(
        &mut layers.colours,
        f.halved,
        (grid.size.0.div_ceil(8), grid.size.1.div_ceil(8)),
        work,
    )?;
    colour::from_stored(&mut layers.colours, f.ycbcr, image, work)?;
    out.begin(layers.size())?;
    out.put(0, &layers, work)
}

/// All of a frame, some rows of it after the other.
fn bands(
    parts: &mut Parts<'_>,
    f: &Frame,
    image: &Header,
    kept: &mut Kept,
    missing: &mut Missing,
    by: usize,
    out: &mut dyn Out,
) -> Result<(), Error> {
    let grid = f.grid();
    let mut begun = Begun::read(parts, f, image, kept, missing)?;
    let mut whole = std::mem::take(&mut begun.global.whole);
    let lossy = begun.global.lossy.as_ref().ok_or(NO_FREQUENCIES)?;
    let strengths = if by == 1 && f.filter.passes > 0 { strengths(lossy, f)? } else { Vec::new() };
    let mut room = Some(Room::new(grid.blocks, &mut parts.work)?);
    let (w, h) = (grid.size.0.div_ceil(by), grid.size.1.div_ceil(by));
    out.begin((w, h))?;
    // Rows of blocks: what is next to those shown, for filters look at seven samples up and down. Of halved colours the
    // sample next to one is two away, so there are two rows of blocks.
    let edge = if f.halved.iter().any(|own| own.1 > 0) { 2usize } else { 1 };
    let more = edge.saturating_mul(2);
    let in_block = |by: usize| 8usize.checked_div(by).unwrap_or(1);
    let side = in_block(by);
    // Of each colour the samples a block has across and down, and how often it is still to be doubled.
    let sides = f.halved.map(|own| {
        let (across, down) = times(own, by);
        (in_block(across), in_block(down))
    });
    let done = by.trailing_zeros();
    let halved = f.halved.map(|(hs, vs)| (hs.saturating_sub(done), vs.saturating_sub(done)));
    let of_group = f.group / 8;
    let most = grid.blocks.1.min(of_group.saturating_add(more));
    let mut raw: [Plane; 3] = Default::default();
    let each = raw.iter_mut().zip(&lossy.means).zip(f.halved).zip(sides);
    for (((plane, mean), (_, vs)), side) in each {
        let rows = most.div_ceil(1usize.wrapping_shl(vs));
        *plane = Plane::new(mean.w.saturating_mul(side.0), rows.saturating_mul(side.1))?;
    }
    // The first row of blocks there is, and the first row of samples not shown yet.
    let (mut top, mut next) = (0usize, 0usize);
    for row in 0..grid.groups.1 {
        for col in 0..grid.groups.0 {
            begun.group(parts, (col, row), &mut room, &mut whole, missing)?;
            let Some(room) = &mut room else { continue };
            let area = Area::new(
                (col.saturating_mul(of_group), row.saturating_mul(of_group)),
                of_group,
                grid.blocks,
            );
            lossy.samples(&mut parts.work, room, area, &mut raw, (by, top))?;
        }
        let last = row.saturating_add(1) == grid.groups.1;
        let end = row.saturating_add(1).saturating_mul(of_group).min(grid.blocks.1);
        let first = top.saturating_mul(side);
        let rows = if last { h } else { end.saturating_mul(side) }.saturating_sub(first);
        let shown = if last { h } else { end.saturating_sub(edge).saturating_mul(side) };
        let mut layers = Layers::default();
        for (to, from) in layers.colours.iter_mut().zip(&raw) {
            parts.work.spend(render::passing(from.data.len()))?;
            *to = from.copy()?;
        }
        let work = &mut parts.work;
        whole_colours(&mut layers.colours, halved, (w, rows), work)?;
        if let Some(weights) = f.filter.gaborish {
            render::soften(&mut layers.colours, &weights.map(|own| lighter(own, by)), work)?;
        }
        if by == 1 {
            let wide = grid.blocks.0;
            let own = strengths.get(top.saturating_mul(wide)..).unwrap_or_default();
            render::smooth(&mut layers.colours, &f.filter, &Strength::Blocks(own, wide), work)?;
        }
        for plane in &mut layers.colours {
            plane.keep(next.saturating_sub(first), shown.saturating_sub(next));
        }
        colour::from_stored(&mut layers.colours, f.ycbcr, image, work)?;
        out.put(next, &layers, work)?;
        next = shown;
        if !last {
            // What the next rows have above them goes to the top.
            let from = end.saturating_sub(more);
            for ((plane, (_, vs)), side) in raw.iter_mut().zip(f.halved).zip(sides) {
                let first = from.saturating_sub(top).wrapping_shr(vs).saturating_mul(side.1);
                let start = first.saturating_mul(plane.w).min(plane.data.len());
                plane.data.copy_within(start.., 0);
            }
            top = from;
        }
    }
    Ok(())
}

/// What the filter of a frame has of the samples round each, for one of means of `by` by `by`: as much as those have of what
/// is one sample further on, of which 1 / `by` is new.
fn lighter((next, across): (f32, f32), by: usize) -> (f32, f32) {
    let new = 1.0 / real_size(by);
    let old = 1.0 - new;
    let own = 1.0 + 4.0 * (next * old + across * old * old);
    ((next * new + 2.0 * across * old * new) / own, across * new * new / own)
}

/// What there is of an image of which there are only smaller pictures so far, meant to be its low frequencies.
pub(crate) fn from_lows(
    kept: &mut Kept,
    image: &Header,
    work: &mut Work,
) -> Result<Option<Layers>, Error> {
    let whole = (size(image.width), size(image.height));
    let Some(level) = kept.fresh.take() else { return Ok(None) };
    let Some(mut planes) = kept.lows.get_mut(level).and_then(Option::take) else { return Ok(None) };
    for plane in &mut planes {
        for _ in 0..=level {
            if plane.w < whole.0 || plane.h < whole.1 {
                *plane = render::enlarge(plane, 8, &image.larger, work)?;
            }
        }
        if plane.w < whole.0 || plane.h < whole.1 {
            return Ok(None);
        }
        plane.cut(whole.0, whole.1);
    }
    colour::from_stored(&mut planes, false, image, work)?;
    // (What is not there of an extra channel hides nothing, and is no ink.)
    let mut layers = Layers { colours: planes, ..Layers::default() };
    for extra in &image.extras {
        let much = if matches!(extra.ink, Ink::Spot(_)) { 0.0 } else { 1.0 };
        let count = whole.0.saturating_mul(whole.1);
        work.spend(render::passing(count))?;
        let plane = Plane { w: whole.0, h: whole.1, data: many(count, much)? };
        push(&mut layers.extras, plane)?;
    }
    Ok(Some(layers))
}

/// Puts a frame over those it says: what is to be seen then, if anything is.
pub(crate) fn put(
    layers: Layers,
    f: &Frame,
    image: &Header,
    kept: &mut Kept,
    work: &mut Work,
) -> Result<Option<Layers>, Error> {
    if draw::is_alone(&layers, f, image) {
        return keep(layers, f, kept, work);
    }
    let layers = draw::compose(&layers, f, image, &kept.frames, work)?;
    keep(layers, f, kept, work)
}

/// Keeps a frame with its colours, if a later one may need it so.
fn keep(
    layers: Layers,
    f: &Frame,
    kept: &mut Kept,
    work: &mut Work,
) -> Result<Option<Layers>, Error> {
    let shown = f.is_shown();
    if !f.is_kept() || f.before_colours {
        return Ok(shown.then_some(layers));
    }
    let own = if shown { Some(layers.copy(work)?) } else { None };
    set(&mut kept.frames, f.save, Some(Reference { layers, before: false }));
    Ok(own)
}

/// What a frame's first section says.
struct Global {
    drawn: Drawn,
    whole: Image,
    tree: Option<Tree>,
    /// What a step of X, Y and B is worth.
    steps: [f32; 3],
    lossy: Option<Lossy>,
}

/// What is drawn over the samples.
#[derive(Default)]
struct Drawn {
    patches: Option<Patches>,
    splines: Option<Splines>,
    noise: Option<[f32; 8]>,
}

/// A frame's samples before filters.
struct Raw {
    layers: Layers,
    lossy: Option<Lossy>,
    drawn: Drawn,
}

fn global(
    bits: &mut Bits<'_>,
    f: &Frame,
    image: &Header,
    grid: &Grid,
    kept: &Kept,
    missing: &mut Missing,
) -> Result<Global, Error> {
    let mut drawn = Drawn::default();
    let (w, h) = grid.size;
    let pixels = w.saturating_mul(h);
    if f.patches {
        if f.upsampling != 1 && f.extra_upsampling.iter().any(|up| *up != f.upsampling) {
            return Err(bad("pieces of frames in channels of several sizes"));
        }
        let sides = (w.div_ceil(8).saturating_mul(8), h.div_ceil(8).saturating_mul(8));
        drawn.patches = Some(Patches::read(bits, sides, image, &kept.frames)?);
    }
    if f.splines {
        drawn.splines = Some(Splines::read(bits, pixels)?);
    }
    if f.noise {
        drawn.noise = Some(draw::read_noise(bits)?);
    }
    let mut steps = [1.0 / 4096.0, 1.0 / 512.0, 1.0 / 256.0];
    if !bits.flag()? {
        bits.halves(&mut steps)?;
        for v in &mut steps {
            *v /= 128.0;
            if *v < 1e-8 {
                return Err(bad("a step too small"));
            }
        }
    }
    let lossy = if f.modular { None } else { Some(Lossy::read(bits, f, image, steps)?) };
    let colours = if image.is_grey() && !image.xyb && !f.ycbcr { 1 } else { 3 };
    let tree = if bits.flag()? {
        let samples = pixels.saturating_mul(image.extras.len().saturating_add(colours));
        Some(Tree::read(bits, (samples / 16).saturating_add(1024).min(1 << 22))?)
    } else {
        None
    };
    let mut channels = Vec::new();
    if f.modular {
        for &(hs, vs) in f.halved.iter().take(colours) {
            let own = Channel::new(render::part(w, hs), render::part(h, vs), (hs, vs));
            push(&mut channels, own)?;
        }
    }
    for &up in &f.extra_upsampling {
        let shift = up.max(1).ilog2().saturating_sub(f.upsampling.max(1).ilog2());
        let side = |v: u32| f.side(v).div_ceil(size(up).max(1));
        push(&mut channels, Channel::new(side(f.width), side(f.height), (shift, shift)))?;
    }
    let mut whole = Image::new(channels, image.depth.bits);
    let own = whole.read(bits, tree.as_ref(), 0, f.group);
    // (What there is may still be of use if there is no more: the smallest channels come first.)
    missing.damage(own.is_err());
    own.or_else(|why| if why == Error::Truncated { Ok(()) } else { Err(why) })?;
    for c in &mut whole.channels {
        bits.work.spend(render::passing(c.shape.count()))?;
        c.fill()?;
    }
    Ok(Global { drawn, whole, tree, steps, lossy })
}

/// Which samples of the larger channels a section has.
#[derive(Clone, Copy)]
struct Part {
    at: (usize, usize),
    side: usize,
    largest: usize,
    stream: usize,
}

/// Reads those, of channels halved as often as `shifts` says.
fn group(
    bits: &mut Bits<'_>,
    whole: &mut Image,
    tree: Option<&Tree>,
    part: Part,
    shifts: RangeInclusive<u32>,
) -> Result<(), Error> {
    let Part { at: (left, top), side, largest, stream } = part;
    let is_large = |c: &Channel| c.shape.w > largest || c.shape.h > largest;
    let first = whole.channels.get(whole.meta..).unwrap_or_default().iter().position(is_large);
    let Some(first) = first.map(|i| i.saturating_add(whole.meta)) else { return Ok(()) };
    let (mut places, mut channels) = (Vec::new(), Vec::new());
    for (i, c) in crate::num::numbered(&whole.channels).skip(first) {
        let Some((hs, vs)) = c.shape.halved else { continue };
        if !shifts.contains(&hs.min(vs)) {
            continue;
        }
        let one = |from: usize, times: u32, all: usize| {
            let from = from.checked_shr(times).unwrap_or(0);
            (from, side.checked_shr(times).unwrap_or(0).min(all.saturating_sub(from)))
        };
        let ((x, w), (y, h)) = (one(left, hs, c.shape.w), one(top, vs, c.shape.h));
        if w > 0 && h > 0 {
            push(&mut places, (i, x, y))?;
            push(&mut channels, Channel::new(w, h, (hs, vs)))?;
        }
    }
    let mut own = Image::new(channels, whole.depth);
    let read = own.read(bits, tree, stream, usize::MAX);
    if !matches!(read, Ok(()) | Err(Error::Truncated)) {
        return read;
    }
    own.undo(&mut bits.work)?;
    for (from, (i, x, y)) in own.channels.iter().zip(places) {
        let Some(to) = whole.channels.get_mut(i) else { break };
        for row in 0..from.shape.h {
            let start = y.saturating_add(row).saturating_mul(to.shape.w).saturating_add(x);
            let slots = to.data.get_mut(start..).unwrap_or_default();
            slots.iter_mut().zip(from.row(row)).for_each(|(slot, v)| *slot = *v);
        }
    }
    read
}

/// Reads the sections of low frequencies, and how blocks are transformed. Says which are good.
fn read_lows(
    parts: &mut Parts<'_>,
    f: &Frame,
    grid: &Grid,
    own: &mut Global,
    missing: &mut Missing,
) -> Result<Vec<bool>, Error> {
    let Global { whole, tree, lossy, .. } = own;
    let (tree, depth) = (tree.as_ref(), whole.depth);
    let count = grid.lows.0.saturating_mul(grid.lows.1);
    let mut all = many(count, true)?;
    for ((i, (x, y)), good) in each(grid.lows).zip(&mut all) {
        let first = (x.saturating_mul(f.group), y.saturating_mul(f.group));
        let area = Area::new(first, f.group, grid.blocks);
        let streams =
            |times: usize| count.saturating_mul(times).saturating_add(1).saturating_add(i);
        let own = parts.with(i.saturating_add(1), |bits| {
            if let Some(lossy) = lossy.as_mut().filter(|_| !f.from_low) {
                lossy.read_means(bits, tree, streams(0), area, depth)?;
            }
            let part = Part {
                at: (first.0.saturating_mul(8), first.1.saturating_mul(8)),
                side: f.group.saturating_mul(8),
                largest: f.group,
                stream: streams(1),
            };
            group(bits, whole, tree, part, 3..=u32::MAX)?;
            lossy.as_mut().map_or(Ok(()), |l| l.read_ways(bits, tree, streams(2), area, depth))
        });
        *good = note(own, missing)?;
        if let Some(lossy) = lossy.as_mut().filter(|_| !*good) {
            lossy.give_up(area);
        }
    }
    Ok(all)
}

/// Takes the means of blocks from the frame that has them, if one does; else makes them smooth.
fn finish_lows(lossy: &mut Lossy, f: &Frame, kept: &Kept, work: &mut Work) -> Result<(), Error> {
    if !f.from_low {
        return if f.rough { Ok(()) } else { lossy.smooth(work) };
    }
    let from = kept.lows.get(size(f.level)).and_then(Option::as_ref);
    let from = from.ok_or(bad("low frequencies that are not there"))?;
    for (to, from) in lossy.means.iter_mut().zip(from) {
        if (to.w, to.h) != (from.w, from.h) {
            return Err(bad("low frequencies of another size"));
        }
        work.spend(render::passing(from.data.len()))?;
        crate::num::copy(&from.data, &mut to.data);
    }
    Ok(())
}

/// Each of so many across and down, with its number.
fn each((across, down): (usize, usize)) -> impl Iterator<Item = (usize, (usize, usize))> {
    crate::num::numbered((0..down).flat_map(move |y| (0..across).map(move |x| (x, y))))
}

/// What is said of a file whose lossy frame has nothing lossy in it.
const NO_FREQUENCIES: Error = bad("a frame of no frequencies");

/// A frame whose groups come next.
struct Begun<'f> {
    f: &'f Frame,
    grid: Grid,
    global: Global,
    /// Which groups of low frequencies could be read.
    good_lows: Vec<bool>,
    /// How frequencies are coded could be read, if there are any.
    coded: bool,
    /// Streams before those of the quantizers' tables.
    tables: usize,
}

impl<'f> Begun<'f> {
    fn read(
        parts: &mut Parts<'_>,
        f: &'f Frame,
        image: &Header,
        kept: &mut Kept,
        missing: &mut Missing,
    ) -> Result<Self, Error> {
        let grid = f.grid();
        kept.seen = if f.is_end() {
            (kept.seen.0.wrapping_add(1), 0)
        } else {
            (kept.seen.0, kept.seen.1.wrapping_add(1))
        };
        let mut global = parts.with(0, |bits| global(bits, f, image, &grid, kept, missing))?;
        let good_lows = read_lows(parts, f, &grid, &mut global, missing)?;
        let all = |(a, b): (usize, usize)| a.saturating_mul(b);
        let (groups, lows) = (all(grid.groups), all(grid.lows));
        let tables = lows.saturating_mul(3).saturating_add(1);
        let mut coded = true;
        if let Some(lossy) = &mut global.lossy {
            finish_lows(lossy, f, kept, &mut parts.work)?;
            let own = parts.with(lows.saturating_add(1), |bits| {
                lossy.read_passes(bits, global.tree.as_ref(), tables, groups, f.passes.len())
            });
            coded = note(own, missing)?;
        }
        Ok(Self { f, grid, global, good_lows, coded, tables })
    }

    /// Reads the group in a column and a row of them: its frequencies, if it has any, and its part of the channels of whole numbers.
    fn group(
        &self,
        parts: &mut Parts<'_>,
        (x, y): (usize, usize),
        room: &mut Option<Room>,
        whole: &mut Image,
        missing: &mut Missing,
    ) -> Result<(), Error> {
        let all = |(a, b): (usize, usize)| a.saturating_mul(b);
        let (f, grid) = (self.f, &self.grid);
        let (groups, lows) = (all(grid.groups), all(grid.lows));
        let i = y.saturating_mul(grid.groups.0).saturating_add(x);
        let side = f.group;
        let (lossy, tree) = (self.global.lossy.as_ref(), self.global.tree.as_ref());
        let corner = (x.saturating_mul(side), y.saturating_mul(side));
        let of_blocks = Area::new((corner.0 / 8, corner.1 / 8), side / 8, grid.blocks);
        let low = (y / 8).saturating_mul(grid.lows.0).saturating_add(x / 8);
        let mut good = self.coded && at(&self.good_lows, low);
        let mut read = 0usize;
        if let Some(room) = room {
            room.clear();
        }
        let section = |pass: usize| {
            pass.saturating_mul(groups).saturating_add(i).saturating_add(lows).saturating_add(2)
        };
        let mut before = 3u32;
        for (pass, &(shift, least)) in crate::num::numbered(&f.passes) {
            if !good {
                break;
            }
            let shifts = least..=before.wrapping_sub(1);
            before = least;
            let own = parts.with(section(pass), |bits| {
                if let (Some(lossy), Some(room)) = (lossy, &mut *room) {
                    lossy.read_values(bits, room, pass, of_blocks, shift)?;
                }
                // (17 streams are for tables of quantizers.)
                let stream = self.tables.saturating_add(17).saturating_add(section(pass));
                let stream = stream.saturating_sub(lows).saturating_sub(2);
                let part = Part { at: corner, side, largest: side, stream };
                group(bits, whole, tree, part, shifts)
            });
            let cut = own == Err(Error::Truncated);
            good = note(own, missing)?;
            if good || cut {
                read = pass.saturating_add(1);
            }
        }
        let (Some(lossy), Some(room)) = (lossy, room) else { return Ok(()) };
        if !good && read < f.passes.len() {
            // Some of a pass was not to be trusted: only those before it are taken.
            room.clear();
            for (pass, &(shift, _)) in crate::num::numbered(&f.passes).take(read) {
                let own = parts.with(section(pass), |bits| {
                    lossy.read_values(bits, room, pass, of_blocks, shift)
                });
                note(own, missing)?;
            }
        }
        Ok(())
    }
}

/// All sections of a frame.
fn read(
    parts: &mut Parts<'_>,
    f: &Frame,
    image: &Header,
    kept: &mut Kept,
    missing: &mut Missing,
) -> Result<Raw, Error> {
    let grid = f.grid();
    let mut begun = Begun::read(parts, f, image, kept, missing)?;
    let mut whole = std::mem::take(&mut begun.global.whole);
    let mut layers = Layers::default();
    let mut room = None;
    if let Some(lossy) = &begun.global.lossy {
        for (plane, mean) in layers.colours.iter_mut().zip(&lossy.means) {
            *plane = Plane::new(mean.w.saturating_mul(8), mean.h.saturating_mul(8))?;
        }
        room = Some(Room::new(grid.blocks, &mut parts.work)?);
    }
    for (_, (x, y)) in each(grid.groups) {
        begun.group(parts, (x, y), &mut room, &mut whole, missing)?;
        let (Some(lossy), Some(room)) = (&begun.global.lossy, &mut room) else { continue };
        let side = f.group / 8;
        let area = Area::new((x.saturating_mul(side), y.saturating_mul(side)), side, grid.blocks);
        lossy.samples(&mut parts.work, room, area, &mut layers.colours, (1, 0))?;
    }
    let Global { drawn, steps, lossy, .. } = begun.global;
    whole.undo(&mut parts.work)?;
    planes(&mut layers, whole, lossy.is_some(), f, image, steps, &mut parts.work)?;
    Ok(Raw { layers, lossy, drawn })
}

/// Makes the numbers read samples of colours and of extra channels.
fn planes(
    layers: &mut Layers,
    whole: Image,
    lossy: bool,
    f: &Frame,
    image: &Header,
    steps: [f32; 3],
    work: &mut Work,
) -> Result<(), Error> {
    /// What is said of a file where a group's channel has no place in the frame.
    const NONE: Error = bad("a channel that is not there");
    let mut channels = whole.channels.into_iter();
    let mut made = |c: Channel, of: &dyn Fn(i32) -> f32| {
        work.spend(render::passing(c.data.len()))?;
        let mut plane = Plane::new(c.shape.w, c.shape.h)?;
        plane.data.iter_mut().zip(&c.data).for_each(|(slot, v)| *slot = of(*v));
        Ok::<_, Error>(plane)
    };
    if !lossy {
        let samples = Samples::new(image.depth);
        let mut next = || channels.next().ok_or(NONE);
        layers.colours = if image.xyb && !f.ycbcr {
            let [of_x, of_y, of_b] = steps;
            let (light, x, mut b) = (next()?, next()?, next()?);
            b.data.iter_mut().zip(&light.data).for_each(|(b, v)| *b = b.wrapping_add(*v));
            let light = made(light, &|v| real(v) * of_y)?;
            [made(x, &|v| real(v) * of_x)?, light, made(b, &|v| real(v) * of_b)?]
        } else {
            let first = made(next()?, &|v| samples.of(v))?;
            if image.is_grey() && !image.xyb && !f.ycbcr {
                [first.copy()?, first.copy()?, first]
            } else {
                [first, made(next()?, &|v| samples.of(v))?, made(next()?, &|v| samples.of(v))?]
            }
        };
    }
    for extra in &image.extras {
        let samples = Samples::new(extra.depth);
        let own = channels.next().ok_or(NONE)?;
        push(&mut layers.extras, made(own, &|v| samples.of(v))?)?;
    }
    Ok(())
}

/// How strong the filter that keeps edges is for each block.
fn strengths(lossy: &Lossy, f: &Frame) -> Result<Vec<f32>, Error> {
    let filter = &f.filter;
    let mut all = many(lossy.quant.len(), 0f32)?;
    for (slot, (quant, sharp)) in all.iter_mut().zip(lossy.quant.iter().zip(&lossy.sharp)) {
        let own = filter.quant * lossy.step / (f32::from(*quant) * render::STRENGTH);
        *slot = 1.0 / (own * at(&filter.sharp, *sharp)).min(-1e-4);
    }
    Ok(all)
}

/// Cuts colours to a size, and makes those as large that were stored with fewer samples.
fn whole_colours(
    colours: &mut [Plane; 3],
    halved: [(u32, u32); 3],
    (w, h): (usize, usize),
    work: &mut Work,
) -> Result<(), Error> {
    for (plane, (hs, vs)) in colours.iter_mut().zip(halved) {
        plane.cut(render::part(w, hs), render::part(h, vs));
        if hs > 0 {
            *plane = render::double(plane, true, work)?;
            plane.cut(w, plane.h);
        }
        if vs > 0 {
            *plane = render::double(plane, false, work)?;
            plane.cut(w, h);
        }
    }
    Ok(())
}

/// Filters, making it larger, and colours, in the order the format has them. Nothing, if it is not to be seen and what
/// there is of it has been kept.
fn shape(
    raw: Raw,
    f: &Frame,
    image: &Header,
    kept: &mut Kept,
    work: &mut Work,
) -> Result<Option<Layers>, Error> {
    let Raw { mut layers, lossy, drawn } = raw;
    let grid = f.grid();
    let (w, h) = grid.size;
    whole_colours(&mut layers.colours, f.halved, (w, h), work)?;
    if let Some(weights) = &f.filter.gaborish {
        render::soften(&mut layers.colours, weights, work)?;
    }
    if f.filter.passes > 0 {
        let own = lossy.as_ref().map(|lossy| strengths(lossy, f)).transpose()?;
        let strength = match (&own, &lossy) {
            (Some(own), Some(lossy)) => Strength::Blocks(own, lossy.blocks.0),
            _ => Strength::Same(render::STRENGTH / f.filter.sigma),
        };
        render::smooth(&mut layers.colours, &f.filter, &strength, work)?;
    }
    let base = lossy.as_ref().map_or([0.0, 1.0], |l| l.base);
    drop(lossy);
    // Extra channels as small as the colours stay so until pieces of other frames are in.
    let together = f.extra_upsampling.iter().all(|up| *up == f.upsampling);
    let larger = |layers: &mut Layers, work: &mut Work| {
        for (plane, up) in layers.extras.iter_mut().zip(&f.extra_upsampling) {
            if *up > 1 {
                *plane = render::enlarge(plane, size(*up), &image.larger, work)?;
            }
        }
        Ok::<_, Error>(())
    };
    if !together {
        larger(&mut layers, work)?;
    }
    if let Some(patches) = &drawn.patches {
        patches.draw(&mut layers, image, &kept.frames, work)?;
    }
    if let Some(splines) = &drawn.splines {
        splines.draw(&mut layers.colours, base, work)?;
    }
    if together {
        larger(&mut layers, work)?;
    }
    if f.upsampling > 1 {
        for plane in &mut layers.colours {
            *plane = render::enlarge(plane, size(f.upsampling), &image.larger, work)?;
        }
    }
    if f.kind != Kind::Low {
        layers.all_mut().for_each(|plane| plane.cut(size(f.width), size(f.height)));
    }
    if let Some(strength) = &drawn.noise {
        draw::noise(&mut layers.colours, strength, f.group, kept.seen, base, work)?;
    }
    if f.kind == Kind::Low {
        let level = size(f.level).saturating_sub(1);
        set(&mut kept.lows, level, Some(layers.colours));
        kept.fresh = Some(level);
        return Ok(None);
    }
    if f.is_kept() && f.before_colours {
        let own = if f.is_shown() { Some(layers.copy(work)?) } else { None };
        set(&mut kept.frames, f.save, Some(Reference { layers, before: true }));
        let Some(own) = own else { return Ok(None) };
        layers = own;
    }
    if draw::are_spots_light(f, image) {
        let extras = &layers.extras;
        colour::from_stored_with(&mut layers.colours, image, work, |colours, work| {
            draw::spots(colours, extras, image, work)
        })?;
        layers.inked = true;
    } else {
        colour::from_stored(&mut layers.colours, f.ycbcr, image, work)?;
    }
    Ok(Some(layers))
}
