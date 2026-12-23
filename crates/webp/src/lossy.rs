//! Lossy images: one key frame of VP8 (RFC 6386), to the very pixels of libwebp.
//!
//! The first partition says how each square of 16 by 16 pixels is guessed from those before it, the
//! others what is left after the guess. The whole picture is made so, then its edges are smoothed, and
//! then its colours, at half the size each way, are drawn as large as its light.

use crate::tables::{CHANCES, CHANGES, Chances, GUESSES, MEAN_STEPS, STEPS};
use crate::{Error, Meter, zeroed};

/// Units of work a square of 16 by 16: guessing, smoothing and colours; and a block of coefficients, and
/// each of them.
const SQUARE_WORK: u64 = 6000;
const BLOCK_WORK: u64 = 24;
const COEFFICIENT_WORK: u64 = 24;

/// Decisions of an arithmetic coder.
struct Decisions<'a> {
    rest: &'a [u8],
    value: u64,
    /// The range less than 256; and how many bits there are below the eight compared with it.
    range: u32,
    count: i32,
    over: bool,
}

impl<'a> Decisions<'a> {
    fn new(data: &'a [u8]) -> Self {
        let mut own = Self { rest: data, value: 0, range: 255, count: -8, over: false };
        own.fill();
        own
    }

    #[inline]
    fn fill(&mut self) {
        if let Some((four, rest)) = self.rest.split_first_chunk::<4>() {
            self.value = self.value.wrapping_shl(32) | u64::from(u32::from_be_bytes(*four));
            self.count = self.count.wrapping_add(32);
            self.rest = rest;
        } else if let Some((&byte, rest)) = self.rest.split_first() {
            self.value = self.value.wrapping_shl(8) | u64::from(byte);
            self.count = self.count.wrapping_add(8);
            self.rest = rest;
        } else {
            // Past the end are zeros.
            self.value = self.value.wrapping_shl(8);
            self.over = true;
            self.count = self.count.wrapping_add(8);
        }
    }

    /// Whether something is so, which it is not in `chance` of 256 cases.
    #[inline]
    fn next(&mut self, chance: u8) -> bool {
        if self.count < 0 {
            self.fill();
        }
        let split = self.range.wrapping_sub(1).wrapping_mul(u32::from(chance)).wrapping_shr(8);
        let split = split.wrapping_add(1);
        let below = self.count.cast_unsigned();
        let at = u64::from(split).wrapping_shl(below);
        let yes = self.value >= at;
        if yes {
            self.value = self.value.wrapping_sub(at);
            self.range = self.range.wrapping_sub(split);
        } else {
            self.range = split;
        }
        let shift = self.range.leading_zeros().wrapping_sub(24);
        self.range = self.range.wrapping_shl(shift);
        self.count = self.count.wrapping_sub(shift.cast_signed());
        yes
    }

    fn flag(&mut self) -> bool {
        self.next(128)
    }

    fn number(&mut self, bits: u32) -> i32 {
        (0..bits).fold(0, |v, _| v.wrapping_shl(1) | i32::from(self.flag()))
    }

    /// A number and its sign after it.
    fn signed(&mut self, bits: u32) -> i32 {
        let v = self.number(bits);
        if self.flag() { v.wrapping_neg() } else { v }
    }

    /// One, if a flag says so; else 0.
    fn maybe(&mut self, bits: u32) -> i32 {
        if self.flag() { self.signed(bits) } else { 0 }
    }
}

/// What a square has in common with others of its segment: the steps its coefficients are in, and how
/// its edges are smoothed.
#[derive(Debug, Clone, Copy, Default)]
struct Segment {
    /// For the mean and for the rest: of light, of the light's means, and of colour.
    light: [i32; 2],
    means: [i32; 2],
    colour: [i32; 2],
    /// With one guess for the square, and with one for each small block.
    smooth: [Smooth; 2],
}

#[derive(Debug, Clone, Copy, Default)]
struct Smooth {
    /// 0: not at all.
    limit: i32,
    inner: i32,
    steep: i32,
}

/// A frame's header.
struct Header<'a> {
    first: Decisions<'a>,
    parts: Vec<Decisions<'a>>,
    segments: [Segment; 4],
    /// How likely a square's segment is each, if they are told.
    told: Option<[u8; 3]>,
    simple: bool,
    chances: Chances,
    /// How likely a square has coefficients, if that is told.
    empty: Option<u8>,
}

/// A frame's own size, from its first ten bytes, and how long the first partition is.
pub(crate) fn size(data: &[u8]) -> Result<((u32, u32), usize), Error> {
    let head = data.first_chunk::<10>().ok_or(Error::Truncated)?;
    let [a, b, c, s0, s1, s2, w0, w1, h0, h1] = *head;
    let bits = u32::from_le_bytes([a, b, c, 0]);
    if bits & 1 != 0 {
        return Err(Error::Corrupt("a lossy image that begins with no key frame"));
    }
    if [s0, s1, s2] != [0x9D, 1, 0x2A] {
        return Err(Error::Corrupt("no lossy image where one should be"));
    }
    if bits.wrapping_shr(1) & 7 > 3 {
        return Err(Error::Corrupt("a lossy image of no profile there is"));
    }
    if bits & 0x10 == 0 {
        return Err(Error::Corrupt("a lossy image that is not to be shown"));
    }
    let side = |low, high| u32::from(u16::from_le_bytes([low, high]) & 0x3FFF);
    let first = usize::try_from(bits.wrapping_shr(5)).unwrap_or(usize::MAX);
    Ok(((side(w0, w1), side(h0, h1)), first))
}

fn held(v: i32, most: i32) -> usize {
    usize::try_from(v.max(0).min(most)).unwrap_or(0)
}

