//! Shorten: one stream of bits, with the head of a WAV or AIFF file in it, which says what the sound is.

use crate::note::Notes;
use crate::plain::Plain;
use crate::{Error, Sound, Track};

/// The longest head of the first file, as `paranoid-shorten` has it.
const HEAD: u32 = 16_384;
/// So much silence comes after that head, for a reader that looks at how the sound begins.
const SILENCE: usize = 64;

/// Whether a file begins so.
pub(crate) fn is_one(own: &[u8]) -> bool {
    own.starts_with(b"ajkg")
}

/// Bits, the first of each byte first.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<u32> {
        let own = self.data.get(self.at.wrapping_shr(3))?;
        let [low, ..] = self.at.to_le_bytes();
        self.at = self.at.saturating_add(1);
        Some(u32::from(own.wrapping_shl(u32::from(low & 7)).wrapping_shr(7)))
    }

    /// A number: how many zeros there are before a one says what is above its lowest bits.
    fn number(&mut self, low: u32) -> Option<u32> {
        let mut own = 0u32;
        while self.bit()? == 0 {
            own = own.checked_add(1).filter(|own| *own <= HEAD)?;
        }
        for _ in 0..low {
            own = own.wrapping_shl(1) | self.bit()?;
        }
        Some(own)
    }

    /// One whose count of lowest bits is told before it, but for the first version.
    fn told(&mut self, version: u8, low: u32) -> Option<u32> {
        let low = if version == 0 { low } else { self.number(2)? };
        self.number(Some(low).filter(|own| *own < 16)?)
    }
}

/// The head of the first file, with some silence; and how many channels there are. `None` if it is not all there, or no such thing.
fn first(own: &[u8]) -> Option<(Vec<u8>, u32)> {
    let (_, [version, rest @ ..]) = own.split_first_chunk::<4>()? else { return None };
    let version = Some(*version).filter(|own| *own < 4)?;
    let mut bits = Bits { data: rest, at: 0 };
    let _form = bits.told(version, 4)?;
    let channels = bits.told(version, 0)?;
    if version > 0 {
        // How long a block is, and two more for its decoder; and bytes that say nothing.
        for low in [8, 2, 0] {
            bits.told(version, low)?;
        }
        for _ in 0..bits.told(version, 1)? {
            bits.number(7)?;
        }
    }
    let is_plain = bits.number(2)? == 9;
    let long = bits.number(5).filter(|own| is_plain && *own <= HEAD)?;
    let mut head = Vec::new();
    head.try_reserve(usize::try_from(long).ok()?.saturating_add(SILENCE)).ok()?;
    for _ in 0..long {
        let [low, ..] = bits.number(8)?.to_le_bytes();
        head.push(low);
    }
    head.extend_from_slice(&[0; SILENCE]);
    Some((head, channels))
}

/// What the sound is, how many samples each channel has, or 0 if that is not known, and what else the first file said.
pub(crate) fn head(own: &[u8], room: usize) -> Option<(Sound, i64, Notes)> {
    let (own, channels) = first(own)?;
    let mut plain = Plain::new(&own, room)?;
    let mut tracks: Vec<Track> = Vec::new();
    // (As long as a file can be: that more is wanted is no matter once it is known what the sound is.)
    let read: Result<_, Error> = plain.read((0, &own), u32::MAX.into(), &mut tracks);
    read.ok()?;
    let track = tracks.first()?;
    let sound = track.sound.filter(|own| own.channels == channels && matches!(own.bits, 8 | 16))?;
    // (Who wrote it before the end was known said nothing, or as much as there can be.)
    let bytes = i64::from(sound.bits.wrapping_shr(3)).saturating_mul(channels.into());
    let most = i64::from(u32::MAX).wrapping_sub(HEAD.into()).checked_div(bytes)?;
    let all = track.ends.filter(|own| *own < most).unwrap_or(0);
    Some((sound, all, plain.notes))
}
