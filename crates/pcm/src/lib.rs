#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
//! Sound that is stored as plain numbers (PCM), of every kind that films, WAV files and discs have, held to the Paranoid standard
//! (docs/plan.md): no `unsafe`, no panics, and every sample as it was.

mod disc;

use std::fmt;

/// Channels at the most.
const CHANNELS: usize = 255;

/// Why there is no decoder, or no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// It is of a kind that is not known.
    Unknown,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutOfMemory => "no memory for the sound",
            Self::Unknown => "sound of a kind that is not known",
        })
    }
}

impl std::error::Error for Error {}

/// How many bytes a number has that is stored, and whether the lowest comes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "bytes have no more to say")]
pub struct Bytes {
    pub count: u32,
    pub is_low_first: bool,
}

/// What the numbers are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Kind {
    /// One byte, of which 128 is silent.
    Unsigned,
    /// One to four bytes.
    Signed(Bytes),
    /// Four or eight bytes, IEEE 754.
    Real(Bytes),
    /// One byte, by the two ways of ITU-T G.711.
    ALaw,
    MuLaw,
    /// As DVD films have it: 16, 20 or 24 bits, and each packet says how many, and how many channels there are.
    Dvd,
    /// The same of Blu-ray films.
    BluRay,
}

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
    BackCenter,
    SideLeft,
    SideRight,
    /// It is not known where they are: the channels are counted from 0, in the order in which the file has them.
    Further(u8),
}

/// Where the speakers of so many channels are, if the file does not say it: as WAV files have them.
fn places(count: usize) -> &'static [Place] {
    use Place::{BackCenter, BackLeft, BackRight, Center, Left, Low, Right, SideLeft, SideRight};
    match count {
        1 => &[Center],
        2 => &[Left, Right],
        3 => &[Left, Right, Center],
        4 => &[Left, Right, BackLeft, BackRight],
        5 => &[Left, Right, Center, BackLeft, BackRight],
        6 => &[Left, Right, Center, Low, BackLeft, BackRight],
        7 => &[Left, Right, Center, Low, BackCenter, SideLeft, SideRight],
        8 => &[Left, Right, Center, Low, BackLeft, BackRight, SideLeft, SideRight],
        _ => &[],
    }
}

/// Samples as they were stored: those of all channels for a time, and then those for the next.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Samples<'a> {
    /// From -2^(depth - 1) on, and less than 2^(depth - 1).
    Whole { depth: u32, own: &'a [i32] },
    /// From -1 to 1, or beyond. (Those of 64 bits are rounded.)
    Real(&'a [f32]),
}

/// The sound of a packet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Where the speakers of its channels are, in the order in which they have samples. (A file may have a list that says otherwise.)
    pub places: &'a [Place],
    /// Samples a second, where the packet says it: only those of discs do.
    pub rate: Option<u32>,
    pub samples: Samples<'a>,
    /// The packet says what cannot be. It has no samples.
    pub is_damaged: bool,
}

/// Reads packets, as a file has them, or any whole number of samples.
#[derive(Clone, Debug)]
pub struct Decoder {
    kind: Kind,
    places: Vec<Place>,
    whole: Vec<i32>,
    real: Vec<f32>,
    /// Of a disc: what a packet has of a block that the next one ends.
    rest: disc::Rest,
}

/// Makes a list as long as it is to be.
fn set<T: Clone + Default>(to: &mut Vec<T>, count: usize) -> Result<&mut [T], Error> {
    if to.len() < count {
        to.try_reserve_exact(count.wrapping_sub(to.len())).ok().ok_or(Error::OutOfMemory)?;
        to.resize(count, T::default());
    }
    Ok(to.get_mut(..count).unwrap_or_default())
}

/// Makes whole numbers of so many bytes each, that `N` is, the lowest first or last.
fn whole<const N: usize>(from: &[u8], is_low_first: bool, to: &mut [i32]) {
    for (to, own) in to.iter_mut().zip(from.as_chunks::<N>().0) {
        // (Into the highest bytes, and back: so the sign is right.)
        let mut all = [0; 4];
        if is_low_first {
            for (to, own) in all.iter_mut().zip(own.iter().rev()) {
                *to = *own;
            }
        } else {
            for (to, own) in all.iter_mut().zip(own) {
                *to = *own;
            }
        }
        let up = 32usize.saturating_sub(N.wrapping_mul(8));
        *to = i32::from_be_bytes(all).wrapping_shr(u32::try_from(up).unwrap_or(0));
    }
}

