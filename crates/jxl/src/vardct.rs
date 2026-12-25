//! Lossy frames: means of blocks, how each block is transformed, its frequencies, and all of that to samples
//! (Annexes C.5 to C.8, and I).
#![expect(clippy::many_single_char_names, reason = "places in a small square, or X, Y and B")]

use crate::bits::Bits;
use crate::dct::{Sides, Small, Waves, means_of};
use crate::entropy::{Coding, Numbers, order, read_clusters};
use crate::header::{Frame, Image as Header};
use crate::modular::{Channel, Image, Tree};
use crate::num::{at, bits_for, long, real, rem, set, signed, size};
use crate::quant::Tables;
use crate::render::Plane;
use crate::tables::{FREQUENCY, LEFT};
use crate::{Error, Work, many, push};

const fn bad(what: &'static str) -> Error {
    Error::Corrupt(what)
}

/// Work for a block, for a sample of one, and for one frequency that is read.
const BLOCK_WORK: u64 = 60;
const SAMPLE_WORK: u64 = 6;
const VALUE_WORK: u64 = 12;
/// And for the tables that transforms need.
const ROOM_WORK: u64 = 40_000;
/// A group's side in blocks: a transform lies in one.
const GROUP: usize = 32;
/// Contexts for how many frequencies are not 0, and for the frequencies, of each kind of block.
const COUNTS: usize = 37;
const VALUES: usize = 458;
/// Samples in a block.
const BLOCK: usize = 64;

/// A way to transform.
#[derive(Clone, Copy, Debug, Default)]
struct Form {
    /// Blocks across and down.
    across: u8,
    down: u8,
    /// Which of 13 orders its frequencies are in, and which of 17 tables says what their steps are.
    order: u8,
    table: u8,
}

const fn form(across: u8, down: u8, order: u8, table: u8) -> Form {
    Form { across, down, order, table }
}

/// Orders of frequencies the format has: transforms of as many samples and a like shape share one.
const ORDERS: usize = 13;
/// The transforms, by the format's numbers for them.
const FORMS: [Form; 27] = [
    form(1, 1, 0, 0),
    form(1, 1, 1, 1),
    form(1, 1, 1, 2),
    form(1, 1, 1, 3),
    form(2, 2, 2, 4),
    form(4, 4, 3, 5),
    form(1, 2, 4, 6),
    form(2, 1, 4, 6),
    form(1, 4, 5, 7),
    form(4, 1, 5, 7),
    form(2, 4, 6, 8),
    form(4, 2, 6, 8),
    form(1, 1, 1, 9),
    form(1, 1, 1, 9),
    form(1, 1, 1, 10),
    form(1, 1, 1, 10),
    form(1, 1, 1, 10),
    form(1, 1, 1, 10),
    form(8, 8, 7, 11),
    form(4, 8, 8, 12),
    form(8, 4, 8, 12),
    form(16, 16, 9, 13),
    form(8, 16, 10, 14),
    form(16, 8, 10, 14),
    form(32, 32, 11, 15),
    form(16, 32, 12, 16),
    form(32, 16, 12, 16),
];

impl Form {
    fn sides(self) -> Sides {
        Sides { rows: self.down.into(), cols: self.across.into() }
    }

    fn blocks(self) -> usize {
        usize::from(self.across).wrapping_mul(self.down.into())
    }
}

/// What a block has been found to be.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Way {
    #[default]
    Nothing,
    /// The first block of a transform.
    First(u8),
    /// Another block of one.
    More,
}

/// The transforms that are not one of a whole block.
fn small(way: u8) -> Option<Small> {
    Some(match way {
        1 => Small::Plain,
        2 => Small::Twos,
        3 => Small::Fours,
        12 => Small::Flat,
        13 => Small::Tall,
        14 => Small::Corner(false, false),
        15 => Small::Corner(true, false),
        16 => Small::Corner(false, true),
        17 => Small::Corner(true, true),
        _ => return None,
    })
}

/// The order colours are coded in: Y, X, B.
const CODED: [usize; 3] = [1, 0, 2];

/// Which numbers share a context.
#[derive(Debug)]
struct Contexts {
    /// Where means of X, Y and B, and quantizers, are one kind or the next.
    low: [Vec<i32>; 3],
    steps: Vec<u32>,
    map: Vec<u8>,
    count: usize,
    lows: usize,
}

