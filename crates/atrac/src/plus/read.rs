//! What a frame of `ATRAC3plus` has: how long the words of each unit are, how loud it is, which code its lines have, and those lines. Each of the first three can
//! be told in four ways, and the second channel's by how they differ from the first's.

use super::tables::{
    BOOKS, Book, Codes, FULL, LEVEL_SHAPES, LEVELS, SHORT, SHORTS, WHICH, WORD_SHAPES,
    WORD_WEIGHTS, WORDS,
};
use super::{BANDS, SAMPLES, UNITS};
use crate::bits::Bits;

/// Units that share a number in shapes: the first three have the first one, and what comes after so many threes has the last.
const THREES: usize = 9;
/// The most bits that a level's number has, and that of a unit's code: numbers are taken modulo this and 1 more.
const LEVEL: u8 = 63;
/// The same for the length of a word.
const WORD: u8 = 7;
/// A step in the short numbers of shapes begins here.
const LEAST_STEP: u8 = 7;
/// Groups of bands that have a level of noise each.
const GROUPS: usize = 5;
/// The number of the level that is no noise.
const NO_NOISE: u8 = 15;

impl Codes {
    /// What the next code says.
    pub(super) fn read(&self, bits: &mut Bits<'_>) -> Option<u8> {
        self.values.get(bits.counted(self.counts)?).copied()
    }
}

/// A number of some bits, 8 at the most.
pub(super) fn small(bits: &mut Bits<'_>, size: u8) -> u8 {
    let [_, low] = bits.read(size).to_be_bytes();
    low
}

/// Flags of some bands: none, all, or each its own.
pub(super) fn flags(bits: &mut Bits<'_>, bands: usize) -> [bool; BANDS] {
    let mut all = [false; BANDS];
    if bits.flag() {
        let is_each = bits.flag();
        for to in all.iter_mut().take(bands) {
            *to = !is_each || bits.flag();
        }
    }
    all
}

/// First line of a unit, and how many it has.
pub(super) fn place(unit: usize) -> (usize, usize) {
    // (Units before those of this size, lines before them, and the size.)
    let (units, lines, long) = match unit {
        0..=7 => (0, 0, 16),
        8..=15 => (8, 128, 32),
        16..=21 => (16, 384, 64),
        _ => (22, 768, 128),
    };
    (unit.saturating_sub(units).saturating_mul(long).saturating_add(lines), long)
}

/// How many bands so many units have.
pub(super) fn bands(units: usize) -> usize {
    units.checked_sub(1).map_or(0, |last| (place(last).0 / 128).wrapping_add(1))
}

/// Which group of [`GROUPS`] a band is in.
pub(super) fn group(band: usize) -> usize {
    match band {
        0 => 0,
        1..=2 => 1,
        3..=5 => 2,
        6..=10 => 3,
        _ => 4,
    }
}

/// What is told of the units of a channel.
#[derive(Clone, Copy, Debug)]
pub(super) struct Told {
    /// Bits of a word, 0 being that a unit is silent.
    pub words: [u8; UNITS],
    pub levels: [u8; UNITS],
    codes: [u8; UNITS],
    /// How loud the noise of each group is, by number.
    pub noise: [u8; GROUPS],
}

/// What is told of all channels, and their lines as whole numbers.
#[derive(Clone, Debug)]
pub(super) struct Lines {
    /// How many units a frame has, and how many are not silent up to the last such one.
    pub units: usize,
    pub used: usize,
    pub told: [Told; 2],
}

/// Which units have their lengths told, and what the others have.
struct Reach {
    count: usize,
    /// How far units that are not told have words of 1 bit, or whether each of them says so.
    ones: usize,
    is_said: bool,
}

