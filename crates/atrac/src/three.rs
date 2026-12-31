//! ATRAC3, the sound of later `MiniDiscs`, of Walkmans, and of some `RealMedia`: 1024 samples of four bands of 256 lines, with tones apart, and with levels
//! that change within a frame.

use crate::OutOfMemory;
use crate::bits::Bits;
use crate::wave::{Join, Waves, level, single};
use std::f64::consts::PI;

/// Samples of a channel in a frame, and its lines.
pub(crate) const SAMPLES: usize = 1024;
/// Lines of a band, and its samples.
const BAND: usize = 256;
const HALF: usize = BAND / 2;

/// Blocks of lines, each with a kind of words and a level: how many follow each other, and how many lines each of them has.
const BLOCKS: [(usize, usize); 5] = [(8, 8), (8, 16), (10, 32), (4, 64), (2, 128)];
/// How many blocks there are.
const MOST: usize = 32;
/// By how much the numbers of each kind of words are divided.
const STEPS: [f32; 8] = [1.0, 1.5, 2.5, 3.5, 4.5, 7.5, 15.5, 31.5];
/// Bits of plain words, of each kind. (Those of the first kind have two numbers.)
const PLAIN: [u8; 8] = [0, 2, 3, 3, 4, 4, 5, 6];
/// The numbers in codes of each kind, in the order of the codes: how large, and how many bits it has. All but 0 have one more bit, that is 1 for
/// those below 0. (The first kind has two numbers in a code.)
const CODES: [&[(u8, u8)]; 8] = [
    &[],
    &[(0, 1), (1, 2), (2, 3), (3, 3)],
    &[(0, 1), (1, 2), (2, 2)],
    &[(0, 1), (1, 2), (2, 3), (3, 3)],
    &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 4)],
    &[(0, 2), (1, 2), (2, 3), (3, 3), (7, 3), (4, 4), (5, 5), (6, 5)],
    &[
        (0, 3),
        (1, 3),
        (2, 3),
        (3, 3),
        (15, 3),
        (4, 4),
        (5, 4),
        (6, 4),
        (7, 5),
        (8, 5),
        (9, 5),
        (10, 5),
        (11, 6),
        (12, 6),
        (13, 6),
        (14, 6),
    ],
    &[
        (0, 3),
        (31, 3),
        (1, 4),
        (2, 4),
        (3, 4),
        (4, 4),
        (5, 4),
        (6, 5),
        (7, 5),
        (8, 5),
        (9, 5),
        (10, 5),
        (11, 5),
        (12, 5),
        (13, 5),
        (14, 6),
        (15, 6),
        (16, 6),
        (17, 6),
        (18, 6),
        (19, 6),
        (20, 6),
        (21, 7),
        (22, 7),
        (23, 7),
        (24, 7),
        (25, 7),
        (26, 7),
        (27, 7),
        (28, 7),
        (29, 7),
        (30, 7),
    ],
];
/// The most tones that a channel has.
const TONES: usize = 64;
/// The most numbers that a tone has.
const WIDEST: usize = 8;
/// What begins a channel's part of a frame, in 6 bits; and in 2 bits, that of the second channel of two that are stored together.
const BEGINS: u16 = 0x28;
/// See [`BEGINS`].
const BEGINS_SECOND: u16 = 3;
/// What stands between the two channels that are stored together, as often as there is room.
const FILLED: u8 = 0xF8;

/// What all channels need.
#[derive(Clone, Debug)]
pub(crate) struct Tables {
    waves: Waves<BAND>,
    /// How a frame's sound begins; it ends the same way, backwards.
    slope: [f32; BAND],
}

