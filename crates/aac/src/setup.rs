//! What a USAC stream (xHE-AAC) says of itself (ISO/IEC 23003-3, 5.2 and 6.1).

use crate::bands::Header;
use crate::banks::LOW_BANDS;
use crate::bits::Bits;
use crate::config::{Config, ELEMENTS, Kind, Layout, More, Place, Sort};
use crate::high::Usual;
use crate::numbers::RATES;
use crate::sides::Sides;

/// The rates that are named by the numbers from [`FURTHER`] on.
const FURTHER_RATES: [u32; 13] = [
    57_600, 51_200, 40_000, 38_400, 34_150, 28_800, 25_600, 20_000, 19_200, 17_075, 14_400, 12_800,
    9_600,
];
/// The first number of those: 13 and 14 stand for nothing.
const FURTHER: usize = 15;

/// The kind of a part that is not sound, but has the frames before (`ID_EXT_ELE_AUDIOPREROLL`).
const BEFORE: usize = 3;

/// A part of each frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    /// Channels. Waves of theirs that are 0 are filled with noise, if it `is_noisy`.
    Sound { sort: Sort, is_noisy: bool, high: Option<Usual> },
    /// Something else, which has so many bytes if a frame does not say how many. It can be frames that come before this one, for those who
    /// begin here.
    Other { usual: usize, is_cut: bool, is_before: bool },
}

/// The parts of a stream's frames, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Setup {
    parts: [Option<Part>; ELEMENTS],
}

/// A number in few bits, if it is small: where all of them are 1, more follows that is added.
pub(crate) fn long(bits: &mut Bits<'_>, sizes: [u8; 3]) -> usize {
    let mut all = 0usize;
    for size in sizes {
        let own = bits.count(size);
        all = all.saturating_add(own);
        if own.saturating_add(1) != 1usize.wrapping_shl(size.into()) {
            break;
        }
    }
    all
}

/// The places of the channels that a number stands for, in the order in which frames have them (ISO/IEC 23001-8).
fn known(number: usize) -> &'static [Place] {
    use Place::{
        BackCenter, BackLeft, BackRight, Center, Left, LeftOfCenter, Low, Right, RightOfCenter,
        SideLeft, SideRight,
    };
    match number {
        1 => &[Center],
        // (8 is two sounds for one listener each: they are one on each side.)
        2 | 8 => &[Left, Right],
        3 => &[Center, Left, Right],
        4 => &[Center, Left, Right, BackCenter],
        5 => &[Center, Left, Right, BackLeft, BackRight],
        6 => &[Center, Left, Right, BackLeft, BackRight, Low],
        7 => &[Center, LeftOfCenter, RightOfCenter, Left, Right, BackLeft, BackRight, Low],
        9 => &[Left, Right, BackCenter],
        10 => &[Left, Right, BackLeft, BackRight],
        11 => &[Center, Left, Right, BackLeft, BackRight, BackCenter, Low],
        12 => &[Center, Left, Right, SideLeft, SideRight, BackLeft, BackRight, Low],
        _ => &[],
    }
}

/// The place that a stream names by a number of its own (Table 2 there); others are only counted.
fn named(number: usize) -> Option<Place> {
    /// Those that there is a name for here.
    const PLACES: [Place; 11] = [
        Place::Left,
        Place::Right,
        Place::Center,
        Place::Low,
        Place::SideLeft,
        Place::SideRight,
        Place::LeftOfCenter,
        Place::RightOfCenter,
        Place::BackLeft,
        Place::BackRight,
        Place::BackCenter,
    ];
    match number {
        17 => Some(Place::TopFrontLeft),
        18 => Some(Place::TopFrontRight),
        26 => Some(Place::SecondLow),
        _ => PLACES.get(number).copied(),
    }
}

/// Channels at the most.
const CHANNELS: usize = 64;

/// The places of all channels, in the order in which frames have them.
struct Places {
    all: [Place; CHANNELS],
    count: usize,
}

impl Places {
    fn read(bits: &mut Bits<'_>) -> Option<Self> {
        let mut own = Self { all: [Place::Left; CHANNELS], count: 0 };
        let number = bits.count(5);
        if number > 0 {
            for (to, place) in own.all.iter_mut().zip(known(number)) {
                *to = *place;
                own.count = own.count.saturating_add(1);
            }
            return (own.count > 0).then_some(own);
        }
        own.count = long(bits, [5, 8, 16]);
        let mut further = 0u8;
        let mut seen = 0u32;
        for to in own.all.get_mut(..own.count)? {
            let number = bits.count(5);
            // (None is there twice.)
            let one = 1u32.wrapping_shl(u32::try_from(number).unwrap_or(0));
            *to = named(number).filter(|_| seen & one == 0).unwrap_or_else(|| {
                let own = Place::Further(further);
                further = further.saturating_add(1);
                own
            });
            seen |= one;
        }
        Some(own)
    }
}

