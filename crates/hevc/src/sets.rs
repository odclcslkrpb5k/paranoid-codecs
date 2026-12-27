//! What is said of all pictures, and of some (§7.3.2).

use crate::bits::Bits;
use crate::{Error, Format, at};

/// How strong steps are for each place, by size, for light, two colours, and the same of blocks from other pictures (§7.3.4).
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Scaling {
    lists: [[[u8; 64]; 6]; 4],
    /// The first place, of the two larger sizes.
    first: [[u8; 6]; 2],
}

/// The lists where none are said: of blocks from the picture itself, and from others (Table 7-6).
const LISTS: [[u8; 64]; 2] = [
    [
        16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 16, 17, 16, 17, 18, 17, 18, 18, 17, 18, 21, 19,
        20, 21, 20, 19, 21, 24, 22, 22, 24, 24, 22, 22, 24, 25, 25, 27, 30, 27, 25, 25, 29, 31, 35,
        35, 31, 29, 36, 41, 44, 41, 36, 47, 54, 54, 47, 65, 70, 65, 88, 88, 115,
    ],
    [
        16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 18, 20, 20,
        20, 20, 20, 20, 20, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 28, 28, 28,
        28, 28, 28, 33, 33, 33, 33, 33, 41, 41, 41, 41, 54, 54, 54, 71, 71, 91,
    ],
];

/// A step that is as it is said, of 16ths.
pub(crate) const EVEN: u8 = 16;

impl Scaling {
    fn usual() -> Self {
        let [own, other] = LISTS;
        let each = [own, own, own, other, other, other];
        Self { lists: [[[EVEN; 64]; 6], each, each, each], first: [[EVEN; 6]; 2] }
    }

    /// Those that are told, or else the usual ones.
    fn said(bits: &mut Bits<'_>) -> Result<Self, Error> {
        if bits.flag()? { Self::read(bits) } else { Ok(Self::usual()) }
    }

    fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        let mut own = Self::usual();
        for size in 0..4usize {
            let apart = if size == 3 { 3 } else { 1 };
            for which in (0..6usize).step_by(apart) {
                let larger = size.checked_sub(2);
                if !bits.flag()? {
                    let back = bits.most(5, "a list like one there is none of")?;
                    let back = usize::try_from(back).unwrap_or(0).saturating_mul(apart);
                    let from =
                        which.checked_sub(back).ok_or(Error::Corrupt("a list like a later one"))?;
                    // (Like itself: it stays as it is where none is said.)
                    let list = own.list(size, from);
                    let first = larger.map_or(EVEN, |size| at(&at(&own.first, size), from));
                    own.set((size, which), list, first);
                    continue;
                }
                let mut next = 8i32;
                let mut first = EVEN;
                if larger.is_some() {
                    next = bits.signed((-7, 247), "a list's first step")?.wrapping_add(8);
                    first = u8::try_from(next).unwrap_or(EVEN);
                }
                let mut list = [0u8; 64];
                for slot in list.iter_mut().take(if size == 0 { 16 } else { 64 }) {
                    let change = bits.signed((-128, 127), "a list's step")?;
                    next = next.wrapping_add(change).wrapping_add(256) & 255;
                    *slot = u8::try_from(next).unwrap_or(0);
                }
                own.set((size, which), list, first);
            }
        }
        // Colours of the largest size are as those of the one before (7-50).
        for which in [1, 2, 4, 5usize] {
            let (list, first) = (own.list(2, which), at(&own.first[0], which));
            own.set((3, which), list, first);
        }
        Ok(own)
    }

    fn list(&self, size: usize, which: usize) -> [u8; 64] {
        self.lists.get(size).and_then(|own| own.get(which)).copied().unwrap_or([EVEN; 64])
    }

    fn set(&mut self, (size, which): (usize, usize), list: [u8; 64], first: u8) {
        if let Some(slot) = self.lists.get_mut(size).and_then(|own| own.get_mut(which)) {
            *slot = list;
        }
        let larger = size.checked_sub(2).and_then(|size| self.first.get_mut(size));
        if let Some(slot) = larger.and_then(|own| own.get_mut(which)) {
            *slot = first;
        }
    }

    /// The list of a size (0 is 4 by 4) for light or a colour (0 to 2; 3 to 5 in blocks made of other pictures), in the order in which it is
    /// stored: 16 numbers of the first size. And the first place of the two larger ones (`scaling_list_dc_coef_minus8` + 8).
    #[must_use]
    pub fn of(&self, size: usize, colour: usize) -> ([u8; 64], Option<u8>) {
        let first = size.checked_sub(2).map(|size| at(&at(&self.first, size), colour));
        (self.list(size, colour), first)
    }
}

/// Samples stored as they are (§7.3.8.7).
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Stored {
    pub depths: (u8, u8),
    /// The least and the largest square, as powers of two.
    pub sizes: (u32, u32),
    /// They are not filtered.
    pub kept: bool,
}

/// Tools for pictures with more depth or colours (§7.3.2.2.2).
#[derive(Clone, Copy, Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "tools that are used or not, as the header has them"
)]
#[non_exhaustive]
pub struct Range {
    pub rotate: bool,
    pub skip_codes: bool,
    pub differences: bool,
    /// Blocks made of other pictures may say that they are stored as differences.
    pub said_differences: bool,
    pub rough: bool,
    /// What is added where pictures are weighted is of all the bits a sample has.
    pub fine_weights: bool,
    pub sizes_kept: bool,
}

