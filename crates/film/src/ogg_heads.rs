//! What the codecs' own packets say that lie in Ogg: what a stream is, and how long each packet is.

use crate::entry::put;
use crate::note::{About, Head, Letters, Notes};
use crate::ogg::FIRST;
use crate::{Crop, Error, Kind, Sound, Track};

/// The most comments that are read.
const COMMENTS: usize = 4096;
/// Vorbis' modes: the most there are, and bits of each: whether its block is long, two numbers that are 0, and one more.
const MODES: u32 = 64;
const MODE: usize = 1 + 16 + 16 + 8;

/// What a stream has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Codec {
    Vorbis,
    Opus,
    Flac,
    Speex,
    Theora,
    Unknown,
}

/// What is known of a stream's packets.
#[derive(Debug, Clone)]
pub(crate) struct Known {
    pub(crate) codec: Codec,
    /// Packets before the first with sound or a picture; 0 if they tell themselves.
    heads: usize,
    /// Samples at the beginning that are not to be heard.
    pub(crate) before: u16,
    /// Vorbis: samples of a short block and of a long one, and which modes have which: a bit for each. And of the block before.
    blocks: [u32; 2],
    modes: (u32, u64),
    last: Option<u32>,
    /// Speex: samples of a packet.
    long: u32,
    /// Theora: bits of a time that count pictures from the last whole one on; and what is added to its count to have that of all until then.
    shift: u32,
    more: i64,
}

fn two(own: &[u8], at: usize) -> Option<u32> {
    own.get(at..)?.first_chunk().map(|own| u16::from_be_bytes(*own).into())
}

fn low_four(own: &[u8], at: usize) -> Option<u32> {
    own.get(at..)?.first_chunk().map(|own| u32::from_le_bytes(*own))
}

fn four(own: &[u8], at: usize) -> Option<u32> {
    own.get(at..)?.first_chunk().map(|own| u32::from_be_bytes(*own))
}

fn three(own: &[u8], at: usize) -> Option<u32> {
    own.get(at..)?
        .first_chunk()
        .map(|own: &[u8; 3]| u32::from_be_bytes([0, own[0], own[1], own[2]]))
}

/// A bit of what Vorbis writes, the lowest of a byte first.
fn bit(own: &[u8], at: usize) -> u32 {
    let byte = own.get(at.wrapping_shr(3)).copied().unwrap_or(0);
    u32::from(byte).wrapping_shr(u32::try_from(at & 7).unwrap_or(0)) & 1
}

fn bits(own: &[u8], at: usize, count: usize) -> u32 {
    (0..count).rev().fold(0, |all, one| all.wrapping_shl(1) | bit(own, at.saturating_add(one)))
}

/// Which of Vorbis' modes have a long block, from the end of its third packet, where they lie (Vorbis I, 4.2.4): how many bits tell a mode, and a
/// bit for each. They are found from the end on, as all before them would have to be read otherwise: each has 32 bits that are 0, and before the
/// first is how many there are.
fn modes(own: &[u8]) -> Option<(u32, u64)> {
    // Its last bit is 1, and after it there are zeros.
    let mut end = own.len().checked_mul(8)?;
    while bit(own, end.checked_sub(1)?) == 0 {
        end = end.checked_sub(1)?;
    }
    end = end.checked_sub(1)?;
    let (mut found, mut long) = (None, 0u64);
    for count in 1..=MODES {
        let Some(at) = end.checked_sub(MODE).filter(|own| *own >= 6) else { break };
        if bits(own, at.saturating_add(1), 32) != 0 {
            break;
        }
        long = long.wrapping_shl(1) | u64::from(bit(own, at));
        if bits(own, at.saturating_sub(6), 6) == count.wrapping_sub(1) {
            found = Some((32u32.wrapping_sub(count.wrapping_sub(1).leading_zeros()), long));
        }
        end = at;
    }
    found
}

