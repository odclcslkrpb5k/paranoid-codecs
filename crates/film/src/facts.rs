//! What a track's pictures are, as their codec's own headers say it: for who wants to show it. Nothing is decoded.

use crate::{Colour, Error, Track};
use std::fmt;

/// How pictures are coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Coding {
    /// The name that the codec's specification has for the set of tools it uses, or `None` for one that is not known here; and its number.
    pub profile: Option<&'static str>,
    pub number: u8,
    /// How much a decoder has to be able to do, if it is said.
    pub level: Option<Level>,
    /// It may have more bits a second than others of its level: the "high tier" of HEVC and AV1.
    pub is_high_tier: bool,
    /// Bits of a sample.
    pub depth: u8,
    pub chroma: Chroma,
    /// What the codec's own headers say of its colours, if they do. (A film may say something else: [`crate::Picture`].)
    pub colour: Option<Colour>,
    /// Whether pictures may be of two fields, one line of each by turns, as television had them: `Some(false)` if none is. `None` if the codec does not
    /// say, or only of each picture.
    pub is_interlaced: Option<bool>,
    /// How many pictures a decoder has to keep at the most, to make others of them: of H.264 and HEVC, where each film says it.
    pub references: Option<u8>,
}

/// See [`Coding::level`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a level has a number or a name")]
pub enum Level {
    /// 4 and 1 for "4.1".
    Number(u8, u8),
    Name(&'static str),
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(own, 0) => write!(f, "{own}"),
            Self::Number(own, more) => write!(f, "{own}.{more}"),
            Self::Name(own) => f.write_str(own),
        }
    }
}

/// For how many pixels there is a sample of each colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "no codec has another")]
pub enum Chroma {
    /// Pictures are grey.
    None,
    /// 4:2:0: for each four.
    Quarter,
    /// 4:2:2: for each two side by side.
    Half,
    /// 4:4:4: for each.
    Full,
    /// 4:4:0: for each two of which one is above the other.
    Rows,
}

impl fmt::Display for Chroma {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::None => "4:0:0",
            Self::Quarter => "4:2:0",
            Self::Half => "4:2:2",
            Self::Full => "4:4:4",
            Self::Rows => "4:4:0",
        })
    }
}

/// How light pictures of a high range are: what a player needs to know to show them on a screen that has less.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Light {
    /// The screen that they were made on.
    pub screen: Option<Screen>,
    /// The lightest pixel of all, and the lightest picture's mean, in candela a square metre.
    pub most: Option<u32>,
    pub mean: Option<u32>,
}

/// See [`Light::screen`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Screen {
    /// The colours of its lamps and of white, x and y of CIE 1931, in units of 1/50000.
    pub red: (u16, u16),
    pub green: (u16, u16),
    pub blue: (u16, u16),
    pub white: (u16, u16),
    /// Its lightest and darkest, in 1/10000 candela a square metre.
    pub most: u32,
    pub least: u32,
}

/// Units of the first sample that are looked at: what is looked for comes before its picture.
const UNITS: usize = 64;
/// Bytes of a unit that are read of a sequence's head. What is wanted last, its colours, comes after lists of steps and of pictures to be made
/// of, which have some hundred bytes in the worst of films; in those of which it is cut off here the colours are not told.
const HEAD: usize = 1024;
/// The most bytes of a unit in which an encoder's note is looked for. That of `x264` has 700.
const NOTE: usize = 1 << 13;
/// What a unit of H.264 or HEVC does not have as it is: after two zeros comes a 3 that is not its own.
const FILLED: u8 = 3;

/// Reads bits, the highest of a byte first.
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// So many, 32 at the most; `None` past the end.
    pub(crate) fn read(&mut self, count: u32) -> Option<u32> {
        let mut own = 0u32;
        for _ in 0..count {
            let byte = self.data.get(self.at.wrapping_shr(3))?;
            let bit = byte.wrapping_shr(7u32.wrapping_sub(u32::try_from(self.at & 7).ok()?)) & 1;
            own = own.wrapping_shl(1) | u32::from(bit);
            self.at = self.at.checked_add(1)?;
        }
        Some(own)
    }

    pub(crate) fn skip(&mut self, count: usize) -> Option<()> {
        self.at = self.at.checked_add(count)?;
        Some(())
    }

    fn small(&mut self, count: u32) -> Option<u8> {
        u8::try_from(self.read(count)?).ok()
    }

    /// A number as H.264 and HEVC write it: as many zeros as it has bits after its first.
    fn long(&mut self) -> Option<u32> {
        let mut zeros = 0u32;
        while self.read(1)? == 0 {
            zeros = zeros.checked_add(1).filter(|own| *own < 32)?;
        }
        1u32.checked_shl(zeros)?.wrapping_sub(1).checked_add(self.read(zeros)?)
    }

    pub(crate) fn flag(&mut self) -> Option<bool> {
        Some(self.read(1)? == 1)
    }

    /// So many of them, which are not looked at.
    fn longs(&mut self, count: u32) -> Option<()> {
        for _ in 0..count {
            self.long()?;
        }
        Some(())
    }

    /// One that may be below 0: 1, -1, 2, -2 and so on.
    fn signed(&mut self) -> Option<i32> {
        let own = self.long()?;
        let far = i32::try_from(own.div_ceil(2)).ok()?;
        Some(if own & 1 == 1 { far } else { far.wrapping_neg() })
    }

    /// Three numbers of colours, a byte each (ISO/IEC 23091-2).
    fn colours(&mut self) -> Option<(u16, u16, u16)> {
        Some((self.small(8)?.into(), self.small(8)?.into(), self.small(8)?.into()))
    }

    /// What H.264 and HEVC say of their pictures' use (Annex E of both), as far as the colours.
    fn uses(&mut self) -> Option<Colour> {
        // How wide a sample is, whether all is to be shown, and then what is wanted.
        if self.flag()? && self.read(8)? == 255 {
            self.skip(32)?;
        }
        if self.flag()? {
            self.skip(1)?;
        }
        if !self.flag()? {
            return None;
        }
        self.skip(3)?;
        let is_full = Some(self.flag()?);
        let own = if self.flag()? { self.colours()? } else { UNSAID };
        Some(colour(own, is_full))
    }
}

/// Colours of which nothing is said, by the numbers of ISO/IEC 23091-2.
const UNSAID: (u16, u16, u16) = (2, 2, 2);

fn colour((primaries, transfer, matrix): (u16, u16, u16), is_full: Option<bool>) -> Colour {
    Colour { primaries, transfer, matrix, is_full }
}

fn chroma(own: u32) -> Option<Chroma> {
    Some(match own {
        0 => Chroma::None,
        1 => Chroma::Quarter,
        2 => Chroma::Half,
        3 => Chroma::Full,
        _ => return None,
    })
}

