//! Blocks predicted from other frames (§7.11.3).

use crate::between::{Mix, Way as Moving};
use crate::field::Vector;
use crate::make::Maker;
use crate::predict::{Around, Plane, Way, intra};
use crate::refs::{Motion, Moved};
use crate::seen::Seen;
use crate::tables::{
    DIV_LUT, II_WEIGHTS_1D, OBMC_MASK_2, OBMC_MASK_4, OBMC_MASK_8, OBMC_MASK_16, OBMC_MASK_32,
    QUANT_DIST_LOOKUP, QUANT_DIST_WEIGHT, SUBPEL_FILTERS, WARPED_FILTERS, WEDGE_CODEBOOK,
    WEDGE_MASTER_OBLIQUE_EVEN, WEDGE_MASTER_OBLIQUE_ODD, WEDGE_MASTER_VERTICAL,
};
use crate::tile::{BLOCK_8X8, Block, Map, at, at_row, block_fours, size, whole_row};
use crate::vectors::{GLOBAL, GLOBAL_GLOBAL, Moves, Samples};
use crate::{Error, many};

/// The longest side of a block.
const LONGEST: usize = 128;
/// Rows of samples from which one is made, above it and below; and at most twice as many as there are to be.
const ROWS: usize = 2 * LONGEST + 16;
/// Samples as they are between two filters, and places, have so many bits after the point.
const PLACE_BITS: u32 = 10;
/// How many times larger a frame is than another has so many.
pub(crate) const SCALE_BITS: u32 = 14;
/// How a frame or a block is warped has so many.
const WARP_BITS: u32 = 16;
/// A warp has at most half of this along, and at most so much of all else.
const WARP_FAR: i64 = 1 << 23;
const WARP_MOST: i64 = 1 << 13;
/// Neighbours that moved further than this from a block, in eighths, say nothing of its warp.
const NEIGHBOUR_FAR: i32 = 256;
/// Frames further apart than this count as if they were not.
const FURTHEST: i32 = 31;

/// A frame that is used.
pub(crate) struct Used<'t> {
    pub(crate) planes: &'t Seen,
    /// How large it is, and how much larger than the frame itself.
    pub(crate) size: (u32, u32),
    pub(crate) scale: (i64, i64),
}

/// Room for a block, while it is made.
pub(crate) struct Room {
    /// Samples from each of two frames, with some bits more than they are to have, less [`Cuts::less`].
    two: [Vec<i16>; 2],
    /// Those between two filters; and the same where a frame is of another size.
    short: Vec<i16>,
    rows: Vec<i32>,
    mask: Vec<u8>,
}

impl Room {
    pub(crate) fn new() -> Result<Self, Error> {
        let all = LONGEST * LONGEST;
        let two = [many(all, 0)?, many(all, 0)?];
        let short = many((LONGEST + 8) * LONGEST, 0)?;
        Ok(Self { two, short, rows: many(ROWS * LONGEST, 0)?, mask: many(all, 0)? })
    }
}

/// The middle of what there may be of samples from one of two frames, as a power of two: see [`Cuts::less`].
const LESS: i32 = 1 << 13;

/// How many bits are cut off after the first filter, after the second, and at the end.
#[derive(Clone, Copy)]
struct Cuts {
    first: u32,
    second: u32,
    last: u32,
    /// What samples from one of two frames are less when they are kept, so that 16 bits are enough: they are from -20604 to 36983,
    /// where a filter goes furthest past what there is.
    less: i32,
    /// Whether samples have more than 8 bits.
    deep: bool,
}

impl Cuts {
    fn new(depth: u8, two: bool) -> Self {
        let first = if depth == 12 { 5 } else { 3u32 };
        let second = if two { 7 } else { 14u32.wrapping_sub(first) };
        Self {
            first,
            second,
            last: 14u32.wrapping_sub(first).wrapping_sub(second),
            less: if two { LESS } else { 0 },
            deep: depth > 8,
        }
    }
}

impl Cuts {
    /// As a sample is kept until it is made one of the frame.
    fn kept(self, v: i32) -> i16 {
        half(v.wrapping_sub(self.less))
    }
}

fn cut(v: i32, bits: u32) -> i32 {
    v.wrapping_add(1i32.wrapping_shl(bits) / 2).wrapping_shr(bits)
}

/// `Round2Signed`.
fn cut_long(v: i64, bits: u32) -> i64 {
    let own = v.wrapping_abs().wrapping_add(1i64.wrapping_shl(bits) / 2).wrapping_shr(bits);
    if v < 0 { own.wrapping_neg() } else { own }
}

fn short(v: i64) -> i32 {
    i32::try_from(v.clamp(i32::MIN.into(), i32::MAX.into())).unwrap_or(0)
}

fn signed(v: usize) -> i32 {
    i32::try_from(v).unwrap_or(i32::MAX)
}

/// What a sample is made for its filter. (It has 12 bits at most.)
trait Sample {
    fn of(v: u16) -> Self;
}

impl Sample for u16 {
    fn of(v: u16) -> Self {
        v
    }
}

impl Sample for i16 {
    fn of(v: u16) -> Self {
        v.cast_signed()
    }
}

impl Sample for i32 {
    fn of(v: u16) -> Self {
        v.into()
    }
}

/// A plane of a frame that is used, and its last column and row.
#[derive(Clone, Copy)]
struct From<'p> {
    planes: &'p Seen,
    plane: usize,
    last: (i32, i32),
}

impl<'p> From<'p> {
    /// Rows of the frame from one on, one after the other.
    fn rows(self, y: i32) -> Rows<'p> {
        let wide = self.planes.wide(self.plane);
        let long = usize::try_from(self.last.0).unwrap_or(0).wrapping_add(1).min(wide);
        Rows { from: self, y, wide, long, rest: &[] }
    }

    /// Samples of a row from a column on, as many as there is room for; those outside are as the nearest inside.
    fn row<T: Sample>(self, (x, y): (i32, i32), out: &mut [T]) {
        copied(self.rows(y).next(), x, out);
    }
}

/// See [`From::rows`]. Which row is where is not looked up for each, as most are right after the one before.
struct Rows<'p> {
    from: From<'p>,
    y: i32,
    /// How many samples lie between one and the next, and how many of them are of the picture.
    wide: usize,
    long: usize,
    /// The last row that was given, and all that is known to come after it.
    rest: &'p [u16],
}

impl<'p> Rows<'p> {
    /// The next one; those outside are as the nearest inside.
    #[inline]
    fn next(&mut self) -> &'p [u16] {
        let y = self.y;
        self.y = y.wrapping_add(1);
        let is_after = y > 0 && y <= self.from.last.1;
        let after = self.rest.get(self.wide..).and_then(|own| own.get(..self.long));
        if let Some(own) = after.filter(|_| is_after) {
            self.rest = self.rest.get(self.wide..).unwrap_or_default();
            return own;
        }
        self.look_up(y)
    }

    #[inline(never)]
    fn look_up(&mut self, y: i32) -> &'p [u16] {
        let row = usize::try_from(y.min(self.from.last.1).max(0)).unwrap_or(0);
        self.rest = self.from.planes.row(self.from.plane, row);
        self.rest.get(..self.long).unwrap_or_default()
    }
}

/// Samples of a row from a column on, if all are inside.
#[inline]
fn inside(row: &[u16], x: i32, count: usize) -> Option<&[u16]> {
    usize::try_from(x).ok().and_then(|x| row.get(x..)).and_then(|own| own.get(..count))
}

/// Samples of a row from a column on, as many as there is room for; those outside are as the nearest inside.
#[inline]
fn copied<T: Sample>(row: &[u16], x: i32, out: &mut [T]) {
    if let Some(own) = inside(row, x, out.len()) {
        out.iter_mut().zip(own).for_each(|(slot, &v)| *slot = T::of(v));
    } else {
        stretched(row, x, out);
    }
}