/// To 32 bits.
#[expect(clippy::cast_possible_truncation, clippy::as_conversions, reason = "rounded, as is meant")]
fn single(own: f64) -> f32 {
    own as f32
}

/// What a byte stands for by A-law: 13 bits, here as 16 (ITU-T G.711, table 1a).
fn of_a_law(own: u8) -> i32 {
    let own = own ^ 0x55;
    let (step, low) = (own.wrapping_shr(4) & 7, i32::from(own & 15));
    let size = low.wrapping_mul(16).wrapping_add(8);
    let size = if step == 0 {
        size
    } else {
        size.wrapping_add(256).wrapping_shl(u32::from(step).wrapping_sub(1))
    };
    if own & 0x80 > 0 { size } else { size.wrapping_neg() }
}

/// What a byte stands for by µ-law: 14 bits, here as 16 (ITU-T G.711, table 2a).
fn of_mu_law(own: u8) -> i32 {
    /// What is added to all sizes, so that each step begins at a power of two: 33 of 14 bits.
    const MORE: i32 = 132;
    let own = !own;
    let (step, low) = (own.wrapping_shr(4) & 7, i32::from(own & 15));
    let size = low.wrapping_mul(8).wrapping_add(MORE).wrapping_shl(step.into()).wrapping_sub(MORE);
    if own & 0x80 > 0 { size.wrapping_neg() } else { size }
}

impl Kind {
    /// Of what a film calls it (`Track::codec`), of how many bits a sample has there, and of what the film has to set it up with: `pcmC`, or `enda`
    /// in `QuickTime`. `None` if it is not plain sound.
    #[must_use]
    pub fn of(codec: [u8; 4], bits: u32, setup: Option<&[u8]>) -> Option<Self> {
        let bytes = |count: u32, is_low_first| Some(Bytes { count, is_low_first });
        // (`QuickTime`: the highest byte first, if nothing else is said.)
        let is_low = setup.is_some_and(|own| own.starts_with(&[0, 1]));
        let long = bits.div_ceil(8);
        let whole = |own: Bytes| (1..=4).contains(&own.count).then_some(Self::Signed(own));
        let real = |own: Bytes| matches!(own.count, 4 | 8).then_some(Self::Real(own));
        match &codec {
            b"ipcm" | b"fpcm" => {
                let [_, _, _, _, flags, bits, ..] = *setup? else { return None };
                let own = bytes(u32::from(bits).div_ceil(8), flags & 1 == 1)?;
                if codec == *b"ipcm" { whole(own) } else { real(own) }
            }
            b"raw " | b"NONE" if long <= 1 => Some(Self::Unsigned),
            b"raw " | b"NONE" | b"twos" => bytes(long, false).and_then(whole),
            b"sowt" => bytes(long, true).and_then(whole),
            b"in24" => bytes(3, is_low).and_then(whole),
            b"in32" => bytes(4, is_low).and_then(whole),
            b"fl32" => bytes(4, is_low).and_then(real),
            b"fl64" => bytes(8, is_low).and_then(real),
            b"alaw" => Some(Self::ALaw),
            b"ulaw" => Some(Self::MuLaw),
            b"dvdp" => Some(Self::Dvd),
            b"blup" => Some(Self::BluRay),
            _ => None,
        }
    }

    /// Bytes of a number; 0 for discs, whose packets say it.
    #[must_use]
    pub fn bytes(self) -> usize {
        match self {
            Self::Unsigned | Self::ALaw | Self::MuLaw => 1,
            Self::Signed(own) | Self::Real(own) => usize::try_from(own.count).unwrap_or(0),
            Self::Dvd | Self::BluRay => 0,
        }
    }
}