/// How many bits a sample has that are more than 8.
fn deeper(own: u32) -> Option<u8> {
    u8::try_from(own).ok().filter(|own| *own <= 8)?.checked_add(8)
}

/// Profiles of H.264 (Annex A, G and H).
fn avc_profile(own: u8, flags: u8) -> Option<&'static str> {
    let has = |flag: u8| flags & 0x80u8.wrapping_shr(flag.into()) != 0;
    Some(match own {
        66 if has(1) => "Constrained Baseline",
        66 => "Baseline",
        77 => "Main",
        88 => "Extended",
        100 if has(4) && has(5) => "Constrained High",
        100 if has(4) => "Progressive High",
        100 => "High",
        110 if has(3) => "High 10 Intra",
        110 => "High 10",
        122 if has(3) => "High 4:2:2 Intra",
        122 => "High 4:2:2",
        244 if has(3) => "High 4:4:4 Intra",
        244 => "High 4:4:4 Predictive",
        44 => "CAVLC 4:4:4 Intra",
        83 => "Scalable Baseline",
        86 => "Scalable High",
        118 => "Multiview High",
        128 => "Stereo High",
        _ => return None,
    })
}

/// A sequence of H.264, from after its unit's first byte on (7.3.2.1.1).
fn avc(data: &[u8]) -> Option<Coding> {
    /// Profiles that say how colours are stored.
    const HIGH: [u8; 13] = [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135];
    let mut bits = Bits { data, at: 0 };
    let (number, flags, level) = (bits.small(8)?, bits.small(8)?, bits.small(8)?);
    bits.long()?;
    let (mut depth, mut stored) = (8, Chroma::Quarter);
    if HIGH.contains(&number) {
        let own = bits.long()?;
        stored = chroma(own)?;
        bits.skip(usize::from(own == 3))?;
        depth = deeper(bits.long()?)?;
    }
    let is_old = matches!(number, 66 | 77 | 88);
    let is_between = level == 9 || level == 11 && is_old && flags & 0x10 != 0;
    let level = if is_between {
        Level::Name("1b")
    } else {
        Level::Number(level.wrapping_div(10), level.wrapping_rem(10))
    };
    let mut own = Coding {
        profile: avc_profile(number, flags),
        number,
        level: Some(level),
        is_high_tier: false,
        depth,
        chroma: stored,
        colour: None,
        is_interlaced: None,
        references: None,
    };
    // (That the rest can't be found is no reason to say nothing.)
    own.colour = avc_colour(&mut bits, HIGH.contains(&number).then_some(stored), &mut own);
    Some(own)
}