impl<'a> Header<'a> {
    fn read(data: &'a [u8]) -> Result<Self, Error> {
        let (_, len) = size(data)?;
        let rest = data.get(10..).unwrap_or_default();
        let (first, rest) = rest.split_at_checked(len).unwrap_or((rest, &[]));
        let mut first = Decisions::new(first);
        let _colours_and_clamping = first.number(2);
        let (mut told, mut absolute) = (None, false);
        let (mut steps, mut levels) = ([0i32; 4], [0i32; 4]);
        let segmented = first.flag();
        if segmented {
            let map = first.flag();
            if first.flag() {
                absolute = first.flag();
                steps = steps.map(|_| first.maybe(7));
                levels = levels.map(|_| first.maybe(6));
            }
            if map {
                let chance = |v: i32| u8::try_from(v).unwrap_or(u8::MAX);
                told = Some(
                    [(); 3].map(|()| if first.flag() { chance(first.number(8)) } else { u8::MAX }),
                );
            }
        }
        let simple = first.flag();
        let (level, sharp) = (first.number(6), first.number(3));
        let (mut of_frame, mut of_small) = (0, 0);
        if first.flag() && first.flag() {
            // For each reference, and each kind of guess: a key frame has only the first of both.
            let all = [(); 8].map(|()| first.maybe(6));
            (of_frame, of_small) = (all[0], all[4]);
        }
        let count = 1usize.wrapping_shl(first.number(2).cast_unsigned());
        let (sizes, mut rest) =
            rest.split_at_checked(count.saturating_sub(1).saturating_mul(3)).unwrap_or_default();
        let mut parts = Vec::new();
        parts.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        for &[a, b, c] in sizes.as_chunks::<3>().0 {
            let len = usize::try_from(u32::from_le_bytes([a, b, c, 0])).unwrap_or(usize::MAX);
            let (own, after) = rest.split_at_checked(len).unwrap_or((rest, &[]));
            parts.push(Decisions::new(own));
            rest = after;
        }
        while parts.len() < count {
            parts.push(Decisions::new(rest));
            rest = &[];
        }

        let base = first.number(7);
        let more = [(); 5].map(|()| first.maybe(4));
        let mut segments = [Segment::default(); 4];
        for (segment, (step, own_level)) in segments.iter_mut().zip(steps.into_iter().zip(levels)) {
            let of = |own: i32, all: i32| {
                if !segmented {
                    all
                } else if absolute {
                    own
                } else {
                    own.wrapping_add(all)
                }
            };
            let q = of(step, base);
            let mean = |more: i32, most: i32| {
                i32::from(MEAN_STEPS.get(held(q.wrapping_add(more), most)).copied().unwrap_or(0))
            };
            let other = |more: i32| {
                i32::from(STEPS.get(held(q.wrapping_add(more), 127)).copied().unwrap_or(0))
            };
            segment.light = [mean(more[0], 127), other(0)];
            // (155 of 100, as libwebp has it, and 8 at least.)
            let means = other(more[2]).wrapping_mul(101_581).wrapping_shr(16).max(8);
            segment.means = [mean(more[1], 127).wrapping_mul(2), means];
            segment.colour = [mean(more[3], 117), other(more[4])];
            for (smooth, small) in segment.smooth.iter_mut().zip([0, of_small]) {
                let own = of(own_level, level).wrapping_add(of_frame).wrapping_add(small);
                *smooth = Smooth::of(own.clamp(0, 63), sharp);
                if level == 0 {
                    // (A frame that says so is not smoothed, whatever its parts say.)
                    *smooth = Smooth::default();
                }
            }
        }
        let _kept_for_later = first.flag();
        let mut chances = CHANCES;
        let all = chances.as_flattened_mut().as_flattened_mut().as_flattened_mut();
        let given = CHANGES.as_flattened().as_flattened().as_flattened();
        for (chance, &change) in all.iter_mut().zip(given) {
            if first.next(change) {
                *chance = u8::try_from(first.number(8)).unwrap_or(u8::MAX);
            }
        }
        let empty = first.flag().then(|| u8::try_from(first.number(8)).unwrap_or(u8::MAX));
        Ok(Self { first, parts, segments, told, simple, chances, empty })
    }
}

impl Smooth {
    fn of(level: i32, sharp: i32) -> Self {
        if level == 0 {
            return Self::default();
        }
        let mut inner = level;
        if sharp > 0 {
            inner = inner.wrapping_shr(if sharp > 4 { 2 } else { 1 }).min(9i32.wrapping_sub(sharp));
        }
        let inner = inner.max(1);
        let steep = if level >= 40 { 2 } else { i32::from(level >= 15) };
        Self { limit: level.wrapping_mul(2).wrapping_add(inner), inner, steep }
    }
}

/// How a square or a small block is guessed from what is above it and to the left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Guess {
    #[default]
    Mean,
    /// The one above and the one to the left, less the one in the corner.
    Slope,
    Above,
    Left,
}

/// The numbers small blocks' guesses have (11.2), of which the first four are a square's too.
const SMALL_MEAN: u8 = 0;
const SMALL_SLOPE: u8 = 1;
const SMALL_ABOVE: u8 = 2;
const SMALL_LEFT: u8 = 3;
const DOWN_LEFT: u8 = 4;
const DOWN_RIGHT: u8 = 5;
const RIGHT_DOWN: u8 = 6;
const LEFT_DOWN: u8 = 7;
const DOWN_EAST: u8 = 8;

/// A square: how it is guessed.
#[derive(Debug, Clone, Copy, Default)]
struct Square {
    segment: usize,
    /// It has no coefficients.
    empty: bool,
    /// Guesses for its sixteen small blocks, or one for all.
    small: Option<[u8; 16]>,
    light: Guess,
    colour: Guess,
}

/// What squares after it need to know of one: guesses of its last small blocks, and which of its blocks
/// have coefficients: four of light, two of each colour, and the means.
#[derive(Debug, Clone, Copy, Default)]
struct Edge {
    guesses: [u8; 4],
    light: [bool; 4],
    colours: [bool; 4],
    means: bool,
}

fn small_guess(d: &mut Decisions<'_>, above: u8, left: u8) -> u8 {
    let chances = GUESSES
        .get(usize::from(above))
        .and_then(|all| all.get(usize::from(left)))
        .copied()
        .unwrap_or([128; 9]);
    if !d.next(chances[0]) {
        SMALL_MEAN
    } else if !d.next(chances[1]) {
        SMALL_SLOPE
    } else if !d.next(chances[2]) {
        SMALL_ABOVE
    } else if !d.next(chances[3]) {
        if !d.next(chances[4]) {
            SMALL_LEFT
        } else if !d.next(chances[5]) {
            DOWN_RIGHT
        } else {
            RIGHT_DOWN
        }
    } else if !d.next(chances[6]) {
        DOWN_LEFT
    } else if !d.next(chances[7]) {
        LEFT_DOWN
    } else {
        DOWN_EAST.wrapping_add(u8::from(d.next(chances[8])))
    }
}