/// The same, where some are outside.
#[inline(never)]
fn stretched<T: Sample>(row: &[u16], x: i32, out: &mut [T]) {
    let last = signed(row.len()).wrapping_sub(1);
    for (slot, x) in out.iter_mut().zip(x..i32::MAX) {
        *slot = T::of(at::<u16>(row, usize::try_from(x.min(last).max(0)).unwrap_or(0)));
    }
}

/// The filter for a place between two samples: blocks that are small this way have shorter ones.
fn taps(filter: u8, side: usize, place: i32) -> [i32; 8] {
    let which = match filter {
        0 | 2 if side <= 4 => 4,
        1 if side <= 4 => 5,
        own => own,
    };
    let place = usize::try_from(place.wrapping_shr(6) & 15).unwrap_or(0);
    whole_row(at_row(&SUBPEL_FILTERS, which), place).map(i32::from)
}

fn sum(taps: &[i32; 8], v: &[i32; 8]) -> i32 {
    taps.iter().zip(v).fold(0i32, |all, (tap, v)| all.wrapping_add(tap.wrapping_mul(*v)))
}

fn times(a: i16, b: i16) -> i32 {
    i32::from(a).wrapping_mul(b.into())
}

/// The lower half of a number, which is all there is of it: a sample between two filters has 15 bits and a sign.
#[expect(clippy::as_conversions, clippy::cast_possible_truncation, reason = "nothing is cut off")]
fn half(v: i32) -> i16 {
    v as i16
}

/// A number as far as 16 bits have it: what is less or more is the least there is, or the most. (Processors do that to eight at once, and find the
/// greater of two numbers of 16 bits at once too, but not all of them that of 32 bits.)
pub(crate) fn packed(v: i32) -> i16 {
    half(v.clamp(i16::MIN.into(), i16::MAX.into()))
}

/// What is done with a sum of samples times halved taps: bits are cut off, and something is taken from it. Of what is cut off, `first` are at most
/// 6 bits, and `more` the rest.
#[derive(Clone, Copy)]
struct End {
    first: u32,
    more: u32,
    round: i16,
    less: i16,
    again: i16,
}

/// Bits of a sample that are filtered apart from those above.
const LOW_BITS: u32 = 6;

impl End {
    fn new(bits: u32, less: i32) -> Self {
        let first = bits.min(LOW_BITS);
        let more = bits.wrapping_sub(first);
        // (Where more bits are cut off nothing is to be taken from it; but before that it may have more than 16 bits, if not made less.)
        let (less, again) = if more == 0 { (less, 0) } else { (LESS, LESS.wrapping_shr(more)) };
        let round = half(1i32.wrapping_shl(bits) / 2);
        Self { first, more, round, less: half(less), again: half(again) }
    }
}

/// `W` samples at once, each made of one from each of `TAPS` lines, times half of its tap (all taps are even), and then as `End` says. `deep`:
/// samples may have more than 8 bits.
///
/// Nothing in it needs more than 16 bits. 255 times all taps is less than 2^15. Of samples with more bits than 8 the sum itself has more than
/// that; but the upper bits of all of them, filtered apart, are nearly all of it, and what they are not is so little (63 times all taps) that it
/// is known by the lower 16 bits of the sum. It is one loop over the samples, with nothing looked up: so a compiler makes vectors
/// of it by itself, on any processor. (With the loop over taps outside it does so for some widths only.)
#[expect(
    clippy::inline_always,
    reason = "by itself it would make lines of its taps anew for each few samples, which takes longer than to filter"
)]
#[inline(always)]
fn filtered<const TAPS: usize, const W: usize>(
    lines: &[[i16; W]; TAPS],
    taps: &[i16; TAPS],
    (end, deep): (End, bool),
) -> [i16; W] {
    let mut out = [0i16; W];
    let up = LOW_BITS.wrapping_sub(end.first);
    for (slot, i) in out.iter_mut().zip(0..W) {
        let (mut low, mut high) = (0i16, 0i16);
        for (line, tap) in lines.iter().zip(taps) {
            let v = line.get(i).copied().unwrap_or(0);
            low = low.wrapping_add(v.wrapping_mul(*tap));
            if deep {
                high = high.wrapping_add(v.wrapping_shr(LOW_BITS).wrapping_mul(*tap));
            }
        }
        let v = if deep {
            let rest = low.wrapping_sub(high.wrapping_shl(LOW_BITS)).wrapping_add(end.round);
            let most = high.wrapping_shl(up).wrapping_sub(end.less);
            most.wrapping_add(rest.wrapping_shr(end.first))
        } else {
            low.wrapping_add(end.round).wrapping_shr(end.first).wrapping_sub(end.less)
        };
        *slot = v.wrapping_shr(end.more).wrapping_add(end.again);
    }
    out
}

/// Blocks are as wide as a power of two: they are made of columns of sixteen samples, or are one of less.
macro_rules! widths {
    ($wide:expr, $name:ident, ($($what:expr),+)) => {
        match $wide {
            2 => $name::<_, 2>($($what),+),
            4 => $name::<_, 4>($($what),+),
            8 => $name::<_, 8>($($what),+),
            _ => $name::<_, 16>($($what),+),
        }
    };
}

/// Those of eight taps that are not 0, halved, and which is the first of them. (There are never less than two; four take hardly longer.)
#[derive(Clone, Copy)]
enum Taps {
    Four([i16; 4]),
    Six([i16; 6]),
    Eight([i16; 8]),
}

impl Taps {
    fn new(taps: [i32; 8]) -> Self {
        let own @ [t0, t1, t2, t3, t4, t5, t6, t7] = taps.map(|v| half(v / 2));
        if (t0, t7) != (0, 0) {
            Self::Eight(own)
        } else if (t1, t6) != (0, 0) {
            Self::Six([t1, t2, t3, t4, t5, t6])
        } else {
            Self::Four([t2, t3, t4, t5])
        }
    }

    /// A block of rows of `wide`, each sample of it made of those next to it in a row of the frame; `start` is that of the first tap of eight.
    fn across(
        self,
        from: From<'_>,
        start: (i32, i32),
        end: (End, bool),
        wide: usize,
        out: &mut [i16],
    ) {
        match self {
            Self::Four(taps) => widths!(wide, across, (from, start, &taps, end, wide, out)),
            Self::Six(taps) => widths!(wide, across, (from, start, &taps, end, wide, out)),
            Self::Eight(taps) => widths!(wide, across, (from, start, &taps, end, wide, out)),
        }
    }

    /// The same of rows one after the other, of which `from` has seven more.
    fn down(self, from: &[i16], end: (End, bool), wide: usize, out: &mut [i16]) {
        match self {
            Self::Four(taps) => widths!(wide, down, (from, &taps, end, wide, out)),
            Self::Six(taps) => widths!(wide, down, (from, &taps, end, wide, out)),
            Self::Eight(taps) => widths!(wide, down, (from, &taps, end, wide, out)),
        }
    }
}

/// How many of eight taps come before the first of so many.
const fn before(taps: usize) -> usize {
    4usize.wrapping_sub(taps / 2)
}