impl Tables {
    pub(crate) fn new() -> Result<Self, OutOfMemory> {
        let up = |at: f64| (((at + 0.5) / 256.0 - 0.5) * PI).sin() + 1.0;
        let mut slope = [0.0; BAND];
        for (to, at) in slope.iter_mut().zip(0u32..) {
            // (So that what was made with the slope `up` is as loud as it was, once both halves are added.)
            let (own, other) = (up(f64::from(at)), up(255.0 - f64::from(at)));
            *to = single(2.0 * own / (own * own + other * other));
        }
        Ok(Self { waves: Waves::new()?, slope })
    }
}

/// How loud a band is from a place on, of eight samples each.
#[derive(Clone, Copy, Debug, Default)]
struct Point {
    level: u16,
    place: usize,
}

/// How the level of a band changes within a frame: up to seven points.
#[derive(Clone, Copy, Debug)]
struct Levels {
    points: [Point; 7],
    count: usize,
}

impl Levels {
    /// As loud as it is: no points.
    const NEW: Self = Self { points: [Point { level: 0, place: 0 }; 7], count: 0 };

    fn read(bits: &mut Bits<'_>) -> Option<Self> {
        let mut own = Self::NEW;
        own.count = bits.count(3);
        let mut least = 0;
        for to in own.points.iter_mut().take(own.count) {
            *to = Point { level: bits.read(4), place: bits.count(5) };
            if to.place < least {
                return None;
            }
            least = to.place.wrapping_add(1);
        }
        Some(own)
    }

    fn all(&self) -> impl Iterator<Item = &Point> {
        self.points.iter().take(self.count)
    }
}

/// The level of a point that changes nothing.
const EVEN: u16 = 4;

/// How loud a level is, and those between two: in eighths of one, more is less loud.
fn loud(eighths: i16) -> f32 {
    single((f64::from(eighths) / -8.0).exp2())
}

/// A channel.
#[derive(Clone, Debug)]
pub(crate) struct Channel {
    /// The second halves of the last frame's bands.
    last: [[f32; BAND]; 4],
    levels: [Levels; 4],
    low: Join,
    high: Join,
    all: Join,
}

/// What a frame has of a channel.
struct Unit {
    lines: [f32; SAMPLES],
    levels: [Levels; 4],
}

/// Reads numbers of a kind.
fn numbers(
    bits: &mut Bits<'_>,
    kind: usize,
    is_plain: bool,
    to: &mut [f32],
    by: f32,
) -> Option<()> {
    let signed = |bits: &mut Bits<'_>, own: u8| {
        let own = f32::from(own) * by;
        if bits.flag() { -own } else { own }
    };
    if is_plain {
        let size = PLAIN.get(kind).copied()?;
        for to in to {
            *to = f32::from(bits.number(size)) * by;
        }
        return Some(());
    }
    let codes = CODES.get(kind).copied()?;
    if kind == 1 {
        for [one, two] in to.as_chunks_mut().0 {
            // (Which of the two is not 0: none, the second, the first, both.)
            let (are, _) = *codes.get(bits.code(codes)?)?;
            *one = if are & 2 != 0 { signed(bits, 1) } else { 0.0 };
            *two = if are & 1 != 0 { signed(bits, 1) } else { 0.0 };
        }
        return Some(());
    }
    for to in to {
        let (own, _) = *codes.get(bits.code(codes)?)?;
        *to = if own == 0 { 0.0 } else { signed(bits, own) };
    }
    Some(())
}

/// How loud numbers of a kind are. Its waves stand on their heads, next to those of the first ATRAC.
fn step(kind: usize, loud: u16) -> f32 {
    -level(loud) / STEPS.get(kind).copied().unwrap_or(1.0)
}

impl Unit {
    /// Nothing stored: silence.
    const NEW: Self = Self { lines: [0.0; SAMPLES], levels: [Levels::NEW; 4] };