impl Header<'_> {
    fn square(&mut self, above: &mut Edge, left: &mut Edge) -> Square {
        let d = &mut self.first;
        let mut square = Square::default();
        if let Some([a, b, c]) = self.told {
            square.segment = if d.next(a) {
                usize::from(d.next(c)).wrapping_add(2)
            } else {
                usize::from(d.next(b))
            };
        }
        square.empty = self.empty.is_some_and(|chance| d.next(chance));
        if d.next(145) {
            let (guess, number) = if d.next(156) {
                if d.next(128) { (Guess::Slope, SMALL_SLOPE) } else { (Guess::Left, SMALL_LEFT) }
            } else if d.next(163) {
                (Guess::Above, SMALL_ABOVE)
            } else {
                (Guess::Mean, SMALL_MEAN)
            };
            square.light = guess;
            (above.guesses, left.guesses) = ([number; 4], [number; 4]);
        } else {
            let mut small = [0u8; 16];
            for (row, left) in small.as_chunks_mut::<4>().0.iter_mut().zip(&mut left.guesses) {
                for (slot, above) in row.iter_mut().zip(&mut above.guesses) {
                    *slot = small_guess(d, *above, *left);
                    (*above, *left) = (*slot, *slot);
                }
            }
            square.small = Some(small);
        }
        square.colour = if !d.next(142) {
            Guess::Mean
        } else if !d.next(114) {
            Guess::Above
        } else if d.next(183) {
            Guess::Slope
        } else {
            Guess::Left
        };
        square
    }
}

/// Coefficients in the order they come.
const ZIGZAG: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
/// The chances for each of them go by these.
const BANDS: [u8; 17] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7, 0];

/// Reads one block's coefficients from `first` on, in steps of `steps`; how far they go.
fn coefficients(
    d: &mut Decisions<'_>,
    chances: &[[[u8; 11]; 3]; 8],
    before: usize,
    steps: [i32; 2],
    first: usize,
    out: &mut [i16; 16],
) -> usize {
    let of = |n: usize, before: usize| {
        let band = usize::from(BANDS.get(n).copied().unwrap_or(0));
        chances.get(band).and_then(|all| all.get(before)).copied().unwrap_or([128; 11])
    };
    let mut p = of(first, before);
    let mut n = first;
    while n < 16 {
        if !d.next(p[0]) {
            return n;
        }
        while !d.next(p[1]) {
            n = n.wrapping_add(1);
            if n >= 16 {
                return 16;
            }
            p = of(n, 0);
        }
        let (v, seen) = if d.next(p[2]) { (large(d, &p), 2) } else { (1, 1) };
        let step = if n > 0 { steps[1] } else { steps[0] };
        let v = if d.next(128) { v.wrapping_neg() } else { v }.wrapping_mul(step);
        let [low, high, ..] = v.to_le_bytes();
        let at = usize::from(ZIGZAG.get(n).copied().unwrap_or(0));
        if let Some(slot) = out.get_mut(at) {
            *slot = i16::from_le_bytes([low, high]);
        }
        n = n.wrapping_add(1);
        p = of(n, seen);
    }
    16
}

/// A coefficient of 2 or more.
fn large(d: &mut Decisions<'_>, p: &[u8; 11]) -> i32 {
    // The bits of the four largest kinds, each with its chance.
    const BITS: [&[u8]; 4] = [
        &[173, 148, 140],
        &[176, 155, 140, 135],
        &[180, 157, 141, 134, 130],
        &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129],
    ];
    if !d.next(p[3]) {
        return if d.next(p[4]) { 3i32.wrapping_add(i32::from(d.next(p[5]))) } else { 2 };
    }
    if !d.next(p[6]) {
        if !d.next(p[7]) {
            return 5i32.wrapping_add(i32::from(d.next(159)));
        }
        let v = 7i32.wrapping_add(i32::from(d.next(165)).wrapping_mul(2));
        return v.wrapping_add(i32::from(d.next(145)));
    }
    let high = d.next(p[8]);
    let low = d.next(if high { p[10] } else { p[9] });
    let kind = usize::from(high).wrapping_mul(2).wrapping_add(usize::from(low));
    let bits = BITS.get(kind).copied().unwrap_or_default();
    let v = bits.iter().fold(0i32, |v, &chance| v.wrapping_mul(2) | i32::from(d.next(chance)));
    let from = 8i32.wrapping_shl(u32::try_from(kind).unwrap_or(0));
    v.wrapping_add(from).wrapping_add(3)
}

/// A square's coefficients: sixteen blocks of light, four of each colour; and how far each block's go.
struct Rest {
    blocks: [[i16; 16]; 24],
    ends: [usize; 24],
}

/// Reads what is left of a square after its guess; whether there is anything.
fn rest(
    d: &mut Decisions<'_>,
    chances: &Chances,
    segment: &Segment,
    whole: bool,
    (above, left): (&mut Edge, &mut Edge),
    out: &mut Rest,
    meter: &mut Meter,
) -> Result<bool, Error> {
    out.blocks = [[0; 16]; 24];
    out.ends = [0; 24];
    let mut read = 0usize;
    let (mut kind, mut first) = (3usize, 0usize);
    if whole {
        // The means of the sixteen blocks are a block of their own.
        let mut means = [0i16; 16];
        let before = usize::from(above.means).wrapping_add(usize::from(left.means));
        let end = coefficients(d, &chances[1], before, segment.means, 0, &mut means);
        (above.means, left.means) = (end > 0, end > 0);
        read = read.wrapping_add(end);
        if end > 0 {
            spread(&means, &mut out.blocks);
        }
        (kind, first) = (0, 1);
    }
    let chances_of = |kind: usize| chances.get(kind).unwrap_or(&chances[3]);
    let (light, colour) = out.blocks.split_at_mut(16);
    let (light_ends, colour_ends) = out.ends.split_at_mut(16);
    let rows = light.chunks_mut(4).zip(light_ends.chunks_mut(4)).zip(&mut left.light);
    for ((blocks, ends), left) in rows {
        for ((block, end), above) in blocks.iter_mut().zip(ends).zip(&mut above.light) {
            let before = usize::from(*above).wrapping_add(usize::from(*left));
            *end = coefficients(d, chances_of(kind), before, segment.light, first, block);
            (*above, *left) = (*end > first, *end > first);
            read = read.wrapping_add(*end);
            // (Its mean came before.)
            if block[0] != 0 {
                *end = (*end).max(1);
            } else if *end <= first {
                *end = 0;
            }
        }
    }
    let planes = colour.chunks_mut(4).zip(colour_ends.chunks_mut(4));
    let sides = above.colours.chunks_mut(2).zip(left.colours.chunks_mut(2));
    for ((blocks, ends), (above, left)) in planes.zip(sides) {
        for ((blocks, ends), left) in blocks.chunks_mut(2).zip(ends.chunks_mut(2)).zip(left) {
            for ((block, end), above) in blocks.iter_mut().zip(ends).zip(above.iter_mut()) {
                let before = usize::from(*above).wrapping_add(usize::from(*left));
                *end = coefficients(d, &chances[2], before, segment.colour, 0, block);
                (*above, *left) = (*end > 0, *end > 0);
                read = read.wrapping_add(*end);
            }
        }
    }
    meter.each(read, COEFFICIENT_WORK)?;
    Ok(out.ends.iter().any(|&end| end > 0))
}