impl Reach {
    fn read(bits: &mut Bits<'_>, units: usize, is_second: bool) -> Option<Self> {
        let way = bits.read(2);
        if way == 0 {
            return Some(Self { count: units, ones: 0, is_said: false });
        }
        let count = bits.count(5);
        if count > units {
            return None;
        }
        let (ones, is_said) = match (way, is_second) {
            (2, false) => (units, false),
            (2, true) => (0, true),
            (3, false) => (units.checked_sub(bits.count(2).wrapping_add(1))?, false),
            (3, true) => (bits.count(2).wrapping_add(3).wrapping_add(count), false),
            _ => (0, false),
        };
        Some(Self { count, ones, is_said })
    }
}

/// A shape's numbers for each unit: `first` for three, and then what each three have.
fn shaped<T: Copy>(first: T, shape: &[T; THREES]) -> [T; UNITS] {
    let mut all = [first; UNITS];
    let threes = shape.iter().flat_map(|own| [own; 3]);
    let last = shape.last().into_iter().cycle();
    for (to, own) in all.iter_mut().skip(3).zip(threes.chain(last)) {
        *to = *own;
    }
    all
}

/// The lengths of words of the first channel, or of the second one by the first's.
fn words(bits: &mut Bits<'_>, units: usize, first: Option<&[u8; UNITS]>) -> Option<[u8; UNITS]> {
    let mut own = [0u8; UNITS];
    let way = bits.read(2);
    if way == 0 {
        for to in own.iter_mut().take(units) {
            *to = small(bits, 3);
        }
        return Some(own);
    }
    let weight = if way == 3 || (way == 1 && first.is_none()) { bits.count(2) } else { 0 };
    let reach = Reach::read(bits, units, first.is_some())?;
    let count = reach.count;
    if count > 0 {
        match (way, first) {
            (1, None) => {
                let plain = bits.count(5);
                if plain > count {
                    return None;
                }
                let (size, least) = (small(bits, 2), small(bits, 3));
                for (to, at) in own.iter_mut().take(count).zip(0usize..UNITS) {
                    *to = if at < plain {
                        small(bits, 3)
                    } else {
                        least.wrapping_add(small(bits, size)) & WORD
                    };
                }
            }
            (1, Some(first)) => {
                let codes = WORDS.get(bits.count(2))?;
                for (to, first) in own.iter_mut().zip(first).take(count) {
                    *to = first.wrapping_add(codes.read(bits)?) & WORD;
                }
            }
            (2, None) => shape_of_words(bits, count, &mut own)?,
            (2, Some(first)) => {
                let codes = WORDS.get(bits.count(2))?;
                let (mut last, mut before) = (0u8, 0u8);
                for (to, first) in own.iter_mut().zip(first).take(count) {
                    let step = first.wrapping_sub(before).wrapping_add(codes.read(bits)?);
                    last = last.wrapping_add(step) & WORD;
                    (*to, before) = (last, *first);
                }
            }
            _ => {
                let codes = WORDS.get(bits.count(2))?;
                let mut last = small(bits, 3);
                for (to, at) in own.iter_mut().take(count).zip(0usize..UNITS) {
                    if at > 0 {
                        last = last.wrapping_add(codes.read(bits)?) & WORD;
                    }
                    *to = last;
                }
            }
        }
    }
    for (to, at) in own.iter_mut().take(units).zip(0usize..UNITS).skip(count) {
        if reach.is_said {
            *to = u8::from(bits.flag());
        } else if at < reach.ones {
            *to = 1;
        }
    }
    if let Some(weight) = weight.checked_sub(1) {
        let weights = WORD_WEIGHTS.get(usize::from(first.is_some()))?.get(weight)?;
        for (to, by) in own.iter_mut().take(units).zip(weights) {
            *to = to.wrapping_add(*by);
            if *to > WORD {
                return None;
            }
        }
    }
    Some(own)
}

