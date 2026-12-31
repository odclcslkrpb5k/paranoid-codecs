//! What a stream says of itself: its kind, rate and speakers (ISO/IEC 14496-3, 1.6.2 and 4.4.1).

use crate::banks::LOW_BANDS;
use crate::bits::Bits;
use crate::numbers::RATES;
use crate::setup::Setup;

/// Where a channel's speaker is. They are in the order in which players and files have them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Left,
    Right,
    Center,
    /// Low sounds only: the ".1" of 5.1.
    Low,
    BackLeft,
    BackRight,
    /// Between the left one and the centre.
    LeftOfCenter,
    RightOfCenter,
    BackCenter,
    SideLeft,
    SideRight,
    TopFrontLeft,
    TopFrontRight,
    /// A second one for low sounds.
    SecondLow,
    /// More than these: the channels are counted from 0, in the order in which the stream has them.
    Further(u8),
}

/// How the waves of a stream are foretold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Each from the same wave of the frames before.
    Main,
    /// Not at all.
    Plain,
    /// From the sound that was, some time before.
    Later,
}

/// What an element of a frame has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sort {
    One,
    Pair,
    Low,
}

/// An element that a stream's frames have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Element {
    pub(crate) sort: Sort,
    /// The number that it has in frames, if the stream tells.
    pub(crate) tag: Option<u8>,
    /// Which of the sound's channels it has.
    pub(crate) slots: [usize; 2],
}

/// Elements at the most: 15 each before, beside and behind who listens, and 3 for low sounds (4.4.1.1).
pub(crate) const ELEMENTS: usize = 48;
/// Their channels.
pub(crate) const CHANNELS: usize = 93;

/// The channels of a stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    elements: [Option<Element>; ELEMENTS],
    places: [Place; CHANNELS],
    pub(crate) count: usize,
}

impl Layout {
    /// That of elements in their order, each with its places.
    pub(crate) fn new(all: impl Iterator<Item = (Sort, Option<u8>, [Place; 2])>) -> Self {
        let mut own =
            Self { elements: [None; ELEMENTS], places: [Place::Left; CHANNELS], count: 0 };
        let mut names = [[Place::Left; 2]; ELEMENTS];
        for (((sort, tag, places), to), names) in all.zip(&mut own.elements).zip(&mut names) {
            *to = Some(Element { sort, tag, slots: [0; 2] });
            *names = places;
            for place in places.iter().take(if sort == Sort::Pair { 2 } else { 1 }) {
                if let Some(to) = own.places.get_mut(own.count) {
                    *to = *place;
                    own.count = own.count.saturating_add(1);
                }
            }
        }
        if let Some(all) = own.places.get_mut(..own.count) {
            all.sort_unstable();
        }
        let places = own.places;
        let slot =
            |place: Place| places.iter().take_while(|own| **own != place).map(|_| 1usize).sum();
        for (element, names) in own.elements.iter_mut().flatten().zip(names) {
            element.slots = names.map(slot);
        }
        own
    }

    /// That which a number stands for (Table 1.19).
    fn known(number: u8) -> Option<Self> {
        use Place::{
            BackCenter, BackLeft, BackRight, Center, Left, Low, Right, SideLeft, SideRight,
            TopFrontLeft, TopFrontRight,
        };
        let middle = (Sort::One, None, [Center; 2]);
        let front = (Sort::Pair, None, [Left, Right]);
        let side = (Sort::Pair, None, [SideLeft, SideRight]);
        let back = (Sort::Pair, None, [BackLeft, BackRight]);
        let behind = (Sort::One, None, [BackCenter; 2]);
        let low = (Sort::Low, None, [Low; 2]);
        let top = (Sort::Pair, None, [TopFrontLeft, TopFrontRight]);
        let all: &[_] = match number {
            1 => &[middle],
            2 => &[front],
            3 => &[middle, front],
            4 => &[middle, front, behind],
            5 => &[middle, front, back],
            6 => &[middle, front, back, low],
            // (By the standard, 7 has its first pair between the centre and the second. But most who made files with it meant 12.)
            7 | 12 => &[middle, front, side, back, low],
            11 => &[middle, front, side, behind, low],
            14 => &[middle, front, back, low, top],
            _ => return None,
        };
        Some(Self::new(all.iter().copied()))
    }