/// The means of sixteen blocks from theirs (14.3).
fn spread(means: &[i16; 16], blocks: &mut [[i16; 16]; 24]) {
    let of = |i: usize| i32::from(means.get(i).copied().unwrap_or(0));
    let mut half = [0i32; 16];
    let both = |a: i32, b: i32, c: i32, d: i32| {
        let (sum, middle) = (a.wrapping_add(d), b.wrapping_add(c));
        let (less, within) = (a.wrapping_sub(d), b.wrapping_sub(c));
        [
            sum.wrapping_add(middle),
            within.wrapping_add(less),
            sum.wrapping_sub(middle),
            less.wrapping_sub(within),
        ]
    };
    for i in 0..4usize {
        let at = |row: usize| row.wrapping_mul(4).wrapping_add(i);
        for (row, v) in (0..4).zip(both(of(at(0)), of(at(1)), of(at(2)), of(at(3)))) {
            if let Some(slot) = half.get_mut(at(row)) {
                *slot = v;
            }
        }
    }
    for (row, blocks) in half.as_chunks::<4>().0.iter().zip(blocks.chunks_mut(4)) {
        let [a, b, c, d] = *row;
        for (block, v) in blocks.iter_mut().zip(both(a, b, c, d)) {
            let [low, high, ..] = v.wrapping_add(3).wrapping_shr(3).to_le_bytes();
            block[0] = i16::from_le_bytes([low, high]);
        }
    }
}

/// One of a picture's three planes, larger than it by an edge above and to the left, which is what there
/// is around it for guesses.
struct Plane {
    line: usize,
    pixels: Vec<u8>,
}

/// Pixels before each row: a corner, and as many as the square to the left has of the last.
const BEFORE: usize = 1;
/// Pixels after each row, which the last square's small blocks look at.
const AFTER: usize = 4;

fn held_byte(v: i32) -> u8 {
    u8::try_from(v.max(0)).unwrap_or(u8::MAX)
}

impl Plane {
    fn new(width: usize, height: usize) -> Result<Self, Error> {
        let line = width.saturating_add(BEFORE.wrapping_add(AFTER));
        let mut pixels = zeroed(line.saturating_mul(height.saturating_add(1)), 0u8)?;
        for (y, row) in (0..usize::MAX).zip(pixels.chunks_mut(line.max(1))) {
            if y == 0 {
                row.fill(127);
            } else if let Some(first) = row.first_mut() {
                *first = 129;
            }
        }
        Ok(Self { line, pixels })
    }

    /// Where a pixel is among all; those at -1 are the edge.
    fn at(&self, x: usize, y: usize) -> usize {
        y.wrapping_add(1).wrapping_mul(self.line).wrapping_add(x).wrapping_add(BEFORE)
    }

    /// `N` pixels from one place on.
    fn some<const N: usize>(&self, at: usize) -> [u8; N] {
        self.pixels.get(at..).and_then(|rest| rest.first_chunk::<N>()).copied().unwrap_or([0; N])
    }

    fn some_mut<const N: usize>(&mut self, at: usize) -> Option<&mut [u8; N]> {
        self.pixels.get_mut(at..)?.first_chunk_mut::<N>()
    }

    /// Guesses a block of `N` by `N` at a place.
    fn guess<const N: usize>(&mut self, (x, y): (usize, usize), guess: Guess) {
        let at = self.at(x, y);
        let above: [u8; N] = self.some(at.wrapping_sub(self.line));
        let corner = self.some::<1>(at.wrapping_sub(self.line).wrapping_sub(1))[0];
        let mut left = [0u8; N];
        for (slot, row) in left.iter_mut().zip(0usize..) {
            *slot = self.some::<1>(at.wrapping_add(row.wrapping_mul(self.line)).wrapping_sub(1))[0];
        }
        let sum = |all: &[u8; N]| all.iter().fold(0u32, |sum, &v| sum.wrapping_add(u32::from(v)));
        let bits = N.trailing_zeros();
        let mean = match (y > 0, x > 0) {
            (true, true) => {
                let sum = sum(&above).wrapping_add(sum(&left));
                sum.wrapping_add(1u32.wrapping_shl(bits)).wrapping_shr(bits.wrapping_add(1))
            }
            (false, false) => 128,
            (true, false) | (false, true) => {
                let sum = if y > 0 { sum(&above) } else { sum(&left) };
                sum.wrapping_add(1u32.wrapping_shl(bits.wrapping_sub(1))).wrapping_shr(bits)
            }
        };
        let mean = u8::try_from(mean).unwrap_or(u8::MAX);
        let line = self.line;
        for (row, &left) in (0usize..).zip(&left) {
            let Some(own) = self.some_mut::<N>(at.wrapping_add(row.wrapping_mul(line))) else {
                return;
            };
            match guess {
                Guess::Mean => own.fill(mean),
                Guess::Above => *own = above,
                Guess::Left => own.fill(left),
                Guess::Slope => {
                    let more = i32::from(left).wrapping_sub(i32::from(corner));
                    for (slot, &above) in own.iter_mut().zip(&above) {
                        *slot = held_byte(i32::from(above).wrapping_add(more));
                    }
                }
            }
        }
    }