impl Setup {
    /// Reads a `UsacConfig`.
    pub(crate) fn read(bits: &mut Bits<'_>) -> Option<(Self, Config)> {
        let rate = match bits.count(5) {
            31 => Some(bits.read(24)).filter(|own| (1..=192_000).contains(own)),
            number => RATES
                .get(number)
                .or_else(|| FURTHER_RATES.get(number.checked_sub(FURTHER)?))
                .copied(),
        }?;
        // (The last ones make high sounds of low ones, that are 24, 32 or 16 bands of the 64 there are then.)
        let (samples, low) = match bits.read(3) {
            0 => (768, None),
            1 => (1024, None),
            2 => (768, Some(24u8)),
            3 => (1024, Some(32)),
            4 => (1024, Some(16)),
            _ => return None,
        };
        let is_high = low.is_some();
        let places = Places::read(bits)?;
        let mut left = places.all.get(..places.count)?;
        let mut own = Self { parts: [None; ELEMENTS] };
        let mut sounds = [None; ELEMENTS];
        let mut to = sounds.iter_mut();
        let count = long(bits, [4, 8, 16]).saturating_add(1);
        for part in own.parts.get_mut(..count)? {
            let sort = match bits.read(2) {
                0 => Sort::One,
                1 => Sort::Pair,
                2 => Sort::Low,
                _ => {
                    *part = Some(Self::other(bits));
                    continue;
                }
            };
            let mut is_noisy = false;
            if sort != Sort::Low {
                // (Sound whose time runs faster and slower. No stream is known that has it.)
                if bits.flag() {
                    return None;
                }
                is_noisy = bits.flag();
            }
            let high =
                if is_high && sort != Sort::Low { Some(Self::high(bits, sort)?) } else { None };
            *part = Some(Part::Sound { sort, is_noisy, high });
            let (first, rest) = left.split_first()?;
            let (second, rest) =
                if sort == Sort::Pair { rest.split_first()? } else { (first, rest) };
            left = rest;
            if let Some(to) = to.next() {
                *to = Some((sort, None, [*first, *second]));
            }
        }
        if bits.is_over() || !left.is_empty() {
            return None;
        }
        let can_stretch = own.parts().any(|part| match part {
            Part::Sound { high: Some(usual), .. } => usual.can_stretch,
            Part::Sound { .. } | Part::Other { .. } => false,
        });
        // (What follows says how loud it is, and names the stream.)
        let config = Config {
            kind: Kind::Plain,
            rate: low.map_or(rate, |own| rate.saturating_mul(own.into()).wrapping_shr(6)),
            samples,
            layout: Some(Layout::new(sounds.into_iter().flatten())),
            high: if is_high { More::Has } else { More::Not },
            full: rate,
            low: low.map_or(LOW_BANDS, usize::from),
            sides: More::Not,
            is_unified: true,
            can_stretch,
        };
        Some((own, config))
    }

    /// Reads what is said of an element's high sounds, if they are of a kind that is known here.
    fn high(bits: &mut Bits<'_>, sort: Sort) -> Option<Usual> {
        let (can_stretch, has_shapes, has_ways) = (bits.flag(), bits.flag(), bits.flag());
        let header = Header::usual(bits);
        let kind = if sort == Sort::Pair { bits.read(2) } else { 0 };
        let sides = if kind == 0 { None } else { Some(Sides::read(bits, kind)?) };
        Some(Usual { header, has_shapes, has_ways, can_stretch, sides })
    }

    /// Reads what is said of a part that is not sound.
    fn other(bits: &mut Bits<'_>) -> Part {
        let is_before = BEFORE == long(bits, [4, 8, 16]);
        let size = long(bits, [4, 8, 16]);
        let usual = if bits.flag() { long(bits, [8, 16, 0]).saturating_add(1) } else { 0 };
        let is_cut = bits.flag();
        bits.skip(size.saturating_mul(8));
        Part::Other { usual, is_cut, is_before }
    }

    pub(crate) fn parts(&self) -> impl Iterator<Item = Part> {
        self.parts.iter().map_while(|own| *own)
    }
}