    /// Reads the one that a stream tells of itself (4.4.1.1), and the rate. Bytes begin where `start` does.
    pub(crate) fn read(bits: &mut Bits<'_>, start: usize) -> Option<Self> {
        bits.skip(4 + 2 + 4);
        let counts: [usize; 3] = std::array::from_fn(|_| bits.count(4));
        let low = bits.count(2);
        let data = bits.count(3);
        let coupled = bits.count(4);
        for size in [4, 4, 3] {
            if bits.flag() {
                bits.skip(size);
            }
        }
        let mut all = [None; ELEMENTS];
        let mut to = all.iter_mut();
        let mut further = 0u8;
        for (side, count) in counts.into_iter().enumerate() {
            let own: [(bool, u8); 15] = std::array::from_fn(|at| {
                if at < count { (bits.flag(), bits.small(4)) } else { (false, 0) }
            });
            let own = own.get(..count).unwrap_or_default();
            let pairs = own.iter().filter(|own| own.0).map(|_| 1usize).sum::<usize>();
            let (mut pair, mut one) = (0usize, 0usize);
            for (is_pair, tag) in own {
                let named = if *is_pair {
                    pair = pair.saturating_add(1);
                    Self::pair(side, pair, pairs)
                } else {
                    one = one.saturating_add(1);
                    match (side, one) {
                        (0, 1) => Some([Place::Center; 2]),
                        (2, 1) => Some([Place::BackCenter; 2]),
                        _ => None,
                    }
                };
                let places = named.unwrap_or_else(|| {
                    let first = further;
                    further = further.saturating_add(if *is_pair { 2 } else { 1 });
                    [Place::Further(first), Place::Further(first.saturating_add(1))]
                });
                let sort = if *is_pair { Sort::Pair } else { Sort::One };
                if let Some(to) = to.next() {
                    *to = Some((sort, Some(*tag), places));
                }
            }
        }
        for own in 0..low {
            let place = match own {
                0 => Place::Low,
                1 => Place::SecondLow,
                _ => Place::Further(further),
            };
            if let Some(to) = to.next() {
                *to = Some((Sort::Low, Some(bits.small(4)), [place; 2]));
            }
        }
        bits.skip(data.saturating_mul(4).saturating_add(coupled.saturating_mul(5)));
        // (What follows begins with a byte of the frame, wherever that begins.)
        let far = bits.at.saturating_sub(start);
        bits.skip(far.wrapping_neg() & 7);
        let note = bits.count(8);
        bits.skip(note.saturating_mul(8));
        (!bits.is_over()).then(|| Self::new(all.into_iter().flatten())).filter(|own| own.count > 0)
    }

    /// The places of a pair of one side, by its number from 1, of so many: those before who listens begin at the centre.
    fn pair(side: usize, number: usize, of: usize) -> Option<[Place; 2]> {
        match (side, number, of) {
            (0, 1, 1) | (0, 2, 2..) => Some([Place::Left, Place::Right]),
            (0, 1, _) => Some([Place::LeftOfCenter, Place::RightOfCenter]),
            (1, 1, _) => Some([Place::SideLeft, Place::SideRight]),
            (2, 1, _) => Some([Place::BackLeft, Place::BackRight]),
            _ => None,
        }
    }

    pub(crate) fn places(&self) -> &[Place] {
        self.places.get(..self.count).unwrap_or_default()
    }

    /// The element that is so many after the first.
    pub(crate) fn at(&self, number: usize) -> Option<Element> {
        self.elements.get(number).copied().flatten()
    }

    /// The element of a frame that has a number, or which comes after so many of its sort. Its own number tells which it is.
    pub(crate) fn find(&self, sort: Sort, tag: u8, before: usize) -> Option<(usize, Element)> {
        let all = || self.elements.iter().flatten().copied().enumerate();
        let mut same = all().filter(|own| own.1.sort == sort);
        let named = same.clone().find(|own| own.1.tag == Some(tag));
        named.or_else(|| same.nth(before).filter(|own| own.1.tag.is_none()))
    }
}

/// Whether a stream has more than its frames say at first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum More {
    /// It is seen once a frame has it.
    Untold,
    Not,
    Has,
}

/// What a stream says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Config {
    pub(crate) kind: Kind,
    pub(crate) rate: u32,
    /// Samples of a frame, before there are more of them: 1024 or 960.
    pub(crate) samples: usize,
    pub(crate) layout: Option<Layout>,
    /// High sounds are made from low ones (SBR), and which rate it all has then.
    pub(crate) high: More,
    pub(crate) full: u32,
    /// How many bands low sounds are parted into for that, of the 64 that there are then.
    pub(crate) low: usize,
    /// Two sides are made of one (PS).
    pub(crate) sides: More,
    pub(crate) is_unified: bool,
    /// High sounds may be low ones stretched, which takes a frame longer.
    pub(crate) can_stretch: bool,
}

/// The rate that follows: a number, or itself.
fn rate(bits: &mut Bits<'_>) -> Option<u32> {
    match bits.count(4) {
        15 => Some(bits.read(24)).filter(|own| (1..=192_000).contains(own)),
        number => RATES.get(number).copied(),
    }
}