/// The lengths of words as steps from a shape: each has its own, or two together say that they have none.
fn shape_of_words(bits: &mut Bits<'_>, count: usize, own: &mut [u8; UNITS]) -> Option<()> {
    let is_paired = bits.flag();
    let codes = WORDS.get(bits.count(1))?;
    let first = small(bits, 3);
    let shape = WORD_SHAPES.get(usize::from(first))?.get(bits.count(4))?;
    // (Its first three units come together, even where fewer are told: so `FFmpeg` has it.)
    for (to, own) in own.iter_mut().zip(shaped(first, shape)).take(count.max(3)) {
        *to = own;
    }
    for pair in own.get_mut(..count)?.chunks_mut(2) {
        if is_paired && pair.len() == 2 && bits.flag() {
            continue;
        }
        for to in pair {
            *to = to.wrapping_add(codes.read(bits)?) & WORD;
        }
    }
    Some(())
}

/// A shape of levels.
fn shape_of_levels(bits: &mut Bits<'_>) -> Option<[u8; UNITS]> {
    let first = small(bits, 6);
    let shape = shaped(0, LEVEL_SHAPES.get(bits.count(6))?);
    Some(shape.map(|own| first.wrapping_sub(own.cast_unsigned()) & LEVEL))
}

/// The levels of the first channel, or of the second one by the first's.
fn levels(bits: &mut Bits<'_>, used: usize, first: Option<&[u8; UNITS]>) -> Option<[u8; UNITS]> {
    let mut own = [0u8; UNITS];
    let all = own.iter_mut().take(used);
    let way = bits.read(2);
    match (way, first) {
        (0, _) => {
            for to in all {
                *to = small(bits, 6);
            }
        }
        (1, Some(first)) => {
            let codes = LEVELS.get(bits.count(2))?;
            for (to, first) in all.zip(first) {
                *to = first.wrapping_add(codes.read(bits)?) & LEVEL;
            }
        }
        (2, Some(first)) => {
            let codes = LEVELS.get(bits.count(2))?;
            let (mut last, mut before) = (0u8, 0u8);
            for (to, first) in all.zip(first) {
                let step = first.wrapping_sub(before).wrapping_add(codes.read(bits)?);
                last = last.wrapping_add(step) & LEVEL;
                (*to, before) = (last, *first);
            }
        }
        (_, Some(first)) => {
            for (to, first) in all.zip(first) {
                *to = *first;
            }
        }
        (2, None) => {
            let codes = LEVELS.get(bits.count(2).wrapping_add(4))?;
            let shape = shape_of_levels(bits)?;
            for (to, shape) in all.zip(shape) {
                *to = shape.wrapping_add(codes.read(bits)?) & LEVEL;
            }
        }
        (_, None) => {
            let weight = bits.read(2);
            if way == 1 {
                plain_levels(bits, used, weight == 3, &mut own)?;
            } else {
                stepped_levels(bits, used, weight == 3, &mut own)?;
            }
            if let 1 | 2 = weight {
                let every = if weight == 1 { 2 } else { 3 };
                let by = (0u8..16).flat_map(|by| std::iter::repeat_n(by, every));
                for (to, by) in own.iter_mut().take(used).zip(by) {
                    *to = to.checked_sub(by)?;
                }
            }
        }
    }
    Some(own)
}

/// Levels of which some have all their bits, and the others few above a least one; or that for how they differ from a shape.
fn plain_levels(
    bits: &mut Bits<'_>,
    used: usize,
    is_shaped: bool,
    own: &mut [u8; UNITS],
) -> Option<()> {
    let shape = if is_shaped { shape_of_levels(bits)? } else { [0; UNITS] };
    let plain = bits.count(5);
    let (size, least) = if is_shaped {
        (small(bits, 2), small(bits, 4).wrapping_sub(LEAST_STEP))
    } else {
        (small(bits, 3), small(bits, 6))
    };
    if !is_shaped && (plain > used || size == 7) {
        return None;
    }
    for ((to, shape), at) in own.iter_mut().zip(shape).take(used).zip(0usize..UNITS) {
        let step = match (at < plain, is_shaped) {
            (true, false) => small(bits, 6),
            (true, true) => small(bits, 4).wrapping_sub(LEAST_STEP),
            (false, _) => least.wrapping_add(small(bits, size)),
        };
        *to = shape.wrapping_add(step) & LEVEL;
    }
    // (All that are said are there, even where there are no units for them.)
    for _ in used..plain {
        bits.read(4);
    }
    Some(())
}