impl Contexts {
    fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        /// What is said of a file where blocks are told apart in more ways than the format allows.
        const MANY: Error = bad("too many kinds of blocks");
        /// The kind of a block of Y by its order, where a file does not say.
        const LIGHT: [u8; ORDERS] = [0, 1, 2, 2, 3, 3, 4, 5, 6, 6, 6, 6, 6];
        /// And of a block of X or B.
        const OTHER: [u8; ORDERS] = [7, 8, 9, 9, 10, 11, 12, 13, 14, 14, 14, 14, 14];
        let mut low = [Vec::new(), Vec::new(), Vec::new()];
        let mut steps = Vec::new();
        if bits.flag()? {
            let mut map = many(ORDERS.wrapping_mul(3), 0)?;
            let all = LIGHT.iter().chain(&OTHER).chain(&OTHER);
            map.iter_mut().zip(all).for_each(|(slot, v)| *slot = *v);
            return Ok(Self { low, steps, map, count: 15, lows: 1 });
        }
        for own in &mut low {
            for _ in 0..bits.read(4)? {
                let ways = [(4, 0), (8, 16), (16, 272), (32, 65_808)];
                push(own, signed(bits.number(ways)?))?;
            }
        }
        for _ in 0..bits.read(4)? {
            let v = bits.number([(2, 0), (3, 4), (5, 12), (8, 44)])?;
            push(&mut steps, v.wrapping_add(1))?;
        }
        // (15 of each at most.)
        let lows = low.iter().fold(1usize, |all, l| all.wrapping_mul(l.len().wrapping_add(1)));
        let kinds = lows.wrapping_mul(steps.len().wrapping_add(1));
        if kinds > 64 {
            return Err(MANY);
        }
        let mut map = many(kinds.wrapping_mul(3 * ORDERS), 0)?;
        read_clusters(bits, &mut map)?;
        let count = map.iter().max().map_or(0, |v| usize::from(*v)).wrapping_add(1);
        if count > 16 { Err(MANY) } else { Ok(Self { low, steps, map, count, lows }) }
    }

    /// The kind of a block whose means are of kind `low`.
    fn of(&self, low: u8, quant: u16, order: u8, c: usize) -> usize {
        let step = crate::num::tally(self.steps.iter().filter(|s| u32::from(quant) > **s));
        let first = at(&[1usize, 0, 2], c).wrapping_mul(ORDERS).wrapping_add(order.into());
        let steps = self.steps.len().wrapping_add(1);
        let kind = first.wrapping_mul(steps).wrapping_add(step).wrapping_mul(self.lows);
        at(&self.map, kind.wrapping_add(low.into())).into()
    }

    /// The kind of means.
    fn low(&self, means: [i32; 3]) -> u8 {
        let above = |c: usize| {
            let own = self.low.get(c).map(Vec::as_slice).unwrap_or_default();
            let v = at(&means, c);
            (crate::num::tally(own.iter().filter(|s| v > **s)), own.len().wrapping_add(1))
        };
        let ((x, _), (y, ys), (b, bs)) = (above(0), above(1), above(2));
        let own = x.wrapping_mul(bs).wrapping_add(b).wrapping_mul(ys).wrapping_add(y);
        u8::try_from(own).unwrap_or(0)
    }
}

/// How one pass over the frequencies is coded.
#[derive(Debug)]
struct Pass {
    /// Of X, Y and B, for each order.
    orders: Vec<[Vec<u32>; 3]>,
    coding: Coding,
}

/// Some blocks of a frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Area {
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) w: usize,
    pub(crate) h: usize,
}

impl Area {
    /// A square of `side`, as much of it as there is.
    pub(crate) fn new((x, y): (usize, usize), side: usize, (w, h): (usize, usize)) -> Self {
        Self { x, y, w: side.min(w.saturating_sub(x)), h: side.min(h.saturating_sub(y)) }
    }

    /// Where each is: in the area, and in all.
    fn places(self, wide: usize) -> impl Iterator<Item = (usize, usize, usize)> {
        (0..self.h).flat_map(move |row| {
            let first = self.y.wrapping_add(row).wrapping_mul(wide).wrapping_add(self.x);
            (0..self.w).map(move |col| (col, row, first.wrapping_add(col)))
        })
    }
}

/// Room for one group: its frequencies, and to make samples of them.
#[derive(Debug)]
pub(crate) struct Room {
    /// Those of each transform come together, in the order transforms begin in.
    values: [Vec<i32>; 3],
    blocks: [Vec<f32>; 3],
    means: Vec<f32>,
    counts: [Vec<u8>; 3],
    waves: Waves,
}

