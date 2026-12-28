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
//! A decoder of Windows Media Audio, versions 1 and 2, Professional, Lossless and Voice, as of .wma and .wmv files, held to the Paranoid standard (docs/plan.md): no `unsafe`, no
//! panics, and any packet from the one before it on.
//!
//! There is no public description of it. How it was found out is in the README.

mod bits;
mod book;
mod frames;
mod lossless;
mod old_codes;
mod old_numbers;
mod older;
mod pro;
mod pro_codes;
mod smooth;
mod transform;
mod voice;
mod voice_numbers;

use frames::Packets;
use lossless::Lossless;
use older::Older;
use pro::Pro;
use std::f64::consts::PI;
use std::fmt;
use transform::{real, single};
use voice::Voice;

/// How files call version 1, and version 2.
pub const FIRST: u16 = 0x160;
pub const SECOND: u16 = 0x161;
/// And version 9 or 10 Professional.
pub const PRO: u16 = 0x162;
/// And version 9 Lossless.
pub const LOSSLESS: u16 = 0x163;
/// And version 9 Voice.
pub const VOICE: u16 = 0x0A;

/// Packets that a decoder must be given before those that are to be heard, where it does not begin at the start: the first brings what began
/// before it, and the sound of the next still has some of what was not there.
pub const LEAD: u32 = 2;

/// What is louder is not what it was: a million times as loud as is meant. It is silent instead, as is what is no number.
const LOUDEST: f32 = 1e6;

/// Samples that one call makes at the most, or a packet more: three minutes of two channels. A file can say that packets have a byte each, and
/// each of them can have 15 frames that are silent.
const MOST: usize = 1 << 24;

/// Why there is no decoder, or no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// What is said of the sound is not what it was, or it is of a kind that is not known.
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

/// What a file says of its sound: the fields of a `WAVEFORMATEX`, as ASF, AVI, WAV and Matroska have it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format<'a> {
    /// Which kind it is: [`FIRST`], [`SECOND`], [`PRO`], [`LOSSLESS`] or [`VOICE`].
    pub tag: u16,
    pub channels: usize,
    /// Samples of each channel a second.
    pub rate: u32,
    /// Bytes a second.
    pub bytes: u32,
    /// Bytes of a packet.
    pub align: usize,
    /// What comes after those fields.
    pub extra: &'a [u8],
}

impl<'a> Format<'a> {
    /// Reads a `WAVEFORMATEX`, which `paranoid-film` has as the `priv` of a track.
    #[must_use]
    pub fn read(own: &'a [u8]) -> Option<Self> {
        let two = |at: usize| own.get(at..)?.first_chunk().map(|own| u16::from_le_bytes(*own));
        let four = |at: usize| own.get(at..)?.first_chunk().map(|own| u32::from_le_bytes(*own));
        Some(Self {
            tag: two(0)?,
            channels: two(2)?.into(),
            rate: four(4)?,
            bytes: four(8)?,
            align: two(12)?.into(),
            extra: own.get(18..).unwrap_or_default(),
        })
    }
}

/// The sound of a packet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Those of all channels for a time, left before right, and then those for the next: from -1 to 1, or a little beyond.
    pub samples: &'a [f32],
    /// The first sample is to be heard so many samples before the time that the file gives the packet. (That is the time of the first frame that
    /// begins in it, but what is handed on is often of frames that began before. Of several packets, the first counts.) By this the times are
    /// right at once after a jump, and again after damage. In version 1 and 2 it is so when [`Decoder::lead`] is left out at the beginning; the
    /// file does not say it of the packets that have that.
    ///
    /// Where there are no samples it says nothing.
    pub early: usize,
    /// Some of the packet is not what it was: that is silent.
    pub is_damaged: bool,
    /// There is more to it, stored in a way that nobody has published: version 10 has the higher sounds so at low rates, or all of them, and
    /// Voice has music so. What is handed on is without that, and can be silent.
    pub is_partial: bool,
}

/// What came of a packet: samples of all channels that belong to frames which began before it are `early`.
#[derive(Clone, Copy, Debug)]
struct Part {
    is_good: bool,
    early: usize,
}

/// The kinds that there are.
#[expect(clippy::large_enum_variant, reason = "a decoder has one of them")]
#[derive(Clone, Debug)]
enum Kind {
    Older(Older),
    Pro(Packets, Pro),
    Lossless(Packets, Lossless),
    Voice(Voice),
}

/// Decodes packets.
#[derive(Clone, Debug)]
pub struct Decoder {
    own: Kind,
    sound: Vec<f32>,
}

impl Decoder {
    /// # Errors
    /// If the format is not known, or there is no memory.
    pub fn new(format: &Format<'_>) -> Result<Self, Error> {
        let own = match format.tag {
            FIRST | SECOND => Kind::Older(Older::new(format)?),
            PRO => {
                let own = Pro::new(format)?;
                Kind::Pro(Packets::new(format.align, own.is_told()), own)
            }
            LOSSLESS => {
                let own = Lossless::new(format)?;
                Kind::Lossless(Packets::new(format.align, own.is_told()), own)
            }
            VOICE => Kind::Voice(Voice::new(format)?),
            _ => return Err(Error::Unknown),
        };
        Ok(Self { own, sound: Vec::new() })
    }

    /// Samples of each channel that come before the first that was recorded: what an encoder needs to begin. (None in [`PRO`]: its frames say
    /// themselves what of them is not to be heard, and that is not handed on.)
    #[must_use]
    pub fn lead(&self) -> usize {
        match &self.own {
            Kind::Older(own) => own.lead(),
            Kind::Pro(..) | Kind::Lossless(..) | Kind::Voice(_) => 0,
        }
    }