/// Levels as steps from one unit to the next; or that for how they differ from a shape.
fn stepped_levels(
    bits: &mut Bits<'_>,
    used: usize,
    is_shaped: bool,
    own: &mut [u8; UNITS],
) -> Option<()> {
    let kind = bits.count(2);
    let codes = LEVELS.get(if is_shaped { kind.wrapping_add(4) } else { kind })?;
    let shape = if is_shaped { shape_of_levels(bits)? } else { [0; UNITS] };
    let mut last =
        if is_shaped { small(bits, 4).wrapping_sub(LEAST_STEP + 1) } else { small(bits, 6) };
    for ((to, shape), at) in own.iter_mut().zip(shape).take(used).zip(0usize..UNITS) {
        if at > 0 {
            last = last.wrapping_add(codes.read(bits)?);
        }
        *to = shape.wrapping_add(last) & LEVEL;
    }
    Some(())
}

/// Which codes the lines of a channel have.
fn numbers(
    bits: &mut Bits<'_>,
    used: usize,
    is_full: bool,
    words: &[u8; UNITS],
    first: Option<&Told>,
) -> Option<[u8; UNITS]> {
    let mut own = [0u8; UNITS];
    let way = bits.read(2);
    if way == 3 && first.is_none() {
        return Some(own);
    }
    let count = if bits.flag() { bits.count(5) } else { used };
    if count > used {
        return None;
    }
    let [all, steps, between] = &FULL;
    let [short] = &SHORT;
    let (all, steps, between, most) =
        if is_full { (all, steps, between, 7) } else { (short, short, short, 3) };
    // (Steps are from the last one with lines. Unit 0 has none, even if it is silent and the next one is the first.)
    let mut last = 0u8;
    for ((to, word), at) in own.iter_mut().zip(words).take(count).zip(0usize..UNITS) {
        let (first_word, first_code) = first.map_or((0, 0), |own| {
            let of = |all: &[u8; UNITS]| all.get(at).copied().unwrap_or(0);
            (of(&own.words), of(&own.codes))
        });
        if *word == 0 {
            // (A bit then says whether it is silent, or as the first channel.)
            if first_word > 0 {
                *to = u8::from(bits.flag());
            }
        } else {
            *to = match way {
                0 => small(bits, if is_full { 3 } else { 2 }),
                2 if at > 0 => steps.read(bits)?.wrapping_add(last) & most,
                3 => between.read(bits)?.wrapping_add(first_code) & most,
                _ => all.read(bits)?,
            };
            last = *to;
        }
    }
    Some(own)
}

/// The lines of a unit.
fn unit(bits: &mut Bits<'_>, book: &Book, to: &mut [f32]) -> Option<()> {
    let wide = usize::from(book.wide.max(1));
    let size = 8u8.checked_div(book.wide)?;
    let past = 8u8.wrapping_sub(size);
    for group in to.chunks_mut(wide.wrapping_mul(book.groups.max(1).into())) {
        if book.groups > 1 && !bits.flag() {
            continue;
        }
        for own in group.chunks_mut(wide) {
            let mut code = book.codes.read(bits)?;
            for to in own {
                // (The lowest bits, put highest.)
                let high = code.wrapping_shl(past.into());
                code = code.checked_shr(size.into()).unwrap_or(0);
                *to = if book.is_signed {
                    high.cast_signed().wrapping_shr(past.into()).into()
                } else {
                    let own = f32::from(high.wrapping_shr(past.into()));
                    if own > 0.0 && bits.flag() { -own } else { own }
                };
            }
        }
    }
    Some(())
}

