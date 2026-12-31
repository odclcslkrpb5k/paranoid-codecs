//! What a frame says before its squares (9), and how it changes what they are read with (10 to 13).

use crate::bools::{Bools, Place};
use crate::set::{
    FIRST_AT, GROUPS_AT, LONG_AT, OTHERS_AT, RUNS_AT, SHORT_AT, SIGN_AT, SIZE_AT, Set, Sets, Way,
};
use crate::tables::{
    FIRST_STAYS, GROUPS_STAY, LONG_STAYS, OTHER_KINDS, OTHERS_STAY, RUNS_STAY, SHORT_STAYS,
    SIGNS_STAY, SIZES_STAY,
};
use crate::{Error, Limits, at};

/// The versions there are: 6.0, 6.1 and 6.2.
const VERSIONS: std::ops::RangeInclusive<u8> = 6..=8;

/// What a frame says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// Its size in whole squares of 16 by 16. (What is to be shown of it, the film says.)
    pub width: u32,
    pub height: u32,
    /// It is made of nothing else.
    pub key: bool,
    /// It is kept for later ones, besides being the one before the next.
    pub kept: bool,
    /// 6, 7 and 8 are versions 6.0, 6.1 and 6.2.
    pub version: u8,
    /// From 0, the coarsest, to 63.
    pub degree: u8,
    pub(crate) smooths: bool,
    /// It may have squares whose rows are of two fields; and how likely one has not, where the one before it says nothing.
    pub(crate) fields: Option<u8>,
    pub(crate) between: Between,
    pub(crate) numbers: Stored,
    /// Where all begins that has probabilities, and where in it the squares do.
    pub(crate) from: usize,
    pub(crate) place: Place,
}

impl Header {
    /// How many squares there are across and down.
    pub(crate) fn squares(&self) -> (usize, usize) {
        (crate::size(self.width / 16), crate::size(self.height / 16))
    }

    pub(crate) fn pixels(&self) -> u64 {
        u64::from(self.width).saturating_mul(self.height.into())
    }
}

/// Where the numbers of blocks are, and as what.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stored {
    /// Among all else.
    Among,
    /// From there on, on their own.
    Apart(usize),
    /// The same, as codes of whole bits.
    Codes(usize),
}

/// How samples between others are made (11.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Between {
    pub(crate) mean: Mean,
    /// Which of the 17 rows of numbers four are multiplied by.
    pub(crate) sharp: u8,
}

/// From how many samples.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mean {
    #[default]
    Two,
    Four,
    /// Of four, but where a vector is longer than this, or samples differ less.
    Either {
        longest: i16,
        least: i32,
    },
}

/// What frames leave for those after them, but for probabilities.
#[derive(Clone, Copy, Debug)]
pub(crate) struct State {
    size: (u32, u32),
    version: u8,
    is_simple: bool,
    has_fields: bool,
    between: Between,
    smooths: bool,
}

/// How samples between others are made, if a frame says it.
fn between(bits: &mut Bools<'_>, version: u8) -> Between {
    let is_either = bits.flag();
    let mean = if is_either {
        let least = bits.number(5);
        let longest = bits.number(3);
        // (Of the two versions before, 32 times as much is meant.)
        let least = if version < 8 { least.wrapping_mul(32) } else { least };
        Mean::Either {
            longest: 2i16.wrapping_shl(longest),
            least: i32::try_from(least).unwrap_or(0),
        }
    } else if bits.flag() {
        Mean::Four
    } else {
        Mean::Two
    };
    let [sharp, ..] = if version > 7 { bits.number(4) } else { 16 }.to_le_bytes();
    Between { mean, sharp }
}