/// Pictures that are kept for others, by how much later they are, and whether this one may be made of them (§7.3.7).
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct Others {
    all: [(i32, bool); MOST_OTHERS],
    count: usize,
    /// How many pictures the set has that this one is told by, as what differs from it; 0 if it is told by itself.
    pub like: u8,
}

/// The most pictures one may be made of.
const MOST_OTHERS: usize = 16;
/// The most pictures long before that a sequence may list.
const MOST_LISTED: usize = 32;
/// The most pictures that may be kept until they are shown (§A.4.2).
const MOST_LATE: u32 = 16;
/// The most sets of these there may be.
const MOST_SETS: u32 = 64;

impl Others {
    /// Those before the picture, the nearest first, and then those after it.
    #[must_use]
    pub fn all(&self) -> &[(i32, bool)] {
        self.all.get(..self.count).unwrap_or_default()
    }

    fn push(&mut self, own: (i32, bool)) -> Result<(), Error> {
        let slot = self.all.get_mut(self.count).ok_or(Error::Corrupt("too many pictures"))?;
        *slot = own;
        self.count = self.count.saturating_add(1);
        Ok(())
    }

    /// Put where it belongs: those before the picture, the nearest first, and then those after it.
    fn insert(&mut self, own: (i32, bool)) -> Result<(), Error> {
        let place = |own: (i32, bool)| (own.0 > 0, own.0.unsigned_abs());
        let mut last = own;
        for slot in self.all.iter_mut().take(self.count) {
            if place(last) < place(*slot) {
                std::mem::swap(slot, &mut last);
            }
        }
        self.push(last)
    }

    /// `sets`: those before it; `last`: it is in a slice's header.
    pub(crate) fn read(bits: &mut Bits<'_>, sets: &[Self], last: bool) -> Result<Self, Error> {
        let mut own = Self::default();
        if !sets.is_empty() && bits.flag()? {
            let back = if last { bits.long()? } else { 0 };
            let back = usize::try_from(back).unwrap_or(usize::MAX);
            let from = sets.iter().rev().nth(back).ok_or(Error::Corrupt("a set like none"))?;
            own.like = u8::try_from(from.count).unwrap_or(0);
            let less = bits.flag()?;
            let by = bits.most(1 << 15, "a time too far off")?.wrapping_add(1).cast_signed();
            let by = if less { by.wrapping_neg() } else { by };
            for &(later, _) in from.all().iter().chain(&[(0, false)]) {
                let used = bits.flag()?;
                let taken = used || bits.flag()?;
                let later = later.wrapping_add(by);
                if taken && later != 0 {
                    own.insert((later, used))?;
                }
            }
            return Ok(own);
        }
        let counts = [bits.long()?, bits.long()?];
        for (count, before) in counts.into_iter().zip([true, false]) {
            let mut later = 0i32;
            for _ in 0..count.min(17) {
                let by = bits.most(1 << 15, "a time too far off")?.wrapping_add(1).cast_signed();
                later = later.wrapping_add(if before { by.wrapping_neg() } else { by });
                own.push((later, bits.flag()?))?;
            }
        }
        Ok(own)
    }
}

/// What is said of all pictures (`seq_parameter_set_rbsp`, §7.3.2.2).
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "tools that are used or not, as the header has them"
)]
#[non_exhaustive]
pub struct Sequence {
    /// Its number, and that of what is said of the whole film (`VPS`).
    pub id: u8,
    pub film: u8,
    pub profile: Profile,
    pub format: Format,
    /// How large pictures are as they are stored; and what is not shown of them: left, right, above, below.
    pub size: (u32, u32),
    pub hidden: [u32; 4],
    pub time_bits: u32,
    /// The most pictures that are held at once, the one that is decoded among them.
    pub kept: u8,
    /// The most pictures that come before one and are shown after it.
    pub late: u8,
    /// How long one waits at the most, as `sps_max_latency_increase_plus1` says it.
    pub waits: u32,
    /// How many layers of time there are, of which each can be left out with those over it.
    pub layers: u8,
    /// Squares, as powers of two: the least and the largest that are predicted, and that are transformed.
    pub blocks: (u32, u32),
    pub transforms: (u32, u32),
    /// How often a square may be split for its transforms: one made of other pictures, and any other.
    pub splits: (u32, u32),
    /// Blocks made of other pictures may be parted unevenly.
    pub uneven: bool,
    pub scaling: Option<Scaling>,
    pub offsets: bool,
    pub stored: Option<Stored>,
    pub others: Vec<Others>,
    /// How many pictures long before are listed, if there may be any.
    pub long_before: Option<u32>,
    /// These: the lower bits of when they are, and whether pictures may be made of them.
    pub listed: [(u32, bool); MOST_LISTED],
    pub old_vectors: bool,
    pub smooth: bool,
    pub range: Range,
    pub hard_edges: bool,
    pub screen: Screen,
}

/// What is said of how pictures are to be shown, besides what their samples are.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct Screen {
    /// How wide a pixel is, and how high.
    pub pixel: Option<(u32, u32)>,
    /// Pictures a second, as a fraction.
    pub rate: Option<(u32, u32)>,
    /// Each picture is one of the two fields of a frame.
    pub is_fields: bool,
}