/// The rest of it, as far as the colours; `stored` if it says how they are stored, from after the depth of light on.
fn avc_colour(bits: &mut Bits<'_>, stored: Option<Chroma>, own: &mut Coding) -> Option<Colour> {
    if let Some(stored) = stored {
        bits.long()?;
        bits.skip(1)?;
        if bits.flag()? {
            // Steps: six lists of 16, and two or six of 64.
            for which in 0..if stored == Chroma::Full { 12 } else { 8 } {
                if bits.flag()? {
                    avc_steps(bits, if which < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    bits.long()?;
    match bits.long()? {
        0 => bits.longs(1)?,
        1 => {
            bits.skip(1)?;
            bits.longs(2)?;
            let count = bits.long()?;
            bits.longs(count)?;
        }
        _ => {}
    }
    own.references = u8::try_from(bits.long()?).ok();
    bits.skip(1)?;
    bits.longs(2)?;
    let is_whole = bits.flag()?;
    own.is_interlaced = Some(!is_whole);
    if !is_whole {
        bits.skip(1)?;
    }
    bits.skip(1)?;
    if bits.flag()? {
        bits.longs(4)?;
    }
    if bits.flag()? { bits.uses() } else { None }
}

/// A list of steps (7.3.2.1.1.1): each by how far it is from the one before; a 0 ends it.
fn avc_steps(bits: &mut Bits<'_>, count: u32) -> Option<()> {
    let mut last = 8i32;
    for _ in 0..count {
        last = last.wrapping_add(bits.signed()?) & 255;
        if last == 0 {
            break;
        }
    }
    Some(())
}

/// Profiles of HEVC (Annex A, F to I).
fn hevc_profile(own: u8) -> Option<&'static str> {
    Some(match own {
        1 => "Main",
        2 => "Main 10",
        3 => "Main Still Picture",
        4 => "Range Extensions",
        5 => "High Throughput",
        6 => "Multiview Main",
        7 => "Scalable Main",
        8 => "3D Main",
        9 => "Screen Content Coding",
        10 => "Scalable Range Extensions",
        11 => "High Throughput Screen Content Coding",
        _ => return None,
    })
}

/// What both forms of it have: the byte with the profile, that of the level, how colours are stored, and bits of a sample.
fn hevc(first: u8, level: u8, stored: u32, more: u32) -> Option<Coding> {
    let tenths = level.wrapping_rem(30).wrapping_div(3);
    Some(Coding {
        profile: hevc_profile(first & 31),
        number: first & 31,
        level: (level > 0).then_some(Level::Number(level.wrapping_div(30), tenths)),
        is_high_tier: first & 32 != 0,
        depth: deeper(more)?,
        chroma: chroma(stored)?,
        colour: None,
        is_interlaced: None,
        references: None,
    })
}

/// A sequence of HEVC, from after its unit's two first bytes on (7.3.2.2.1).
fn hevc_sequence(data: &[u8]) -> Option<Coding> {
    let mut bits = Bits { data, at: 4 };
    let layers = bits.read(3)?;
    bits.skip(1)?;
    let first = bits.small(8)?;
    // (Which others it is like; and then whether pictures are whole, or may be fields. Both may be said, or neither: then each picture says it.)
    bits.skip(32)?;
    let (is_whole, has_fields) = (bits.flag()?, bits.flag()?);
    bits.skip(46)?;
    let level = bits.small(8)?;
    let mut skip = 0usize;
    for _ in 0..layers {
        skip = skip.checked_add(if bits.read(1)? == 1 { 88 } else { 0 })?;
        skip = skip.checked_add(if bits.read(1)? == 1 { 8 } else { 0 })?;
    }
    // (Filled up to eight, if there is one.)
    let rest = if layers > 0 { 8u32.checked_sub(layers)?.checked_mul(2)? } else { 0 };
    bits.skip(skip.checked_add(usize::try_from(rest).ok()?)?)?;
    bits.long()?;
    let stored = bits.long()?;
    bits.skip(usize::from(stored == 3))?;
    bits.long()?;
    bits.long()?;
    if bits.read(1)? == 1 {
        for _ in 0..4 {
            bits.long()?;
        }
    }
    let mut own = hevc(first, level, stored, bits.long()?)?;
    own.is_interlaced = (is_whole != has_fields).then_some(has_fields);
    // (That the rest can't be found is no reason to say nothing.)
    own.colour = hevc_colour(&mut bits, layers, &mut own);
    Some(own)
}

/// The rest of it, as far as the colours, from after the depth of light on.
fn hevc_colour(bits: &mut Bits<'_>, layers: u32, own: &mut Coding) -> Option<Colour> {
    /// How many sets, and how many pictures far away, a sequence may have (7.4.3.2.1).
    const MOST: (u32, u32) = (64, 32);
    bits.long()?;
    // The order of pictures has so many bits.
    let order = bits.long()?.checked_add(4)?;
    let sizes = if bits.flag()? { layers.checked_add(1)? } else { 1 };
    // How many pictures there are to hold beside the one that is made, for each layer, of which the last has the most; and then the sides of blocks and transforms.
    for _ in 0..sizes {
        own.references = u8::try_from(bits.long()?).ok();
        bits.longs(2)?;
    }
    bits.longs(6)?;
    if bits.flag()? && bits.flag()? {
        hevc_steps(bits)?;
    }
    bits.skip(2)?;
    if bits.flag()? {
        bits.skip(8)?;
        bits.longs(2)?;
        bits.skip(1)?;
    }
    let count = Some(bits.long()?).filter(|own| *own <= MOST.0)?;
    let mut set = Set::default();
    for which in 0..count {
        set = if which > 0 && bits.flag()? { set.next(bits)? } else { Set::read(bits)? };
    }
    if bits.flag()? {
        let count = Some(bits.long()?).filter(|own| *own <= MOST.1)?;
        for _ in 0..count {
            bits.read(order)?;
            bits.skip(1)?;
        }
    }
    bits.skip(2)?;
    if bits.flag()? { bits.uses() } else { None }
}

/// Lists of steps (7.3.4): six of each of four sizes, and two of the last.
fn hevc_steps(bits: &mut Bits<'_>) -> Option<()> {
    // (The larger two have the first step apart, before the others.)
    for (steps, count) in [(16, 6), (64, 6), (65, 6), (65, 2)] {
        for _ in 0..count {
            if bits.flag()? {
                bits.longs(steps)?;
            } else {
                bits.long()?;
            }
        }
    }
    Some(())
}

/// Pictures that others may be made of, by how far away they are shown (7.4.8): those before, and those after, the nearest of both first. Kept
/// because the next set may be told by it.
#[derive(Clone, Copy, Default)]
struct Set {
    far: [i32; Self::MOST],
    before: usize,
    all: usize,
}

impl Set {
    /// There are never more than 16 to be held.
    const MOST: usize = 16;

    fn put(&mut self, far: i32) -> Option<()> {
        *self.far.get_mut(self.all)? = far;
        self.all = self.all.checked_add(1)?;
        Some(())
    }

    /// One that is told by itself.
    fn read(bits: &mut Bits<'_>) -> Option<Self> {
        let mut own = Self::default();
        let (before, after) = (bits.long()?, bits.long()?);
        for (count, step) in [(before, -1i32), (after, 1)] {
            let mut far = 0i32;
            for _ in 0..count {
                let more = i32::try_from(bits.long()?).ok()?.checked_add(1)?;
                far = far.checked_add(more.checked_mul(step)?)?;
                bits.skip(1)?;
                own.put(far)?;
            }
            if step < 0 {
                own.before = own.all;
            }
        }
        Some(own)
    }

    /// One that is told by this: all of it moved, and what it was told for itself, or some of these.
    fn next(self, bits: &mut Bits<'_>) -> Option<Self> {
        let is_less = bits.flag()?;
        let far = i32::try_from(bits.long()?).ok()?.checked_add(1)?;
        let far = if is_less { far.wrapping_neg() } else { far };
        // Each of these, and then the picture itself.
        let mut moved = [None; Self::MOST + 1];
        for (slot, own) in moved.iter_mut().zip(self.far.iter().take(self.all).chain([&0])) {
            // (One that is not used by this picture is kept for others, or is not in the set.)
            if bits.flag()? || bits.flag()? {
                *slot = Some(own.checked_add(far)?);
            }
        }
        let (own, itself) = (moved.get(..self.all)?, *moved.get(self.all)?);
        let (before, after) = own.split_at_checked(self.before)?;
        let mut to = Self::default();
        let is_before = |own: &i32| *own < 0;
        for own in after.iter().rev().chain([&itself]).chain(before).flatten() {
            if is_before(own) {
                to.put(*own)?;
            }
        }
        to.before = to.all;
        for own in before.iter().rev().chain([&itself]).chain(after).flatten() {
            if *own > 0 {
                to.put(*own)?;
            }
        }
        Some(to)
    }
}

/// `av1C` (AV1 in ISO base media files, 2.3.3).
fn av1(own: &[u8]) -> Option<Coding> {
    let &[_, first, second, ..] = own else { return None };
    let number = first.wrapping_shr(5);
    let level = first & 31;
    let stored = match second.wrapping_shr(2) & 7 {
        4..=7 => Chroma::None,
        3 => Chroma::Quarter,
        2 => Chroma::Half,
        0 => Chroma::Full,
        _ => return None,
    };
    Some(Coding {
        profile: ["Main", "High", "Professional"].get(usize::from(number)).copied(),
        number,
        level: (level < 24)
            .then(|| Level::Number(level.wrapping_shr(2).wrapping_add(2), level & 3)),
        is_high_tier: second & 0x80 != 0,
        depth: match second & 0x60 {
            0 => 8,
            0x60 => 12,
            _ => 10,
        },
        chroma: stored,
        // (After four bytes comes the sequence itself, if it is there.)
        colour: own.get(4..).and_then(av1_colour),
        is_interlaced: Some(false),
        references: None,
    })
}

/// The colours of the first sequence of AV1 among some units (5.3 and 5.5).
fn av1_colour(units: &[u8]) -> Option<Colour> {
    /// How many units are looked at: a sequence comes first, or after what separates times.
    const FIRST: usize = 4;
    let mut rest = units;
    for _ in 0..FIRST {
        let head = *rest.split_off_first()?;
        if head & 4 != 0 {
            rest.split_off_first()?;
        }
        let mut long = rest.len();
        if head & 2 != 0 {
            long = 0;
            for place in 0..5u32 {
                let own = *rest.split_off_first()?;
                let part = usize::from(own & 127).checked_shl(place.wrapping_mul(7))?;
                long |= part;
                if own < 128 {
                    break;
                }
            }
        }
        let own = rest.split_off(..long)?;
        if head.wrapping_shr(3) & 15 == 1 {
            return av1_sequence(own);
        }
    }
    None
}

/// A sequence of AV1 as far as its colours (5.5).
fn av1_sequence(data: &[u8]) -> Option<Colour> {
    let mut bits = Bits { data, at: 0 };
    let profile = bits.small(3)?;
    bits.skip(1)?;
    let is_short = bits.flag()?;
    if is_short {
        bits.skip(5)?;
    } else {
        av1_points(&mut bits)?;
    }
    let (wide, high) = (bits.read(4)?, bits.read(4)?);
    bits.skip(usize::try_from(wide.checked_add(high)?.checked_add(2)?).ok()?)?;
    if !is_short && bits.flag()? {
        bits.skip(7)?;
    }
    bits.skip(3)?;
    if !is_short {
        bits.skip(4)?;
        let has_order = bits.flag()?;
        bits.skip(if has_order { 2 } else { 0 })?;
        // Whether there are tools for screens is said here, or by each frame.
        let has_screens = bits.flag()? || bits.flag()?;
        if has_screens && !bits.flag()? {
            bits.skip(1)?;
        }
        bits.skip(if has_order { 3 } else { 0 })?;
    }
    bits.skip(3)?;
    let is_deep = bits.flag()?;
    if profile == 2 && is_deep {
        bits.skip(1)?;
    }
    let is_grey = profile != 1 && bits.flag()?;
    let own = if bits.flag()? { bits.colours()? } else { UNSAID };
    // (sRGB as it is has all of its range, and does not say so.)
    let is_full = if !is_grey && own == (1, 13, 0) { true } else { bits.flag()? };
    Some(colour(own, Some(is_full)))
}

/// What AV1 says of times, and of what a decoder has to be able to do, which comes before the size of pictures.
fn av1_points(bits: &mut Bits<'_>) -> Option<()> {
    let mut delay = None;
    if bits.flag()? {
        bits.skip(64)?;
        if bits.flag()? {
            bits.long()?;
        }
        if bits.flag()? {
            delay = Some(usize::try_from(bits.read(5)?).ok()?.checked_add(1)?);
            bits.skip(42)?;
        }
    }
    let has_first = bits.flag()?;
    for _ in 0..bits.read(5)?.checked_add(1)? {
        bits.skip(12)?;
        if bits.read(5)? > 7 {
            bits.skip(1)?;
        }
        if let Some(delay) = delay
            && bits.flag()?
        {
            bits.skip(delay.checked_mul(2)?.checked_add(1)?)?;
        }
        if has_first && bits.flag()? {
            bits.skip(4)?;
        }
    }
    Some(())
}

/// VP9 calls its profiles by numbers alone.
fn vp9_profile(own: u8) -> Option<&'static str> {
    ["Profile 0", "Profile 1", "Profile 2", "Profile 3"].get(usize::from(own)).copied()
}

/// `vpcC` (VP codecs in ISO base media files), after its version.
fn vp9(own: &[u8]) -> Option<Coding> {
    let &[_, _, _, _, number, level, more, ref colours @ ..] = own else { return None };
    let depth = Some(more.wrapping_shr(4)).filter(|own| matches!(own, 8 | 10 | 12))?;
    Some(Coding {
        profile: vp9_profile(number),
        number,
        level: (level > 0).then(|| Level::Number(level.wrapping_div(10), level.wrapping_rem(10))),
        is_high_tier: false,
        depth,
        // (The first two are both 4:2:0, with samples of colour at other places.)
        chroma: chroma(u32::from(more.wrapping_shr(1) & 7).max(1))?,
        colour: colours.first_chunk().map(|own| {
            let [primaries, transfer, matrix] = own.map(u16::from);
            colour((primaries, transfer, matrix), Some(more & 1 == 1))
        }),
        is_interlaced: Some(false),
        references: None,
    })
}

/// What Matroska has of VP9 (`WebM`'s own numbers for it, each with a length), or an empty one.
fn vp9_private(own: &[u8]) -> Option<Level> {
    let mut rest = own;
    while let &[name, 1, value, ref after @ ..] = rest {
        if name == 2 {
            return Some(Level::Number(value.wrapping_div(10), value.wrapping_rem(10)));
        }
        rest = after;
    }
    None
}

/// The first frame of VP9 (6.2).
fn vp9_frame(data: &[u8]) -> Option<Coding> {
    let mut bits = Bits { data, at: 0 };
    if bits.read(2)? != 2 {
        return None;
    }
    let number = bits.small(1)? | bits.small(1)?.wrapping_shl(1);
    bits.skip(usize::from(number == 3))?;
    // It is none that is there already, and one that needs no other.
    if bits.read(2)? != 0 {
        return None;
    }
    bits.skip(2)?;
    if bits.read(24)? != 0x0049_8342 {
        return None;
    }
    let depth = match number {
        0 | 1 => 8,
        _ if bits.read(1)? == 1 => 12,
        _ => 10,
    };
    let space = bits.read(3)?;
    let is_plain = space == 7;
    let is_full = is_plain || bits.flag()?;
    // By the table of 7.2.2. (Of what a sample's light is nothing is said, but of sRGB.)
    let said = match space {
        1 => (5, 2, 5),
        2 => (1, 2, 1),
        3 => (6, 2, 6),
        4 => (7, 2, 7),
        5 => (9, 2, 9),
        7 => (1, 13, 0),
        _ => UNSAID,
    };
    let stored = match (is_plain, number & 1) {
        (true, _) => Chroma::Full,
        (false, 0) => Chroma::Quarter,
        (false, _) => match (bits.read(1)?, bits.read(1)?) {
            (1, 1) => Chroma::Quarter,
            (1, _) => Chroma::Half,
            (_, 1) => Chroma::Rows,
            _ => Chroma::Full,
        },
    };
    let profile = vp9_profile(number);
    Some(Coding {
        profile,
        number,
        level: None,
        is_high_tier: false,
        depth,
        chroma: stored,
        colour: Some(colour(said, Some(is_full))),
        is_interlaced: Some(false),
        references: None,
    })
}

/// The heads of a sequence of MPEG-1 or MPEG-2 (ISO/IEC 13818-2, 6.2.2).
fn mpeg(data: &[u8], is_two: bool) -> Option<Coding> {
    let mut own = Coding {
        profile: None,
        number: 0,
        level: None,
        is_high_tier: false,
        depth: 8,
        chroma: Chroma::Quarter,
        colour: None,
        // (The first MPEG knows none.)
        is_interlaced: Some(false),
        references: None,
    };
    if !is_two {
        return Some(own);
    }
    let head = data
        .windows(6)
        .find(|own| own.starts_with(&[0, 0, 1, 0xB5]) && matches!(own.get(4), Some(0x10..=0x1F)))?;
    let &[_, _, _, _, first, second] = head else { return None };
    let all = first.wrapping_shl(4) | second.wrapping_shr(4);
    own.number = all;
    let (profile, level) = match all {
        0x85 => ("4:2:2", "Main"),
        0x82 => ("4:2:2", "High"),
        _ => {
            let profile = match all.wrapping_shr(4) {
                5 => "Simple",
                4 => "Main",
                3 => "SNR Scalable",
                2 => "Spatially Scalable",
                1 => "High",
                _ => "",
            };
            let level = match all & 15 {
                10 => "Low",
                8 => "Main",
                6 => "High 1440",
                4 => "High",
                2 => "HighP",
                _ => "",
            };
            (profile, level)
        }
    };
    own.profile = Some(profile).filter(|own| !own.is_empty());
    own.level = Some(level).filter(|own| !own.is_empty()).map(Level::Name);
    own.chroma =
        chroma(u32::from(second.wrapping_shr(1) & 3)).filter(|own| *own != Chroma::None)?;
    // How it is to be shown (6.2.2.4), if there are colours in it.
    // (And before that, whether there are none but whole pictures: 6.2.2.3.)
    own.is_interlaced = Some(second & 8 == 0);
    let shown = data.windows(8).find(|own| {
        own.starts_with(&[0, 0, 1, 0xB5]) && own.get(4).is_some_and(|own| own & 0xF1 == 0x21)
    });
    own.colour = shown.and_then(|own| {
        let mut bits = Bits { data: own, at: 40 };
        Some(colour(bits.colours()?, None))
    });
    Some(own)
}

/// Which codecs have units.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Avc,
    Hevc,
}

/// What a unit is that is looked at.
#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Sequence,
    /// Said beside the pictures: "supplemental enhancement information".
    Beside,
}

impl Family {
    fn of(codec: [u8; 4]) -> Option<Self> {
        match &codec {
            b"avc1" | b"avc2" | b"avc3" | b"avc4" => Some(Self::Avc),
            b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" => Some(Self::Hevc),
            _ => None,
        }
    }

    /// What a unit is, and what comes after its head.
    fn unit(self, own: &[u8]) -> Option<(What, &[u8])> {
        let (first, rest) = own.split_first()?;
        match self {
            Self::Avc => match first & 31 {
                7 => Some((What::Sequence, rest)),
                6 => Some((What::Beside, rest)),
                _ => None,
            },
            Self::Hevc => match first.wrapping_shr(1) & 63 {
                33 => Some((What::Sequence, rest.get(1..)?)),
                39 => Some((What::Beside, rest.get(1..)?)),
                _ => None,
            },
        }
    }

    /// The units of what sets the codec up (ISO/IEC 14496-15): each has its length in two bytes.
    fn stored(self, setup: &[u8], found: &mut impl FnMut(&[u8]) -> Option<()>) -> Option<()> {
        let mut rest = setup.get(if self == Self::Avc { 5 } else { 22 }..)?;
        // (Lists of one kind each: two of H.264, and of HEVC so many.)
        let lists = if self == Self::Avc { 2 } else { *rest.split_off_first()? };
        for _ in 0..lists {
            let count = if self == Self::Avc {
                (*rest.split_off_first()? & 31).into()
            } else {
                let [_, high, low] = *rest.split_off(..3)?.first_chunk()?;
                u16::from_be_bytes([high, low])
            };
            for _ in 0..count {
                let long = u16::from_be_bytes(*rest.split_off(..2)?.first_chunk()?);
                found(rest.split_off(..usize::from(long))?)?;
            }
        }
        Some(())
    }
}

/// The first units of a sample: each after a start code, or after its length in so many bytes.
fn units(
    sample: &[u8],
    long: Option<usize>,
    found: &mut impl FnMut(&[u8]) -> Option<()>,
) -> Option<()> {
    let mut rest = sample;
    if let Some(long) = long {
        for _ in 0..UNITS {
            let size = rest.split_off(..long)?;
            let size = size.iter().fold(0usize, |all, own| all.wrapping_shl(8) | usize::from(*own));
            found(rest.split_off(..size)?)?;
        }
        return Some(());
    }
    let code = |own: &[u8]| own.windows(3).position(|own| own == [0, 0, 1]);
    rest = rest.get(code(rest)?.checked_add(3)?..)?;
    for _ in 0..UNITS {
        // (No further than what is looked at: a picture is long.)
        let near = rest.get(..NOTE).unwrap_or(rest);
        let Some(end) = code(near) else {
            return found(near);
        };
        found(rest.get(..end)?)?;
        rest = rest.get(end.checked_add(3)?..)?;
    }
    Some(())
}

/// Takes out what a unit is filled with, of its first bytes, and gives them.
fn emptied<const N: usize>(own: &[u8], to: &mut [u8; N]) -> usize {
    let (mut zeros, mut count) = (0u8, 0usize);
    let mut all = to.iter_mut();
    for own in own {
        if zeros >= 2 && *own == FILLED {
            zeros = 0;
            continue;
        }
        zeros = if *own == 0 { zeros.saturating_add(1) } else { 0 };
        let Some(to) = all.next() else { break };
        *to = *own;
        count = count.wrapping_add(1);
    }
    count
}

/// What is said beside the pictures, each with its number, from after the unit's head on (H.264 7.3.2.3, HEVC 7.3.5).
fn beside(data: &[u8], found: &mut impl FnMut(u32, &[u8])) -> Option<()> {
    let mut rest = data;
    while rest.len() > 2 {
        let mut two = [0u32; 2];
        for to in &mut two {
            loop {
                let own = *rest.split_off_first()?;
                *to = to.checked_add(own.into())?;
                if own < 255 {
                    break;
                }
            }
        }
        let long = usize::try_from(two[1]).ok()?.min(rest.len());
        found(two[0], rest.split_off(..long)?);
    }
    Some(())
}

/// Numbers of two bytes, one after the other.
fn pairs<const N: usize>(own: &[u8]) -> Option<[u16; N]> {
    let mut to = [0; N];
    let all = own.as_chunks::<2>().0;
    for (to, own) in to.iter_mut().zip(all.get(..N)?) {
        *to = u16::from_be_bytes(*own);
    }
    Some(to)
}

fn four(own: &[u8], at: usize) -> Option<u32> {
    own.get(at..)?.first_chunk().map(|own| u32::from_be_bytes(*own))
}

/// The screen, as MP4 (`mdcv`), H.264 and HEVC have it.
pub(crate) fn screen(own: &[u8]) -> Option<Screen> {
    // (Its lamps are green, blue, red.)
    let [gx, gy, bx, by, rx, ry, wx, wy] = pairs(own)?;
    let (green, blue, red, white) = ((gx, gy), (bx, by), (rx, ry), (wx, wy));
    Some(Screen { red, green, blue, white, most: four(own, 16)?, least: four(own, 20)? })
}

/// The same as MP4 has it of VP9 (`SmDm`, after its version): in other units, and red first.
pub(crate) fn screen_of_web(own: &[u8]) -> Option<Screen> {
    let own = own.get(4..)?;
    // From 1/65536 to 1/50000.
    let near = |own: u16| {
        let own = u32::from(own).wrapping_mul(50_000).wrapping_add(1 << 15).wrapping_shr(16);
        u16::try_from(own).unwrap_or(u16::MAX)
    };
    let [rx, ry, gx, gy, bx, by, wx, wy] = pairs(own)?.map(near);
    // From 1/256 and from 1/16384 to 1/10000.
    let near = |own: u32, bits: u32| {
        let half = 1u64.wrapping_shl(bits.wrapping_sub(1));
        let own = u64::from(own).wrapping_mul(10_000).wrapping_add(half).wrapping_shr(bits);
        u32::try_from(own).unwrap_or(u32::MAX)
    };
    let (green, blue, red, white) = ((gx, gy), (bx, by), (rx, ry), (wx, wy));
    let (most, least) = (near(four(own, 16)?, 8), near(four(own, 20)?, 14));
    Some(Screen { red, green, blue, white, most, least })
}

impl Light {
    /// Adds the two numbers that are said of all pictures: 0 says that one is not known.
    pub(crate) fn levels(&mut self, own: &[u8]) {
        if let Some([most, mean]) = pairs(own) {
            self.most = self.most.or(Some(most.into()).filter(|own| *own > 0));
            self.mean = self.mean.or(Some(mean.into()).filter(|own| *own > 0));
        }
    }

    pub(crate) fn told(self) -> Option<Self> {
        (self != Self::default()).then_some(self)
    }
}

/// The kinds of `ProRes`, by the names that films have for them; and which of them have all colours, and 12 bits.
const PRORES: [([u8; 4], &str, bool); 6] = [
    (*b"apco", "422 Proxy", false),
    (*b"apcs", "422 LT", false),
    (*b"apcn", "422", false),
    (*b"apch", "422 HQ", false),
    (*b"ap4h", "4444", true),
    (*b"ap4x", "4444 XQ", true),
];

/// The codec's name says all. (The bits are what each kind is made for: no more is stored of them.)
fn prores(codec: [u8; 4]) -> Option<Coding> {
    let (number, own) = (0..u8::MAX).zip(PRORES).find(|own| own.1.0 == codec)?;
    let (depth, chroma) = if own.2 { (12, Chroma::Full) } else { (10, Chroma::Half) };
    Some(Coding {
        profile: Some(own.1),
        number,
        level: None,
        is_high_tier: false,
        depth,
        chroma,
        colour: None,
        is_interlaced: None,
        references: None,
    })
}

/// `DNxHD` and `DNxHR`, by the head of a picture (SMPTE ST 2019-1, 9.3 and annex C). Its number here is that of the standard less 1235.
fn dnxhd(data: &[u8]) -> Option<Coding> {
    let head = data.first_chunk::<0x2D>()?;
    let kind = u32::from_be_bytes([head[0x28], head[0x29], head[0x2A], head[0x2B]]);
    let (profile, is_sized) = match kind {
        1270 => ("DNxHR 444", true),
        1271 => ("DNxHR HQX", true),
        1272 => ("DNxHR HQ", true),
        1273 => ("DNxHR SQ", true),
        1274 => ("DNxHR LB", true),
        1300 | 1301 => ("DNxHR", true),
        1235..=1260 => ("DNxHD", false),
        _ => return None,
    };
    let depth = match (kind, head[0x21].wrapping_shr(5)) {
        (1235 | 1241 | 1250 | 1256, _) | (1270 | 1271, 2) => 10,
        (1270 | 1271, 3) => 12,
        (1270 | 1271, _) => return None,
        _ => 8,
    };
    let format = head[0x2C];
    let chroma = match format.wrapping_shr(5) & 3 {
        _ if matches!(kind, 1256 | 1270 | 1300 | 1301) => Chroma::Full,
        1 if is_sized => Chroma::Quarter,
        _ => Chroma::Half,
    };
    // (BT.709, or BT.2020, whose light may be made in one of two ways.)
    let said = match format.wrapping_shr(1) & 3 {
        own if own == 0 || !is_sized => Some((1, 1, 1)),
        1 => Some((9, 14, 9)),
        2 => Some((9, 14, 10)),
        _ => None,
    };
    let is_rgb = chroma == Chroma::Full && format & 1 > 0;
    Some(Coding {
        profile: Some(profile),
        number: u8::try_from(kind.wrapping_sub(1235)).ok()?,
        level: None,
        is_high_tier: false,
        depth,
        chroma,
        colour: said.map(|(primaries, transfer, matrix)| Colour {
            primaries,
            transfer,
            matrix: if is_rgb { 0 } else { matrix },
            is_full: None,
        }),
        is_interlaced: Some(head[5] & 3 > 1 || head[0x22] & 4 > 0),
        references: None,
    })
}

/// How many tags of `CineForm` are looked through, at most: all that are of the picture come before its first band.
const CINEFORM_TAGS: usize = 256;

/// `CineForm`, by the tags before its first band (SMPTE ST 2073-1, 8, and `cineform-sdk`): each is a number and what it is, of 16 bits each, and the number is
/// less than 0 if it may be passed over. Its number here is that of its kind, and of a sensor's picture it is said that it has all colours, which
/// it has once it is developed. `None` of a sample whose picture came with the one before it.
fn cineform(data: &[u8]) -> Option<Coding> {
    let (mut channels, mut depth, mut kind, mut is_interlaced, mut matrix) = (3, 10, 1, true, 1);
    let mut is_any = false;
    for &[a, b, c, d] in data.as_chunks::<4>().0.iter().take(CINEFORM_TAGS) {
        let value = u16::from_be_bytes([c, d]);
        match i16::from_be_bytes([a, b]).unsigned_abs() {
            // (The lowest band comes.)
            4 if value == 0x0F0F => {
                is_any = true;
                break;
            }
            12 => channels = value,
            68 => is_interlaced = value & 1 == 0,
            // (Of 8 bits two more come out.)
            70 => depth = u8::try_from(value).ok()?.max(10),
            84 => kind = u8::try_from(value).ok()?,
            // (1 stands for BT.601.)
            91 if value & 3 == 1 => matrix = 6,
            _ => {}
        }
    }
    let (profile, chroma) = match (kind, channels) {
        (1, 3) => ("422", Chroma::Half),
        (2, 4) => ("RAW", Chroma::Full),
        (3 | 4, 3) => ("444", Chroma::Full),
        (4, 4) => ("4444", Chroma::Full),
        _ => return None,
    };
    let is_light = kind == 1;
    let colour = Colour { primaries: 2, transfer: 2, matrix, is_full: Some(false) };
    is_any.then_some(Coding {
        profile: Some(profile),
        number: kind,
        level: None,
        is_high_tier: false,
        depth,
        chroma,
        colour: is_light.then_some(colour),
        is_interlaced: Some(is_interlaced),
        references: None,
    })
}

/// APV's profiles by their numbers (RFC 9924, 9.3).
const APV: [(u8, &str); 7] = [
    (33, "422-10"),
    (44, "422-12"),
    (55, "444-10"),
    (66, "444-12"),
    (77, "4444-10"),
    (88, "4444-12"),
    (99, "400-10"),
];

/// APV, by the header of the first frame that is a film's picture (RFC 9924, 5.3): a sample is units, each with its length before it.
fn apv(data: &[u8]) -> Option<Coding> {
    /// Units that are looked at for it, at most: there may be notes before it.
    const UNITS: usize = 64;
    // (Its length may come first.)
    let (first, rest) = data.split_first_chunk::<4>()?;
    let mut rest = if first == b"aPv1" { rest } else { rest.strip_prefix(b"aPv1")? };
    for _ in 0..UNITS {
        let (long, after) = rest.split_first_chunk::<4>()?;
        let long = usize::try_from(u32::from_be_bytes(*long)).ok()?;
        let Some((&[1, _, _, 0], head)) = after.split_first_chunk::<4>() else {
            rest = after.get(long..)?;
            continue;
        };
        let (head, rest) = head.split_first_chunk::<13>()?;
        let (number, level) = (head[0], head[1]);
        let chroma = match head[9] >> 4 {
            0 => Chroma::None,
            2 => Chroma::Half,
            3 | 4 => Chroma::Full,
            _ => return None,
        };
        // (After a bit that says that they are there; then each is of eight, and the range of one.)
        let after = u32::from_be_bytes(*rest.first_chunk::<4>()?);
        let byte = |from: u32| u16::from(after.wrapping_shr(from).to_le_bytes()[0]);
        let colour = Colour {
            primaries: byte(23),
            transfer: byte(15),
            matrix: byte(7),
            is_full: Some(after & 0x40 > 0),
        };
        return Some(Coding {
            profile: APV.iter().find(|own| own.0 == number).map(|own| own.1),
            number,
            // (30 times as much as its name.)
            level: Some(Level::Number(level / 30, level % 30 / 3)),
            is_high_tier: false,
            depth: (head[9] & 15).saturating_add(8),
            chroma,
            colour: (after >> 31 > 0).then_some(colour),
            is_interlaced: Some(false),
            references: None,
        });
    }
    None
}

impl Track {
    /// How many bytes tell the length of a unit within a sample, or `None` if units have start codes.
    fn lengths(&self, family: Family) -> Option<usize> {
        let (name, at) = if family == Family::Avc { (*b"avcC", 4) } else { (*b"hvcC", 21) };
        Some(usize::from(self.setup(name)?.get(at)? & 3).saturating_add(1))
    }

    /// Goes through the units of the setup and of a sample.
    fn each(&self, family: Family, sample: &[u8], found: &mut impl FnMut(&[u8]) -> Option<()>) {
        let name = if family == Family::Avc { *b"avcC" } else { *b"hvcC" };
        // (It goes on until it was found, or makes no sense.)
        let _all = self.setup(name).and_then(|own| family.stored(own, found));
        let _all = units(sample, self.lengths(family), found);
    }

    /// How its pictures are coded, by what the film has to set the codec up, or else by its first sample: the bytes that [`crate::Film::unpack`]
    /// gives of it, or none if they are not at hand. (Those of a film in packets, and VP9 of `WebM`, say it only there.) `None` if neither says it.
    #[must_use]
    pub fn coding(&self, first: &[u8]) -> Option<Coding> {
        match &self.codec {
            b"av01" => return self.setup(*b"av1C").and_then(av1),
            b"vp09" => {
                let own = self.setup(*b"vpcC").and_then(vp9);
                return own.or_else(|| {
                    let level = self.setup(*b"priv").and_then(vp9_private);
                    vp9_frame(first).map(|own| Coding { level, ..own })
                });
            }
            b"mpg1" => return mpeg(first, false),
            b"mpg2" => return mpeg(first, true),
            b"AVdn" | b"AVdh" => return dnxhd(first),
            b"CFHD" | b"cfhd" => return cineform(first),
            b"apv1" => return apv(first),
            _ => {}
        }
        if let Some(own) = prores(self.codec) {
            return Some(own);
        }
        let family = Family::of(self.codec)?;
        let mut found = None;
        self.each(family, first, &mut |unit| {
            let Some((What::Sequence, rest)) = family.unit(unit) else { return Some(()) };
            let mut own = [0; HEAD];
            let count = emptied(rest, &mut own);
            let own = own.get(..count)?;
            found = found.or(if family == Family::Avc { avc(own) } else { hevc_sequence(own) });
            found.is_none().then_some(())
        });
        found
    }

    /// How light its pictures are, if they have a high range: as the film says it, or else as its first sample does, whose bytes are given as for
    /// [`Self::coding`].
    #[must_use]
    pub fn light(&self, first: &[u8]) -> Option<Light> {
        let mut own = self.light.unwrap_or_default();
        if let Some(family) = Family::of(self.codec) {
            self.said(family, first, &mut |number, said| match number {
                137 => own.screen = own.screen.or_else(|| screen(said)),
                144 => own.levels(said),
                _ => {}
            });
        }
        own.told()
    }

    /// Goes through all that is said beside the pictures.
    fn said(&self, family: Family, first: &[u8], found: &mut impl FnMut(u32, &[u8])) {
        self.each(family, first, &mut |unit| {
            if let Some((What::Beside, rest)) = family.unit(unit) {
                let mut own = [0; NOTE];
                let count = emptied(rest, &mut own);
                beside(own.get(..count)?, found);
            }
            Some(())
        });
    }

    /// What the encoder says of itself and how it was set, as `x264` and `x265` do: a text of a few hundred letters, of H.264 and HEVC alone. The
    /// bytes of the first sample are given as for [`Self::coding`]. Letters that are none of ASCII are left out.
    ///
    /// # Errors
    /// If there is no memory for it.
    pub fn encoder(&self, first: &[u8]) -> Result<Option<String>, Error> {
        /// Bytes of a name that tells whose note it is, before its text.
        const NAME: usize = 16;
        let Some(family) = Family::of(self.codec) else { return Ok(None) };
        let mut text = String::new();
        let mut has_room = true;
        self.said(family, first, &mut |number, said| {
            let Some(own) = said.get(NAME..).filter(|_| number == 5 && text.is_empty()) else {
                return;
            };
            // (Others have notes of their own here, which are no text.)
            let own = own.split(|own| *own == 0).next().unwrap_or_default();
            if own.len() < 4 || !own.iter().take(4).all(u8::is_ascii_graphic) {
                return;
            }
            if text.try_reserve(own.len()).is_err() {
                has_room = false;
                return;
            }
            let plain = own.iter().filter(|own| matches!(own, b' '..=b'~'));
            for own in plain {
                text.push(char::from(*own));
            }
        });
        if !has_room {
            return Err(Error::OutOfMemory);
        }
        Ok((!text.is_empty()).then_some(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `WebM` has of VP9 where a program writes it, which `FFmpeg` does not.
    #[test]
    fn levels_of_web_films() {
        let own = [1, 1, 2, 2, 1, 41, 3, 1, 10, 4, 1, 1];
        assert_eq!(vp9_private(&own), Some(Level::Number(4, 1)));
        assert_eq!(vp9_private(&own[..5]), None);
        assert_eq!(vp9_private(&[]), None);
    }

    /// The same screen in either unit: BT.2020's lamps and D65, of 1000 and of 0.005 candela.
    #[test]
    fn screens_of_web_films() {
        let share = |own: f64| u16::try_from(floor(own * 65_536.0 + 0.5)).unwrap().to_be_bytes();
        let mut own = vec![0; 4];
        for x in [0.708, 0.292, 0.170, 0.797, 0.131, 0.046, 0.3127, 0.3290] {
            own.extend(share(x));
        }
        own.extend((1000u32 << 8).to_be_bytes());
        own.extend(82u32.to_be_bytes());
        let own = screen_of_web(&own).unwrap();
        assert_eq!((own.red, own.green), ((35_400, 14_600), (8_500, 39_850)));
        assert_eq!((own.blue, own.white), ((6_550, 2_300), (15_635, 16_450)));
        assert_eq!((own.most, own.least), (10_000_000, 50));
    }

    fn floor(own: f64) -> u64 {
        crate::ebml::floor(own).unwrap()
    }

    /// Bytes by lot are no harm to anything here.
    #[test]
    fn any_bytes_can_be_asked() {
        let mut seed = 1u32;
        for turn in 0..20_000usize {
            let mut own = [0u8; 90];
            for to in &mut own {
                seed ^= seed.wrapping_shl(13);
                seed ^= seed.wrapping_shr(17);
                seed ^= seed.wrapping_shl(5);
                // (Zeros often, as they are what tells units apart.)
                *to = if seed & 0x300 == 0 { 0 } else { seed.to_le_bytes()[2] };
            }
            let own = own.get(..turn.wrapping_rem(91)).unwrap();
            let _all = (av1(own), vp9(own), vp9_frame(own), mpeg(own, true), avc(own));
            let _all = (hevc_sequence(own), screen(own), screen_of_web(own), vp9_private(own));
            for family in [Family::Avc, Family::Hevc] {
                let _all = family.stored(own, &mut |_| Some(()));
            }
            let _all = units(own, Some(2), &mut |_| Some(()));
            let _all = units(own, None, &mut |_| Some(()));
            let _all = beside(own, &mut |_, _| ());
        }
    }

    /// Bits as they are written here, filled up with zeros.
    fn bits(text: &str) -> Vec<u8> {
        let all: Vec<char> = text.chars().filter(|own| *own != ' ').collect();
        let one =
            |own: &[char]| (0..8).fold(0, |sum, at| sum << 1 | u8::from(own.get(at) == Some(&'1')));
        all.chunks(8).map(one).collect()
    }

    /// Those one and three before, and two after; and then all of them one nearer to the end, of which the first is the picture itself, which is in no
    /// set. (No encoder at hand stores such in a sequence; those of the conformance streams do.)
    #[test]
    fn a_set_is_told_by_the_one_before() {
        let data = bits("011 010 11 0101 0101");
        let first = Set::read(&mut Bits { data: &data, at: 0 }).unwrap();
        assert_eq!((&first.far[..3], first.before, first.all), (&[-1, -3, 2][..], 2, 3));
        let data = bits("0 1 1 01 1 1 1");
        let mut own = Bits { data: &data, at: 0 };
        let next = first.next(&mut own).unwrap();
        assert_eq!((&next.far[..3], next.before, next.all), (&[-2, 1, 3][..], 1, 3));
        assert_eq!(own.at, 7);
        // And without those that are not used and not kept: the second, and the picture itself.
        let data = bits("0 1 1 00 1 00");
        let next = first.next(&mut Bits { data: &data, at: 0 }).unwrap();
        assert_eq!((&next.far[..1], next.before, next.all), (&[3][..], 0, 1));
    }

    /// Steps go on from the last, and a 0 ends the list (8 at the beginning, one more, and then 9 less).
    #[test]
    fn a_list_of_steps_ends_early() {
        let data = bits("010 000010011 1111");
        let mut own = Bits { data: &data, at: 0 };
        assert_eq!((avc_steps(&mut own, 16), own.at), (Some(()), 12));
    }
}

#[cfg(test)]
mod apv_tests {
    use super::{Chroma, apv};

    /// The beginning of a sample, as `FFmpeg` stores it: notes, and a frame of 4:2:2 and 10 bits.
    #[test]
    fn apv_is_told_by_its_first_frame() {
        let head = [33, 123, 0x40, 0, 7, 128, 0, 4, 56, 0x22, 0, 0, 0, 0x84, 0x88, 0x04, 0xC0, 0];
        let own = |units: &[&[u8]]| -> Vec<u8> {
            let all = units.iter().flat_map(|own| {
                u32::try_from(own.len())
                    .unwrap()
                    .to_be_bytes()
                    .into_iter()
                    .chain(own.iter().copied())
            });
            b"aPv1".iter().copied().chain(all).collect()
        };
        let notes: &[u8] = &[66, 0, 1, 0, 9, 9, 9];
        let frame = [&[1, 0, 1, 0][..], &head].concat();
        let data = own(&[notes, &frame]);
        let coding = apv(&data).unwrap();
        let level = coding.level.unwrap().to_string();
        assert_eq!((coding.profile, level.as_str(), coding.depth), (Some("422-10"), "4.1", 10));
        let colour = coding.colour.unwrap();
        assert_eq!((coding.chroma, colour.primaries, colour.transfer), (Chroma::Half, 9, 16));
        assert_eq!((colour.matrix, colour.is_full), (9, Some(true)));
        let long = [&[0, 0, 1, 0][..], &data].concat();
        assert_eq!(apv(&long), Some(coding));
        assert_eq!(apv(&data[..data.len() - 2]), None);
        assert_eq!(apv(&own(&[notes])), None);
    }
}