/// Reads the header of a frame. If that fails, nothing is as if it had been read.
pub(crate) fn read(
    data: &[u8],
    limits: Limits,
    last: &mut Option<State>,
    sets: &mut Sets,
) -> Result<(Header, Way), Error> {
    let [first, rest @ ..] = data else { return Err(Error::Truncated) };
    let (key, degree, is_apart) = (first & 0x80 == 0, first.wrapping_shr(1) & 63, first & 1 > 0);
    let two = |own: &[u8]| own.first_chunk().map(|own| usize::from(u16::from_be_bytes(*own)));
    let (mut state, mut from, mut numbers) = (*last, 1usize, None);
    if key {
        let [second, rest @ ..] = rest else { return Err(Error::Truncated) };
        let (version, profile) = (second.wrapping_shr(3), second & 6);
        if !VERSIONS.contains(&version) {
            return Err(Error::Unsupported("a version other than 6.0, 6.1 and 6.2"));
        }
        let is_simple = profile == 0;
        let mut own = rest;
        from = 6;
        if is_apart || is_simple {
            numbers = Some(two(own).ok_or(Error::Truncated)?);
            own = own.get(2..).unwrap_or_default();
            from = 8;
        }
        // (How many squares down and across, and how many of them are to be shown, which no program heeds.)
        let [high, wide, _, _] = *own.first_chunk().ok_or(Error::Truncated)?;
        let (width, height) = (u32::from(wide).wrapping_mul(16), u32::from(high).wrapping_mul(16));
        if width == 0 || height == 0 {
            return Err(Error::Corrupt("a frame of no size"));
        }
        let pixels = u64::from(width).saturating_mul(height.into());
        if width.max(height) > limits.max_side || pixels > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        let smooths = state.is_some_and(|own| own.smooths);
        let between = Between::default();
        let has_fields = second & 1 > 0;
        state =
            Some(State { size: (width, height), version, is_simple, has_fields, between, smooths });
    }
    let Some(mut state) = state else { return Err(Error::Corrupt("a film without a beginning")) };
    if !key && (is_apart || state.is_simple) {
        numbers = Some(two(rest).ok_or(Error::Truncated)?);
        from = 3;
    }
    // (Nobody writes one that says 2, but it is as if there was none.)
    let numbers = numbers.filter(|own| *own != 2);
    if numbers.is_some_and(|own| own < 2 || own > data.len()) {
        return Err(Error::Corrupt("numbers past the end of a frame"));
    }
    let mut bits = Bools::new(data.get(from..).unwrap_or_default());
    let mut kept = true;
    let mut says = !state.is_simple;
    if key {
        // (How the picture is to be made to fit a window.)
        bits.number(2);
    } else {
        kept = bits.flag();
        if !state.is_simple {
            state.smooths = bits.flag();
            if state.smooths {
                // (Another way to smooth, which nobody defined.)
                bits.flag();
            }
            says = state.version > 7 && bits.flag();
        }
    }
    if says {
        state.between = between(&mut bits, state.version);
    }
    let is_coded = bits.flag();
    let mut set = if key { Set::new(state.has_fields) } else { sets.last() };
    if !key {
        kinds(&mut bits, &mut set);
        vectors(&mut bits, &mut set);
    }
    choices(&mut bits, &mut set, key);
    let fields = state.has_fields.then(|| {
        let [own, ..] = bits.number(8).to_le_bytes();
        own
    });
    let way = sets.push(&set, key)?;
    *last = Some(state);
    let head = Header {
        width: state.size.0,
        height: state.size.1,
        key,
        kept,
        version: state.version,
        degree,
        smooths: state.smooths && !key,
        fields,
        between: state.between,
        numbers: match numbers {
            None => Stored::Among,
            Some(from) if is_coded => Stored::Codes(from),
            Some(from) => Stored::Apart(from),
        },
        from,
        place: bits.place(),
    };
    Ok((head, way))
}

/// How often each kind of square comes (tables 8 and 9).
fn kinds(bits: &mut Bools<'_>, set: &mut Set) {
    for (others, way) in OTHER_KINDS.iter().zip(0usize..3) {
        let mut own = set.kinds(way);
        if bits.read(174) {
            own = at_or(others, bits.number(4), own);
        }
        if bits.read(254) {
            for own in &mut own {
                if bits.read(205) {
                    let is_less = bits.flag();
                    let [by, ..] = step(bits).to_le_bytes();
                    // (It goes round where it is too much.)
                    *own = if is_less { own.wrapping_sub(by) } else { own.wrapping_add(by) };
                }
            }
        }
        set.put_kinds(way, &own);
    }
}

fn at_or<T: Copy>(list: &[T], number: u32, other: T) -> T {
    list.get(crate::size(number)).copied().unwrap_or(other)
}

/// By how much one changes (figure 9).
fn step(bits: &mut Bools<'_>) -> u32 {
    if !bits.read(171) {
        if bits.read(83) { 4 } else { 8 }
    } else if bits.read(199) {
        bits.number(7).wrapping_mul(4)
    } else if bits.read(140) {
        12
    } else if bits.read(125) {
        16
    } else if bits.read(104) {
        20
    } else {
        24
    }
}