/// Which tools a film may have, and how much of what (§7.3.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Profile {
    /// `general_profile_idc`, with what is above it.
    pub number: u8,
    /// Which profiles' decoders can read it: the highest bit is that of number 0.
    pub like: u32,
    /// The level is of the high tier.
    pub is_high: bool,
    /// 30 times the level.
    pub level: u8,
}

/// Bits of a profile and what it is limited to (§7.3.3), without the level.
const PROFILE_BITS: u32 = 88;
/// Of these the ones that say more of what it is limited to, after its number and what it is like.
const LIMIT_BITS: u32 = 48;

fn profile(bits: &mut Bits<'_>, parts: u32) -> Result<Profile, Error> {
    bits.skip(2)?;
    let (is_high, number, like) = (bits.flag()?, bits.byte(5)?, bits.number(32)?);
    bits.skip(LIMIT_BITS)?;
    let own = Profile { number, like, is_high, level: bits.byte(8)? };
    let mut there = [(false, false); 8];
    for (slot, i) in there.iter_mut().zip(0..8u32) {
        if parts > 0 {
            let own = (bits.flag()?, bits.flag()?);
            *slot = if i < parts { own } else { (false, false) };
        }
    }
    for (own, level) in there {
        bits.skip(if own { PROFILE_BITS } else { 0 })?;
        bits.skip(if level { 8 } else { 0 })?;
    }
    Ok(own)
}

/// The tools of later editions (§7.3.2.2.1): those of the range extensions, and whether edges stay hard.
fn more(bits: &mut Bits<'_>) -> Result<(Range, bool), Error> {
    let [with_range, layers, solid, screen] =
        [bits.flag()?, bits.flag()?, bits.flag()?, bits.flag()?];
    bits.skip(4)?;
    let range = if with_range { Range::read(bits)? } else { Range::default() };
    if layers {
        bits.skip(1)?;
    }
    if solid {
        return Err(Error::Unsupported("pictures with depth"));
    }
    if !screen {
        return Ok((range, false));
    }
    if bits.flag()? || bits.flag()? {
        return Err(Error::Unsupported("tools for pictures of screens"));
    }
    bits.skip(2)?;
    Ok((range, bits.flag()?))
}

/// What samples are, before anything is said of colours.
fn plain_format(depths: (u8, u8), layout: u32, halved: (bool, bool)) -> Format {
    Format {
        depth: depths.0,
        colour_depth: depths.1,
        grey: layout == 0,
        halved,
        primaries: 2,
        transfer: 2,
        matrix: 2,
        full: false,
        place: 0,
    }
}

/// How many pictures are held, how many of these come before one that is shown before them, and how long they wait at the most.
fn holding(bits: &mut Bits<'_>) -> Result<(u8, u8, u32), Error> {
    let mut one = || Ok(u8::try_from(bits.long()?.min(MOST_LATE)).unwrap_or(0));
    let (kept, late) = (one()?.wrapping_add(1), one()?);
    Ok((kept, late, bits.long()?))
}

/// The least and the largest side of blocks, and of transforms, as powers of two.
fn sides(bits: &mut Bits<'_>) -> Result<[(u32, u32); 2], Error> {
    let wrong = "sizes of blocks";
    let least = bits.most(3, wrong)?.wrapping_add(3);
    let blocks = (least, least.wrapping_add(bits.most(3, wrong)?));
    let least = bits.most(3, wrong)?.wrapping_add(2);
    let transforms = (least, least.wrapping_add(bits.most(3, wrong)?));
    if !(4..=6).contains(&blocks.1) || transforms.0 >= blocks.0 || transforms.1 > blocks.1.min(5) {
        return Err(Error::Corrupt(wrong));
    }
    Ok([blocks, transforms])
}

/// Sets of pictures that others are made of, which are read to get past them.
fn sets(bits: &mut Bits<'_>) -> Result<Vec<Others>, Error> {
    let count = usize::try_from(bits.most(MOST_SETS, "too many sets of pictures")?).unwrap_or(0);
    let mut others: Vec<Others> = Vec::new();
    others.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    for _ in 0..count {
        others.push(Others::read(bits, &others, false)?);
    }
    Ok(others)
}