impl Room {
    /// For groups of a frame of so many blocks.
    pub(crate) fn new((w, h): (usize, usize), work: &mut Work) -> Result<Self, Error> {
        let count = w.min(GROUP).wrapping_mul(h.min(GROUP)).wrapping_mul(BLOCK);
        work.spend(ROOM_WORK.saturating_add(long(count)))?;
        let values = || many(count, 0i32);
        let blocks = || many(count, 0f32);
        let counts = || many(GROUP * GROUP, 0u8);
        Ok(Self {
            values: [values()?, values()?, values()?],
            blocks: [blocks()?, blocks()?, blocks()?],
            means: many(GROUP * GROUP, 0.0)?,
            counts: [counts()?, counts()?, counts()?],
            waves: Waves::new(count)?,
        })
    }

    /// Forgets all frequencies.
    pub(crate) fn clear(&mut self) {
        self.values.iter_mut().for_each(|v| v.fill(0));
    }
}

/// A frame of frequencies.
#[derive(Debug)]
pub(crate) struct Lossy {
    /// Blocks across and down, with those that halved colours need to be whole.
    pub(crate) blocks: (usize, usize),
    halved: [(u32, u32); 3],
    alike: bool,
    contexts: Contexts,
    /// One step of a block with quantizer 1.
    pub(crate) step: f32,
    /// One step of a mean.
    low_step: [f32; 3],
    /// What X and B have of Y: before anything, of the means, and for each number of a tile.
    pub(crate) base: [f32; 2],
    of_means: [f32; 2],
    per: f32,
    pub(crate) means: [Plane; 3],
    low_kind: Vec<u8>,
    ways: Vec<Way>,
    pub(crate) quant: Vec<u16>,
    pub(crate) sharp: Vec<u8>,
    tiles: [Vec<i8>; 2],
    tables: Option<Tables>,
    sets: u32,
    passes: Vec<Pass>,
    /// How much finer X and B are.
    finer: [f32; 3],
    lean: [f32; 4],
}

/// The usual order of frequencies: the lowest (which means of blocks give) first, then along diagonals.
fn usual(form: Form) -> Result<Vec<u32>, Error> {
    let (long, short) = (form.across.max(form.down), form.across.min(form.down));
    let (long, short) = (usize::from(long), usize::from(short).max(1));
    let (ratio, wide) = (crate::num::parts(long, short), long.wrapping_mul(8));
    let lowest = long.wrapping_mul(short);
    let mut order = many(lowest.wrapping_mul(BLOCK), 0u32)?;
    let mut next = lowest;
    for diagonal in 0..wide.wrapping_mul(2).wrapping_sub(1) {
        let first = diagonal.saturating_sub(wide.wrapping_sub(1));
        for j in first..=diagonal.min(wide.wrapping_sub(1)) {
            let other = diagonal.wrapping_sub(j);
            let (x, y) = if diagonal % 2 == 1 { (other, j) } else { (j, other) };
            if rem(y, ratio) != 0 {
                continue;
            }
            let y = y.checked_div(ratio).unwrap_or(0);
            let mut place = y.wrapping_mul(long).wrapping_add(x);
            if x >= long || y >= short {
                place = next;
                next = next.wrapping_add(1);
            }
            let own = y.wrapping_mul(wide).wrapping_add(x);
            set(&mut order, place, u32::try_from(own).unwrap_or(0));
        }
    }
    Ok(order)
}

impl Lossy {
    /// `steps`: what those of means are, of X, Y and B.
    pub(crate) fn read(
        bits: &mut Bits<'_>,
        frame: &Frame,
        image: &Header,
        steps: [f32; 3],
    ) -> Result<Self, Error> {
        let scale = bits.number([(11, 1), (11, 2049), (12, 4097), (16, 8193)])?;
        let low_quant = bits.number([(0, 16), (5, 1), (8, 1), (16, 1)])?;
        let contexts = Contexts::read(bits)?;
        let whole = |v: u32| real(v.cast_signed());
        let (mut per, mut base) = (1.0 / 84.0, [0.0, if image.xyb { 1.0 } else { 0.0 }]);
        let mut own = [0.0; 2];
        if !bits.flag()? {
            per = 1.0 / whole(bits.number([(0, 84), (0, 256), (8, 2), (16, 258)])?);
            bits.halves(&mut base)?;
            if base.iter().any(|v| v.abs() > 4.0) {
                return Err(bad("colours too far from light"));
            }
            for v in &mut own {
                *v = whole(bits.read(8)?) - 128.0;
            }
        }
        let blocks = frame.grid().blocks;
        let count = blocks.0.saturating_mul(blocks.1);
        bits.work.spend(long(count).saturating_mul(BLOCK_WORK))?;
        let (w, h) = blocks;
        let tiles = w.div_ceil(8).saturating_mul(h.div_ceil(8));
        let step = 65_536.0 / whole(scale);
        let [red, blue] = own;
        let [x, b] = base;
        let mean =
            |(across, down): (u32, u32)| Plane::new(w.wrapping_shr(across), h.wrapping_shr(down));
        let [first, second, third] = frame.halved;
        let finer = |v: u32| 0.8f32.powf(whole(v) - 2.0);
        Ok(Self {
            blocks,
            halved: frame.halved,
            alike: frame.halved == [(0, 0); 3],
            contexts,
            step,
            low_step: steps.map(|v| v * step / whole(low_quant)),
            base,
            of_means: [x + red * per, b + blue * per],
            per,
            means: [mean(first)?, mean(second)?, mean(third)?],
            low_kind: many(count, 0)?,
            ways: many(count, Way::Nothing)?,
            quant: many(count, 1)?,
            sharp: many(count, 0)?,
            tiles: [many(tiles, 0)?, many(tiles, 0)?],
            tables: None,
            sets: 0,
            passes: Vec::new(),
            finer: [finer(frame.scales.0), 1.0, finer(frame.scales.1)],
            lean: image.lean,
        })
    }