/// [`Taps::across`].
fn across<const TAPS: usize, const W: usize>(
    from: From<'_>,
    (x, y): (i32, i32),
    taps: &[i16; TAPS],
    end: (End, bool),
    wide: usize,
    out: &mut [i16],
) {
    let mut room = [0u16; LONGEST + 7];
    let room = room.get_mut(..wide.wrapping_add(7)).unwrap_or_default();
    let mut rows = from.rows(y);
    for row in out.chunks_exact_mut(wide.max(1)) {
        let from = rows.next();
        let own = if let Some(own) = inside(from, x, room.len()) {
            own
        } else {
            stretched(from, x, room);
            &*room
        };
        let own = own.get(before(TAPS)..).unwrap_or_default();
        for (slots, x) in row.as_chunks_mut::<W>().0.iter_mut().zip((0..usize::MAX).step_by(W)) {
            let mut lines = [[0i16; W]; TAPS];
            // (Asked for once, all of it, so that it is not asked again for each line.)
            let long = TAPS.wrapping_add(W).wrapping_sub(1);
            let all = own.get(x..).and_then(|own| own.get(..long));
            let Some(all) = all else { continue };
            for (line, k) in lines.iter_mut().zip(0..TAPS) {
                if let Some(own) = all.get(k..).and_then(<[u16]>::first_chunk::<W>) {
                    *line = own.map(u16::cast_signed);
                }
            }
            *slots = filtered(&lines, taps, end);
        }
    }
}

/// [`Taps::down`].
fn down<const TAPS: usize, const W: usize>(
    from: &[i16],
    taps: &[i16; TAPS],
    end: (End, bool),
    wide: usize,
    out: &mut [i16],
) {
    let from = from.get(before(TAPS).wrapping_mul(wide)..).unwrap_or_default();
    let column = |row: &[i16], x: usize| row.get(x..).and_then(<[i16]>::first_chunk::<W>).copied();
    for x in (0..wide).step_by(W) {
        let mut rows = from.chunks_exact(wide.max(1));
        // (The last of them is the next row each time.)
        let mut lines = [[0i16; W]; TAPS];
        for (line, row) in lines.iter_mut().skip(1).zip(rows.by_ref().take(TAPS.wrapping_sub(1))) {
            *line = column(row, x).unwrap_or([0; W]);
        }
        for (slots, next) in out.chunks_exact_mut(wide.max(1)).zip(rows) {
            let Some(next) = column(next, x) else { break };
            let Some(slots) = slots.get_mut(x..).and_then(<[i16]>::first_chunk_mut::<W>) else {
                break;
            };
            lines.rotate_left(1);
            if let Some(last) = lines.last_mut() {
                *last = next;
            }
            *slots = filtered(&lines, taps, end);
        }
    }
}

/// [`fetch`] from a frame as large, where all samples are as far from those of the other frame.
fn fetch_even(
    from: From<'_>,
    start: (i32, i32),
    (wide, high): (usize, usize),
    filters: [u8; 2],
    cuts: Cuts,
    (rows, out): (&mut [i16], &mut [i16]),
) {
    // (Less than a 16th further is none.)
    let part = |v: i32, filter: u8, side: usize| {
        (v & 1023 >= 64).then(|| Taps::new(taps(filter, side, v & 1023)))
    };
    let (across, down) = (part(start.0, filters[1], wide), part(start.1, filters[0], high));
    let (left, top) = (start.0.wrapping_shr(PLACE_BITS), start.1.wrapping_shr(PLACE_BITS));
    // Of a filter three rows more are above, and four below; a column is the same.
    let before = left.wrapping_sub(3);
    let (top, count) =
        if down.is_some() { (top.wrapping_sub(3), high.wrapping_add(7)) } else { (top, high) };
    let deep = cuts.deep;
    // (One bit is gone already, as taps are halved.)
    let first = End::new(cuts.first.wrapping_sub(1), 0);
    // What a sample has more than 8 bits where it is filtered once, or not at all.
    let shift = 7u32.wrapping_sub(cuts.first);
    let rows = rows.get_mut(..count.wrapping_mul(wide)).unwrap_or_default();
    let out = out.get_mut(..high.wrapping_mul(wide)).unwrap_or_default();
    let Some(down) = down else {
        if let Some(taps) = across {
            taps.across(from, (before, top), (first, deep), wide, out);
            // (Of what is filtered once 16 bits are not all used.)
            let bits = cuts.second.wrapping_sub(7);
            let (round, less) = (1i16.wrapping_shl(bits) / 2, half(cuts.less));
            for slot in out {
                *slot = slot.wrapping_add(round).wrapping_shr(bits).wrapping_sub(less);
            }
            return;
        }
        let less = half(cuts.less);
        let mut from = from.rows(top);
        for out in out.chunks_exact_mut(wide.max(1)) {
            copied(from.next(), left, out);
            for slot in out {
                *slot = slot.wrapping_shl(cuts.last).wrapping_sub(less);
            }
        }
        return;
    };
    let (deep, bits) = if let Some(taps) = across {
        taps.across(from, (before, top), (first, deep), wide, rows);
        (true, cuts.second)
    } else {
        let mut from = from.rows(top);
        for row in rows.chunks_exact_mut(wide.max(1)) {
            copied(from.next(), left, row);
        }
        (deep, cuts.second.wrapping_sub(shift))
    };
    down.down(rows, (End::new(bits.wrapping_sub(1), cuts.less), deep), wide, out);
}

/// Block inter prediction (§7.11.3.4). `start`, `step`: where it begins in the other frame, and how far its samples are from each
/// other there. The first of two filters is that down.
fn fetch(
    from: From<'_>,
    (start, step): ((i32, i32), (i32, i32)),
    (wide, high): (usize, usize),
    filters: [u8; 2],
    cuts: Cuts,
    ((short, rows), out): ((&mut [i16], &mut [i32]), &mut [i16]),
) {
    if step == (1 << PLACE_BITS, 1 << PLACE_BITS) {
        return fetch_even(from, start, (wide, high), filters, cuts, (short, out));
    }
    let whole = |v: i32| v.wrapping_shr(PLACE_BITS);
    let last = |count: usize, step: i32| signed(count).wrapping_sub(1).wrapping_mul(step);
    let more = |v: i32| usize::try_from(v).unwrap_or(0);
    let part = 1023;
    let down = start.1 & part;
    let count = more(whole(down.wrapping_add(last(high, step.1)))).wrapping_add(8);
    let across = start.0 & part;
    let long = more(whole(across.wrapping_add(last(wide, step.0)))).wrapping_add(8);
    let first = whole(start.0).wrapping_sub(3);
    let mut line = [0i32; ROWS];
    let line = line.get_mut(..long).unwrap_or_default();
    let top = whole(start.1).wrapping_sub(3);
    for (row, y) in rows.chunks_exact_mut(wide.max(1)).take(count).zip(top..i32::MAX) {
        from.row((first, y), line);
        for (slot, i) in row.iter_mut().zip(0..i32::MAX) {
            let place = across.wrapping_add(step.0.wrapping_mul(i));
            let own = line.get(more(whole(place))..).and_then(<[i32]>::first_chunk::<8>);
            *slot = own.map_or(0, |own| cut(sum(&taps(filters[1], wide, place), own), cuts.first));
        }
    }
    for (out, i) in out.chunks_exact_mut(wide.max(1)).take(high).zip(0..i32::MAX) {
        let place = down.wrapping_add(step.1.wrapping_mul(i));
        let taps = taps(filters[0], high, place);
        let own = rows.get(more(whole(place)).wrapping_mul(wide)..).unwrap_or_default();
        for (slot, x) in out.iter_mut().zip(0usize..LONGEST) {
            let column = own.get(x..).unwrap_or_default().iter().step_by(wide.max(1));
            let all = taps
                .iter()
                .zip(column)
                .fold(0i32, |all, (tap, v)| all.wrapping_add(tap.wrapping_mul(*v)));
            *slot = cuts.kept(cut(all, cuts.second));
        }
    }
}

/// `Resolve divisor` (§7.11.3.7): a number and a shift that divide by `d`, about.
fn divisor(d: i64) -> (i64, u32) {
    let much = d.unsigned_abs();
    let bits = much.checked_ilog2().unwrap_or(0);
    let rest = much.wrapping_sub(1u64.wrapping_shl(bits));
    let which = if bits > 8 {
        let shift = bits.wrapping_sub(8);
        rest.wrapping_add(1u64.wrapping_shl(shift) / 2).wrapping_shr(shift)
    } else {
        rest.wrapping_shl(8u32.wrapping_sub(bits))
    };
    let own = i64::from(at::<u16>(&DIV_LUT, usize::try_from(which).unwrap_or(0)));
    (if d < 0 { own.wrapping_neg() } else { own }, bits.wrapping_add(14))
}