impl Sequence {
    /// It and its number.
    pub(crate) fn read(bits: &mut Bits<'_>) -> Result<(usize, Self), Error> {
        let film = bits.byte(4)?;
        let parts = bits.number(3)?;
        bits.skip(1)?;
        let profile = profile(bits, parts)?;
        let number = bits.most(15, "a sequence's number")?;
        let layout = bits.most(3, "colours of no known layout")?;
        if layout == 3 && bits.flag()? {
            return Err(Error::Unsupported("colours coded apart"));
        }
        let size = (bits.long()?, bits.long()?);
        let halved = (layout == 1 || layout == 2, layout == 1);
        let mut hidden = [0u32; 4];
        if bits.flag()? {
            for (slot, halved) in hidden.iter_mut().zip([halved.0, halved.0, halved.1, halved.1]) {
                *slot = bits.long()?.saturating_mul(if halved { 2 } else { 1 });
            }
        }
        let mut depth = || Ok(u8::try_from(bits.most(8, "a depth over 16")?).unwrap_or(0));
        let depths = (depth()?.wrapping_add(8), depth()?.wrapping_add(8));
        if depths.0.max(depths.1) > 12 {
            return Err(Error::Unsupported("more than 12 bits a sample"));
        }
        let time_bits = bits.most(12, "how long times are")?.wrapping_add(4);
        let from = if bits.flag()? { 0 } else { parts };
        let mut last = (0, 0, 0);
        for _ in from..=parts {
            last = holding(bits)?;
        }
        let (kept, late, waits) = last;
        let [blocks, transforms] = sides(bits)?;
        let whole = |v: u32| v > 0 && v & 1u32.wrapping_shl(blocks.0).wrapping_sub(1) == 0;
        let [left, right, above, below] = hidden;
        if !whole(size.0)
            || !whole(size.1)
            || left.saturating_add(right) >= size.0
            || above.saturating_add(below) >= size.1
        {
            return Err(Error::Corrupt("a picture's size"));
        }
        let wrong = "how often blocks are split";
        let splits = (bits.most(4, wrong)?, bits.most(4, wrong)?);
        let scaling = if bits.flag()? { Some(Scaling::said(bits)?) } else { None };
        let uneven = bits.flag()?;
        let offsets = bits.flag()?;
        let stored = if bits.flag()? { Some(Stored::read(bits, depths, blocks)?) } else { None };
        let others = sets(bits)?;
        let (mut long_before, mut listed) = (None, [(0, false); MOST_LISTED]);
        if bits.flag()? {
            let count = bits.most(32, "too many pictures")?;
            for (slot, _) in listed.iter_mut().zip(0..count) {
                *slot = (bits.number(time_bits)?, bits.flag()?);
            }
            long_before = Some(count);
        }
        let (old_vectors, smooth) = (bits.flag()?, bits.flag()?);
        let mut format = plain_format(depths, layout, halved);
        let mut screen = Screen::default();
        if bits.flag()? {
            shown(bits, (&mut format, &mut screen), parts)?;
        }
        let (range, hard_edges) =
            if bits.flag()? { more(bits)? } else { (Range::default(), false) };
        let own = Self {
            id: u8::try_from(number).unwrap_or(0),
            film,
            profile,
            format,
            size,
            hidden,
            time_bits,
            kept,
            late,
            waits,
            layers: u8::try_from(parts).unwrap_or(0).wrapping_add(1),
            blocks,
            transforms,
            splits,
            uneven,
            scaling,
            offsets,
            stored,
            others,
            long_before,
            listed,
            old_vectors,
            smooth,
            range,
            hard_edges,
            screen,
        };
        Ok((usize::try_from(number).unwrap_or(0), own))
    }

    /// How large a picture is where it is shown.
    pub(crate) fn shown(&self) -> (u32, u32) {
        let [left, right, above, below] = self.hidden;
        let side = |v: u32, a: u32, b: u32| v.saturating_sub(a).saturating_sub(b);
        (side(self.size.0, left, right), side(self.size.1, above, below))
    }
}

impl Stored {
    fn read(bits: &mut Bits<'_>, most: (u8, u8), blocks: (u32, u32)) -> Result<Self, Error> {
        let depths = (bits.byte(4)?.wrapping_add(1), bits.byte(4)?.wrapping_add(1));
        let least = bits.most(3, "sizes of stored blocks")?.wrapping_add(3);
        let largest = least.wrapping_add(bits.most(3, "sizes of stored blocks")?);
        if depths.0 > most.0 || depths.1 > most.1 || largest > blocks.1.min(5) {
            return Err(Error::Corrupt("how blocks are stored"));
        }
        Ok(Self { depths, sizes: (least, largest), kept: bits.flag()? })
    }
}

impl Range {
    fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        let [rotate, skip_codes, differences] = [bits.flag()?, bits.flag()?, bits.flag()?];
        let said_differences = bits.flag()?;
        let long = bits.flag()?;
        let (rough, fine_weights) = (bits.flag()?, bits.flag()?);
        let sizes_kept = bits.flag()?;
        if long || bits.flag()? {
            return Err(Error::Unsupported("tools for 16 bits a sample"));
        }
        Ok(Self {
            rotate,
            skip_codes,
            differences,
            said_differences,
            rough,
            fine_weights,
            sizes_kept,
        })
    }
}

/// Widths and heights of a pixel, by their numbers from 1 on (Table E-1).
const SHAPES: [(u32, u32); 16] = [
    (1, 1),
    (12, 11),
    (10, 11),
    (16, 11),
    (40, 33),
    (24, 11),
    (20, 11),
    (32, 11),
    (80, 33),
    (18, 11),
    (15, 11),
    (64, 33),
    (160, 99),
    (4, 3),
    (3, 2),
    (2, 1),
];

