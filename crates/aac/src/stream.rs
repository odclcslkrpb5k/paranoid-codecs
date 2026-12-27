//! Streams that have frames one after the other, each with a head of its own: ADTS, as of files named `.aac` and of most broadcasts, and
//! LOAS (LATM), as of others (ISO/IEC 14496-3, 1.7 and 1.A.3).

use crate::bits::Bits;
use crate::config::Config;
use crate::{Decoder, Frame, OutOfMemory};

/// Bytes that tell where a frame of either kind ends.
const HEAD: usize = 7;
/// Bits of the head of an ADTS frame, and those of its sum.
const HEAD_BITS: usize = 56;
const SUM: usize = 16;

/// What frames that belong to the same stream have alike.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// ADTS: the sort of sound, the number of its rate, and that of its channels.
    Plain { object: u8, rate: usize, channels: u8 },
    /// LOAS, which tells of its sound inside.
    Wrapped,
}

/// The head of a frame.
#[derive(Clone, Copy, Debug)]
struct Head {
    kind: Kind,
    size: usize,
}

impl Head {
    fn read(bytes: &[u8]) -> Option<Self> {
        let mut bits = Bits::new(bytes);
        if bits.read(11) == 0x2B7 {
            let size = bits.count(13).saturating_add(3);
            return Some(Self { kind: Kind::Wrapped, size });
        }
        bits.at = 0;
        // (Twelve 1, a bit of no matter, and two 0.)
        if bits.read(15) & 0x7FFB != 0x7FF8 {
            return None;
        }
        bits.skip(1);
        let object = bits.small(2).saturating_add(1);
        let rate = bits.count(4);
        bits.skip(1);
        let channels = bits.small(3);
        bits.skip(4);
        let size = bits.count(13);
        let is_one = rate < 13 && size > HEAD;
        is_one.then_some(Self { kind: Kind::Plain { object, rate, channels }, size })
    }
}

/// What is left of a frame that has more than one part.
#[derive(Clone, Copy, Debug, Default)]
struct Parts {
    /// Where the next one begins, in bits from the frame's first.
    at: usize,
    left: usize,
}

/// How a LOAS frame's parts are told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Wrapping {
    config: Config,
    parts: usize,
    /// Bits of each part, if they are not told before it.
    bits: Option<usize>,
}

/// Decodes a stream of sound whose frames say themselves what they are. It takes some 100 KB, more for sound with high parts, and the
/// bytes that it was given and has not read yet.
#[derive(Clone, Debug, Default)]
pub struct Stream {
    /// Bytes that were given, how many of them are done with, and how many were given before them.
    bytes: Vec<u8>,
    from: usize,
    before: u64,
    is_last: bool,
    /// What the last frame was, if the next one is to follow it.
    kind: Option<Kind>,
    /// The frame that is being read, and what is left of it.
    size: usize,
    parts: Parts,
    wrapping: Option<Wrapping>,
    /// What the decoder was made for.
    config: Option<Config>,
    decoder: Option<Decoder>,
    skipped: u64,
}