/// A warp as two shears (§7.11.3.6), if it is one that can be made so.
#[derive(Clone, Copy)]
pub(crate) struct Warp {
    by: [i64; 6],
    across: (i32, i32),
    down: (i32, i32),
}

impl Warp {
    pub(crate) fn new(by: [i32; 6]) -> Option<Self> {
        let by = by.map(i64::from);
        let one = 1i64.wrapping_shl(WARP_BITS);
        let (much, shift) = divisor(by[2]);
        let divide = |v: i128| {
            let v = v.wrapping_mul(much.into());
            let half = 1i128.wrapping_shl(shift) / 2;
            let own = v.wrapping_abs().wrapping_add(half).wrapping_shr(shift);
            i64::try_from(if v < 0 { own.wrapping_neg() } else { own }).unwrap_or(i64::MAX)
        };
        let gamma = divide(i128::from(by[4]).wrapping_shl(WARP_BITS));
        let delta = by[5]
            .wrapping_sub(divide(i128::from(by[3]).wrapping_mul(by[4].into())))
            .wrapping_sub(one);
        // (The lowest six bits do not count.)
        let fit = |v: i64| short(cut_long(v.clamp(-32_768, 32_767), 6).wrapping_shl(6));
        let across = (fit(by[2].wrapping_sub(one)), fit(by[3]));
        let down = (fit(gamma), fit(delta));
        let far = |(a, b): (i32, i32), times: i32| {
            a.wrapping_abs().wrapping_mul(4).wrapping_add(b.wrapping_abs().wrapping_mul(times))
        };
        let most = 1i32.wrapping_shl(WARP_BITS);
        (by[2] > 0 && far(across, 7) < most && far(down, 4) < most).then_some(Self {
            by,
            across,
            down,
        })
    }

    /// `Warp estimation` (§7.11.3.8): of what neighbours did.
    fn of(samples: &Samples, own: &Block) -> Option<Self> {
        let middle = |place: u32, side: u32| {
            place.wrapping_mul(4).wrapping_add(side.wrapping_mul(2)).cast_signed().wrapping_sub(1)
        };
        let (mid_y, mid_x) = (middle(own.row, own.high), middle(own.col, own.wide));
        let (y, x) = (mid_y.wrapping_mul(8), mid_x.wrapping_mul(8));
        let (down, over) = own.vectors[0];
        let product = |a: i32, b: i32| {
            i64::from(a.wrapping_mul(b).wrapping_shr(2).wrapping_add(a).wrapping_add(b))
        };
        let (mut a, mut bx, mut by) = ([0i64; 3], [0i64; 2], [0i64; 2]);
        for &[from_y, from_x, to_y, to_x] in samples.all.iter().take(samples.count) {
            let (sy, sx) = (from_y.wrapping_sub(y), from_x.wrapping_sub(x));
            let dy = to_y.wrapping_sub(y.wrapping_add(down));
            let dx = to_x.wrapping_sub(x.wrapping_add(over));
            let far = |a: i32, b: i32| a.wrapping_sub(b).wrapping_abs() >= NEIGHBOUR_FAR;
            if far(sx, dx) || far(sy, dy) {
                continue;
            }
            let add = |to: &mut i64, a: i32, b: i32, more: i64| {
                *to = to.wrapping_add(product(a, b)).wrapping_add(more);
            };
            add(&mut a[0], sx, sx, 8);
            add(&mut a[1], sx, sy, 4);
            add(&mut a[2], sy, sy, 8);
            add(&mut bx[0], sx, dx, 8);
            add(&mut bx[1], sy, dx, 4);
            add(&mut by[0], sx, dy, 4);
            add(&mut by[1], sy, dy, 8);
        }
        let cross =
            |a: i64, b: i64, c: i64, d: i64| a.wrapping_mul(b).wrapping_sub(c.wrapping_mul(d));
        let det = cross(a[0], a[2], a[1], a[1]);
        if det == 0 {
            return None;
        }
        let (mut much, shift) = divisor(det);
        let mut left = 0;
        if shift >= WARP_BITS {
            left = shift.wrapping_sub(WARP_BITS);
        } else {
            much = much.wrapping_shl(WARP_BITS.wrapping_sub(shift));
        }
        let divide = |v: i64, middle: i64| {
            let v = i128::from(v).wrapping_mul(much.into());
            let half = 1i128.wrapping_shl(left) / 2;
            let own = v.wrapping_abs().wrapping_add(half).wrapping_shr(left);
            let own = if v < 0 { own.wrapping_neg() } else { own };
            let most = i128::from(WARP_MOST).wrapping_sub(1);
            let middle_long = i128::from(middle);
            let own = own.clamp(middle_long.wrapping_sub(most), middle_long.wrapping_add(most));
            i64::try_from(own).unwrap_or(0)
        };
        let one = 1i64.wrapping_shl(WARP_BITS);
        let two = divide(cross(a[2], bx[0], a[1], bx[1]), one);
        let three = divide(cross(a[0], bx[1], a[1], bx[0]), 0);
        let four = divide(cross(a[2], by[0], a[1], by[1]), 0);
        let five = divide(cross(a[0], by[1], a[1], by[0]), one);
        let along = |v: i32, by_x: i64, by_y: i64| {
            let moved = i64::from(mid_x)
                .wrapping_mul(by_x)
                .wrapping_add(i64::from(mid_y).wrapping_mul(by_y));
            let own = i64::from(v).wrapping_shl(WARP_BITS.wrapping_sub(3)).wrapping_sub(moved);
            own.clamp(WARP_FAR.wrapping_neg(), WARP_FAR.wrapping_sub(1))
        };
        let zero = along(over, two.wrapping_sub(one), three);
        let first = along(down, four, five.wrapping_sub(one));
        Self::new([zero, first, two, three, four, five].map(short))
    }

    /// `Block warp` (§7.11.3.5), all of a block.
    fn fetch(
        &self,
        from: From<'_>,
        ((x, y), (halved_x, halved_y)): ((usize, usize), (u32, u32)),
        (wide, high): (usize, usize),
        cuts: Cuts,
        out: &mut [i16],
    ) {
        for top in (0..high).step_by(8) {
            for left in (0..wide).step_by(8) {
                let middle = |place: usize, more: usize, halved: u32| {
                    i64::from(signed(place.wrapping_add(more).wrapping_add(4))).wrapping_shl(halved)
                };
                let (src_x, src_y) = (middle(x, left, halved_x), middle(y, top, halved_y));
                let to = |a: i64, b: i64, c: i64, halved: u32| {
                    a.wrapping_mul(src_x)
                        .wrapping_add(b.wrapping_mul(src_y))
                        .wrapping_add(c)
                        .wrapping_shr(halved)
                };
                let by = &self.by;
                let (to_x, to_y) =
                    (to(by[2], by[3], by[0], halved_x), to(by[4], by[5], by[1], halved_y));
                let whole = |v: i64| short(v.wrapping_shr(WARP_BITS));
                let part = |v: i64| short(v & 0xFFFF);
                let taps = |v: i32| {
                    let which = usize::try_from(cut(v, 10).wrapping_add(64)).unwrap_or(0);
                    whole_row(&WARPED_FILTERS, which).map(i32::from)
                };
                let mut rows = [[0i32; 8]; 15];
                for (row, i) in rows.iter_mut().zip(-7i32..) {
                    let mut line = [0i32; 15];
                    from.row((whole(to_x).wrapping_sub(7), whole(to_y).wrapping_add(i)), &mut line);
                    let first = part(to_x).wrapping_add(self.across.1.wrapping_mul(i));
                    for ((slot, own), j) in
                        row.iter_mut().zip(line.array_windows::<8>()).zip(-4..i32::MAX)
                    {
                        let place = first.wrapping_add(self.across.0.wrapping_mul(j));
                        *slot = cut(sum(&taps(place), own), cuts.first);
                    }
                }
                let slots = out.chunks_exact_mut(wide.max(1)).skip(top);
                for ((slots, rows), i) in slots.zip(rows.array_windows::<8>()).zip(-4i32..4) {
                    let first = part(to_y).wrapping_add(self.down.1.wrapping_mul(i));
                    let slots = slots.iter_mut().skip(left).take(8);
                    for ((slot, column), j) in slots.zip(0..usize::MAX).zip(-4..i32::MAX) {
                        let place = first.wrapping_add(self.down.0.wrapping_mul(j));
                        let own = rows.map(|row| at(&row, column));
                        *slot = cuts.kept(cut(sum(&taps(place), &own), cuts.second));
                    }
                }
            }
        }
    }
}