/// How samples are to be shown (`vui_parameters`, §E.2.1).
fn shown(
    bits: &mut Bits<'_>,
    (format, screen): (&mut Format, &mut Screen),
    parts: u32,
) -> Result<(), Error> {
    /// Sides of samples follow, and are not one of a list (`EXTENDED_SAR`).
    const OWN_SIDES: u32 = 255;
    if bits.flag()? {
        let own = bits.number(8)?;
        let sides = if own == OWN_SIDES {
            Some((bits.number(16)?, bits.number(16)?))
        } else {
            usize::try_from(own).ok().and_then(|own| SHAPES.get(own.checked_sub(1)?).copied())
        };
        screen.pixel = sides.filter(|own| own.0 > 0 && own.1 > 0);
    }
    if bits.flag()? {
        bits.skip(1)?;
    }
    if bits.flag()? {
        bits.skip(3)?;
        format.full = bits.flag()?;
        if bits.flag()? {
            (format.primaries, format.transfer, format.matrix) =
                (bits.byte(8)?, bits.byte(8)?, bits.byte(8)?);
        }
    }
    if bits.flag()? {
        format.place = u8::try_from(bits.most(5, "where colours are")?).unwrap_or(0);
        bits.long()?;
    }
    bits.skip(1)?;
    screen.is_fields = bits.flag()?;
    bits.skip(1)?;
    if bits.flag()? {
        for _ in 0..4 {
            bits.long()?;
        }
    }
    if bits.flag()? {
        // (How long a unit of time is, as a part of a second; a picture is as long as one.)
        let (unit, second) = (bits.number(32)?, bits.number(32)?);
        screen.rate = (unit > 0 && second > 0).then_some((second, unit));
        if bits.flag()? {
            bits.long()?;
        }
        if bits.flag()? {
            timing(bits, parts)?;
        }
    }
    if bits.flag()? {
        bits.skip(3)?;
        for _ in 0..5 {
            bits.long()?;
        }
    }
    Ok(())
}

/// How fast data comes (`hrd_parameters`, §E.2.2), which is passed over.
fn timing(bits: &mut Bits<'_>, parts: u32) -> Result<(), Error> {
    let both = [bits.flag()?, bits.flag()?];
    let mut finer = false;
    if both[0] || both[1] {
        finer = bits.flag()?;
        bits.skip(if finer { 19 } else { 0 })?;
        bits.skip(if finer { 12 } else { 8 })?;
        bits.skip(15)?;
    }
    for _ in 0..=parts {
        let even = bits.flag()? || bits.flag()?;
        let mut late = false;
        if even {
            bits.long()?;
        } else {
            late = bits.flag()?;
        }
        let count = if late { 0 } else { bits.most(31, "how fast data comes")? };
        for _ in both.iter().filter(|own| **own) {
            for _ in 0..=count {
                for _ in 0..if finer { 4 } else { 2 } {
                    bits.long()?;
                }
                bits.skip(1)?;
            }
        }
    }
    Ok(())
}

/// The most tiles there may be across or down: twice what any level allows (§A.4.2: 20 and 22).
const MOST_TILES: usize = 44;

/// How a picture is parted (§7.3.2.3.1): how many across and down, and where they are not even how large all are but the last.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Tiles {
    pub counts: (usize, usize),
    pub sizes: Option<([u32; MOST_TILES], [u32; MOST_TILES])>,
    /// Filters go on over their edges.
    pub across: bool,
}

/// How filters of edges differ from what they are by the steps, halved: of what is flat, and of how far a sample changes.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct Strengths {
    pub off: bool,
    pub flat: i8,
    pub change: i8,
}

impl Strengths {
    pub(crate) fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        if bits.flag()? {
            return Ok(Self { off: true, flat: 0, change: 0 });
        }
        let mut one =
            || Ok(i8::try_from(bits.signed((-6, 6), "how strong filters are")?).unwrap_or(0));
        Ok(Self { off: false, flat: one()?, change: one()? })
    }
}

/// Steps of colours that a square may choose from (§7.3.2.3.2).
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct ColourSteps {
    /// How often a square is split before the parts choose for themselves.
    pub depth: u32,
    pub count: usize,
    pub list: [(i8, i8); 6],
}

/// What is said of some pictures (`pic_parameter_set_rbsp`, §7.3.2.3).
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "tools that are used or not, as the header has them"
)]
#[non_exhaustive]
pub struct Settings {
    pub id: u8,
    /// The number of the sequence that they are for.
    pub sequence: usize,
    /// There may be parts of slices that depend on the one before.
    pub dependent: bool,
    /// Slices say whether their picture is to be shown.
    pub said_output: bool,
    /// So many bits of a slice's header are kept for later editions.
    pub more_bits: u32,
    /// The sign of one coefficient may be told by the sum of all.
    pub signs_hidden: bool,
    /// The steps that slices begin with (`init_qp_minus26` + 26).
    pub step: i32,
    /// Blocks may have no transform.
    pub skips: bool,
    /// How often a square is split before the parts have steps of their own, if any have.
    pub step_depth: Option<u32>,
    /// What is added to them for each colour; and slices say more of that.
    pub colour_steps: (i8, i8),
    pub slice_colour_steps: bool,
    /// Blocks may be stored without loss.
    pub exact: bool,
    pub tiles: Option<Tiles>,
    /// Each row of squares can be read when the one above is two squares ahead (`entropy_coding_sync_enabled_flag`).
    pub rows_apart: bool,
    /// Filters go on over the edges of slices.
    pub across_slices: bool,
    /// Something is said of the filters of edges; and slices may say it otherwise.
    pub said_strengths: bool,
    pub own_strengths: bool,
    pub strengths: Strengths,
    pub scaling: Option<Scaling>,
    /// Headers of slices have a part for later editions.
    pub header_more: bool,
    /// The largest square without a transform, as a power of two.
    pub largest_skip: u32,
    /// Colours may be told as what differs from light.
    pub from_light: bool,
    pub some_colour_steps: Option<ColourSteps>,
    /// Offsets of light and of colours are multiplied by these powers of two.
    pub offset_shifts: (u32, u32),
    pub others: MadeOf,
}