impl Known {
    /// By the first packet of a stream.
    pub(crate) fn new(first: &[u8]) -> Self {
        let mut own = Self {
            codec: Codec::Unknown,
            heads: 0,
            before: 0,
            blocks: [0; 2],
            modes: (0, 0),
            last: None,
            long: 0,
            shift: 0,
            more: 0,
        };
        let known = if first.starts_with(b"\x01vorbis") {
            own.vorbis(first)
        } else if first.starts_with(b"OpusHead") {
            own.opus(first)
        } else if first.starts_with(b"\x7FFLAC\x01") && first.get(9..13) == Some(b"fLaC") {
            // (How many come after it, or 0 where that was not known.)
            let more = usize::try_from(two(first, 7).unwrap_or(0)).unwrap_or(0);
            own.heads = if more > 0 { more.saturating_add(1) } else { 0 };
            Some(Codec::Flac)
        } else if first.starts_with(b"Speex   ") {
            own.speex(first)
        } else if first.starts_with(b"\x80theora") {
            own.theora(first)
        } else {
            None
        };
        own.codec = known.unwrap_or(Codec::Unknown);
        own
    }

    fn vorbis(&mut self, first: &[u8]) -> Option<Codec> {
        let own = *first.get(28)?;
        let block = |own: u8| Some(own).filter(|own| (6..=13).contains(own)).map(|own| 1 << own);
        self.blocks = [block(own & 15)?, block(own.wrapping_shr(4))?];
        self.heads = 3;
        Some(Codec::Vorbis)
    }

    fn opus(&mut self, first: &[u8]) -> Option<Codec> {
        self.before = u16::from_le_bytes(*first.get(10..)?.first_chunk()?);
        self.heads = 2;
        Some(Codec::Opus)
    }

    fn speex(&mut self, first: &[u8]) -> Option<Codec> {
        let each = low_four(first, 56)?.checked_mul(low_four(first, 64)?.max(1))?;
        self.long = Some(each).filter(|own| *own <= 1 << 16)?;
        // (Two, and others that it tells of.)
        let more = usize::try_from(low_four(first, 68)?).ok().filter(|own| *own < 16)?;
        self.heads = more.saturating_add(2);
        Some(Codec::Speex)
    }

    fn theora(&mut self, first: &[u8]) -> Option<Codec> {
        let version = three(first, 7).filter(|own| own.wrapping_shr(8) == 0x0302)?;
        self.shift = two(first, 40)?.wrapping_shr(5) & 31;
        // (Since 3.2.1 the first picture has the number 1.)
        self.more = i64::from(version.to_be_bytes()[3] == 0);
        self.heads = 3;
        Some(Codec::Theora)
    }

    /// Whether a packet that begins so is one of the first, before any sound or picture, and not the first of those.
    pub(crate) fn is_head(&self, first: &[u8; FIRST], before: usize) -> bool {
        match self.codec {
            // (Its blocks begin with 14 bits that are 1.)
            Codec::Flac => first[0] != 0xFF,
            Codec::Vorbis | Codec::Opus | Codec::Speex | Codec::Theora => before < self.heads,
            Codec::Unknown => false,
        }
    }

    pub(crate) fn is_done(&self, count: usize) -> bool {
        self.heads > 0 && count >= self.heads
    }

    /// The track that a stream is, by its first packets; `None` if they make no sense.
    pub(crate) fn track(&mut self, kept: &[u8], sizes: &[usize]) -> Result<Option<Track>, Error> {
        let first = kept.get(..sizes.first().copied().unwrap_or(0)).unwrap_or_default();
        match self.codec {
            Codec::Vorbis => {
                self.modes = modes(kept).unwrap_or((0, 0));
                let rate = low_four(first, 12).unwrap_or(0);
                let channels = first.get(11).copied().unwrap_or(0);
                laced(sound(*b"vorb", (rate, channels.into(), 0)), kept, sizes)
            }
            Codec::Opus => {
                let channels = first.get(9).copied().unwrap_or(0);
                let Some(mut track) = sound(*b"Opus", (48_000, channels.into(), 0)) else {
                    return Ok(None);
                };
                put(&mut track, *b"dOps", first)?;
                Ok(Some(track))
            }
            Codec::Flac => {
                // STREAMINFO: 34 bytes after four of its own head.
                let Some(own) = first.get(17..51) else { return Ok(None) };
                let packed = four(own, 10).unwrap_or(0);
                let (rate, channels) = (packed.wrapping_shr(12), packed.wrapping_shr(9) & 7);
                let depth = (packed.wrapping_shr(4) & 31).wrapping_add(1);
                let Some(mut track) = sound(*b"fLaC", (rate, channels.wrapping_add(1), depth))
                else {
                    return Ok(None);
                };
                let mut all = [0u8; 42];
                // (Version 0, and then the block, which is the last here.)
                for (to, own) in all.iter_mut().zip([0, 0, 0, 0, 0x80, 0, 0, 34].iter().chain(own))
                {
                    *to = *own;
                }
                put(&mut track, *b"dfLa", &all)?;
                Ok(Some(track))
            }
            Codec::Speex => {
                let rate = low_four(first, 36).unwrap_or(0);
                let own = sound(*b"spex", (rate, low_four(first, 48).unwrap_or(1), 0));
                let Some(mut track) = own else { return Ok(None) };
                put(&mut track, *b"priv", first)?;
                Ok(Some(track))
            }
            Codec::Theora => laced(theora(first), kept, sizes),
            Codec::Unknown => Ok(None),
        }
    }

