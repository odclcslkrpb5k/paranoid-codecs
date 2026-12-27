//! What a stream says of itself: with it, sound can begin.

use crate::Place;
use crate::bits::Bits;
use crate::sums;

/// Bytes of an access unit before what a stream says of itself: how many it has, and when it is to be there.
pub(crate) const UNIT: usize = 4;
/// What the head begins with, but for its last bit, which says which of the two formats it is.
const MARK: u32 = 0xF872_6FBA;
/// Bytes of a head, if it has nothing more.
const HEAD: usize = 28;
/// Of a head with more: where that is said, and where it says how much.
const HAS_MORE: usize = 25;
const MORE: usize = 26;
/// Of a head's end: bytes that are its sum.
const SUM: usize = 2;

/// Channels at the most.
pub(crate) const CHANNELS: usize = 8;
/// Substreams at the most, of which those after the third are for things that are not channels (Dolby Atmos).
pub(crate) const PARTS: usize = 4;
/// Samples of a channel in an access unit at the most.
pub(crate) const SAMPLES: usize = 160;

/// What a stream says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Head {
    /// Its bytes.
    pub(crate) size: usize,
    /// It is MLP, of DVDs with sound alone, and not `TrueHD`.
    pub(crate) is_old: bool,
    pub(crate) rate: u32,
    /// Bits of a sample.
    pub(crate) depth: u32,
    /// Samples of each channel in an access unit.
    pub(crate) samples: usize,
    /// Substreams that it has, and how many of them are decoded.
    pub(crate) parts: usize,
    pub(crate) used: usize,
    /// Which substreams the sound of six channels is in, and that of more: a bit for each.
    pub(crate) six: u32,
    pub(crate) all: u32,
    /// Where the channels of the last substream that is decoded are.
    pub(crate) places: [Option<Place>; CHANNELS],
}

/// Whether bytes begin like a head.
pub(crate) fn begins(data: &[u8]) -> bool {
    Bits::new(data).next() | 1 == MARK | 1
}

/// The channels of MLP by the number of their arrangement, as they are stored.
fn old_places(own: u32) -> Option<&'static [Place]> {
    use Place::{
        BackCenter as S, Center as C, Left as L, Low, Right as R, SideLeft as SL, SideRight as SR,
    };
    Some(match own {
        0 => &[C],
        1 => &[L, R],
        2 => &[L, R, S],
        3 => &[L, R, SL, SR],
        4 => &[L, R, Low],
        5 => &[L, R, Low, S],
        6 => &[L, R, Low, SL, SR],
        7 => &[L, R, C],
        8 | 13 => &[L, R, C, S],
        9 | 14 => &[L, R, C, SL, SR],
        10 | 15 => &[L, R, C, Low],
        11 | 16 => &[L, R, C, Low, S],
        12 | 17 => &[L, R, C, Low, SL, SR],
        18 => &[L, R, SL, SR, Low],
        19 => &[L, R, SL, SR, C],
        20 => &[L, R, SL, SR, C, Low],
        _ => return None,
    })
}

/// The channels that each bit of a `TrueHD` stream stands for, from the lowest on. They are stored in this order.
const PLACES: [&[Place]; 13] = [
    &[Place::Left, Place::Right],
    &[Place::Center],
    &[Place::Low],
    &[Place::SideLeft, Place::SideRight],
    &[Place::TopLeft, Place::TopRight],
    &[Place::NearLeft, Place::NearRight],
    &[Place::BackLeft, Place::BackRight],
    &[Place::BackCenter],
    &[Place::Top],
    &[Place::DirectLeft, Place::DirectRight],
    &[Place::WideLeft, Place::WideRight],
    &[Place::TopCenter],
    &[Place::OtherLow],
];

/// Puts places in a list, or says that there are too many.
fn fill(all: impl Iterator<Item = Place>) -> Option<[Option<Place>; CHANNELS]> {
    let mut to = [None; CHANNELS];
    let mut all = all;
    for to in &mut to {
        *to = all.next();
    }
    all.next().is_none().then_some(to)
}

fn places(mask: u32) -> Option<[Option<Place>; CHANNELS]> {
    let own = (0..32u32).zip(PLACES).flat_map(|(bit, own)| {
        let count = if mask.wrapping_shr(bit) & 1 == 1 { own.len() } else { 0 };
        own.iter().copied().take(count)
    });
    fill(own)
}

/// Samples a second, and samples of an access unit.
fn rate(own: u32) -> Option<(u32, usize)> {
    let times = Some(own & 7).filter(|own| *own <= 2)?;
    let rate = if own & 8 == 0 { 48_000u32 } else { 44_100 };
    Some((rate.wrapping_shl(times), 40usize.wrapping_shl(times)))
}

/// How many bits a sample has in MLP.
fn depth(own: u32) -> Option<u32> {
    match own {
        0 => Some(16),
        1 => Some(20),
        2 => Some(24),
        _ => None,
    }
}

impl Head {
    /// Reads one, whose sum has to be right.
    pub(crate) fn read(data: &[u8]) -> Option<Self> {
        if !begins(data) {
            return None;
        }
        let mut bits = Bits::new(data);
        let is_old = bits.read(32) & 1 == 1;
        let mut size = HEAD;
        if !is_old && data.get(HAS_MORE)? & 1 == 1 {
            let more = usize::from(data.get(MORE)?.wrapping_shr(4));
            size = more.checked_mul(2)?.checked_add(2)?.checked_add(HEAD)?;
        }
        let (summed, sum) = data.get(..size)?.split_last_chunk::<SUM>()?;
        if sums::head(summed) != u32::from(u16::from_be_bytes(*sum)) {
            return None;
        }
        let mut own = Self {
            size,
            is_old,
            rate: 0,
            depth: 24,
            samples: 0,
            parts: 0,
            used: 0,
            six: 0,
            all: 0,
            places: [None; CHANNELS],
        };
        let mut masks = [0; 2];
        if is_old {
            own.depth = depth(bits.read(4))?;
            // (How many bits the others have, if it is less: their lowest are 0 then.)
            bits.skip(4);
            (own.rate, own.samples) = rate(bits.read(4))?;
            // (Channels of another rate are none that any decoder is known to read.)
            let other = bits.read(4);
            if other != 15 && rate(other) != Some((own.rate, own.samples)) {
                return None;
            }
            bits.skip(11);
            own.places = fill(old_places(bits.read(5))?.iter().copied())?;
        } else {
            (own.rate, own.samples) = rate(bits.read(4))?;
            // How the channels were mixed before they came here.
            bits.skip(8);
            masks[0] = bits.read(5);
            bits.skip(2);
            masks[1] = bits.read(13);
        }
        // Marks, and how many bytes a second there are at the most.
        bits.skip(48);
        bits.skip(16);
        own.parts = Some(bits.count(4)).filter(|own| (1..=PARTS).contains(own))?;
        own.used = own.parts.min(3);
        bits.skip(4);
        let which = bits.read(8);
        own.six = which.wrapping_shr(2) & 3;
        own.all = which.wrapping_shr(4) & 7;
        if is_old {
            return (own.parts <= 2).then_some(own);
        }
        // (The first of several is for two speakers. One that is alone can be for one.)
        let mask = match own.parts {
            1 if masks == [2, 2] => 2,
            1 => 1,
            _ if masks[1] != 0 => masks[1],
            _ => masks[0],
        };
        own.places = places(mask)?;
        Some(own)
    }
}