/// What is said of pictures that are made of others.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct MadeOf {
    /// How many there are in each list, where a slice does not say.
    pub counts: [u8; 2],
    /// Slices may say in which order they are.
    pub said_orders: bool,
    /// Slices may say that their codes begin as those of the other kind.
    pub said_codes: bool,
    /// They are weighted in slices of one list, and in those of two.
    pub weighted: [bool; 2],
    /// Blocks in squares of this size do not know of each other's vectors, as a power of two.
    pub apart: u32,
    /// Blocks that are predicted from their own picture are so only from others like them.
    pub own_alone: bool,
}

impl Settings {
    /// It and its number.
    pub(crate) fn read(bits: &mut Bits<'_>) -> Result<(usize, Self), Error> {
        let number = usize::try_from(bits.most(63, "settings' number")?).unwrap_or(0);
        let sequence = usize::try_from(bits.most(15, "a sequence's number")?).unwrap_or(0);
        let (dependent, said_output) = (bits.flag()?, bits.flag()?);
        let more_bits = bits.number(3)?;
        let signs_hidden = bits.flag()?;
        let mut others = MadeOf { said_codes: bits.flag()?, ..MadeOf::default() };
        for slot in &mut others.counts {
            let own = bits.most(14, "how many pictures there are")?.wrapping_add(1);
            *slot = u8::try_from(own).unwrap_or(1);
        }
        let step = bits.signed((-50, 25), "how coarse steps are")?.wrapping_add(26);
        others.own_alone = bits.flag()?;
        let skips = bits.flag()?;
        let step_depth =
            if bits.flag()? { Some(bits.most(3, "how deep steps differ")?) } else { None };
        let colour_steps = colour_steps(bits)?;
        let slice_colour_steps = bits.flag()?;
        others.weighted = [bits.flag()?, bits.flag()?];
        let exact = bits.flag()?;
        let (tiled, rows_apart) = (bits.flag()?, bits.flag()?);
        let parts = if tiled { Some(Tiles::read(bits)?) } else { None };
        let across_slices = bits.flag()?;
        let (mut own_strengths, mut strengths) = (false, Strengths::default());
        let said_strengths = bits.flag()?;
        if said_strengths {
            own_strengths = bits.flag()?;
            strengths = Strengths::read(bits)?;
        }
        let scaling = if bits.flag()? { Some(Scaling::read(bits)?) } else { None };
        others.said_orders = bits.flag()?;
        others.apart = bits.most(4, "sizes of blocks")?.wrapping_add(2);
        let header_more = bits.flag()?;
        let mut own = Self {
            id: u8::try_from(number).unwrap_or(0),
            sequence,
            dependent,
            said_output,
            more_bits,
            signs_hidden,
            step,
            skips,
            step_depth,
            colour_steps,
            slice_colour_steps,
            exact,
            tiles: parts,
            rows_apart,
            across_slices,
            said_strengths,
            own_strengths,
            strengths,
            scaling,
            header_more,
            largest_skip: 2,
            from_light: false,
            some_colour_steps: None,
            offset_shifts: (0, 0),
            others,
        };
        if bits.flag()? {
            own.more(bits)?;
        }
        Ok((number, own))
    }

    /// §7.3.2.3.2, §7.3.2.3.3.
    fn more(&mut self, bits: &mut Bits<'_>) -> Result<(), Error> {
        let [with_range, layers, solid, screen] =
            [bits.flag()?, bits.flag()?, bits.flag()?, bits.flag()?];
        bits.skip(4)?;
        if with_range {
            if self.skips {
                self.largest_skip = bits.most(3, "blocks without a transform")?.wrapping_add(2);
            }
            self.from_light = bits.flag()?;
            if bits.flag()? {
                let depth = bits.most(3, "how deep steps differ")?;
                let count = usize::try_from(bits.most(5, "steps of colours")?).unwrap_or(0);
                let mut list = [(0, 0); 6];
                for slot in list.iter_mut().take(count.saturating_add(1)) {
                    *slot = colour_steps(bits)?;
                }
                self.some_colour_steps =
                    Some(ColourSteps { depth, count: count.saturating_add(1), list });
            }
            self.offset_shifts =
                (bits.most(2, "how large offsets are")?, bits.most(2, "how large offsets are")?);
        }
        if screen && (layers || solid || bits.flag()? || bits.flag()?) {
            return Err(Error::Unsupported("tools for pictures of screens"));
        }
        Ok(())
    }
}

/// Of both colours, how much coarser their steps are than those of light.
pub(crate) fn colour_steps(bits: &mut Bits<'_>) -> Result<(i8, i8), Error> {
    let mut one = || Ok(i8::try_from(bits.signed((-12, 12), "steps of colours")?).unwrap_or(0));
    Ok((one()?, one()?))
}

