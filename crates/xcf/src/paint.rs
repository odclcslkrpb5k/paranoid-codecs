//! Puts the layers together, a band of rows after the other: what is worked on at once is small.

use crate::blend::{How, Noise, is_known, part_way, put};
use crate::file::{Document, Keep, Layer, Space};
use crate::tiles::{Band, Part, Pixel, Room, SIDE, Tables, part_of, row_at};
use crate::{Error, Meter, Missing, many};
use paranoid_pixels::{Look, Shade};
use std::ops::Range;
use std::sync::{Mutex, PoisonError};

/// The mode of a layer that hides what is under it; that of a group whose layers go on what is under the
/// group; and that of pixels that are there or not.
const NORMAL: u32 = 28;
const PASS: u32 = 61;
const DISSOLVE: u32 = 1;
/// Groups in groups, at most; and how many pixels the places they are worked on in may have together (256 MB),
/// so that a wide picture may have fewer.
const MAX_DEPTH: usize = 64;
const MAX_ROOM: usize = 1 << 24;
/// How many pixels are worth a thread of their own, which takes some 30 microseconds to begin, or tables of a curve.
const WORTH: usize = 1 << 12;
/// Units of work a layer in a band; a pixel of a place to work in; and one put on another plainly, in a mode
/// that works on light, on colours as they are stored, or in Lab.
const LAYER_WORK: u64 = 32;
const ROOM_WORK: u64 = 1;
const PLAIN_WORK: u64 = 4;
const LINEAR_WORK: u64 = 8;
const SEEN_WORK: u64 = 32;
const LAB_WORK: u64 = 24;
/// And of noise: what begins it, a row of it, a pixel.
const NOISE_WORK: u64 = 1 << 14;
const ROW_WORK: u64 = 2048;
const DOT_WORK: u64 = 4;

/// What all bands are made with.
struct Shared<'a> {
    document: &'a Document<'a>,
    tables: Tables,
    shade: Shade,
    /// If a layer is dissolved.
    noise: Option<Noise>,
    width: usize,
}

/// Makes one band after the other.
struct Painter<'a> {
    shared: &'a Shared<'a>,
    meter: Meter,
    room: Room,
    canvas: Vec<Pixel>,
    /// Places to work in that are not in use.
    spare: Vec<Vec<Pixel>>,
    band: Band,
    missing: Missing,
}

/// A band of the picture, by its number, and where its samples go.
type Strip<'a> = (usize, &'a mut [u8]);

/// A band made before its turn: the work it was, and what of it is missing.
type Early = (u64, Missing);

/// All layers put together, RGBA; and what of it is not as GIMP has it.
pub(crate) fn picture(
    document: &Document<'_>,
    meter: &mut Meter,
    threads: usize,
) -> Result<(Vec<u8>, Missing), Error> {
    let size = |v: u32| usize::try_from(v).map_err(|_e| Error::OutOfMemory);
    let (width, height) = (size(document.size.0)?, size(document.size.1)?);
    let row = width.checked_mul(4).ok_or(Error::OutOfMemory)?;
    let mut out = many(row.checked_mul(height).ok_or(Error::OutOfMemory)?, 0u8)?;
    let noise = if document.layers.iter().any(|own| own.mode == DISSOLVE && own.opacity > 0.0) {
        meter.spend(NOISE_WORK)?;
        Some(Noise::new()?)
    } else {
        None
    };
    let shade = Shade::new(Look::default());
    let pixels = width.saturating_mul(height);
    let tables = Tables::new(pixels >= WORTH && document.needs_curves())?;
    let shared = Shared { document, tables, shade, noise, width };
    let len = row.saturating_mul(SIDE).max(1);
    let mut found = Vec::new();
    let threads =
        shared.at_once(threads, SIDE.min(height)).min(height.div_ceil(SIDE)).min(pixels / WORTH);
    if threads > 1 {
        // (Without the memory for that all are made in their turn.)
        found = early(&shared, *meter, threads, (&mut out, len)).unwrap_or_default();
    }
    let mut painter = Painter::new(&shared, *meter)?;
    painter.missing.damage(!document.whole);
    let mut found = found.into_iter();
    for (number, rows) in (0..usize::MAX).zip(out.chunks_mut(len)) {
        // What was made early is taken if there is work left for it: it is then what would be made now.
        if let Some((spent, missing)) = found.next().flatten()
            && painter.meter.spend(spent).is_ok()
        {
            painter.missing.join(missing);
            continue;
        }
        match painter.strip((number, &mut *rows)) {
            // What is done is shown.
            Err(Error::WorkLimit) if number > 0 => {
                painter.missing.limit(true);
                // (Of this band and those after it nothing: some may have been made early.)
                let done = number.saturating_mul(len);
                out.get_mut(done..).unwrap_or_default().fill(0);
                break;
            }
            Err(error) => {
                *meter = painter.meter;
                return Err(error);
            }
            Ok(()) => {}
        }
    }
    *meter = painter.meter;
    let missing = painter.missing;
    Ok((out, missing))
}