impl Decoder {
    /// Of so many channels. (Of discs, each packet says it: any number is right here.)
    ///
    /// # Errors
    /// If there can be none of this kind, or there is no memory.
    pub fn new(kind: Kind, channels: u32) -> Result<Self, Error> {
        let is_known = match kind {
            Kind::Signed(own) => (1..=4).contains(&own.count),
            Kind::Real(own) => matches!(own.count, 4 | 8),
            Kind::Unsigned | Kind::ALaw | Kind::MuLaw | Kind::Dvd | Kind::BluRay => true,
        };
        let is_disc = kind.bytes() == 0;
        let channels = usize::try_from(channels).unwrap_or(usize::MAX);
        if !is_known || !is_disc && !(1..=CHANNELS).contains(&channels) {
            return Err(Error::Unknown);
        }
        let channels = if is_disc { 0 } else { channels };
        let mut own = Vec::new();
        own.try_reserve_exact(channels).ok().ok_or(Error::OutOfMemory)?;
        let known = places(channels);
        own.extend(
            (0..channels)
                .zip(0..=u8::MAX)
                .map(|(at, further)| known.get(at).copied().unwrap_or(Place::Further(further))),
        );
        Ok(Self { kind, places: own, whole: Vec::new(), real: Vec::new(), rest: disc::Rest::new() })
    }

    /// Forgets what the last packet had left: for one that does not follow it. (Only those of DVDs leave anything.)
    pub fn reset(&mut self) {
        self.rest = disc::Rest::new();
    }

    /// Reads the sound of a packet. Of what is no whole number of samples, the last part is left out.
    ///
    /// # Errors
    /// If there is no memory for it.
    pub fn frame(&mut self, packet: &[u8]) -> Result<Frame<'_>, Error> {
        if self.kind.bytes() == 0 {
            return self.disc(packet);
        }
        let channels = self.places.len().max(1);
        let every = self.kind.bytes().wrapping_mul(channels).max(1);
        let count = packet.len().checked_div(every).unwrap_or(0).wrapping_mul(channels);
        let mut depth = 16;
        let mut is_real = false;
        match self.kind {
            Kind::Unsigned => {
                depth = 8;
                for (to, own) in set(&mut self.whole, count)?.iter_mut().zip(packet) {
                    *to = i32::from(*own).wrapping_sub(128);
                }
            }
            Kind::Signed(own) => {
                depth = own.count.wrapping_mul(8);
                let to = set(&mut self.whole, count)?;
                match own.count {
                    1 => whole::<1>(packet, own.is_low_first, to),
                    2 => whole::<2>(packet, own.is_low_first, to),
                    3 => whole::<3>(packet, own.is_low_first, to),
                    _ => whole::<4>(packet, own.is_low_first, to),
                }
            }
            Kind::Real(own) => {
                is_real = true;
                let to = set(&mut self.real, count)?;
                let is_low = own.is_low_first;
                if own.count == 4 {
                    for (to, own) in to.iter_mut().zip(packet.as_chunks::<4>().0) {
                        *to = if is_low {
                            f32::from_le_bytes(*own)
                        } else {
                            f32::from_be_bytes(*own)
                        };
                    }
                } else {
                    for (to, own) in to.iter_mut().zip(packet.as_chunks::<8>().0) {
                        let own = if is_low {
                            f64::from_le_bytes(*own)
                        } else {
                            f64::from_be_bytes(*own)
                        };
                        *to = single(own);
                    }
                }
                // (What is no number, or has no end, is silent: no player can play it.)
                for own in to {
                    if !own.is_finite() {
                        *own = 0.0;
                    }
                }
            }
            Kind::ALaw | Kind::MuLaw => {
                let of = if self.kind == Kind::ALaw { of_a_law } else { of_mu_law };
                for (to, own) in set(&mut self.whole, count)?.iter_mut().zip(packet) {
                    *to = of(*own);
                }
            }
            Kind::Dvd | Kind::BluRay => {}
        }
        let samples = if is_real {
            Samples::Real(self.real.get(..count).unwrap_or_default())
        } else {
            Samples::Whole { depth, own: self.whole.get(..count).unwrap_or_default() }
        };
        Ok(Frame { places: &self.places, rate: None, samples, is_damaged: false })
    }

    fn disc(&mut self, packet: &[u8]) -> Result<Frame<'_>, Error> {
        let own = if self.kind == Kind::Dvd {
            disc::dvd(packet, &mut self.rest, &mut self.whole)?
        } else {
            disc::blu_ray(packet, &mut self.whole)?
        };
        let Some(own) = own else {
            let samples = Samples::Whole { depth: 16, own: &[] };
            return Ok(Frame { places: &[], rate: None, samples, is_damaged: true });
        };
        let samples = Samples::Whole {
            depth: own.depth,
            own: self.whole.get(..own.count).unwrap_or_default(),
        };
        Ok(Frame { places: own.places, rate: Some(own.rate), samples, is_damaged: false })
    }
}