    /// How long a packet is that begins so, in the units of its track.
    pub(crate) fn long(&mut self, first: &[u8]) -> u32 {
        match self.codec {
            Codec::Vorbis => {
                // (After a bit that is 0: that it is sound.)
                let mode = bits(first, 1, usize::try_from(self.modes.0).unwrap_or(0));
                let is_long = self.modes.1.wrapping_shr(mode) & 1 == 1;
                let own = if is_long { self.blocks[1] } else { self.blocks[0] };
                let last = self.last.replace(own);
                last.map_or(0, |last| last.wrapping_shr(2).wrapping_add(own.wrapping_shr(2)))
            }
            Codec::Opus => opus(first),
            Codec::Flac => flac(first).unwrap_or(0),
            Codec::Speex => self.long,
            Codec::Theora => 1,
            Codec::Unknown => 0,
        }
    }

    /// When a page ends that says this, in the units of its track.
    pub(crate) fn time(&self, until: i64) -> Option<i64> {
        if self.codec != Codec::Theora {
            return Some(until);
        }
        let after = until & 1i64.wrapping_shl(self.shift).wrapping_sub(1);
        until.wrapping_shr(self.shift).checked_add(after)?.checked_add(self.more)
    }

    /// The same, for a stream that is read from its middle on.
    pub(crate) fn again(&self) -> Self {
        Self { last: None, ..self.clone() }
    }

    /// The last picture that is whole, by when a page says that it ends: when that one ends.
    pub(crate) fn key(&self, until: i64) -> Option<i64> {
        (self.codec == Codec::Theora)
            .then(|| until.wrapping_shr(self.shift).saturating_add(self.more))
    }

    /// Whether decoding can begin with a packet.
    pub(crate) fn begins(&self, first: [u8; FIRST], size: usize) -> bool {
        // (A picture that is whole has the second bit 0. An empty one is the last again.)
        self.codec != Codec::Theora || size > 0 && first[0] & 0x40 == 0
    }
}

/// Samples of a packet of Opus (RFC 6716, 3.1).
fn opus(first: &[u8]) -> u32 {
    let own = first.first().copied().unwrap_or(0);
    let kind = own.wrapping_shr(3);
    let each = match (kind, kind & 3) {
        (0..=11, 3) => 2880,
        (0..=11, own) => 480u32.wrapping_shl(own.into()),
        (12..=15, own) => 480u32.wrapping_shl(u32::from(own) & 1),
        (_, own) => 120u32.wrapping_shl(own.into()),
    };
    let count = match own & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => first.get(1).map_or(0, |own| own & 63).into(),
    };
    // (120 ms at the most.)
    each.wrapping_mul(count).min(5760)
}

/// Samples of a frame of FLAC (RFC 9639, 9.1).
fn flac(first: &[u8]) -> Option<u32> {
    let own = u32::from(first.get(2)?.wrapping_shr(4));
    Some(match own {
        1 => 192,
        2..=5 => 576u32.wrapping_shl(own.wrapping_sub(2)),
        6 | 7 => {
            // It is told after the frame's number, whose first byte says how many it has.
            let ones = usize::try_from(first.get(4)?.leading_ones()).ok()?;
            let at = ones.max(1).checked_add(4)?;
            let told = if own == 6 { u32::from(*first.get(at)?) } else { two(first, at)? };
            told.wrapping_add(1)
        }
        8..=15 => 256u32.wrapping_shl(own.wrapping_sub(8)),
        _ => return None,
    })
}