    fn read(bits: &mut Bits<'_>, begins: (u8, u16)) -> Option<Self> {
        if bits.read(begins.0) != begins.1 {
            return None;
        }
        let mut own = Self::NEW;
        let bands = bits.count(2).wrapping_add(1);
        for to in own.levels.iter_mut().take(bands) {
            *to = Levels::read(bits)?;
        }
        // (Tones are stored first, but added to what the blocks have.)
        let mut tones = [0f32; SAMPLES];
        Self::tones(bits, bands, &mut tones)?;
        own.blocks(bits)?;
        for (to, tone) in own.lines.iter_mut().zip(&tones) {
            *to += tone;
        }
        if bits.is_over() { None } else { Some(own) }
    }

    /// Reads tones: a few lines each, at any place.
    fn tones(bits: &mut Bits<'_>, bands: usize, lines: &mut [f32; SAMPLES]) -> Option<()> {
        let groups = bits.count(5);
        if groups == 0 {
            return Some(());
        }
        let way = bits.read(2);
        if way == 2 {
            return None;
        }
        let mut left = TONES;
        for _ in 0..groups {
            let mut has = [false; 4];
            for to in has.iter_mut().take(bands) {
                *to = bits.flag();
            }
            let (wide, kind) = (bits.count(3).wrapping_add(1), bits.count(3));
            if kind <= 1 {
                return None;
            }
            let is_plain = if way == 3 { bits.flag() } else { way == 1 };
            // (Each band has four parts of 64 lines.)
            for (_, from) in has
                .iter()
                .flat_map(|own| [own; 4])
                .zip((0usize..SAMPLES).step_by(64))
                .filter(|own| *own.0)
            {
                for _ in 0..bits.read(3) {
                    left = left.checked_sub(1)?;
                    let by = step(kind, bits.read(6));
                    let at = bits.count(6).wrapping_add(from);
                    let wide = wide.min(SAMPLES.saturating_sub(at));
                    let mut own = [0f32; WIDEST];
                    numbers(bits, kind, is_plain, own.get_mut(..wide)?, by)?;
                    for (to, own) in lines.iter_mut().skip(at).zip(own.iter().take(wide)) {
                        *to += own;
                    }
                }
            }
        }
        Some(())
    }

    /// Reads the blocks of lines.
    fn blocks(&mut self, bits: &mut Bits<'_>) -> Option<()> {
        let count = bits.count(5).wrapping_add(1);
        let is_plain = bits.flag();
        let (mut kinds, mut levels) = ([0usize; MOST], [0u16; MOST]);
        for to in kinds.iter_mut().take(count) {
            *to = bits.count(3);
        }
        for (to, kind) in levels.iter_mut().zip(&kinds) {
            if *kind > 0 {
                *to = bits.read(6);
            }
        }
        let mut lines = self.lines.as_mut_slice();
        let longs = BLOCKS.iter().flat_map(|(count, long)| (0..*count).map(|_| *long));
        for ((kind, loud), long) in kinds.iter().zip(&levels).zip(longs) {
            let (block, rest) = std::mem::take(&mut lines).split_at_mut_checked(long)?;
            lines = rest;
            if *kind > 0 {
                numbers(bits, *kind, is_plain, block, step(*kind, *loud))?;
            }
        }
        Some(())
    }
}

impl Channel {
    /// Before any sound.
    pub(crate) const NEW: Self = Self {
        last: [[0.0; BAND]; 4],
        levels: [Levels::NEW; 4],
        low: Join::NEW,
        high: Join::NEW,
        all: Join::NEW,
    };