    /// The means of some blocks.
    pub(crate) fn read_means(
        &mut self,
        bits: &mut Bits<'_>,
        tree: Option<&Tree>,
        stream: usize,
        area: Area,
        depth: u32,
    ) -> Result<(), Error> {
        let finer = 0.5f32.powi(bits.read(2)?.cast_signed());
        let steps = self.low_step.map(|v| v * finer);
        let mut channels = Vec::new();
        for c in CODED {
            let (hs, vs) = at(&self.halved, c);
            let (w, h) = (area.w.wrapping_shr(hs), area.h.wrapping_shr(vs));
            push(&mut channels, Channel::new(w, h, (0, 0)))?;
        }
        let mut image = Image::new(channels, depth);
        let read = image.read(bits, tree, stream, usize::MAX);
        if !matches!(read, Ok(()) | Err(Error::Truncated)) {
            return read;
        }
        image.undo(&mut bits.work)?;
        let [light, x, b] = image.channels.as_slice() else {
            return Err(bad("means of other colours"));
        };
        let from = [x, light, b];
        let [of_x, of_b] = if self.alike { self.of_means } else { [0.0; 2] };
        let all = self.means.iter_mut().zip(from).zip(self.halved);
        let ways = steps.into_iter().zip([of_x, 0.0, of_b]);
        let [_, light_step, _] = steps;
        for (((plane, own), (hs, vs)), (step, much)) in all.zip(ways) {
            let (x, y) = (area.x.wrapping_shr(hs), area.y.wrapping_shr(vs));
            for row in 0..own.shape.h {
                let out = plane.row_mut(y.wrapping_add(row)).get_mut(x..).unwrap_or_default();
                for (slot, v) in out.iter_mut().zip(own.row(row)) {
                    *slot = real(*v) * step;
                }
                if much != 0.0 {
                    let part = light_step * much;
                    for (slot, v) in out.iter_mut().zip(light.row(row)) {
                        *slot += real(*v) * part;
                    }
                }
            }
        }
        if self.contexts.lows > 1 {
            for (col, row, here) in area.places(self.blocks.0) {
                let of = |c: usize| {
                    let (hs, vs) = at(&self.halved, c);
                    let own = from.get(c).map(|own| own.row(row.wrapping_shr(vs)));
                    at(own.unwrap_or_default(), col.wrapping_shr(hs))
                };
                set(&mut self.low_kind, here, self.contexts.low([of(0), of(1), of(2)]));
            }
        }
        read
    }

    /// Takes blocks of which not all is known for such as have nothing but their mean.
    pub(crate) fn give_up(&mut self, area: Area) {
        for (_, _, here) in area.places(self.blocks.0) {
            set(&mut self.ways, here, Way::First(0));
            set(&mut self.quant, here, 1);
            set(&mut self.sharp, here, 0);
        }
    }