/// How much the first counts at a place, of 64, by a wedge (§7.11.3.11): made for each block by itself.
fn wedge(block: u8, (which, other): (u8, bool), (wide, high): (usize, usize), out: &mut [u8]) {
    let shape = match high.cmp(&wide) {
        std::cmp::Ordering::Greater => 0usize,
        std::cmp::Ordering::Less => 1,
        std::cmp::Ordering::Equal => 2,
    };
    debug_assert!(block >= BLOCK_8X8, "smaller ones have none");
    let [way, x, y] = whole_row(at_row(&WEDGE_CODEBOOK, shape), which);
    let from = |eighths: u8, side: usize| {
        32usize.wrapping_sub(usize::from(eighths).wrapping_mul(side) / 8)
    };
    let (first_x, first_y) = (from(x, wide), from(y, high));
    let steep = |row: usize, col: usize| {
        // (Half a column further left in each row; from the middle on it is less than 0.)
        let shift = 16i32.wrapping_sub(signed(row.wrapping_add(1) / 2));
        let place = signed(col).wrapping_sub(shift).clamp(0, 63);
        let table =
            if row & 1 == 0 { &WEDGE_MASTER_OBLIQUE_EVEN } else { &WEDGE_MASTER_OBLIQUE_ODD };
        at::<u8>(table, usize::try_from(place).unwrap_or(0))
    };
    let less = |v: u8| 64u8.wrapping_sub(v);
    let master = |row: usize, col: usize| match way {
        0 => at(&WEDGE_MASTER_VERTICAL, row),
        1 => at(&WEDGE_MASTER_VERTICAL, col),
        2 => steep(col, row),
        3 => steep(row, col),
        4 => less(steep(row, 63usize.wrapping_sub(col))),
        _ => less(steep(col, 63usize.wrapping_sub(row))),
    };
    let own = |row: usize, col: usize| master(first_y.wrapping_add(row), first_x.wrapping_add(col));
    // Which side of it is the first is told by what is along its edges.
    let count = wide.wrapping_add(high).wrapping_sub(1);
    let above = (0..wide).map(|col| usize::from(own(0, col))).fold(0, usize::wrapping_add);
    let before = (1..high).map(|row| usize::from(own(row, 0))).fold(0, usize::wrapping_add);
    let mean = above.wrapping_add(before).checked_div(count).unwrap_or(0);
    let turned = (mean < 32) != other;
    for (slots, row) in out.chunks_exact_mut(wide.max(1)).take(high).zip(0..usize::MAX) {
        for (slot, col) in slots.iter_mut().zip(0..usize::MAX) {
            let v = own(row, col);
            *slot = if turned { less(v) } else { v };
        }
    }
}

/// How much the first of two counts for each sample of a block, of 64.
struct Shares<'m> {
    /// For each of light, in rows of `wide`.
    mask: &'m [u8],
    wide: usize,
    halved: (u32, u32),
    /// The way the block is predicted from the frame itself, where nothing but that says so; and its longer side.
    smooth: Option<u8>,
    side: usize,
}

impl Shares<'_> {
    fn row(&self, y: usize, out: &mut [u8]) {
        if let Some(mode) = self.smooth {
            let step = LONGEST.checked_div(self.side).unwrap_or(1);
            for (slot, x) in out.iter_mut().zip(0usize..LONGEST) {
                let far = match mode {
                    1 => y,
                    2 => x,
                    3 => y.min(x),
                    _ => {
                        *slot = 32;
                        continue;
                    }
                };
                *slot = at(&II_WEIGHTS_1D, far.wrapping_mul(step));
            }
            return;
        }
        // (Of colours it is the mean of what it is of light.)
        let (across, down) = (size(self.halved.0), self.halved.1);
        let row = |y: usize| self.mask.get(y.wrapping_mul(self.wide)..).unwrap_or_default();
        let first = row(y.wrapping_shl(down));
        let second = if down == 0 { first } else { row(y.wrapping_shl(down).wrapping_add(1)) };
        // (Never more than four times 64, and two.)
        if across == 0 {
            for (slot, (&a, &b)) in out.iter_mut().zip(first.iter().zip(second)) {
                *slot = a.wrapping_add(b).wrapping_add(1).wrapping_shr(1);
            }
            return;
        }
        let pairs = first.as_chunks::<2>().0.iter().zip(second.as_chunks::<2>().0);
        for (slot, ([a, b], [c, d])) in out.iter_mut().zip(pairs) {
            let sum = [a, b, c, d].iter().fold(2u16, |sum, &&v| sum.wrapping_add(v.into()));
            *slot = u8::try_from(sum.wrapping_shr(2)).unwrap_or(64);
        }
    }
}

/// `Distance weights` (§7.11.3.15): how much each of two frames counts, of 16, by how far they are.
fn by_time(first: i32, second: i32) -> (i32, i32) {
    let far = |v: i32| v.wrapping_abs().clamp(0, FURTHEST);
    let (d0, d1) = (far(second), far(first));
    let order = d0 <= d1;
    let (own, other) = (usize::from(order), usize::from(!order));
    // (If one of them is 0 it is the last, without asking: no number is less than 0.)
    let which = (0..3usize)
        .find(|&i| {
            let row = at_row(&QUANT_DIST_WEIGHT, i);
            let a = d0.wrapping_mul(at::<u8>(row, own).into());
            let b = d1.wrapping_mul(at::<u8>(row, other).into());
            if order { a > b } else { a < b }
        })
        .unwrap_or(3);
    let row = at_row(&QUANT_DIST_LOOKUP, which);
    (at::<u8>(row, own).into(), at::<u8>(row, other).into())
}

impl<'t> Maker<'t> {
    /// Which frame a name is of.
    fn used(&self, from: i8) -> Option<&'t Used<'t>> {
        self.past.used.get(usize::try_from(from).ok()?)?.as_ref()
    }

    /// Where a block of a plane is in another frame, and how far its samples are from each other there (§7.11.3.3).
    fn place_in(
        &self,
        used: &Used<'_>,
        plane: usize,
        (x, y): (usize, usize),
        (down, over): Vector,
    ) -> ((i32, i32), (i32, i32)) {
        let halved = self.halved(plane);
        let one = |place: usize, by: i32, halved: u32, scale: i64| {
            let own = i64::from(signed(place))
                .wrapping_mul(16)
                .wrapping_add(by.wrapping_mul(2).wrapping_shr(halved).into())
                .wrapping_add(8);
            let base = own.wrapping_mul(scale).wrapping_sub(8i64.wrapping_shl(SCALE_BITS));
            let start = cut_long(base, SCALE_BITS.wrapping_add(4).wrapping_sub(PLACE_BITS));
            let step = cut_long(scale, SCALE_BITS.wrapping_sub(PLACE_BITS));
            (short(start.wrapping_add(32)), short(step))
        };
        let (start_x, step_x) = one(x, over, halved.0, used.scale.0);
        let (start_y, step_y) = one(y, down, halved.1, used.scale.1);
        ((start_x, start_y), (step_x, step_y))
    }