/// Makes bands on threads, each of which takes the next that is not begun. One that could not be made is left to its
/// turn, which then says why.
fn early(
    shared: &Shared<'_>,
    meter: Meter,
    threads: usize,
    (out, len): (&mut [u8], usize),
) -> Result<Vec<Option<Early>>, Error> {
    let mut found = many(out.len().div_ceil(len.max(1)), None)?;
    let mut painters = Vec::new();
    for _ in 0..threads {
        crate::push(&mut painters, Painter::new(shared, meter)?)?;
    }
    let left = Mutex::new((0..usize::MAX).zip(out.chunks_mut(len.max(1))).zip(&mut found));
    crate::parallel::run(&mut painters, |painter| {
        loop {
            // (Whoever has it only takes the next.)
            let next = left.lock().unwrap_or_else(PoisonError::into_inner).next();
            let Some((strip, slot)) = next else { break };
            (painter.meter, painter.missing) = (meter, Missing::default());
            if painter.strip(strip).is_err() {
                break;
            }
            *slot = Some((painter.meter.spent.saturating_sub(meter.spent), painter.missing));
        }
    });
    Ok(found)
}

/// Groups in groups, at most, with so many pixels in a band.
fn deepest(pixels: usize) -> usize {
    MAX_ROOM.checked_div(pixels).unwrap_or(0).min(MAX_DEPTH)
}

impl Shared<'_> {
    /// How many threads there may be, so that all together have no more to work in than one may.
    fn at_once(&self, threads: usize, rows: usize) -> usize {
        let pixels = self.width.saturating_mul(rows);
        // Its canvas and, of each group it is in, two places; and one for a layer.
        let depth = self.document.depth().min(deepest(pixels));
        let each = pixels.saturating_mul(depth.saturating_mul(2).saturating_add(2));
        threads.min(MAX_ROOM.checked_div(each).unwrap_or(1)).max(1)
    }
}

impl<'a> Painter<'a> {
    fn new(shared: &'a Shared<'a>, meter: Meter) -> Result<Self, Error> {
        let (room, missing) = (Room::new()?, Missing::default());
        let band = Band { top: 0, rows: 0, width: shared.width };
        Ok(Self { shared, meter, room, canvas: Vec::new(), spare: Vec::new(), band, missing })
    }

    /// Makes a band, where nothing is yet.
    fn strip(&mut self, (number, out): Strip<'_>) -> Result<(), Error> {
        let slots = out.as_chunks_mut::<4>().0;
        let rows = slots.len().checked_div(self.shared.width).unwrap_or(0);
        self.band = Band { top: number.saturating_mul(SIDE), rows, width: self.shared.width };
        if let Some(layer) = self.alone() {
            return self.plain(layer, slots);
        }
        let mut canvas = std::mem::take(&mut self.canvas);
        if canvas.len() < slots.len() {
            canvas = many(slots.len(), [0.0; 4])?;
        }
        canvas.truncate(slots.len());
        canvas.fill([0.0; 4]);
        self.stack(0..self.shared.document.layers.len(), &mut canvas, &mut true, 0)?;
        let shade = &self.shared.shade;
        for (slot, &[r, g, b, alpha]) in slots.iter_mut().zip(&canvas) {
            let alpha = Shade::alpha(alpha);
            // (What is not seen has no colour.)
            *slot = if alpha == 0 {
                [0; 4]
            } else {
                [shade.byte(r), shade.byte(g), shade.byte(b), alpha]
            };
        }
        self.canvas = canvas;
        Ok(())
    }

    /// A place to work in, with nothing there. (To be given back when it is done with.)
    fn clear(&mut self) -> Result<Vec<Pixel>, Error> {
        let pixels = self.band.width.saturating_mul(self.band.rows);
        self.meter.each(pixels, ROOM_WORK)?;
        // (All are as large, but that the last band may have fewer rows.)
        if let Some(mut own) = self.spare.pop() {
            own.truncate(pixels);
            own.fill([0.0; 4]);
            return Ok(own);
        }
        many(pixels, [0.0; 4])
    }