impl Lines {
    /// Before anything is read: silence.
    pub(super) const NEW: Self = Self { units: UNITS, used: 0, told: [Told::NEW; 2] };

    /// Reads all up to the lines and how loud noise is.
    pub(super) fn read(
        bits: &mut Bits<'_>,
        channels: usize,
        lines: &mut [[f32; SAMPLES]; 2],
    ) -> Option<Self> {
        let mut own = Self::NEW;
        own.units = bits.count(5).wrapping_add(1);
        if (29..=31).contains(&own.units) {
            return None;
        }
        let is_mute = bits.flag();
        let [one, two] = &mut own.told;
        one.words = words(bits, own.units, None)?;
        if channels > 1 {
            two.words = words(bits, own.units, Some(&one.words))?;
        }
        let mut all = one.words.iter().zip(&two.words).take(own.units);
        let last = all.rposition(|(one, two)| *one > 0 || *two > 0);
        own.used = last.map_or(0, |own| own.wrapping_add(1));
        if own.used == 0 {
            return Some(own);
        }
        one.levels = levels(bits, own.used, None)?;
        if channels > 1 {
            two.levels = levels(bits, own.used, Some(&one.levels))?;
        }
        let is_full = bits.flag();
        let mut kinds = [0usize; 2];
        let [first_kind, second_kind] = &mut kinds;
        *first_kind = bits.count(1);
        one.codes = numbers(bits, own.used, is_full, &one.words, None)?;
        if channels > 1 {
            *second_kind = bits.count(1);
            two.codes = numbers(bits, own.used, is_full, &two.words, Some(one))?;
        }
        for (channel, kind) in (0..channels).zip(kinds) {
            own.lines(bits, channel, (kind, is_full), lines)?;
        }
        if is_mute {
            // (All is read, but nothing is to be heard.)
            lines.as_flattened_mut().fill(0.0);
            own.told = [Told::NEW; 2];
        }
        Some(own)
    }

    /// Reads the lines of a channel, and its noise.
    fn lines(
        &mut self,
        bits: &mut Bits<'_>,
        channel: usize,
        (kind, is_full): (usize, bool),
        lines: &mut [[f32; SAMPLES]; 2],
    ) -> Option<()> {
        let [one, two] = &mut self.told;
        let [first, second] = lines;
        let (told, lines, before) = if channel == 0 {
            (one, first, None)
        } else {
            (two, second, Some((&one.words, &*first)))
        };
        for number in 0..self.used {
            let (from, long) = place(number);
            let range = from..from.wrapping_add(long);
            let code = *told.codes.get(number)?;
            let word = told.words.get_mut(number)?;
            let to = lines.get_mut(range.clone())?;
            if let Some(size) = word.checked_sub(1) {
                let code = if is_full {
                    code
                } else {
                    *SHORTS.get(kind)?.get(usize::from(size))?.get(usize::from(code))?
                };
                let which = WHICH.get(kind)?.get(usize::from(code))?.get(usize::from(size))?;
                unit(bits, BOOKS.get(usize::from(*which))?, to)?;
            } else if let Some((words, first)) = before.filter(|_| code == 0) {
                // (As the first channel, but for how loud it is. There all are 0 where it is silent.)
                *word = *words.get(number)?;
                for (to, own) in to.iter_mut().zip(first.get(range)?) {
                    *to = *own;
                }
            }
        }
        // (The first two units never have noise.)
        if self.used > 2 {
            let groups = group(bands(self.used).saturating_sub(1)).wrapping_add(1);
            for to in told.noise.iter_mut().take(groups) {
                *to = small(bits, 4);
            }
        }
        if bits.is_over() { None } else { Some(()) }
    }
}

impl Told {
    /// Silence.
    const NEW: Self = Self {
        words: [0; UNITS],
        levels: [0; UNITS],
        codes: [0; UNITS],
        noise: [NO_NOISE; GROUPS],
    };
}