    /// Guesses a small block, with these pixels to the right of what is above it (12.3).
    #[expect(clippy::too_many_lines, reason = "ten kinds, each a few lines")]
    fn guess_small(&mut self, at: usize, guess: u8, right: [u8; 4]) {
        let line = self.line;
        let [a0, a1, a2, a3] = self.some::<4>(at.wrapping_sub(line));
        let [a4, a5, a6, a7] = right;
        let side =
            |row: usize| self.some::<1>(at.wrapping_add(row.wrapping_mul(line)).wrapping_sub(1))[0];
        let corner = self.some::<1>(at.wrapping_sub(line).wrapping_sub(1))[0];
        let (l0, l1, l2, l3) = (side(0), side(1), side(2), side(3));
        let two = |a: u8, b: u8| {
            let sum = u16::from(a).wrapping_add(u16::from(b)).wrapping_add(1);
            u8::try_from(sum.wrapping_shr(1)).unwrap_or(u8::MAX)
        };
        let three = |a: u8, b: u8, c: u8| {
            let ends = u16::from(a).wrapping_add(u16::from(c)).wrapping_add(2);
            let sum = u16::from(b).wrapping_mul(2).wrapping_add(ends);
            u8::try_from(sum.wrapping_shr(2)).unwrap_or(u8::MAX)
        };
        let block: [[u8; 4]; 4] = match guess {
            SMALL_MEAN => {
                let sum = [a0, a1, a2, a3, l0, l1, l2, l3]
                    .iter()
                    .fold(4u32, |sum, &v| sum.wrapping_add(u32::from(v)));
                [[u8::try_from(sum.wrapping_shr(3)).unwrap_or(u8::MAX); 4]; 4]
            }
            SMALL_SLOPE => [l0, l1, l2, l3].map(|left| {
                let more = i32::from(left).wrapping_sub(i32::from(corner));
                [a0, a1, a2, a3].map(|above| held_byte(i32::from(above).wrapping_add(more)))
            }),
            SMALL_ABOVE => {
                [[three(corner, a0, a1), three(a0, a1, a2), three(a1, a2, a3), three(a2, a3, a4)];
                    4]
            }
            SMALL_LEFT => [
                [three(corner, l0, l1); 4],
                [three(l0, l1, l2); 4],
                [three(l1, l2, l3); 4],
                [three(l2, l3, l3); 4],
            ],
            DOWN_LEFT => {
                let v = [
                    three(a0, a1, a2),
                    three(a1, a2, a3),
                    three(a2, a3, a4),
                    three(a3, a4, a5),
                    three(a4, a5, a6),
                    three(a5, a6, a7),
                    three(a6, a7, a7),
                ];
                [
                    [v[0], v[1], v[2], v[3]],
                    [v[1], v[2], v[3], v[4]],
                    [v[2], v[3], v[4], v[5]],
                    [v[3], v[4], v[5], v[6]],
                ]
            }
            DOWN_RIGHT => {
                let v = [
                    three(l3, l2, l1),
                    three(l2, l1, l0),
                    three(l1, l0, corner),
                    three(l0, corner, a0),
                    three(corner, a0, a1),
                    three(a0, a1, a2),
                    three(a1, a2, a3),
                ];
                [
                    [v[3], v[4], v[5], v[6]],
                    [v[2], v[3], v[4], v[5]],
                    [v[1], v[2], v[3], v[4]],
                    [v[0], v[1], v[2], v[3]],
                ]
            }
            RIGHT_DOWN => {
                let (first, second) = (
                    [two(corner, a0), two(a0, a1), two(a1, a2), two(a2, a3)],
                    [
                        three(l0, corner, a0),
                        three(corner, a0, a1),
                        three(a0, a1, a2),
                        three(a1, a2, a3),
                    ],
                );
                [
                    first,
                    second,
                    [three(l1, l0, corner), first[0], first[1], first[2]],
                    [three(l2, l1, l0), second[0], second[1], second[2]],
                ]
            }
            LEFT_DOWN => {
                let (first, second) = (
                    [two(a0, a1), two(a1, a2), two(a2, a3), two(a3, a4)],
                    [three(a0, a1, a2), three(a1, a2, a3), three(a2, a3, a4), three(a3, a4, a5)],
                );
                [
                    first,
                    second,
                    [first[1], first[2], first[3], three(a4, a5, a6)],
                    [second[1], second[2], second[3], three(a5, a6, a7)],
                ]
            }
            DOWN_EAST => {
                let v = [
                    two(l3, l2),
                    three(l3, l2, l1),
                    two(l2, l1),
                    three(l2, l1, l0),
                    two(l1, l0),
                    three(l1, l0, corner),
                    two(l0, corner),
                    three(l0, corner, a0),
                    three(corner, a0, a1),
                    three(a0, a1, a2),
                ];
                [
                    [v[6], v[7], v[8], v[9]],
                    [v[4], v[5], v[6], v[7]],
                    [v[2], v[3], v[4], v[5]],
                    [v[0], v[1], v[2], v[3]],
                ]
            }
            _ => {
                let v = [
                    two(l0, l1),
                    three(l0, l1, l2),
                    two(l1, l2),
                    three(l1, l2, l3),
                    two(l2, l3),
                    three(l2, l3, l3),
                ];
                [[v[0], v[1], v[2], v[3]], [v[2], v[3], v[4], v[5]], [v[4], v[5], l3, l3], [l3; 4]]
            }
        };
        for (row, own) in (0usize..).zip(block) {
            if let Some(slot) = self.some_mut::<4>(at.wrapping_add(row.wrapping_mul(line))) {
                *slot = own;
            }
        }
    }