    /// How many channels the sound has.
    #[must_use]
    pub fn channels(&self) -> usize {
        match &self.own {
            Kind::Older(own) => own.channels(),
            Kind::Pro(_, own) => own.channels(),
            Kind::Lossless(_, own) => own.channels(),
            Kind::Voice(_) => 1,
        }
    }

    /// Where the channels are to be heard, as a `WAVEFORMATEXTENSIBLE` says it: a bit for each, in their order. 0 if that is not told.
    #[must_use]
    pub fn speakers(&self) -> u32 {
        match &self.own {
            Kind::Older(_) | Kind::Voice(_) => 0,
            Kind::Pro(_, own) => own.speakers(),
            Kind::Lossless(_, own) => own.speakers(),
        }
    }

    /// Whether decoding can begin with this packet. (Always but for [`LOSSLESS`]: there it can with one of about four. What is given before the
    /// first of them is silent, and after it all is as it was, without [`LEAD`]; the next packet brings the sound of what begins in it.)
    #[must_use]
    pub fn begins(&self, packet: &[u8]) -> bool {
        match &self.own {
            Kind::Older(_) | Kind::Pro(..) | Kind::Voice(_) => true,
            Kind::Lossless(..) => packet.first().is_some_and(|own| own & 8 != 0),
        }
    }

    /// Makes the sound of a packet, or of several one after the other: that of all frames that end in them, which can be none.
    /// What is beyond some minutes is not read, and [`Frame::is_damaged`] is set.
    ///
    /// # Errors
    /// If there is no memory. What is damaged is no error.
    pub fn frame(&mut self, packet: &[u8]) -> Result<Frame<'_>, Error> {
        self.sound.clear();
        // (One that is empty is one that was lost.)
        let align = match &self.own {
            Kind::Older(own) => own.align(),
            Kind::Pro(own, _) | Kind::Lossless(own, _) => own.align(),
            Kind::Voice(own) => own.align(),
        };
        let (mut is_damaged, mut early) = (false, None);
        for own in packet.chunks(align.max(1)).chain(packet.is_empty().then_some(packet)) {
            if self.sound.len() >= MOST {
                is_damaged = true;
                break;
            }
            let part = self.packet(own)?;
            is_damaged |= !part.is_good;
            early = early.or(Some(part.early));
        }
        let is_partial = match &mut self.own {
            Kind::Older(_) => false,
            Kind::Pro(_, own) => own.is_partial(),
            Kind::Lossless(_, own) => own.is_partial(),
            Kind::Voice(own) => own.is_partial(),
        };
        let early = early.unwrap_or(0).checked_div(self.channels()).unwrap_or(0);
        Ok(Frame { samples: &self.sound, early, is_damaged, is_partial })
    }

    fn packet(&mut self, own: &[u8]) -> Result<Part, Error> {
        match &mut self.own {
            Kind::Older(kind) => kind.packet(own, &mut self.sound),
            Kind::Pro(packets, kind) => packets.packet(own, &mut self.sound, kind),
            Kind::Lossless(packets, kind) => packets.packet(own, &mut self.sound, kind),
            Kind::Voice(kind) => kind.packet(own, &mut self.sound),
        }
    }

    /// What is left when there is no further packet: one frame, or half of one.
    ///
    /// # Errors
    /// If there is no memory.
    pub fn finish(&mut self) -> Result<Frame<'_>, Error> {
        self.sound.clear();
        let (is_damaged, is_partial) = match &mut self.own {
            Kind::Older(own) => {
                own.finish(&mut self.sound)?;
                (false, false)
            }
            Kind::Pro(packets, own) => {
                let is_good = packets.finish(&mut self.sound, own)?;
                own.finish(&mut self.sound)?;
                (!is_good, own.is_partial())
            }
            Kind::Lossless(packets, own) => {
                (!packets.finish(&mut self.sound, own)?, own.is_partial())
            }
            Kind::Voice(own) => (!own.finish(&mut self.sound)?, own.is_partial()),
        };
        self.reset();
        Ok(Frame { samples: &self.sound, early: 0, is_damaged, is_partial })
    }

    /// Forgets all sound: for a packet that does not follow the last one.
    pub fn reset(&mut self) {
        match &mut self.own {
            Kind::Older(own) => own.reset(),
            Kind::Voice(own) => own.reset(),
            Kind::Pro(packets, own) => {
                packets.reset();
                own.reset();
            }
            Kind::Lossless(packets, own) => {
                packets.reset();
                own.reset();
            }
        }
    }
}

/// Makes a list as long as it is to be.
fn grow<T: Clone>(to: &mut Vec<T>, count: usize, own: T) -> Result<(), Error> {
    to.try_reserve(count.saturating_sub(to.len())).ok().ok_or(Error::OutOfMemory)?;
    to.resize(count, own);
    Ok(())
}

fn wide(own: usize) -> u64 {
    u64::try_from(own).unwrap_or(u64::MAX)
}

/// What is no number is not less than anything: it is silent.
#[inline]
fn heard(own: f32) -> f32 {
    if own.abs() < LOUDEST { own } else { 0.0 }
}

/// How a block begins where it has so many samples in common with the last: as a sine does.
fn rise(size: usize) -> Result<Vec<f32>, Error> {
    let mut own = Vec::new();
    grow(&mut own, size, 0.0)?;
    for (to, at) in own.iter_mut().zip(0..usize::MAX) {
        *to = single((PI / 2.0 * (real(at) + 0.5) / real(size)).sin());
    }
    Ok(own)
}
