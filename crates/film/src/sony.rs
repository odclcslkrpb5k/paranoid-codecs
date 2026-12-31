//! What Sony's files say of their sound: `.aea`, which is that of a `MiniDisc`, and `.oma` or `.aa3`, which its players for memory had.
//!
//! Neither has a public description. What the heads mean was found by changing them and asking `FFmpeg` what it takes them for.

use crate::boxes::two;
use crate::entry::put;
use crate::note::{About, Head, Letters, Notes};
use crate::plain::{Rows, filled, numbers, same, track};
use crate::{Error, Track};

/// `.aea` begins so.
pub(crate) const DISC: [u8; 4] = [0, 8, 0, 0];
/// How long its head is, the sound coming next.
pub(crate) const HEAD: u64 = 2048;
/// As much of it says something: the number of channels is the last.
pub(crate) const NEEDED: usize = CHANNELS + 1;
/// Where its title is, how long that is at most, and where the number of channels.
const TITLE: usize = 4;
const LETTERS: usize = 256;
const CHANNELS: usize = 264;
/// Bytes of a channel's frame, of the first ATRAC; and the moments of sound in it.
const FIRST: u32 = 212;
const ONE: u32 = 512;
/// Moments of a frame of ATRAC3, and of `ATRAC3plus`.
pub(crate) const THREE: u32 = 1024;
pub(crate) const PLUS: u32 = 2048;
/// Rates of `.oma`, by their number.
const RATES: [u32; 5] = [32_000, 44_100, 48_000, 88_200, 96_000];
/// Channels of `ATRAC3plus` there, by their number.
const WAYS: [u32; 8] = [0, 1, 2, 3, 4, 6, 7, 8];
/// The numbers of WAV for ATRAC3, and for codecs that have a long name instead.
const NUMBER: u16 = 0x0270;
const LONG: u16 = 0xFFFE;

/// What a file says of its sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Told {
    codec: [u8; 4],
    rate: u32,
    channels: u32,
    /// Bytes of a frame of all channels, and its moments.
    size: u32,
    moments: u32,
    /// The channels are coded as a pair.
    is_pair: bool,
}

/// What `.aea` says, if this is one.
pub(crate) fn disc(own: &[u8]) -> Option<Told> {
    let channels = own.get(CHANNELS).copied().filter(|own| matches!(own, 1 | 2))?;
    let channels = u32::from(channels);
    own.starts_with(&DISC).then_some(Told {
        codec: *b"atr1",
        rate: 44_100,
        channels,
        size: channels.wrapping_mul(FIRST),
        moments: ONE,
        is_pair: false,
    })
}

/// Its title.
pub(crate) fn title(to: &mut Notes, own: &[u8]) -> Result<(), Error> {
    let own = own.get(TITLE..).unwrap_or_default();
    let text = filled(own.get(..LETTERS).unwrap_or(own));
    to.text(&Head::new(About::Film, "title"), text, Letters::Latin)
}

/// What the head of `.oma` says.
pub(crate) fn file(own: &[u8]) -> Option<Told> {
    let [kind, a, b, c] = *own.get(32..)?.first_chunk()?;
    let all = u32::from_be_bytes([0, a, b, c]);
    let of = |shift: u32| usize::try_from(all.wrapping_shr(shift) & 7).unwrap_or(0);
    let rate = RATES.get(of(13)).copied();
    let units = all & 0x3FF;
    let plain = Told {
        codec: *b"atr3",
        rate: 44_100,
        channels: 2,
        size: units.wrapping_mul(8),
        moments: THREE,
        is_pair: all & 0x2_0000 != 0,
    };
    // (Neither -1 nor -128: it is encrypted, for one player.)
    if !matches!(two(own, 6)?, 0xFFFF | 0xFF80) {
        return Some(Told { codec: *b"enca", size: 0, ..plain });
    }
    Some(match kind {
        0 => Told { rate: rate?, ..plain },
        1 => Told {
            codec: *b"at3p",
            rate: rate?,
            channels: *WAYS.get(of(10))?,
            size: units.wrapping_add(1).wrapping_mul(8),
            moments: PLUS,
            is_pair: false,
        },
        // (Their frames say it themselves.)
        2 => Told { codec: *b"mp4a", size: 0, ..plain },
        3 => Told { codec: *b"mpga", size: 0, ..plain },
        4 => Told { codec: *b"ipcm", size: 4, moments: 1, ..plain },
        // (Such as those that lose nothing.)
        _ => Told { codec: *b"????", size: 0, ..plain },
    })
}

impl Told {
    /// The track, and how its samples lie. It is set up as in WAV, whatever file it was in.
    pub(crate) fn track(self) -> Result<(Track, Rows), Error> {
        let Self { codec, rate, channels, size, moments, is_pair } = self;
        let is_plain = codec == *b"ipcm";
        let told = track(codec, (rate, channels, if is_plain { 16 } else { 0 }));
        let mut track = told.ok_or(Error::Invalid("sound without channels"))?;
        if is_plain {
            numbers(&mut track, 2, false)?;
        } else if size > 0 {
            let is_three = codec == *b"atr3";
            let number = if is_three { NUMBER } else { LONG };
            let every = u64::from(rate).saturating_mul(size.into());
            let every = every.checked_div(moments.into()).unwrap_or(0);
            let every = u32::try_from(every).unwrap_or(0);
            let half = |own: u32| u16::try_from(own & 0xFFFF).unwrap_or(0);
            let (more, pair) = (if is_three { 14 } else { 0 }, u16::from(is_pair));
            // (As all have it in WAV, and then what only ATRAC3 has.)
            let all: [u16; 16] = [
                number,
                half(channels),
                half(rate),
                half(rate.wrapping_shr(16)),
                half(every),
                half(every.wrapping_shr(16)),
                half(size),
                0,
                more,
                1,
                half(rate),
                half(rate.wrapping_shr(16)),
                pair,
                pair,
                1,
                0,
            ];
            let all = all.map(u16::to_le_bytes);
            let own = all.as_flattened();
            put(&mut track, *b"priv", if is_three { own } else { own.get(..18).unwrap_or(own) })?;
        }
        Ok((track, same(size, moments)))
    }
}