    /// The sound of a frame's bands.
    fn bands(&mut self, tables: &Tables, unit: &Unit, to: &mut [f32; SAMPLES]) {
        let bands = unit.lines.as_chunks::<BAND>().0.iter().zip([false, true, false, true]);
        let own = self.last.iter_mut().zip(&mut self.levels).zip(&unit.levels);
        for (((lines, is_turned), ((last, levels), next)), to) in
            bands.zip(own).zip(to.as_chunks_mut::<BAND>().0)
        {
            let middle = if is_turned {
                tables.waves.middle(lines.iter().rev())
            } else {
                tables.waves.middle(lines.iter())
            };
            // (The first half is made as loud as the next frame begins, and all of the last frame then as it says.)
            let by = next.all().next().map_or(1.0, |own| loud(even(own.level, EVEN)));
            let (first, second) = middle.split_at(HALF);
            let begins = first.iter().rev().map(|own| -own).chain(first.iter().copied());
            for (((to, own), last), slope) in
                to.iter_mut().zip(begins).zip(last.iter()).zip(&tables.slope)
            {
                *to = own * slope * by + last;
            }
            let ends = second.iter().chain(second.iter().rev());
            for ((to, own), slope) in last.iter_mut().zip(ends).zip(tables.slope.iter().rev()) {
                *to = own * slope;
            }
            follow(levels, to);
            *levels = *next;
        }
    }

    /// Joins the bands: the third is the higher one of its pair.
    fn join(&mut self, bands: &[f32; SAMPLES], to: &mut [f32; SAMPLES]) {
        let [first, second, third, fourth] = bands.as_chunks::<BAND>().0 else { return };
        let (mut low, mut high) = ([0f32; 2 * BAND], [0f32; 2 * BAND]);
        self.low.join(first, second.iter(), &mut low);
        self.high.join(fourth, third.iter(), &mut high);
        self.all.join(&low, high.iter(), to);
    }

    /// The sound of a frame, and whether all was well with it: if not, it is as if nothing had been stored.
    pub(crate) fn frame(&mut self, tables: &Tables, unit: &[u8], to: &mut [f32; SAMPLES]) -> bool {
        let unit = Unit::read(&mut Bits::new(unit), (6, BEGINS));
        let mut bands = [0f32; SAMPLES];
        self.bands(tables, unit.as_ref().unwrap_or(&Unit::NEW), &mut bands);
        self.join(&bands, to);
        unit.is_some()
    }
}

/// How much less loud one level is than another, in eighths of one.
fn even(level: u16, than: u16) -> i16 {
    level.cast_signed().wrapping_sub(than.cast_signed()).wrapping_mul(8)
}

/// Makes a band as loud as its points say: each level up to its place, and then in eight samples to the next one's. After the last it is as it is.
fn follow(levels: &Levels, to: &mut [f32; BAND]) {
    let nexts = levels.all().skip(1).map(|own| own.level).chain([EVEN]);
    let mut at = 0usize;
    for (point, next) in levels.all().zip(nexts) {
        let place = point.place.wrapping_mul(8);
        let (own, next) = (even(point.level, EVEN), even(next, EVEN));
        let by = loud(own);
        for to in to.iter_mut().skip(at).take(place.saturating_sub(at)) {
            *to *= by;
        }
        // (An eighth of the way with each sample.)
        let each = next.wrapping_sub(own).wrapping_shr(3);
        for (to, eighth) in to.iter_mut().skip(place).zip(0i16..8) {
            *to *= loud(own.wrapping_add(each.wrapping_mul(eighth)));
        }
        at = place.wrapping_add(8);
    }
}

/// What two channels that are stored together need besides.
#[derive(Clone, Copy, Debug)]
struct Between {
    /// How the first and the second are told, for each band: of the frame before the last one, and so on to what the next one is to have.
    ways: [[u16; 4]; 3],
    /// How loud each side is, in the same order.
    sides: [(bool, u16); 3],
}

/// How much of each stored channel the first side has, by the number of its way. The second side is twice the first channel less that. (The
/// third is not known in any file: it is taken for the last.)
const WAYS: [(f32, f32); 4] = [(0.0, 2.0), (2.0, 2.0), (1.0, 1.0), (1.0, 1.0)];
/// The number by which both sides are as loud as they are.
const AS_THEY_ARE: u16 = 7;

/// Two channels that are stored together.
#[derive(Clone, Debug)]
pub(crate) struct Pair {
    own: [Channel; 2],
    between: Between,
}