    /// Adds what is left of a small block after its guess (14.3, 14.4).
    fn add(&mut self, at: usize, block: &[i16; 16], end: usize) {
        if end == 0 {
            return;
        }
        let line = self.line;
        let places = [0usize, 1, 2, 3].map(|row| at.wrapping_add(row.wrapping_mul(line)));
        if end == 1 {
            let more = i32::from(block[0]).wrapping_add(4).wrapping_shr(3);
            for at in places {
                for slot in self.some_mut::<4>(at).into_iter().flatten() {
                    *slot = held_byte(i32::from(*slot).wrapping_add(more));
                }
            }
            return;
        }
        let one = |v: i32| v.wrapping_mul(20091).wrapping_shr(16).wrapping_add(v);
        let other = |v: i32| v.wrapping_mul(35468).wrapping_shr(16);
        let turned = |v: [i32; 4]| {
            let (sum, less) = (v[0].wrapping_add(v[2]), v[0].wrapping_sub(v[2]));
            let low = other(v[1]).wrapping_sub(one(v[3]));
            let high = one(v[1]).wrapping_add(other(v[3]));
            [
                sum.wrapping_add(high),
                less.wrapping_add(low),
                less.wrapping_sub(low),
                sum.wrapping_sub(high),
            ]
        };
        let columns =
            [0usize, 1, 2, 3].map(|column| {
                turned([0usize, 4, 8, 12].map(|row| {
                    i32::from(block.get(row.wrapping_add(column)).copied().unwrap_or(0))
                }))
            });
        for (row, at) in (0usize..).zip(places) {
            let mut across = columns.map(|column| column.get(row).copied().unwrap_or(0));
            across[0] = across[0].wrapping_add(4);
            let v = turned(across);
            for (slot, v) in self.some_mut::<4>(at).into_iter().flatten().zip(v) {
                *slot = held_byte(i32::from(*slot).wrapping_add(v.wrapping_shr(3)));
            }
        }
    }

    /// Smooths across an edge of `N` pixels that goes along a row (`level`) or a column, `at` its first
    /// pixel after the edge.
    fn smooth<const N: usize>(&mut self, at: usize, level: bool, how: How) {
        let line = self.line;
        let mut rows = [[0u8; N]; 8];
        if level {
            let first = at.wrapping_sub(line.wrapping_mul(4));
            for (row, k) in rows.iter_mut().zip(0usize..) {
                *row = self.some::<N>(first.wrapping_add(k.wrapping_mul(line)));
            }
            if smoothed(&mut rows, how) {
                // (The first and the last are only looked at.)
                for (k, row) in (1usize..7).zip(rows.iter().skip(1)) {
                    if let Some(own) = self.some_mut::<N>(first.wrapping_add(k.wrapping_mul(line)))
                    {
                        *own = *row;
                    }
                }
            }
            return;
        }
        let first = at.wrapping_sub(4);
        for k in 0..N {
            let across = self.some::<8>(first.wrapping_add(k.wrapping_mul(line)));
            for (row, v) in rows.iter_mut().zip(across) {
                if let Some(slot) = row.get_mut(k) {
                    *slot = v;
                }
            }
        }
        if smoothed(&mut rows, how) {
            for k in 0..N {
                if let Some(own) = self.some_mut::<8>(first.wrapping_add(k.wrapping_mul(line))) {
                    for (slot, row) in own.iter_mut().zip(&rows) {
                        *slot = row.get(k).copied().unwrap_or(0);
                    }
                }
            }
        }
    }
}

/// Smooths between the fourth and the fifth of eight rows (15.2 and 15.3); whether anything was changed.
/// Without a branch for any pixel, so that a processor does them side by side.
fn smoothed<const N: usize>(rows: &mut [[u8; N]; 8], how: How) -> bool {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = &mut *rows;
    let (simple, (most, corner)) = (how.inner.is_none(), how.inner.unwrap_or((0, 0)));
    let small = |v: i32| i16::try_from(v).unwrap_or(i16::MAX);
    let (limit, most, corner) = (small(how.limit), small(most), small(corner));
    let mut need = [0i16; N];
    let mut any = 0i16;
    let near = p1.iter().zip(&*p0).zip(q0.iter().zip(&*q1));
    let far = p3.iter().zip(&*p2).zip(q2.iter().zip(&*q3));
    let apart = |a: &u8, b: &u8| i16::from(a.abs_diff(*b));
    for (need, (((p1, p0), (q0, q1)), ((p3, p2), (q2, q3)))) in need.iter_mut().zip(near.zip(far)) {
        let step = apart(p0, q0).wrapping_mul(4).wrapping_add(apart(p1, q1));
        let steps = apart(p3, p2).max(apart(p2, p1)).max(apart(p1, p0));
        let steps = steps.max(apart(q0, q1)).max(apart(q1, q2)).max(apart(q2, q3));
        // All bits, or none.
        let yes = i16::from(step <= limit && (simple || steps <= most)).wrapping_neg();
        *need = yes;
        any |= yes;
    }
    if any == 0 {
        return false;
    }
    let wide = i16::from(how.wide && !simple).wrapping_neg();
    let near = p1.iter_mut().zip(p0).zip(q0.iter_mut().zip(q1));
    for ((need, (p2, q2)), ((p1, p0), (q0, q1))) in need.iter().zip(p2.iter_mut().zip(q2)).zip(near)
    {
        let of = |v: &u8| i16::from(*v);
        let sharp = (apart(p1, p0) > corner) | (apart(q0, q1) > corner) | simple;
        let sharp = i16::from(sharp).wrapping_neg();
        // As far as a byte with a sign goes; and an eighth of it.
        let short = |v: i16| v.clamp(-128, 127);
        let few = |v: i16| v.wrapping_shr(3).clamp(-16, 15);
        let slope = of(q0).wrapping_sub(of(p0)).wrapping_mul(3);
        let base = short(of(p1).wrapping_sub(of(q1)));
        // Over a corner, two pixels are changed.
        let all = slope.wrapping_add(base);
        let (corner_up, corner_down) = (few(all.wrapping_add(3)), few(all.wrapping_add(4)));
        // Else six of them, between squares, or four, within one.
        let part = |by: i16| short(all).wrapping_mul(by).wrapping_add(63).wrapping_shr(7);
        let (up, down) = (few(slope.wrapping_add(3)), few(slope.wrapping_add(4)));
        let half = down.wrapping_add(1).wrapping_shr(1);
        let pick = |mask: i16, yes: i16, no: i16| (yes & mask) | (no & !mask);
        let up = pick(sharp, corner_up, pick(wide, part(27), up)) & need;
        let down = pick(sharp, corner_down, pick(wide, part(27), down)) & need;
        let next = pick(wide, part(18), half) & !sharp & need;
        let last = part(9) & wide & !sharp & need;
        let held = |v: i16| {
            let [low, _] = v.clamp(0, 255).to_le_bytes();
            low
        };
        *p2 = held(of(p2).wrapping_add(last));
        *p1 = held(of(p1).wrapping_add(next));
        *p0 = held(of(p0).wrapping_add(up));
        *q0 = held(of(q0).wrapping_sub(down));
        *q1 = held(of(q1).wrapping_sub(next));
        *q2 = held(of(q2).wrapping_sub(last));
    }
    true
}