    /// How the same blocks are transformed and quantized.
    pub(crate) fn read_ways(
        &mut self,
        bits: &mut Bits<'_>,
        tree: Option<&Tree>,
        stream: usize,
        area: Area,
        depth: u32,
    ) -> Result<(), Error> {
        let all = u32::try_from(area.w.saturating_mul(area.h)).unwrap_or(u32::MAX);
        let count = size(bits.read(bits_for(all))?).wrapping_add(1);
        let (tiles_w, tiles_h) = (area.w.div_ceil(8), area.h.div_ceil(8));
        let mut channels = Vec::new();
        push(&mut channels, Channel::new(tiles_w, tiles_h, (3, 3)))?;
        push(&mut channels, Channel::new(tiles_w, tiles_h, (3, 3)))?;
        push(&mut channels, Channel::new(count, 2, (0, 0)))?;
        push(&mut channels, Channel::new(area.w, area.h, (0, 0)))?;
        let mut image = Image::new(channels, depth);
        image.read(bits, tree, stream, usize::MAX)?;
        image.undo(&mut bits.work)?;
        let [x, b, ways, sharp] = image.channels.as_slice() else {
            return Err(bad("ways to transform"));
        };
        let wide = self.blocks.0.div_ceil(8);
        let tiles = Area { x: area.x / 8, y: area.y / 8, w: tiles_w, h: tiles_h };
        for (to, from) in self.tiles.iter_mut().zip([x, b]) {
            for ((_, _, here), v) in tiles.places(wide).zip(&from.data) {
                set(to, here, i8::try_from((*v).clamp(-128, 127)).unwrap_or(0));
            }
        }
        for ((_, _, here), v) in area.places(self.blocks.0).zip(&sharp.data) {
            let v = u8::try_from(*v).ok().filter(|v| *v < 8);
            set(&mut self.sharp, here, v.ok_or(bad("a sharpness out of range"))?);
        }
        let mut each = ways.row(0).iter().zip(ways.row(1));
        for (col, row, here) in area.places(self.blocks.0) {
            if at(&self.ways, here) != Way::Nothing {
                continue;
            }
            let (&way, &quant) = each.next().ok_or(bad("too few ways to transform"))?;
            let known = u8::try_from(way).ok().filter(|way| usize::from(*way) < FORMS.len());
            let way = known.ok_or(bad("a way to transform there is none of"))?;
            let form = at(&FORMS, way);
            let Sides { rows, cols } = form.sides();
            if form.blocks() > 1 && !self.alike {
                return Err(bad("a large transform of halved colours"));
            }
            // (Groups of means begin where others do.)
            let over = |from: usize, own: usize, all: usize| {
                (from % GROUP).wrapping_add(own) > GROUP || from.wrapping_add(own) > all
            };
            if over(col, cols, area.w) || over(row, rows, area.h) {
                return Err(bad("a transform over an edge"));
            }
            let quant = u16::try_from(quant.clamp(0, 255)).unwrap_or(0).wrapping_add(1);
            for (i, j, place) in (Area { x: 0, y: 0, w: cols, h: rows }).places(self.blocks.0) {
                let slot = self.ways.get_mut(here.wrapping_add(place));
                let slot = slot.filter(|slot| **slot == Way::Nothing);
                *slot.ok_or(bad("transforms over each other"))? =
                    if (i, j) == (0, 0) { Way::First(way) } else { Way::More };
                set(&mut self.quant, here.wrapping_add(place), quant);
            }
        }
        Ok(())
    }

    /// Evens out the means where they differ by less than a step would show.
    pub(crate) fn smooth(&mut self, work: &mut Work) -> Result<(), Error> {
        /// The share in a smoothed mean of each of the four next to it (libjxl's numbers).
        const SIDE: f32 = 0.203_451_4;
        /// The share of each of the four across from it.
        const CORNER: f32 = 0.033_482_92;
        /// What is left for the mean itself.
        const OWN: f32 = 1.0 - 4.0 * (SIDE + CORNER);
        let count = self.blocks.0.saturating_mul(self.blocks.1);
        work.spend(long(count).saturating_mul(BLOCK_WORK))?;
        let mut old: [Vec<f32>; 3] = Default::default();
        for (old, plane) in old.iter_mut().zip(&self.means) {
            *old = many(plane.data.len(), 0.0)?;
            crate::num::copy(&plane.data, old);
        }
        let near = |from: &[f32], w: usize, i: usize| {
            let row = |start: usize| {
                let own = from.get(start..).and_then(<[f32]>::first_chunk::<3>);
                own.copied().unwrap_or_default()
            };
            let first = i.wrapping_sub(1);
            let ([a, b, c], [d, own, e], [f, g, h]) =
                (row(first.wrapping_sub(w)), row(first), row(first.wrapping_add(w)));
            (own, own * OWN + (d + e + b + g) * SIDE + (a + c + f + h) * CORNER)
        };
        let shapes: [(usize, usize); 3] =
            std::array::from_fn(|c| self.means.get(c).map_or((0, 0), |p| (p.w, p.h)));
        let gap = |c: usize, i: usize| {
            let from = old.get(c).map(Vec::as_slice).unwrap_or_default();
            let (own, even) = near(from, at(&shapes, c).0, i);
            let gap = ((own - even) / at(&self.low_step, c)).abs();
            (own, even, gap)
        };
        for (c, plane) in (0..3usize).zip(&mut self.means) {
            let (w, h) = (plane.w, plane.h);
            for y in 1..h.saturating_sub(1) {
                let row = plane.row_mut(y);
                let start = y.wrapping_mul(w);
                for (x, slot) in (0..w).zip(row).skip(1).take(w.saturating_sub(2)) {
                    let i = start.wrapping_add(x);
                    let (own, even, mut most) = gap(c, i);
                    if self.alike {
                        most = most.max(gap(rem(c.wrapping_add(1), 3), i).2);
                        most = most.max(gap(rem(c.wrapping_add(2), 3), i).2);
                    }
                    *slot = own + (even - own) * (3.0 - 4.0 * most.max(0.5)).max(0.0);
                }
            }
        }
        Ok(())
    }