/// How loud both sides are by a number.
fn sides((is_turned, number): (bool, u16)) -> (f32, f32) {
    if number == AS_THEY_ARE {
        return (1.0, 1.0);
    }
    let one = f32::from(number) / 7.0;
    let other = (2.0 - one * one).sqrt();
    if is_turned { (other, one) } else { (one, other) }
}

/// A number on the way from one to another, which takes eight samples.
fn between(from: f32, to: f32, at: u8) -> f32 {
    from + (to - from) * (f32::from(at) / 8.0)
}

impl Between {
    /// Before any frame: both sides as loud as they are, and made in the plainest way.
    const NEW: Self = Self { ways: [[3; 4]; 3], sides: [(false, AS_THEY_ARE); 3] };

    /// Makes two sides of what is stored.
    fn apply(&self, one: &mut [f32; SAMPLES], two: &mut [f32; SAMPLES]) {
        let [before, now, _] = &self.ways;
        let bands = one.as_chunks_mut::<BAND>().0.iter_mut().zip(two.as_chunks_mut::<BAND>().0);
        let [old, new, _] = self.sides.map(sides);
        for (((one, two), (before, now)), band) in bands.zip(before.iter().zip(now)).zip(0usize..4)
        {
            let way = |own: &u16| WAYS.get(usize::from(*own)).copied().unwrap_or_default();
            let (from, to) = (way(before), way(now));
            for ((one, two), at) in
                one.iter_mut().zip(two).zip((0..8u8).chain(std::iter::repeat(8)))
            {
                let own = *one * between(from.0, to.0, at) + *two * between(from.1, to.1, at);
                (*one, *two) = (own, *one * 2.0 - own);
                // (The lowest band has sound for both sides alike.)
                if band > 0 {
                    *one *= between(old.0, new.0, at);
                    *two *= between(old.1, new.1, at);
                }
            }
        }
    }
}

impl Pair {
    /// Before any sound.
    pub(crate) const NEW: Self = Self { own: [Channel::NEW; 2], between: Between::NEW };

    /// The sound of a frame of both, and whether all was well with it.
    pub(crate) fn frame(
        &mut self,
        tables: &Tables,
        unit: &[u8],
        to: &mut [[f32; SAMPLES]; 2],
        turned: &mut Vec<u8>,
    ) -> Result<bool, OutOfMemory> {
        let first = Unit::read(&mut Bits::new(unit), (6, BEGINS));
        // (The second one's bytes are stored backwards, from the end on.)
        turned.clear();
        turned.try_reserve_exact(unit.len()).map_err(|_unavailable| OutOfMemory)?;
        turned.extend(unit.iter().rev().skip_while(|own| **own == FILLED));
        let mut bits = Bits::new(turned);
        let side = (bits.flag(), bits.read(3));
        let ways = [(); 4].map(|()| bits.read(2));
        let second = Unit::read(&mut bits, (2, BEGINS_SECOND));
        let is_good = first.is_some() && second.is_some();
        let [_, one, two] = self.between.sides;
        let [_, now, next] = self.between.ways;
        // (Where the second is damaged, so is this: then it stays as it was.)
        self.between = if second.is_some() {
            Between { ways: [now, next, ways], sides: [one, two, side] }
        } else {
            Between { ways: [now, next, next], sides: [one, two, two] }
        };
        let mut bands = [[0f32; SAMPLES]; 2];
        for ((own, unit), to) in self.own.iter_mut().zip([&first, &second]).zip(&mut bands) {
            own.bands(tables, unit.as_ref().unwrap_or(&Unit::NEW), to);
        }
        let [one, two] = &mut bands;
        self.between.apply(one, two);
        for ((own, bands), to) in self.own.iter_mut().zip(&bands).zip(to) {
            own.join(bands, to);
        }
        Ok(is_good)
    }
}