/// How vectors are read (11.2).
fn vectors(bits: &mut Bools<'_>, set: &mut Set) {
    let mut one = |place: usize, stays: u8| {
        if bits.read(stays) {
            let own = bits.prob();
            set.set(place, own);
        }
    };
    for ((long, sign), axis) in LONG_STAYS.iter().zip(&SIGNS_STAY).zip(0usize..2) {
        one(LONG_AT.wrapping_add(axis), *long);
        one(SIGN_AT.wrapping_add(axis), *sign);
    }
    for (stays, place) in SHORT_STAYS.as_flattened().iter().zip(0usize..14) {
        one(SHORT_AT.wrapping_add(place), *stays);
    }
    for (stays, place) in SIZES_STAY.as_flattened().iter().zip(0usize..16) {
        one(SIZE_AT.wrapping_add(place), *stays);
    }
}

/// How the numbers of blocks are read, and in which order they come (12 and 13).
fn choices(bits: &mut Bools<'_>, set: &mut Set, key: bool) {
    // (In a frame that begins anew, what is not told is as it was told last for the same choice.)
    let mut told = [128u8; 11];
    let mut one = |bits: &mut Bools<'_>, set: &mut Set, place: usize, stays: &[u8; 11]| {
        for ((stays, told), number) in stays.iter().zip(&mut told).zip(0usize..11) {
            if bits.read(*stays) {
                *told = bits.prob();
            } else if !key {
                continue;
            }
            set.set(place.wrapping_add(number), *told);
        }
    };
    for (stays, plane) in FIRST_STAYS.iter().zip(0usize..2) {
        one(bits, set, FIRST_AT.wrapping_add(plane.wrapping_mul(11)), stays);
    }
    if bits.flag() {
        for (stays, number) in GROUPS_STAY.iter().zip(0usize..64).skip(1) {
            if bits.read(*stays) {
                let [group, ..] = bits.number(4).to_le_bytes();
                set.set(GROUPS_AT.wrapping_add(number), group);
            }
        }
    }
    for (stays, place) in RUNS_STAY.as_flattened().iter().zip(0usize..28) {
        if bits.read(*stays) {
            let own = bits.prob();
            set.set(RUNS_AT.wrapping_add(place), own);
        }
    }
    for (planes, before) in OTHERS_STAY.iter().zip(0usize..3) {
        for (bands, plane) in planes.iter().zip(0usize..2) {
            for (stays, band) in bands.iter().zip(0usize..6) {
                one(bits, set, others(plane, before, band), stays);
            }
        }
    }
}

/// Where the choices are for a number that is not the first.
#[inline]
pub(crate) fn others(plane: usize, before: usize, band: usize) -> usize {
    let own = plane.wrapping_mul(3).wrapping_add(before).wrapping_mul(6).wrapping_add(band);
    OTHERS_AT.wrapping_add(own.wrapping_mul(11))
}

/// How likely each choice is on the way to a kind of square (figure 10), from how often each comes: by the kind before; the first number says how likely it is
/// the same again.
pub(crate) fn ways(often: &[u8; 20]) -> [[u8; 10]; 10] {
    let mut all = [[0; 10]; 10];
    for (to, last) in all.iter_mut().zip(0usize..10) {
        let mut own = [0u32; 10];
        for ((to, pair), number) in own.iter_mut().zip(often.as_chunks::<2>().0).zip(0usize..10) {
            *to = if number == last { 0 } else { u32::from(pair[1]).wrapping_mul(100) };
        }
        let [same, other] = at(often.as_chunks::<2>().0, last).map(u32::from);
        let part = |some: u32, all: u32| {
            let own = some.wrapping_mul(255).checked_div(all.wrapping_add(1)).unwrap_or(0);
            let [low, ..] = own.to_le_bytes();
            low
        };
        let sum =
            |some: &[usize]| some.iter().fold(0u32, |sum, one| sum.wrapping_add(at(&own, *one)));
        let more = |some: &[usize], all: &[usize]| part(sum(some), sum(all)).wrapping_add(1);
        *to = [
            255u8.wrapping_sub(part(same, same.wrapping_add(other))),
            more(&[0, 2, 3, 4], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]),
            more(&[0, 2], &[0, 2, 3, 4]),
            more(&[1, 7], &[1, 5, 6, 7, 8, 9]),
            more(&[0], &[0, 2]),
            more(&[3], &[3, 4]),
            more(&[1], &[1, 7]),
            more(&[5, 6], &[5, 6, 8, 9]),
            more(&[5], &[5, 6]),
            more(&[8], &[8, 9]),
        ];
    }
    all
}