    /// The quantizers, and how each pass is coded.
    pub(crate) fn read_passes(
        &mut self,
        bits: &mut Bits<'_>,
        tree: Option<&Tree>,
        stream: usize,
        groups: usize,
        passes: usize,
    ) -> Result<(), Error> {
        let mut used = [false; FORMS.len()];
        for way in &self.ways {
            if let Way::First(way) = way {
                set(&mut used, usize::from(*way), true);
            }
        }
        let mut tables = Tables::read(bits, tree, stream)?;
        for (form, _) in FORMS.iter().zip(used).filter(|(_, used)| *used) {
            tables.prepare(bits, form.table.into())?;
        }
        self.tables = Some(tables);
        let groups = u32::try_from(groups).unwrap_or(u32::MAX);
        self.sets = bits.read(bits_for(groups))?.wrapping_add(1);
        let kinds = size(self.sets).saturating_mul(self.contexts.count);
        for _ in 0..passes {
            let own = bits.number([(0, 0x5f), (0, 0x13), (0, 0), (13, 0)])?;
            let coding = if own == 0 { None } else { Some(Coding::read(bits, 8)?) };
            let mut numbers = match &coding {
                Some(coding) => Some(Numbers::new(coding, bits, 0)?),
                None => None,
            };
            let mut orders = Vec::new();
            for which in 0..13u8 {
                let is_own = own.wrapping_shr(which.into()) & 1 == 1;
                let mut alike = FORMS.iter().zip(used).filter(|(form, _)| form.order == which);
                let first = alike.clone().next().map(|(form, _)| *form).unwrap_or_default();
                let mut own_orders: [Vec<u32>; 3] = Default::default();
                if is_own || alike.any(|(_, used)| used) {
                    let count = first.blocks().wrapping_mul(BLOCK);
                    bits.work.spend(long(count).saturating_mul(VALUE_WORK))?;
                    let plain = usual(first)?;
                    for to in &mut own_orders {
                        *to = many(count, 0)?;
                        match numbers.as_mut().filter(|_| is_own) {
                            Some(numbers) => {
                                let moved = order(bits, numbers, count, first.blocks())?;
                                for (slot, from) in to.iter_mut().zip(moved) {
                                    *slot = at(&plain, size(from));
                                }
                            }
                            None => crate::num::copy(&plain, to),
                        }
                    }
                }
                push(&mut orders, own_orders)?;
            }
            if let Some(numbers) = numbers {
                numbers.end()?;
            }
            let coding = Coding::read(bits, kinds.saturating_mul(COUNTS.wrapping_add(VALUES)))?;
            push(&mut self.passes, Pass { orders, coding })?;
        }
        Ok(())
    }