/// The kind of what follows (Table 1.17).
fn object(bits: &mut Bits<'_>) -> u8 {
    match bits.small(5) {
        31 => bits.small(6).saturating_add(32),
        own => own,
    }
}

impl Config {
    /// That of a stream whose frames tell it with two numbers (ADTS).
    pub(crate) fn plain(object: u8, number: usize, channels: u8) -> Option<Self> {
        let rate = RATES.get(number).copied()?;
        Some(Self {
            kind: Self::kind(object)?,
            rate,
            samples: 1024,
            layout: Layout::known(channels),
            high: More::Untold,
            full: rate.saturating_mul(2),
            sides: More::Untold,
            low: LOW_BANDS,
            is_unified: false,
            can_stretch: false,
        })
        .filter(|own| own.layout.is_some() || channels == 0)
    }

    /// Reads the one of USAC, if it is that (1.6.2.1, object 42).
    pub(crate) fn unified(bits: &mut Bits<'_>) -> Option<(Setup, Self)> {
        if object(bits) != 42 {
            return None;
        }
        // (The rate and the channels follow once more.)
        rate(bits)?;
        bits.skip(4);
        Setup::read(bits)
    }

    fn kind(object: u8) -> Option<Kind> {
        match object {
            1 => Some(Kind::Main),
            2 => Some(Kind::Plain),
            4 => Some(Kind::Later),
            _ => None,
        }
    }

    /// Reads an `AudioSpecificConfig` (1.6.2.1): all of `bits` if `is_alone`, and else what more would say is not known.
    pub(crate) fn read(bits: &mut Bits<'_>, is_alone: bool) -> Option<Self> {
        let start = bits.at;
        let mut first = object(bits);
        let low = rate(bits)?;
        let channels = bits.small(4);
        let (mut high, mut sides, mut full) = (More::Untold, More::Untold, low.saturating_mul(2));
        if first == 5 || first == 29 {
            high = More::Has;
            // (Where it is not said that there are two sides, they can be there all the same.)
            sides = if first == 29 { More::Has } else { More::Untold };
            full = rate(bits)?;
            first = object(bits);
        }
        let kind = Self::kind(first)?;
        let samples = if bits.flag() { 960 } else { 1024 };
        if bits.flag() {
            bits.skip(14);
        }
        let has_more = bits.flag();
        let layout =
            if channels == 0 { Layout::read(bits, start) } else { Layout::known(channels) };
        if has_more {
            bits.skip(1);
        }
        let is_open = is_alone && high == More::Untold && bits.left() >= 16;
        if is_open && bits.read(11) == 0x2B7 && object(bits) == 5 {
            high = if bits.flag() { More::Has } else { More::Not };
            if high == More::Has {
                full = rate(bits)?;
                if bits.left() >= 12 && bits.read(11) == 0x548 {
                    sides = if bits.flag() { More::Has } else { More::Not };
                }
            }
        }
        // (All of it has the rate that it is made with, or twice that.)
        full = if full <= low { low } else { low.saturating_mul(2) };
        let own = Self {
            kind,
            rate: low,
            samples,
            layout,
            high,
            full,
            low: LOW_BANDS,
            sides,
            is_unified: false,
            can_stretch: false,
        };
        (layout.is_some() && !bits.is_over()).then_some(own)
    }
}

/// Takes a descriptor (ISO/IEC 14496-1, 7.2.2) of a kind, and returns what it has.
fn descriptor(bytes: &[u8], kind: u8) -> Option<&[u8]> {
    let (own, mut rest) = bytes.split_first()?;
    let mut size = 0usize;
    for _ in 0..4 {
        let (more, after) = rest.split_first()?;
        size = size.wrapping_shl(7) | usize::from(*more & 0x7F);
        rest = after;
        if *more & 0x80 == 0 {
            break;
        }
    }
    (*own == kind).then(|| rest.get(..size).unwrap_or(rest))
}

/// The `AudioSpecificConfig` in what a film's file has under the name `esds`.
pub(crate) fn inner(all: &[u8]) -> Option<&[u8]> {
    // (Four zeros: no `AudioSpecificConfig` begins so.)
    let stream = descriptor(all.strip_prefix(&[0; 4])?, 3)?;
    let (head, mut rest) = stream.split_at_checked(3)?;
    let told = head.last().copied()?;
    if told & 0x80 != 0 {
        rest = rest.get(2..)?;
    }
    if told & 0x40 != 0 {
        rest = rest.get(usize::from(*rest.first()?).checked_add(1)?..)?;
    }
    if told & 0x20 != 0 {
        rest = rest.get(2..)?;
    }
    descriptor(descriptor(rest, 4)?.get(13..)?, 5)
}