/// How an edge is smoothed: when, and, but for the simple way, when not; and how far to either side.
#[derive(Clone, Copy)]
struct How {
    limit: i32,
    inner: Option<(i32, i32)>,
    wide: bool,
}

/// A picture as it is made: light, and two colours at half its size.
struct Picture {
    light: Plane,
    colours: [Plane; 2],
}

impl Picture {
    /// Makes a square: its guess, and what is left.
    fn square(&mut self, (x, y): (usize, usize), square: &Square, rest: Option<&Rest>, last: bool) {
        let (left, top) = (x.wrapping_mul(16), y.wrapping_mul(16));
        let block = |i: usize| -> Option<(&[i16; 16], usize)> {
            let rest = rest?;
            Some((rest.blocks.get(i)?, *rest.ends.get(i)?))
        };
        if square.small.is_none() {
            self.light.guess::<16>((left, top), square.light);
        }
        // What is above and to the right is for all four rows of small blocks that of the first.
        let above = self.light.at(left, top).wrapping_sub(self.light.line);
        let mut right: [u8; 4] = self.light.some(above.wrapping_add(16));
        if last && y > 0 {
            right = [self.light.some::<1>(above.wrapping_add(15))[0]; 4];
        }
        for i in 0..16usize {
            let (dx, dy) = ((i & 3).wrapping_mul(4), (i / 4).wrapping_mul(4));
            let at = self.light.at(left.wrapping_add(dx), top.wrapping_add(dy));
            if let Some(&guess) = square.small.as_ref().and_then(|small| small.get(i)) {
                let near = if dx == 12 {
                    right
                } else {
                    self.light.some(at.wrapping_sub(self.light.line).wrapping_add(4))
                };
                self.light.guess_small(at, guess, near);
            }
            if let Some((own, end)) = block(i) {
                self.light.add(at, own, end);
            }
        }
        for (plane, first) in self.colours.iter_mut().zip([16usize, 20]) {
            let (left, top) = (x.wrapping_mul(8), y.wrapping_mul(8));
            plane.guess::<8>((left, top), square.colour);
            for i in 0..4usize {
                let (dx, dy) = ((i & 1).wrapping_mul(4), (i / 2).wrapping_mul(4));
                if let Some((own, end)) = block(first.wrapping_add(i)) {
                    let at = plane.at(left.wrapping_add(dx), top.wrapping_add(dy));
                    plane.add(at, own, end);
                }
            }
        }
    }

    /// Smooths a square's edges, and those within it when it is not all one guess.
    fn smooth(&mut self, (x, y): (usize, usize), smooth: Smooth, inside: bool, simple: bool) {
        if smooth.limit == 0 {
            return;
        }
        let how = |limit: i32, wide: bool| How {
            limit: limit.wrapping_mul(2).wrapping_add(1),
            inner: (!simple).then_some((smooth.inner, smooth.steep)),
            wide,
        };
        let (outer, inner) = (how(smooth.limit.wrapping_add(4), true), how(smooth.limit, false));
        let [first, second] = &mut self.colours;
        let planes: &mut [(&mut Plane, usize)] =
            &mut [(&mut self.light, 16usize), (first, 8), (second, 8)];
        let count = if simple { 1 } else { 3 };
        for (plane, side) in planes.iter_mut().take(count) {
            let side = *side;
            let line = plane.line;
            let at = plane.at(x.wrapping_mul(side), y.wrapping_mul(side));
            for (level, step, edge) in [(false, 1usize, x > 0), (true, line, y > 0)] {
                let mut one = |at: usize, how: How| {
                    if side == 16 {
                        plane.smooth::<16>(at, level, how);
                    } else {
                        plane.smooth::<8>(at, level, how);
                    }
                };
                if edge {
                    one(at, outer);
                }
                if inside {
                    let mut k = 4usize;
                    while k < side {
                        one(at.wrapping_add(k.wrapping_mul(step)), inner);
                        k = k.wrapping_add(4);
                    }
                }
            }
        }
    }
}

/// A decoded image: red, green and blue, and `spare` bytes after them, for each pixel; and how many rows
/// are as they should be.
pub(crate) struct Decoded {
    pub(crate) samples: Vec<u8>,
    pub(crate) rows: usize,
}

/// Decodes a frame of `width` by `height` pixels into pixels of `each` bytes, 3 or 4, the last 255.
pub(crate) fn decode(
    data: &[u8],
    (width, height): (usize, usize),
    each: usize,
    meter: &mut Meter,
) -> Result<Decoded, Error> {
    let mut header = Header::read(data)?;
    let (across, down) = (width.div_ceil(16), height.div_ceil(16));
    meter.each(across.saturating_mul(down), SQUARE_WORK)?;
    let plane = |side: usize| Plane::new(across.saturating_mul(side), down.saturating_mul(side));
    let mut picture = Picture { light: plane(16)?, colours: [plane(8)?, plane(8)?] };
    let mut above = zeroed(across, Edge::default())?;
    // What squares are smoothed by, when all are made.
    let mut smooths = zeroed(across.saturating_mul(down), (Smooth::default(), false))?;
    let mut rest_of = Rest { blocks: [[0; 16]; 24], ends: [0; 24] };
    let mut whole = down;
    let parts = header.parts.len().max(1);
    'rows: for (y, smooths) in (0..down).zip(smooths.chunks_mut(across.max(1))) {
        let mut left = Edge::default();
        for (x, (above, slot)) in (0..across).zip(above.iter_mut().zip(smooths)) {
            let square = header.square(above, &mut left);
            if header.first.over {
                whole = y;
                break 'rows;
            }
            let segment = header.segments.get(square.segment).copied().unwrap_or_default();
            let one = square.small.is_none();
            let mut any = false;
            if square.empty {
                // (Whether the means had any is still as it was, if it has none.)
                let keep = (above.means, left.means);
                for edge in [&mut *above, &mut left] {
                    (edge.light, edge.colours, edge.means) = ([false; 4], [false; 4], false);
                }
                if !one {
                    (above.means, left.means) = keep;
                }
            } else {
                meter.each(25, BLOCK_WORK)?;
                let Some(d) = header.parts.get_mut(y & parts.wrapping_sub(1)) else { break 'rows };
                let edges = (&mut *above, &mut left);
                any = rest(d, &header.chances, &segment, one, edges, &mut rest_of, meter)?;
                if d.over {
                    whole = y;
                    break 'rows;
                }
            }
            let own = any.then_some(&rest_of);
            picture.square((x, y), &square, own, x.wrapping_add(1) == across);
            let [large, small] = segment.smooth;
            *slot = (if one { large } else { small }, any || !one);
        }
    }
    for (y, row) in (0..whole).zip(smooths.chunks(across.max(1))) {
        for (x, &(smooth, inside)) in (0..across).zip(row) {
            picture.smooth((x, y), smooth, inside, header.simple);
        }
    }
    let samples = coloured(&picture, (width, height), each)?;
    Ok(Decoded { samples, rows: whole.saturating_mul(16).min(height) })
}