    /// Transforms of a group: where each begins in it, in all, and among frequencies.
    fn transforms(&self, area: Area) -> impl Iterator<Item = Begin> + '_ {
        let mut values = 0usize;
        area.places(self.blocks.0).filter_map(move |(col, row, here)| {
            let Way::First(way) = at(&self.ways, here) else { return None };
            let form = at(&FORMS, way);
            let own = values;
            values = values.wrapping_add(form.blocks().wrapping_mul(BLOCK));
            Some(Begin { col, row, here, way, form, values: own })
        })
    }

    /// One pass over the frequencies of a group.
    pub(crate) fn read_values(
        &self,
        bits: &mut Bits<'_>,
        room: &mut Room,
        pass: usize,
        area: Area,
        shift: u32,
    ) -> Result<(), Error> {
        let set_of = bits.read(bits_for(self.sets))?;
        if set_of >= self.sets {
            return Err(bad("a set of codes there is none of"));
        }
        let pass = self.passes.get(pass).ok_or(bad("a pass there is none of"))?;
        let kinds = self.contexts.count;
        let first = size(set_of).wrapping_mul(kinds).wrapping_mul(COUNTS.wrapping_add(VALUES));
        let mut numbers = Numbers::new(&pass.coding, bits, 0)?;
        room.counts.iter_mut().for_each(|c| c.fill(0));
        for own in self.transforms(area) {
            let Begin { col, row, here, form, .. } = own;
            let Sides { rows, cols } = form.sides();
            let blocks = form.blocks().max(1);
            let log = blocks.ilog2();
            let all = blocks.wrapping_mul(BLOCK);
            bits.work.spend(BLOCK_WORK)?;
            for c in CODED {
                let Some((x, y)) = within(at(&self.halved, c), col, row) else { continue };
                let (Some(counts), Some(values), Some(order)) = (
                    room.counts.get_mut(c),
                    room.values.get_mut(c).and_then(|v| v.get_mut(own.values..)),
                    pass.orders.get(usize::from(form.order)).and_then(|three| three.get(c)),
                ) else {
                    break;
                };
                let place = |x: usize, y: usize| y.wrapping_mul(GROUP).wrapping_add(x);
                let above = y.checked_sub(1).map(|y| u32::from(at(counts, place(x, y))));
                let left = x.checked_sub(1).map(|x| u32::from(at(counts, place(x, y))));
                let near = match (above, left) {
                    (None, None) => 32,
                    (Some(one), None) | (None, Some(one)) => one,
                    (Some(a), Some(b)) => a.wrapping_add(b).wrapping_add(1) / 2,
                };
                let near = size(if near < 8 { near } else { near.wrapping_div(2).wrapping_add(4) });
                // (The quantizer is that of the block as far across as the halved colour's: a slip that stayed.)
                let quant = at(&self.quant, here.wrapping_sub(col).wrapping_add(x));
                let kind = self.contexts.of(at(&self.low_kind, here), quant, form.order, c);
                let context = first.wrapping_add(near.wrapping_mul(kinds)).wrapping_add(kind);
                let mut left = size(numbers.next(bits, context)?);
                if left > all.wrapping_sub(blocks) {
                    return Err(bad("too many frequencies"));
                }
                let each = u8::try_from(left.div_ceil(blocks)).unwrap_or(u8::MAX);
                for j in 0..rows {
                    let start = place(x, y.wrapping_add(j));
                    let slots = counts.get_mut(start..).unwrap_or_default();
                    slots.iter_mut().take(cols).for_each(|slot| *slot = each);
                }
                let start = first
                    .wrapping_add(kinds.wrapping_mul(COUNTS))
                    .wrapping_add(VALUES.wrapping_mul(kind));
                let mut before = usize::from(left <= all / 16);
                let (mut read, mut k) = (0u64, blocks);
                while left > 0 {
                    let Some(&to) = order.get(k) else { return Err(bad("frequencies missing")) };
                    let some = left.wrapping_add(blocks).wrapping_sub(1).wrapping_shr(log);
                    let by = at(&LEFT, some).wrapping_add(at(&FREQUENCY, k.wrapping_shr(log)));
                    let by = usize::from(by).wrapping_mul(2).wrapping_add(before);
                    let v = numbers.next(bits, start.wrapping_add(by))?;
                    before = usize::from(v != 0);
                    left = left.wrapping_sub(before);
                    if let Some(slot) = values.get_mut(size(to)).filter(|_| v != 0) {
                        *slot = slot.wrapping_add(signed(v).wrapping_shl(shift));
                    }
                    k = k.wrapping_add(1);
                    read = read.wrapping_add(1);
                }
                bits.work.spend(read.saturating_mul(VALUE_WORK))?;
            }
        }
        numbers.end()
    }

    /// The samples of a group; each plane is as wide as its blocks, or a half or a quarter of that (`by` 2 or 4): then the means
    /// of so many across and down. The first row they have is that of the blocks `top` down.
    pub(crate) fn samples(
        &self,
        work: &mut Work,
        room: &mut Room,
        area: Area,
        out: &mut [Plane; 3],
        (by, top): (usize, usize),
    ) -> Result<(), Error> {
        let count = area.w.saturating_mul(area.h).saturating_mul(BLOCK).saturating_mul(3);
        work.spend(long(count).saturating_mul(SAMPLE_WORK))?;
        let Room { values, blocks, means, waves, .. } = room;
        for own in self.transforms(area) {
            let form = own.form;
            let sides = form.sides();
            let all = form.blocks().wrapping_mul(BLOCK);
            let quant = at(&self.quant, own.here);
            let step = self.step / f32::from(quant);
            let tables = self.tables.as_ref().and_then(|t| t.of(form.table.into()));
            for (c, block) in (0..3usize).zip(&mut *blocks) {
                let block = block.get_mut(..all).unwrap_or_default();
                let own = values.get(c).and_then(|v| v.get(own.values..)).unwrap_or_default();
                let Some(table) = tables.and_then(|t| t.get(c)) else {
                    // (Without quantizers no frequencies were read.)
                    block.fill(0.0);
                    continue;
                };
                let (step, own_lean) = (step * at(&self.finer, c), at(&self.lean, c));
                let [_, _, _, over] = self.lean;
                for ((slot, table), &v) in block.iter_mut().zip(table).zip(own) {
                    let much = real(v);
                    *slot = table
                        * step
                        * match v {
                            0 => 0.0,
                            -1 | 1 => much * own_lean,
                            _ => much - over / much,
                        };
                }
            }
            let x = area.x.wrapping_add(own.col);
            let y = area.y.wrapping_add(own.row);
            self.add_light(blocks, (x, y), all);
            for (c, block) in (0..3usize).zip(&mut *blocks) {
                let Some((x, y)) = within(at(&self.halved, c), x, y) else { continue };
                let (Some(from), Some(plane)) = (self.means.get(c), out.get_mut(c)) else { break };
                if form.blocks() == 1 {
                    let mean = at(from.row(y), x);
                    block.iter_mut().take(1).for_each(|slot| *slot = mean);
                } else {
                    let mut slots = means.iter_mut();
                    for row in 0..sides.rows {
                        let own = from.row(y.wrapping_add(row)).get(x..).unwrap_or_default();
                        let own = own.iter().take(sides.cols);
                        own.zip(&mut slots).for_each(|(v, slot)| *slot = *v);
                    }
                    let means = means.get(..form.blocks()).unwrap_or_default();
                    waves.lowest(means, sides, block);
                }
                let small_by = times(at(&self.halved, c), by);
                let side = |by: usize| 8usize.checked_div(by).unwrap_or(1);
                let side = (side(small_by.0), side(small_by.1));
                let cols = sides.cols.wrapping_mul(side.0);
                let (rows, cols_whole) = (sides.rows.wrapping_mul(8), sides.cols.wrapping_mul(8));
                let mut whole = Sides { rows, cols: cols_whole };
                let how = small(own.way);
                // (Those smaller in one way only are of colours with fewer samples, whose blocks are of eight by eight.)
                let odd = how.is_some() || small_by.0 != small_by.1;
                if let (true, Some(square)) = (odd, block.first_chunk_mut()) {
                    match how {
                        Some(how) => waves.small(square, how),
                        None => waves.block(square, whole),
                    }
                    if small_by != (1, 1) {
                        means_of(square, small_by);
                    }
                } else {
                    for _ in 0..small_by.0 / 2 {
                        whole = waves.halve(block, whole);
                    }
                    waves.block(block, whole);
                }
                let above = top.wrapping_shr(at(&self.halved, c).1);
                let (x, y) = (x.wrapping_mul(side.0), y.wrapping_sub(above).wrapping_mul(side.1));
                let all = cols.wrapping_mul(sides.rows).wrapping_mul(side.1);
                let lines = block.get(..all).unwrap_or_default().chunks_exact(cols.max(1));
                for (row, line) in (y..usize::MAX).zip(lines) {
                    let out = plane.row_mut(row).get_mut(x..).unwrap_or_default();
                    out.iter_mut().zip(line).for_each(|(slot, v)| *slot = *v);
                }
            }
        }
        Ok(())
    }

    /// Gives X and B what they have of Y.
    fn add_light(&self, blocks: &mut [Vec<f32>; 3], (x, y): (usize, usize), all: usize) {
        let tile = (y / 8).wrapping_mul(self.blocks.0.div_ceil(8)).wrapping_add(x / 8);
        let [first, light, last] = blocks;
        for ((to, tiles), base) in [first, last].into_iter().zip(&self.tiles).zip(self.base) {
            let much = base + f32::from(at(tiles, tile)) * self.per;
            if much != 0.0 {
                let both = to.iter_mut().zip(&*light).take(all);
                both.for_each(|(slot, v)| *slot += much * v);
            }
        }
    }
}

/// Where a transform is.
#[derive(Clone, Copy, Debug)]
struct Begin {
    col: usize,
    row: usize,
    here: usize,
    way: u8,
    form: Form,
    values: usize,
}

/// How many times smaller across and down a colour is made of a picture `by` times smaller: one stored with fewer samples is
/// smaller already.
pub(crate) fn times((hs, vs): (u32, u32), by: usize) -> (usize, usize) {
    (by.wrapping_shr(hs).max(1), by.wrapping_shr(vs).max(1))
}

/// Where a block is of a colour that is halved, if it has one there.
fn within((hs, vs): (u32, u32), x: usize, y: usize) -> Option<(usize, usize)> {
    let own = (x.wrapping_shr(hs), y.wrapping_shr(vs));
    (own.0.wrapping_shl(hs) == x && own.1.wrapping_shl(vs) == y).then_some(own)
}