    /// The layer that is all there is in the band, if it is one whose samples are those of the picture.
    fn alone(&self) -> Option<&'a Layer> {
        let document = self.shared.document;
        let mut found = None;
        let mut at = 0usize;
        let mut lowest = None;
        while let Some(layer) = document.layers.get(at) {
            at = layer.end.max(at.saturating_add(1));
            if layer.opacity <= 0.0 {
                continue;
            }
            lowest = Some(layer);
            let simple = !(layer.group || layer.effects) && is_known(layer.mode);
            if !simple || !matches!(layer.keep, Keep::Both | Keep::Under) {
                return None;
            }
            if part_of(layer, self.band).pixels() > 0 && found.replace(layer).is_some() {
                return None;
            }
        }
        let own = found?;
        // On nothing the lowest is shown as it is, whatever its mode.
        let as_it_is = match own.mode {
            0 | NORMAL => own.keep == Keep::Both,
            DISSOLVE => false,
            _ => lowest.is_some_and(|lowest| std::ptr::eq(lowest, own)),
        };
        let whole = own.opacity >= 1.0 && own.mask.is_none();
        (as_it_is && whole && self.shared.document.is_plain(own)).then_some(own)
    }

    /// Puts the samples of a layer that is [`Self::alone`] in the picture.
    fn plain(&mut self, layer: &Layer, out: &mut [[u8; 4]]) -> Result<(), Error> {
        let tools = (&mut self.room, &mut self.meter);
        let part = part_of(layer, self.band);
        let there = self.shared.document.bytes(layer, (self.band, part), tools, out)?;
        self.missing.damage(!there);
        Ok(())
    }

    /// Puts some layers, those in the same group, on a canvas, from the lowest up. `bare` is whether nothing
    /// is there yet.
    fn stack(
        &mut self,
        range: Range<usize>,
        canvas: &mut [Pixel],
        bare: &mut bool,
        depth: usize,
    ) -> Result<(), Error> {
        let document = self.shared.document;
        // The list is from the top down, and what is in a group is only found from its start.
        let mut own = Vec::new();
        let mut at = range.start;
        while let Some(layer) = document.layers.get(at).filter(|_| at < range.end) {
            self.meter.spend(LAYER_WORK)?;
            if layer.opacity > 0.0 {
                crate::push(&mut own, (at, layer))?;
            }
            at = layer.end.max(at.saturating_add(1));
        }
        for (at, layer) in own.into_iter().rev() {
            self.missing.leave_out(layer.effects || !is_known(layer.mode));
            let first = std::mem::replace(bare, false);
            let inside = at.saturating_add(1)..layer.end;
            if layer.group && depth >= deepest(self.band.width.saturating_mul(self.band.rows)) {
                self.missing.limit(true);
            } else if layer.group && layer.mode == PASS {
                self.pass(layer, inside, canvas, (first, depth))?;
            } else {
                self.one(layer, inside, canvas, (first, depth))?;
            }
        }
        Ok(())
    }

    /// A group whose layers go on what is under it.
    fn pass(
        &mut self,
        layer: &Layer,
        inside: Range<usize>,
        canvas: &mut [Pixel],
        (mut first, depth): (bool, usize),
    ) -> Result<(), Error> {
        let depth = depth.saturating_add(1);
        if layer.opacity >= 1.0 && layer.mask.is_none() {
            return self.stack(inside, canvas, &mut first, depth);
        }
        let mut made = self.clear()?;
        for (slot, &pixel) in made.iter_mut().zip(canvas.iter()) {
            *slot = pixel;
        }
        self.stack(inside, &mut made, &mut first, depth)?;
        let mut much = self.clear()?;
        self.meter.each(much.len(), LINEAR_WORK)?;
        let part = part_of(layer, self.band);
        if layer.mask.is_some() {
            for row in rows_of(&mut much, self.band, part) {
                row.fill([1.0; 4]);
            }
            self.mask(layer, part, &mut much)?;
        } else {
            much.fill([1.0; 4]);
        }
        part_way(canvas, &made, much.iter().map(|one| one[3] * layer.opacity));
        crate::push(&mut self.spare, made)?;
        crate::push(&mut self.spare, much)
    }

    fn mask(&mut self, layer: &Layer, part: Part, out: &mut [Pixel]) -> Result<(), Error> {
        let Some(at) = layer.mask else { return Ok(()) };
        let tools = (&mut self.room, &mut self.meter);
        let there = self.shared.document.mask((layer, at), (self.band, part), out, tools)?;
        self.missing.damage(!there);
        Ok(())
    }

    /// A layer, or a group as one.
    fn one(
        &mut self,
        layer: &Layer,
        inside: Range<usize>,
        canvas: &mut [Pixel],
        (first, depth): (bool, usize),
    ) -> Result<(), Error> {
        let (band, part) = (self.band, part_of(layer, self.band));
        let mut how = How {
            mode: layer.mode,
            blend: layer.blend,
            composite: layer.composite,
            keep: layer.keep,
            opacity: layer.opacity,
        };
        // The lowest is as it is, as there is nothing for its mode to work with.
        if first && !matches!(how.mode, 0 | DISSOLVE | NORMAL) || !is_known(how.mode) {
            let (blend, composite) = (Space::Linear, Space::Linear);
            how = How { mode: NORMAL, blend, composite, keep: Keep::Both, ..how };
        }
        // Outside of it there is nothing to do, unless what is there is to go.
        let all = Part { left: 0, right: band.width, first: 0, last: band.rows };
        let within = if matches!(how.keep, Keep::Both | Keep::Under) { part } else { all };
        if within.pixels() == 0 {
            return Ok(());
        }
        let units = match (how.mode, how.blend, how.composite) {
            (0 | DISSOLVE | NORMAL, _, Space::Linear) => PLAIN_WORK,
            (3..=21, ..) | (_, Space::Seen, _) | (_, _, Space::Seen) => SEEN_WORK,
            (_, Space::Lab, _) | (_, _, Space::Lab) => LAB_WORK,
            _ => LINEAR_WORK,
        };
        self.meter.each(within.pixels(), units)?;
        let one_by_one = matches!(how.keep, Keep::Both | Keep::Under) && how.mode != DISSOLVE;
        if one_by_one && layer.mask.is_none() && !layer.group {
            // Nothing more is to be done to its pixels: each row of a tile goes where it is to be.
            let Shared { document, tables, .. } = self.shared;
            let tools = (tables, &mut self.room, &mut self.meter);
            let there = document.pixels(layer, (band, part), tools, &mut |at, row| {
                put(how, &tables.curves, row_at(canvas, band, at), row);
            })?;
            self.missing.damage(!there);
            return Ok(());
        }
        let mut own = self.clear()?;
        if layer.group {
            self.stack(inside, &mut own, &mut true, depth.saturating_add(1))?;
        } else {
            let tools = (&self.shared.tables, &mut self.room, &mut self.meter);
            let there =
                self.shared.document.pixels(layer, (band, part), tools, &mut |at, row| {
                    for (slot, &pixel) in row_at(&mut own, band, at).iter_mut().zip(row) {
                        *slot = pixel;
                    }
                })?;
            self.missing.damage(!there);
        }
        self.mask(layer, part, &mut own)?;
        if how.mode == DISSOLVE {
            self.dissolve(&mut how, part, &mut own)?;
        }
        for (under, over) in rows_of(canvas, band, within).zip(rows_of(&mut own, band, within)) {
            put(how, &self.shared.tables.curves, under, over);
        }
        crate::push(&mut self.spare, own)
    }

    fn dissolve(&mut self, how: &mut How, part: Part, own: &mut [Pixel]) -> Result<(), Error> {
        // (Each row's noise is from the picture's left edge on.)
        let from_edge = Part { left: 0, ..part };
        self.meter.each(part.last.saturating_sub(part.first), ROW_WORK)?;
        self.meter.each(from_edge.pixels(), DOT_WORK)?;
        let top = self.band.top.saturating_add(part.first);
        if let Some(noise) = &self.shared.noise {
            for (y, row) in (top..usize::MAX).zip(rows_of(own, self.band, from_edge)) {
                noise.dissolve(y, row, how.opacity);
            }
        }
        how.opacity = 1.0;
        Ok(())
    }
}

/// The rows of a part of a band.
fn rows_of(all: &mut [Pixel], band: Band, part: Part) -> impl Iterator<Item = &mut [Pixel]> {
    all.chunks_exact_mut(band.width.max(1))
        .take(part.last)
        .skip(part.first)
        .map(move |row| row.get_mut(part.left..part.right).unwrap_or_default())
}