/// How many pixels get their colours side by side.
const TOGETHER: usize = 16;

/// Red, green and blue from light and two colours, as libwebp rounds them.
#[inline]
fn colour(light: &[u8; TOGETHER], u: &[u8; TOGETHER], v: &[u8; TOGETHER]) -> [[u8; TOGETHER]; 3] {
    let mut out = [[0u8; TOGETHER]; 3];
    let [red, green, blue] = &mut out;
    // (The high half of a product of two times 16 bits, which processors have.)
    let by = |v: u8, by: u16| {
        let product = u32::from(u16::from(v).wrapping_shl(8)).wrapping_mul(u32::from(by));
        product.wrapping_shr(16).cast_signed()
    };
    let slots = red.iter_mut().zip(green).zip(blue);
    for (((red, green), blue), (&y, (&u, &v))) in slots.zip(light.iter().zip(u.iter().zip(v))) {
        let light = by(y, 19077);
        *red = held_byte(light.wrapping_add(by(v, 26149)).wrapping_sub(14234).wrapping_shr(6));
        let less = by(u, 6419).wrapping_add(by(v, 13320));
        *green = held_byte(light.wrapping_sub(less).wrapping_add(8708).wrapping_shr(6));
        *blue = held_byte(light.wrapping_add(by(u, 33050)).wrapping_sub(17685).wrapping_shr(6));
    }
    out
}

/// The picture's colours, drawn as large as its light: each from the four around it, the nearest most.
fn coloured(
    picture: &Picture,
    (width, height): (usize, usize),
    each: usize,
) -> Result<Vec<u8>, Error> {
    let line = width.saturating_mul(each);
    let mut out = zeroed(line.saturating_mul(height), 255u8)?;
    let half = height.div_ceil(2);
    // A row of each colour, as wide as the light; some more, so that the last sixteen are all there.
    let room = width.saturating_add(TOGETHER);
    let (mut us, mut vs) = (zeroed(room, 0u8)?, zeroed(room, 0u8)?);
    let across = width.div_ceil(2);
    for (y, out) in (0..height).zip(out.chunks_mut(line.max(1))) {
        let near = y / 2;
        let far = if y & 1 == 0 { near.saturating_sub(1) } else { near.wrapping_add(1) };
        let far = far.min(half.saturating_sub(1));
        for (plane, row) in picture.colours.iter().zip([&mut us, &mut vs]) {
            let of = |y: usize| {
                let at = plane.at(0, y);
                plane.pixels.get(at..at.wrapping_add(across)).unwrap_or_default()
            };
            enlarge(of(near), of(far), row);
        }
        let at = picture.light.at(0, y);
        let light = picture.light.pixels.get(at..).unwrap_or_default();
        let parts = light.chunks(TOGETHER).zip(us.chunks(TOGETHER).zip(vs.chunks(TOGETHER)));
        for (out, (light, (u, v))) in
            out.chunks_mut(TOGETHER.saturating_mul(each).max(1)).zip(parts)
        {
            // (Past the end is nothing that is seen.)
            let whole = |some: &[u8]| {
                some.first_chunk::<TOGETHER>().copied().unwrap_or_else(|| {
                    let mut all = [0; TOGETHER];
                    for (slot, &v) in all.iter_mut().zip(some) {
                        *slot = v;
                    }
                    all
                })
            };
            let [red, green, blue] = colour(&whole(light), &whole(u), &whole(v));
            let all = red.iter().zip(&green).zip(&blue);
            for (pixel, ((&red, &green), &blue)) in out.chunks_mut(each.max(1)).zip(all) {
                if let Some(slot) = pixel.first_chunk_mut::<3>() {
                    *slot = [red, green, blue];
                }
            }
        }
    }
    Ok(out)
}

/// A row of a colour at twice its width, with the nearer of the rows above and below: nine, three, three
/// and one sixteenths, rounded as libwebp rounds.
fn enlarge(near: &[u8], far: &[u8], out: &mut [u8]) {
    let end = |a: Option<&u8>, b: Option<&u8>| {
        let of = |v: Option<&u8>| u16::from(v.copied().unwrap_or(0));
        let sum = of(a).wrapping_mul(3).wrapping_add(of(b)).wrapping_add(2);
        let [low, _] = sum.wrapping_shr(2).to_le_bytes();
        low
    };
    let Some((first, rest)) = out.split_first_mut() else { return };
    *first = end(near.first(), far.first());
    let count = near.len().min(far.len()).saturating_sub(1).saturating_mul(2);
    let (pairs, after) = rest.split_at_mut_checked(count).unwrap_or_default();
    let next = near.iter().skip(1).zip(far.iter().skip(1));
    let four = near.iter().zip(far).zip(next);
    for ([one, other], ((&a, &c), (&b, &d))) in pairs.as_chunks_mut::<2>().0.iter_mut().zip(four) {
        let [a, b, c, d] = [a, b, c, d].map(u16::from);
        let all = a.wrapping_add(b).wrapping_add(c).wrapping_add(d).wrapping_add(8);
        let left = all.wrapping_add(b.wrapping_add(c).wrapping_mul(2)).wrapping_shr(3);
        let right = all.wrapping_add(a.wrapping_add(d).wrapping_mul(2)).wrapping_shr(3);
        let [low, _] = left.wrapping_add(a).wrapping_shr(1).to_le_bytes();
        *one = low;
        let [low, _] = right.wrapping_add(b).wrapping_shr(1).to_le_bytes();
        *other = low;
    }
    if let Some(last) = after.first_mut() {
        *last = end(near.last(), far.last());
    }
}