impl Tiles {
    fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        let mut count = || {
            let own = usize::try_from(bits.long()?).unwrap_or(usize::MAX).saturating_add(1);
            if own > MOST_TILES { Err(Error::Unsupported("so many tiles")) } else { Ok(own) }
        };
        let counts = (count()?, count()?);
        let mut sizes = None;
        if !bits.flag()? {
            let mut all = ([0u32; MOST_TILES], [0u32; MOST_TILES]);
            for (list, count) in [(&mut all.0, counts.0), (&mut all.1, counts.1)] {
                for slot in list.iter_mut().take(count.saturating_sub(1)) {
                    *slot = bits.most(1 << 16, "how large tiles are")?.wrapping_add(1);
                }
            }
            sizes = Some(all);
        }
        Ok(Self { counts, sizes, across: bits.flag()? })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{
        MOST_OTHERS, MOST_TILES, Others, Range, Sequence, Settings, Stored, Tiles, more, profile,
        sides, timing,
    };
    use crate::Error;
    use crate::bits::Bits;
    use crate::bits::tests::{is_at_end, written};

    /// What is read of [`written`] bits, if it is all of them.
    #[expect(clippy::panic_in_result_fn, reason = "a test: what is left unread is a failure")]
    fn read<T>(text: &str, one: impl Fn(&mut Bits<'_>) -> Result<T, Error>) -> Result<T, Error> {
        let data = written(text);
        let mut bits = Bits::new(&data);
        let own = one(&mut bits)?;
        assert!(is_at_end(&mut bits), "{text}");
        Ok(own)
    }

    /// A sequence's header, of pictures of 8 bits: how large they are, what is not shown of them, and what comes after the sets
    /// (how many there are first).
    pub(crate) fn sequence(size: (u32, u32), hidden: [u32; 4], more: &str) -> Vec<u8> {
        let [left, right, above, below] = hidden;
        written(&format!(
            "4:0 3:0 1 {} u0 u0 u{} u{} 1 u{left} u{right} u{above} u{below} u0 u0 u4 1 u0 u0 u0 \
             u0 u1 u0 u2 u0 u0 0 0 0 0 {more} 0 0 0 0",
            "0".repeat(96),
            size.0,
            size.1,
        ))
    }

    #[test]
    fn others_are_put_the_nearest_before_first_and_then_those_after() {
        let some = [3, -1, 7, -4, 1, -2, 7, -9, 2, -1, 12, 5, -30, 4, -3, 6];
        let mut own = Others::default();
        for (count, &later) in some.iter().enumerate() {
            own.insert((later, later % 2 == 0)).unwrap();
            let mut sorted = some[..=count].to_vec();
            sorted.sort_by_key(|&own: &i32| (own > 0, own.abs()));
            let sorted: Vec<_> = sorted.into_iter().map(|own| (own, own % 2 == 0)).collect();
            assert_eq!(own.all(), sorted);
        }
        assert_eq!(own.count, MOST_OTHERS);
        assert!(own.insert((1, true)).is_err());
    }

    #[test]
    fn a_picture_is_whole_blocks_of_which_some_are_shown() {
        let read = |size, hidden| {
            let data = sequence(size, hidden, "u0 0");
            let mut bits = Bits::new(&data);
            let own = Sequence::read(&mut bits).map(|own| own.1.shown());
            assert!(own.is_err() || is_at_end(&mut bits));
            own
        };
        assert_eq!(read((64, 48), [0; 4]), Ok((64, 48)));
        assert_eq!(read((64, 48), [1, 62, 40, 7]), Ok((1, 1)));
        for (size, hidden) in [
            ((0, 48), [0; 4]),
            ((64, 0), [0; 4]),
            ((65, 48), [0; 4]),
            ((64, 44), [0; 4]),
            ((64, 48), [1, 63, 0, 0]),
            ((64, 48), [0, 0, 40, 8]),
        ] {
            assert_eq!(read(size, hidden), Err(Error::Corrupt("a picture's size")), "{size:?}");
        }
    }

    #[test]
    fn sets_of_others_are_as_they_are_said() {
        let list = |own: Others| own.all().iter().map(|own| own.0).collect::<Vec<_>>();
        // Two before (1, and 3 more), and one after (5).
        let first = read("u2 u1 u0 1 u2 0 u4 1", |bits| Others::read(bits, &[], false)).unwrap();
        assert_eq!(list(first), [-1, -4, 5]);
        // Like it, but all two earlier: the second of these is left out, and the last is the one it is like.
        let like = "1 1 u1 1 00 01 1";
        let second = read(like, |bits| Others::read(bits, &[first], false)).unwrap();
        assert_eq!(list(second), [-2, -3, 3]);
        // Five earlier: one is the picture itself, and is none of the others.
        let own = read("1 1 u4 1 1 1 1", |bits| Others::read(bits, &[first], false)).unwrap();
        assert_eq!(list(own), [-5, -6, -9]);
        // One later, and in a slice, where it is said which it is like.
        for (back, wanted) in [(0, [-1, -2, 1, 4]), (1, [-3, 1, 6, 0])] {
            let text = format!("1 u{back} 0 u0 1 1 1 1");
            let own = read(&text, |bits| Others::read(bits, &[first, second], true)).unwrap();
            let count = if back == 0 { 4 } else { 3 };
            assert_eq!(list(own), wanted[..count]);
        }
        let like_none =
            read("1 u2 0 u0 1 1 1 1", |bits| Others::read(bits, &[first, second], true));
        assert!(like_none.is_err());
        // One of its own, though there is one it could be like.
        let own = read("0 u0 u1 u0 1", |bits| Others::read(bits, &[first], false)).unwrap();
        assert_eq!(list(own), [1]);
        let far = |by: u32| read(&format!("u1 u0 u{by} 1"), |bits| Others::read(bits, &[], false));
        assert!(far(1 << 15).is_ok() && far((1 << 15) + 1).is_err());
    }

    #[test]
    fn what_is_said_of_parts_is_passed_over() {
        let some = "01".repeat(44);
        // (Of parts that are not there nothing follows, whatever is said of them.)
        let parts = format!("{some} 8:9 11 01 11 11 11 11 11 11 {some} 8:7 8:3");
        read(&parts, |bits| profile(bits, 2)).unwrap();
        read(&format!("{some} 8:9 10 11 00 00 00 00 00 00 {some} {some} 8:7"), |bits| {
            profile(bits, 2)
        })
        .unwrap();
        read(&format!("{some} 8:9"), |bits| profile(bits, 0)).unwrap();
    }

    #[test]
    fn how_fast_data_comes_is_passed_over() {
        let four = "u3 u0 u9 u1 1";
        for (text, parts) in [
            // Both kinds, and finer: always as fast, two each; and late, with one each.
            (format!("1 1 1 31:5 15:9 1 u4 u1 {four} {four} {four} {four} 0 0 1 {four} {four}"), 1),
            // One kind.
            ("1 0 0 8:5 15:9 0 1 u4 u0 u3 u7 0".to_string(), 0),
            ("0 1 0 8:5 15:9 0 0 0 u1 u3 u7 0 u3 u7 1".to_string(), 0),
            ("0 0 1 u4 u1".to_string(), 0),
        ] {
            read(&text, |bits| timing(bits, parts)).unwrap();
        }
    }

    #[test]
    fn tools_that_are_not_known_are_refused() {
        let hard = read("0001 4:0 0 0 2:0 1", more).unwrap();
        assert!(hard.1);
        assert!(!read("0100 4:0 0", more).unwrap().1);
        for text in ["0001 4:0 1 0 2:0 1", "0001 4:0 0 1 2:0 1", "0010 4:0"] {
            assert!(matches!(read(text, more), Err(Error::Unsupported(_))), "{text}");
        }
        assert!(read("111 0 0 1 0 1 0", Range::read).unwrap().sizes_kept);
        for text in ["000 0 1 0 0 0 0", "000 0 0 0 0 0 1"] {
            assert!(matches!(read(text, Range::read), Err(Error::Unsupported(_))), "{text}");
        }
        // The same of settings, after all that may be said of them.
        let settings = |more: &str| {
            let text = format!("{SETTINGS} 1 {more}");
            read(&text, Settings::read).map(|own| own.1.offset_shifts)
        };
        assert_eq!(settings("1001 4:0 0 0 u1 u2 0 0"), Ok((1, 2)));
        assert_eq!(settings("0110 4:0"), Ok((0, 0)));
        for text in ["0001 4:0 1 0", "0001 4:0 0 1", "0101 4:0 0 0", "0011 4:0 0 0"] {
            assert!(matches!(settings(text), Err(Error::Unsupported(_))), "{text}");
        }
    }

    /// Settings of nothing much, but that some slices are not to be shown, and that two bits more are in their headers; all but
    /// whether more follows.
    pub(crate) const SETTINGS: &str =
        "u0 u0 0 1 3:2 0 0 u0 u0 s0 0 0 0 s0 s0 0 00 0 0 0 0 0 0 0 u0 0";

    #[test]
    fn sizes_are_within_each_other() {
        assert_eq!(read("u0 u1 u0 u2", sides), Ok([(3, 4), (2, 4)]));
        assert_eq!(read("u1 u2 u1 u2", sides), Ok([(4, 6), (3, 5)]));
        for text in ["u0 u0 u0 u0", "u1 u3 u0 u1", "u0 u1 u1 u0", "u1 u0 u0 u3", "u1 u2 u1 u3"] {
            assert!(read(text, sides).is_err(), "{text}");
        }
        let stored = |text| {
            read(text, |bits| Stored::read(bits, (8, 8), (3, 4))).map(|own| (own.depths, own.sizes))
        };
        assert_eq!(stored("4:7 4:6 u0 u1 1"), Ok(((8, 7), (3, 4))));
        for text in ["4:8 4:7 u0 u1 1", "4:7 4:8 u0 u1 1", "4:7 4:7 u0 u2 1"] {
            assert!(stored(text).is_err(), "{text}");
        }
        let tiles = |across: usize, down: usize| {
            let own = read(&format!("u{} u{} 1 0", across - 1, down - 1), Tiles::read)?;
            Ok::<_, Error>(own.counts)
        };
        assert_eq!(tiles(MOST_TILES, 1), Ok((MOST_TILES, 1)));
        assert_eq!(tiles(1, MOST_TILES), Ok((1, MOST_TILES)));
        assert!(tiles(MOST_TILES + 1, 1).is_err() && tiles(1, MOST_TILES + 1).is_err());
    }
}