impl Stream {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the next bytes of the stream, cut anywhere. (Those of frames that were not asked for yet are kept.)
    ///
    /// # Errors
    /// If there is no memory for them.
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), OutOfMemory> {
        let all = self.bytes.len();
        let left = all.saturating_sub(self.from);
        self.bytes.copy_within(self.from.min(all).., 0);
        self.bytes.truncate(left);
        self.before = self.before.saturating_add(u64::try_from(self.from).unwrap_or(u64::MAX));
        self.from = 0;
        self.bytes.try_reserve(bytes.len()).map_err(|_unavailable| OutOfMemory)?;
        self.bytes.extend_from_slice(bytes);
        self.is_last = false;
        Ok(())
    }

    /// No more bytes come: the last frame need not wait for one after it.
    pub fn finish(&mut self) {
        self.is_last = true;
    }

    /// Forgets all that it was given: what comes next is from another place. ([`Frame::at`] begins at 0 again.) What the stream has said
    /// of itself is kept, as broadcasts say it only from time to time.
    pub fn reset(&mut self) {
        self.bytes.clear();
        (self.from, self.before, self.is_last, self.kind) = (0, 0, false, None);
        (self.size, self.parts) = (0, Parts::default());
        if let Some(own) = &mut self.decoder {
            own.reset();
        }
    }

    /// How many frames were left out: of a kind that is not known, or before the stream said what it is.
    #[must_use]
    pub fn skipped(&self) -> u64 {
        self.skipped
    }

    /// The next frame, or `None` if it needs more bytes.
    ///
    /// # Errors
    /// If there is no memory for what it needs: it is left out then.
    pub fn frame(&mut self) -> Result<Option<Frame<'_>>, OutOfMemory> {
        loop {
            if self.parts.left == 0 {
                self.from = self.from.saturating_add(self.size).min(self.bytes.len());
                self.size = 0;
                let Some(head) = self.next() else { return Ok(None) };
                self.size = head.size;
                self.kind = Some(head.kind);
                if self.open(head.kind)?.is_none() {
                    self.parts.left = 0;
                    self.skipped = self.skipped.saturating_add(1);
                    continue;
                }
            }
            if self.read_part() {
                break;
            }
        }
        let at = self.before.saturating_add(u64::try_from(self.from).unwrap_or(u64::MAX));
        Ok(self.decoder.as_mut().map(|own| own.mix(at)))
    }

    /// Goes to where a frame begins of which all bytes are there.
    fn next(&mut self) -> Option<Head> {
        loop {
            let rest = self.bytes.get(self.from..).unwrap_or_default();
            if rest.len() < HEAD {
                return None;
            }
            let Some(head) = Head::read(rest) else {
                // (The next that can begin one: nothing else is of use here.)
                let more = rest.iter().skip(1).position(|own| matches!(own, 0xFF | 0x56));
                let skip = more.map_or(rest.len(), |own| own.saturating_add(1));
                self.from = self.from.saturating_add(skip);
                self.kind = None;
                continue;
            };
            let after = rest.get(head.size..);
            // Where none came before, what follows has to be one as well, as sound can look like a head.
            let next = after.filter(|own| own.len() >= HEAD);
            let is_one = match (self.kind == Some(head.kind), next, after) {
                (true, _, Some(_)) => true,
                (false, Some(next), _) => Head::read(next).is_some_and(|own| own.kind == head.kind),
                (false, None, Some(_)) if self.is_last => true,
                _ if self.is_last => false,
                _ => return None,
            };
            if is_one {
                return Some(head);
            }
            self.from = self.from.saturating_add(1);
            self.kind = None;
        }
    }

    /// Reads what a frame says of its sound, and makes a decoder for it, if there is none yet.
    fn open(&mut self, kind: Kind) -> Result<Option<()>, OutOfMemory> {
        let rest = self.bytes.get(self.from..).unwrap_or_default();
        let mut bits = Bits::new(rest.get(..self.size).unwrap_or(rest));
        let config = match kind {
            Kind::Plain { object, rate, channels } => {
                bits.skip(15);
                let has_sum = !bits.flag();
                bits.at = HEAD_BITS.saturating_sub(2);
                let count = bits.count(2).saturating_add(1);
                if has_sum {
                    // (Where the other parts begin is told as well, but they follow each other in any case.)
                    bits.skip(SUM.saturating_mul(count));
                }
                self.parts = Parts { at: bits.at, left: count };
                Config::plain(object, rate, channels)
            }
            Kind::Wrapped => {
                bits.skip(24);
                if !bits.flag() {
                    self.wrapping = Wrapping::read(&mut bits);
                }
                let count = self.wrapping.map_or(0, |own| own.parts);
                self.parts = Parts { at: bits.at, left: count };
                self.wrapping.filter(|_| !bits.is_over()).map(|own| own.config)
            }
        };
        let Some(config) = config else { return Ok(None) };
        if self.config != Some(config) || self.decoder.is_none() {
            (self.config, self.decoder) = (None, None);
            self.decoder = Some(Decoder::with(&config)?);
            self.config = Some(config);
        }
        Ok(Some(()))
    }

    /// Decodes a frame's next part, and returns whether there is one.
    fn read_part(&mut self) -> bool {
        let rest = self.bytes.get(self.from..).unwrap_or_default();
        let mut bits = Bits::new(rest.get(..self.size).unwrap_or(rest));
        bits.at = self.parts.at;
        self.parts.left = self.parts.left.saturating_sub(1);
        let Some(decoder) = &mut self.decoder else { return false };
        let is_plain = self.kind != Some(Kind::Wrapped);
        let is_whole = if is_plain {
            let is_whole = decoder.block(&mut bits);
            bits.align();
            let has_sum = rest.get(1).is_some_and(|own| own & 1 == 0);
            if has_sum && self.parts.left > 0 {
                bits.skip(SUM);
            }
            is_whole
        } else {
            let size = self.wrapping.and_then(|own| own.bits).unwrap_or_else(|| {
                let mut size = 0usize;
                loop {
                    let own = bits.count(8);
                    size = size.saturating_add(own);
                    if own != 255 {
                        break size.saturating_mul(8);
                    }
                }
            });
            let is_there = size <= bits.left();
            let mut own = bits.part(size);
            decoder.block(&mut own) && is_there
        };
        // (Where the next one begins is not known.)
        if !is_whole && is_plain {
            self.parts.left = 0;
        }
        self.parts.at = bits.at;
        true
    }
}

/// A number of one to four bytes, which are told first.
fn value(bits: &mut Bits<'_>) -> usize {
    let bytes = bits.small(2).saturating_add(1);
    bits.count(bytes.saturating_mul(8))
}

impl Wrapping {
    /// Reads a `StreamMuxConfig` (Table 1.42) of one sound.
    fn read(bits: &mut Bits<'_>) -> Option<Self> {
        let is_new = bits.flag();
        if is_new {
            // (There is no other kind of it yet.)
            if bits.flag() {
                return None;
            }
            value(bits);
        }
        let is_even = bits.flag();
        let parts = bits.count(6).saturating_add(1);
        let (programs, layers) = (bits.read(4), bits.read(3));
        if !is_even || programs > 0 || layers > 0 {
            return None;
        }
        let config = if is_new {
            let size = value(bits);
            Config::read(&mut bits.part(size), true)?
        } else {
            Config::read(bits, false)?
        };
        let size = match bits.read(3) {
            0 => {
                bits.skip(8);
                None
            }
            1 => Some(bits.count(9).saturating_add(20).saturating_mul(8)),
            _ => return None,
        };
        if bits.flag() {
            if is_new {
                value(bits);
            } else {
                while bits.flag() && !bits.is_over() {
                    bits.skip(8);
                }
                bits.skip(8);
            }
        }
        if bits.flag() {
            bits.skip(8);
        }
        Some(Self { config, parts, bits: size })
    }
}