    fn plane_of(&self, used: &'t Used<'t>, plane: usize) -> From<'t> {
        let halved = self.halved(plane);
        let last = |side: u32, halved: u32| {
            side.wrapping_add(halved).wrapping_shr(halved).wrapping_sub(1).cast_signed()
        };
        let last = (last(used.size.0, halved.0), last(used.size.1, halved.1));
        From { planes: used.planes, plane, last }
    }

    /// `compute_prediction` (§5.11.33) of a block from other frames.
    pub(crate) fn predict_between(&mut self, (map, planes): (&Map, &mut [Plane; 3]), own: &Block) {
        let local = match &own.way {
            Moving::Warped(samples) => Warp::of(samples, own),
            Moving::Along | Moving::WithNeighbours => None,
        };
        for plane in 0..if own.coloured { 3usize } else { 1 } {
            let (halved_x, halved_y) = self.halved(plane);
            let place = (
                size(own.col.wrapping_shr(halved_x)).wrapping_mul(4),
                size(own.row.wrapping_shr(halved_y)).wrapping_mul(4),
            );
            let side = |fours: u32, halved: u32| size(fours.wrapping_mul(4).wrapping_shr(halved));
            let small = (side(own.wide, halved_x), side(own.high, halved_y));
            let sides = (small.0.max(4), small.1.max(4));
            if let Some(mode) = own.with_intra {
                // (Such a block is of 8 by 8 at least: of colours the same is there.)
                let around =
                    Around { left: own.left, above: own.up, above_right: false, below_left: false };
                let way =
                    Way { mode: at(&[0, 1, 2, 9], mode), angle: 0, filter: None, edges: None };
                let log2 = |v: usize| v.checked_ilog2().unwrap_or(0);
                let depth = self.sequence.format.depth;
                if let Some(plane) = planes.get_mut(plane) {
                    intra(plane, place, (log2(sides.0), log2(sides.1)), around, way, depth);
                }
            }
            let moves = map.moves(own.row, own.col);
            // The colours of blocks of four samples are of two or four of them, if none is from the frame itself.
            let (x, y) = (u32::from(small.0 < 4), u32::from(small.1 < 4));
            let near = |down: u32, over: u32| {
                map.moves(
                    own.row.wrapping_sub(y).wrapping_add(down),
                    own.col.wrapping_sub(x).wrapping_add(over),
                )
            };
            let each = [near(0, 0), near(0, x), near(y, 0), near(y, x)];
            if (x, y) == (0, 0) || each.iter().any(|own| own.from[0] <= 0) {
                self.region(planes, own, plane, (place, sides), moves, local.as_ref());
            } else {
                for down in 0..=y {
                    for over in 0..=x {
                        let which = size(down.wrapping_mul(2).wrapping_add(over));
                        let place = (
                            place.0.wrapping_add(size(over).wrapping_mul(small.0)),
                            place.1.wrapping_add(size(down).wrapping_mul(small.1)),
                        );
                        self.region(planes, own, plane, (place, small), at(&each, which), None);
                    }
                }
            }
            if matches!(own.way, Moving::WithNeighbours) {
                self.overlap((map, &mut *planes), own, plane, sides);
            }
        }
    }

    /// §7.11.3.1: a part of a plane, by the vectors of one block.
    fn region(
        &mut self,
        planes: &mut [Plane; 3],
        own: &Block,
        plane: usize,
        (to_place, sides): ((usize, usize), (usize, usize)),
        moves: Moves,
        local: Option<&Warp>,
    ) {
        let depth = self.sequence.format.depth;
        let two = moves.from[1] > 0;
        let cuts = Cuts::new(depth, two);
        let whole = self.frame.uses.as_ref().is_some_and(|own| own.whole);
        let count = sides.0.wrapping_mul(sides.1);
        for list in 0..if two { 2usize } else { 1 } {
            let name = at(&moves.from, list);
            let Some(used) = self.used(name) else { return };
            let from = self.plane_of(used, plane);
            let motion: Motion = at(&self.frame.motions, usize::try_from(name).unwrap_or(0));
            let global = matches!(own.mode, GLOBAL | GLOBAL_GLOBAL)
                && motion.kind > Moved::Along
                && used.scale == (1 << SCALE_BITS, 1 << SCALE_BITS);
            let warp = if sides.0 < 8 || sides.1 < 8 || whole {
                None
            } else if let Some(local) = local {
                Some(*local)
            } else if global {
                Warp::new(motion.by)
            } else {
                None
            };
            let halved = self.halved(plane);
            let (down, over) = at(&moves.vectors, list);
            let at_place = self.place_in(used, plane, to_place, (down.into(), over.into()));
            let Some(room) = &mut self.room else { return };
            let Some(out) = room.two.get_mut(list).and_then(|own| own.get_mut(..count)) else {
                return;
            };
            if let Some(warp) = warp {
                warp.fetch(from, (to_place, halved), sides, cuts, out);
            } else {
                fetch(
                    from,
                    at_place,
                    sides,
                    moves.filters,
                    cuts,
                    ((&mut room.short, &mut room.rows), out),
                );
            }
        }
        self.blend(planes, own, plane, (to_place, sides), two);
    }

    /// Makes one of two, or of what is there, and puts it into the frame.
    fn blend(
        &mut self,
        planes: &mut [Plane; 3],
        own: &Block,
        plane: usize,
        ((x, y), (wide, high)): ((usize, usize), (usize, usize)),
        two: bool,
    ) {
        let (depth, halved) = (self.sequence.format.depth, self.halved(plane));
        let cuts = Cuts::new(depth, two);
        let white = 1i32.wrapping_shl(depth.into()).wrapping_sub(1);
        let frames = [0, 1usize].map(|which| {
            let name = usize::try_from(at(&own.from, which)).unwrap_or(0);
            at(&self.past.frames, name)
        });
        let Some(room) = &mut self.room else { return };
        let Some(to) = planes.get_mut(plane) else { return };
        let [first, second] = &room.two;
        let own_wide = size(own.wide).wrapping_mul(4);
        let rows = to.rows(x, y, wide).take(high);
        let most = half(white);
        let shown = |v: i32| packed(v).max(0).min(most).cast_unsigned();
        // What there is less of samples that are kept, for each time one is counted.
        let less = |times: i32| times.wrapping_mul(cuts.less);
        let all = rows.zip(first.chunks_exact(wide.max(1)).zip(second.chunks_exact(wide.max(1))));
        if !two && own.with_intra.is_none() {
            for (row, (own, _)) in all {
                for (slot, v) in row.iter_mut().zip(own) {
                    *slot = (*v).max(0).min(most).cast_unsigned();
                }
            }
            return;
        }
        if two && matches!(own.mix, Mix::Mean) {
            // (16 bits are enough: black is what two times `LESS` are less than nothing, and white is 2^15 more at most. What is beyond 16 bits
            // is beyond one of these too, and so is the least or the most there is of it.)
            let bits = cuts.last.wrapping_add(1);
            let round = 1i16.wrapping_shl(bits) / 2;
            let black = half(less(2).wrapping_shr(bits));
            for (row, (one, other)) in all {
                for (slot, (one, other)) in row.iter_mut().zip(one.iter().zip(other)) {
                    let sum = one.saturating_add(*other).saturating_add(round);
                    let v = sum.wrapping_shr(bits).wrapping_add(black);
                    *slot = v.max(0).min(most).cast_unsigned();
                }
            }
            return;
        }
        if two && matches!(own.mix, Mix::ByTime) {
            let ((a, b), bits) = (by_time(frames[0], frames[1]), 4u32);
            let (a, b, less) = (half(a), half(b), less(a.wrapping_add(b)));
            for (row, (one, other)) in all {
                for (slot, (one, other)) in row.iter_mut().zip(one.iter().zip(other)) {
                    let sum = times(*one, a).wrapping_add(times(*other, b)).wrapping_add(less);
                    *slot = shown(cut(sum, bits.wrapping_add(cuts.last)));
                }
            }
            return;
        }
        if plane == 0 {
            match own.mix {
                Mix::Wedge(which, other) => {
                    wedge(own.block, (which, other), (wide, high), &mut room.mask);
                }
                Mix::ByDifference(other) => {
                    // (Two samples are never 2^16 apart, less what is added to round; and a 16th of what is left is small.)
                    let bits = u32::from(depth).wrapping_sub(8).wrapping_add(cuts.last);
                    let round = 1u16.wrapping_shl(bits) / 2;
                    let count = wide.wrapping_mul(high);
                    let both = first.iter().zip(second);
                    for (slot, (a, b)) in room.mask.iter_mut().take(count).zip(both) {
                        let far = a.abs_diff(*b).wrapping_add(round).wrapping_shr(bits);
                        let much = (far / 16).wrapping_add(38).cast_signed().min(64);
                        let [much, _] = much.to_le_bytes();
                        *slot = if other { 64u8.wrapping_sub(much) } else { much };
                    }
                }
                Mix::Mean | Mix::ByTime => {}
            }
        }
        let smooth = own.with_intra.filter(|_| !matches!(own.mix, Mix::Wedge(..)));
        let masks =
            Shares { mask: &room.mask, wide: own_wide, halved, smooth, side: wide.max(high) };
        let mut shares = [0u8; LONGEST];
        let last = 6u32.wrapping_add(cuts.last);
        for ((row, (one, other)), y) in all.zip(0..usize::MAX) {
            masks.row(y, shares.get_mut(..wide).unwrap_or_default());
            // (With what is predicted from the frame itself, that is what counts so much.)
            let samples = row.iter_mut().zip(&shares).zip(one.iter().zip(other));
            if two {
                for ((slot, &much), (&one, &other)) in samples {
                    let much = i16::from(much);
                    let sum = times(one, much).wrapping_add(times(other, 64i16.wrapping_sub(much)));
                    *slot = shown(cut(sum.wrapping_add(less(64)), last));
                }
            } else {
                for ((slot, &much), (&one, _)) in samples {
                    let much = i16::from(much);
                    let one = half(cut(one.into(), cuts.last).clamp(0, white));
                    let rest = times(one, 64i16.wrapping_sub(much));
                    *slot = shown(cut(times(slot.cast_signed(), much).wrapping_add(rest), 6));
                }
            }
        }
    }

    /// `Overlapped motion compensation` (§7.11.3.9): near its edges a block is also as its neighbours moved.
    fn overlap(
        &mut self,
        (map, planes): (&Map, &mut [Plane; 3]),
        own: &Block,
        plane: usize,
        (wide, high): (usize, usize),
    ) {
        let (halved_x, halved_y) = self.halved(plane);
        for across in [true, false] {
            if !(if across { own.up } else { own.left }) {
                continue;
            }
            // (Colours of 4 by 8 have none from above.)
            if across && wide.min(high) < 8 && wide.max(high) < 16 {
                continue;
            }
            let (first, side, end) = if across {
                (own.col, own.wide, map.across)
            } else {
                (own.row, own.high, map.down)
            };
            let most = side.checked_ilog2().unwrap_or(0).min(4);
            let (mut four, mut count) = (first, 0);
            while count < most && four < end.min(first.wrapping_add(side)) {
                let (row, col) = if across {
                    (own.row.wrapping_sub(1), four | 1)
                } else {
                    (four | 1, own.col.wrapping_sub(1))
                };
                let (fours_wide, fours_high) = block_fours(map.cell(row, col).block);
                let step = if across { fours_wide } else { fours_high }.clamp(2, 16);
                let moves = map.moves(row, col);
                if moves.from[0] > 0 {
                    count = count.wrapping_add(1);
                    let samples = size(step).wrapping_mul(4);
                    let sides = if across {
                        (
                            wide.min(samples.wrapping_shr(halved_x)),
                            (high / 2).min(32usize.wrapping_shr(halved_y)),
                        )
                    } else {
                        (
                            (wide / 2).min(32usize.wrapping_shr(halved_x)),
                            high.min(samples.wrapping_shr(halved_y)),
                        )
                    };
                    let (col, row) = if across { (four, own.row) } else { (own.col, four) };
                    let to = (
                        size(col).wrapping_mul(4).wrapping_shr(halved_x),
                        size(row).wrapping_mul(4).wrapping_shr(halved_y),
                    );
                    self.overlap_one(planes, plane, (to, sides), moves, across);
                }
                four = four.wrapping_add(step);
            }
        }
    }

    fn overlap_one(
        &mut self,
        planes: &mut [Plane; 3],
        plane: usize,
        (to_place, sides): ((usize, usize), (usize, usize)),
        moves: Moves,
        across: bool,
    ) {
        let Some(used) = self.used(moves.from[0]) else { return };
        let from = self.plane_of(used, plane);
        let depth = self.sequence.format.depth;
        let (down, over) = moves.vectors[0];
        let at_place = self.place_in(used, plane, to_place, (down.into(), over.into()));
        let Some(room) = &mut self.room else { return };
        let [out, _] = &mut room.two;
        fetch(
            from,
            at_place,
            sides,
            moves.filters,
            Cuts::new(depth, false),
            ((&mut room.short, &mut room.rows), out),
        );
        let mask: &[u8] = match if across { sides.1 } else { sides.0 } {
            2 => &OBMC_MASK_2,
            4 => &OBMC_MASK_4,
            8 => &OBMC_MASK_8,
            16 => &OBMC_MASK_16,
            _ => &OBMC_MASK_32,
        };
        let white = 1i32.wrapping_shl(depth.into()).wrapping_sub(1);
        let Some(to) = planes.get_mut(plane) else { return };
        let rows = to.rows(to_place.0, to_place.1, sides.0).take(sides.1);
        for ((row, own), y) in rows.zip(out.chunks_exact(sides.0.max(1))).zip(0..usize::MAX) {
            for ((slot, v), x) in row.iter_mut().zip(own).zip(0..usize::MAX) {
                let much = i32::from(at::<u8>(mask, if across { y } else { x }));
                let rest = 64i32.wrapping_sub(much);
                let own = i32::from(*slot).wrapping_mul(much);
                let sum = own.wrapping_add(rest.wrapping_mul(i32::from(*v).clamp(0, white)));
                *slot = u16::try_from(cut(sum, 6)).unwrap_or(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Block, Cuts, End, SUBPEL_FILTERS, Samples, Taps, WARPED_FILTERS, Warp, by_time, cut,
        divisor, half, wedge,
    };

    /// Each filter there is, down a block of each width, against what the standard says; of samples that go as far as they can: at one end
    /// or the other, by turns that fit the taps or by chance.
    #[test]
    fn filters_in_16_bits_are_those_of_the_standard() {
        let mut state = 1u32;
        let mut next = || {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            state >> 16
        };
        // Samples of 8 bits; of 10 and 12; and as they are between two filters, where all 16 are used.
        let kinds = [(0, 255, false), (0, 1023, true), (0, 4095, true), (-9000, 23_700, true)];
        for (least, most, deep) in kinds {
            for (which, bits, less) in [(0, 3, 0), (1, 5, 0), (2, 7, 8192), (3, 11, 0), (4, 9, 0)] {
                for all in SUBPEL_FILTERS.iter().flatten() {
                    let taps = all.map(i32::from);
                    for wide in [2usize, 4, 8, 16, 64] {
                        let high = 3;
                        let turn = next();
                        let from: Vec<i16> = (0..wide * (high + 7))
                            .map(|at| {
                                let row = at / wide;
                                let sign = taps[(row + 7 - usize::from(turn % 3 == 0)) % 8] < 0;
                                let v = match turn % 4 {
                                    0 => next().cast_signed() % (most - least + 1) + least,
                                    1 => {
                                        if next() & 1 == 0 {
                                            least
                                        } else {
                                            most
                                        }
                                    }
                                    2 => {
                                        if sign {
                                            least
                                        } else {
                                            most
                                        }
                                    }
                                    _ => {
                                        if sign {
                                            most
                                        } else {
                                            least
                                        }
                                    }
                                };
                                half(v)
                            })
                            .collect();
                        let mut out = vec![0i16; wide * high];
                        let end = (End::new(bits - 1, less), deep);
                        Taps::new(taps).down(&from, end, wide, &mut out);
                        for (at, &own) in out.iter().enumerate() {
                            let sum: i32 =
                                (0..8).map(|k| taps[k] * i32::from(from[at + k * wide])).sum();
                            let wanted = cut(sum, bits) - less;
                            // (What does not fit 16 bits is never asked for.)
                            if i16::try_from(wanted).is_ok() {
                                assert_eq!(
                                    i32::from(own),
                                    wanted,
                                    "{which} {deep} {wide} {taps:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_divisor_is_a_number_and_a_shift() {
        // To about one in 512, as of the 8 bits after the first only are looked at.
        for d in [1i64, 2, 3, 5, 255, 256, 257, 511, 512, 513, 1023, 99_999, 1 << 40, (1 << 41) - 1]
        {
            let (own, shift) = divisor(d);
            let (one, own_one) = (1i128 << shift, i128::from(own) * i128::from(d));
            assert!((own_one - one).abs() * 500 < one, "{d}: {own} {shift}");
            assert_eq!(divisor(-d), (-own, shift), "-{d}");
        }
    }

    #[test]
    fn neighbours_that_went_elsewhere_say_nothing_of_a_warp() {
        // A block of 16 by 16 at 0 that stays, and three neighbours that do, or nearly.
        let own = Block { wide: 4, high: 4, ..Block::default() };
        let of = |more: &[[i32; 4]]| {
            let mut samples = Samples::default();
            for (slot, own) in
                samples.all.iter_mut().zip([[-8, 40, -8, 40], [40, -8, 40, -8]].iter().chain(more))
            {
                *slot = *own;
                samples.count += 1;
            }
            Warp::of(&samples, &own).map(|own| own.by)
        };
        let two = of(&[]);
        assert!(two.is_some());
        // Less than 32 samples more or less than the block, both down and across.
        for (down, over, is_used) in [
            (255, 0, true),
            (0, -255, true),
            (256, 0, false),
            (0, 256, false),
            (-256, 9, false),
            (9, -256, false),
            (300, 300, false),
        ] {
            let three = of(&[[-8, 90, -8 + down, 90 + over]]);
            assert_eq!(three != two, is_used, "{down} {over}");
        }
    }

    #[test]
    fn a_wedge_begins_with_the_side_that_counts_more_along_its_edges() {
        // (None is within a half of 32, so how the mean is rounded is of no matter.)
        for block in 3..=9u8 {
            let side = |fours: u32| usize::try_from(fours * 4).unwrap();
            let (wide, high) = crate::tile::block_fours(block);
            let (wide, high) = (side(wide), side(high));
            for which in 0..16 {
                let made = |other| {
                    let mut out = vec![0u8; wide * high];
                    wedge(block, (which, other), (wide, high), &mut out);
                    out
                };
                let (one, two) = (made(false), made(true));
                let edges = one[..wide].iter().chain(one[wide..].iter().step_by(wide));
                let sum: usize = edges.map(|&v| usize::from(v)).sum();
                assert!(sum * 2 > (wide + high - 1) * 65, "{block} {which}");
                assert!(one.iter().zip(&two).all(|(a, b)| a + b == 64), "{block} {which}");
            }
        }
    }

    /// Samples between two filters, and after them, are held in 16 bits.
    #[test]
    fn there_is_room_for_filtered_samples() {
        let of = |all: &[i16; 8], sign: i32| {
            all.iter().map(|v| (i32::from(*v) * sign).max(0)).sum::<i32>()
        };
        for all in SUBPEL_FILTERS.iter().flatten() {
            assert!(all.iter().all(|v| v % 2 == 0));
            assert!(of(all, 1).max(of(all, -1)) / 2 * 255 <= i32::from(i16::MAX));
        }
        // The furthest a filter goes past white, and past black.
        let warps = WARPED_FILTERS.map(|all| all.map(i16::from));
        let filters = || SUBPEL_FILTERS.iter().flatten().chain(&warps);
        let most = |sign: i32| filters().map(|all| of(all, sign)).max().unwrap();
        let (up, down) = (most(1), most(-1));
        let fits = |v: i32| assert!(i16::try_from(v).is_ok(), "{v}");
        for (depth, white) in [(8, 255), (10, 1023), (12, 4095)] {
            for two in [false, true] {
                let cuts = Cuts::new(depth, two);
                let (light, dark) = (cut(up * white, cuts.first), cut(-down * white, cuts.first));
                fits(light);
                fits(dark);
                fits(cut(up * light - down * dark, cuts.second) - cuts.less);
                fits(cut(up * dark - down * light, cuts.second) - cuts.less);
            }
        }
    }

    #[test]
    fn the_nearer_of_two_frames_counts_for_more() {
        // Each limit, at it and past it: the ratios are 3 to 2, 5 to 2 and 7 to 2 (`Quant_Dist_Weight`, §7.11.3.15).
        for (far, near, wanted) in [
            (1, 1, (7, 9)),
            (4, 3, (7, 9)),
            (3, 2, (5, 11)),
            (2, 1, (5, 11)),
            (5, 2, (4, 12)),
            (3, 1, (4, 12)),
            (7, 2, (3, 13)),
            (31, 1, (3, 13)),
            // (No more than 31 frames count: 11 to 1 would be the last.)
            (99, 9, (4, 12)),
            (1, 0, (3, 13)),
            (0, 0, (3, 13)),
        ] {
            assert_eq!(by_time(far, near), wanted, "{far} {near}");
            assert_eq!(by_time(-far, near), wanted, "{far} {near}");
            if far != near {
                assert_eq!(by_time(near, -far), (wanted.1, wanted.0), "{near} {far}");
            }
        }
    }

    #[test]
    fn a_warp_slants_no_more_than_it_may() {
        // No film shows it, for `aomenc` makes none that slants more. (`warpValid`, §7.11.3.6: 4 times how much wider it is and
        // 7 times how far a row goes over have to be less than 1 together; and 4 times the same of columns, and of higher.)
        const ONE: i32 = 1 << 16;
        for (by, valid) in [
            ([0, 0, ONE, 0, 0, ONE], true),
            ([0, 0, ONE, 9344, 0, ONE], true),
            ([0, 0, ONE, 9408, 0, ONE], false),
            ([0, 0, ONE, -9344, 0, ONE], true),
            ([0, 0, ONE, -9408, 0, ONE], false),
            ([0, 0, ONE + 16_320, 0, 0, ONE], true),
            ([0, 0, ONE + 16_384, 0, 0, ONE], false),
            ([0, 0, ONE, 0, 16_320, ONE], true),
            ([0, 0, ONE, 0, 16_384, ONE], false),
            ([0, 0, ONE, 0, 0, ONE - 16_320], true),
            ([0, 0, ONE, 0, 0, ONE - 16_384], false),
            ([0, 0, 0, 0, 0, ONE], false),
        ] {
            assert_eq!(Warp::new(by).is_some(), valid, "{by:?}");
        }
    }
}