/// A track of sound, if it has a rate and channels.
fn sound(codec: [u8; 4], (rate, channels, bits): (u32, u32, u32)) -> Option<Track> {
    if rate == 0 || channels == 0 || channels > 255 {
        return None;
    }
    let mut track = Track::new(Kind::Sound, codec, (0, 0), (rate, 1));
    track.sound = Some(Sound { channels, rate, bits });
    Some(track)
}

/// A track of pictures, by its first packet (Theora, 6.2).
fn theora(first: &[u8]) -> Option<Track> {
    let size = (two(first, 10)?.wrapping_mul(16), two(first, 12)?.wrapping_mul(16));
    let seen = (three(first, 14)?, three(first, 17)?);
    let [x, y] = *first.get(20..)?.first_chunk()?;
    let second = (four(first, 22)?, four(first, 26)?);
    if [size.0, size.1, seen.0, seen.1, second.0, second.1].contains(&0) {
        return None;
    }
    let mut track = Track::new(Kind::Picture, *b"theo", size, second);
    let pixel = (three(first, 30)?, three(first, 33)?);
    if pixel.0 > 0 && pixel.1 > 0 {
        track.pixel = pixel;
    }
    if seen != size {
        // (It counts from below.)
        let y = size.1.checked_sub(seen.1)?.checked_sub(y.into())?;
        size.0.checked_sub(seen.0)?.checked_sub(x.into())?;
        track.crop = Some(Crop { x: x.into(), y, width: seen.0, height: seen.1 });
    }
    Some(track)
}

/// Adds the three first packets as Matroska has them: how many there are after the first, how long all but the last are, and then all.
fn laced(track: Option<Track>, kept: &[u8], sizes: &[usize]) -> Result<Option<Track>, Error> {
    let (Some(mut track), &[one, two, _]) = (track, sizes) else { return Ok(None) };
    let mut own = Vec::new();
    let more = one.wrapping_div(255).saturating_add(two.wrapping_div(255)).saturating_add(3);
    own.try_reserve_exact(kept.len().saturating_add(more))
        .map_err(|_unavailable| Error::OutOfMemory)?;
    own.push(2);
    for size in [one, two] {
        own.extend(std::iter::repeat_n(255, size.wrapping_div(255)));
        own.push(u8::try_from(size.wrapping_rem(255)).unwrap_or(0));
    }
    own.extend_from_slice(kept);
    put(&mut track, *b"priv", &own)?;
    Ok(Some(track))
}

/// A text with its length before it.
fn text_of(own: &[u8]) -> Option<&[u8]> {
    let size = usize::try_from(low_four(own, 0)?).ok()?;
    own.get(4..)?.get(..size)
}

/// Reads the comments of a stream: who wrote it, and then `NAME=text` each, with its length before it.
pub(crate) fn comments(to: &mut Notes, about: About, own: &[u8]) -> Result<(), Error> {
    let Some(vendor) = text_of(own) else { return Ok(()) };
    to.text(&Head::new(about, "vendor"), vendor, Letters::Utf8)?;
    let Some(after) = own.get(vendor.len().saturating_add(4)..) else { return Ok(()) };
    let count = usize::try_from(low_four(after, 0).unwrap_or(0)).unwrap_or(0);
    let mut rest = after.get(4..).unwrap_or_default();
    for _ in 0..count.min(COMMENTS) {
        let Some(own) = text_of(rest) else { break };
        rest = rest.get(own.len().saturating_add(4)..).unwrap_or_default();
        comment(to, about, own)?;
    }
    Ok(())
}

/// One of these.
pub(crate) fn comment(to: &mut Notes, about: About, own: &[u8]) -> Result<(), Error> {
    let end = own.iter().position(|own| *own == b'=');
    let Some((name, text)) = end.and_then(|end| own.split_at_checked(end)) else { return Ok(()) };
    let Ok(name) = std::str::from_utf8(name) else { return Ok(()) };
    // (Pictures are written as letters here, which nobody reads as such.)
    if name.eq_ignore_ascii_case("METADATA_BLOCK_PICTURE") {
        to.left_out = to.left_out.saturating_add(1);
        return Ok(());
    }
    to.text(&Head::new(about, name), text.get(1..).unwrap_or_default(), Letters::Utf8)
}
