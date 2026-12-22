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
//! Copied from <https://github.com/odclcslkrpb5k/mainsheet/blob/ef1998bbcdab5b9c58c600640dc524f044f2bb8c/crates/filters/src/lzw.rs>
//! (MIT, the same owner), and adapted (docs/provenance.md): a crate of its own, with its own
//! output and error types, and generalised from PDF's one variant to a [`Variant`]: the bit
//! order, the literal width and early change, so that GIF (least significant bit first, 2 to 8
//! literal bits, no early change) and TIFF use it as PDF does.
//!
//! LZW, for untrusted input (docs/plan.md §3). Codes start one bit wider than the literals and
//! grow to 12 bits. The first code past the literals clears the table, the next ends the data,
//! and new strings take codes from there up to 4096; a full table stays full (and its width 12)
//! until it is cleared.
//!
//! - Output is capped by the caller's `limit`; data that would exceed it stops there.
//! - Broken data keeps everything decoded before the break, and [`Decoded::problem`] says why.
//! - Memory is reserved with `try_reserve`, so an allocation failure is an error, not an abort.
//! - Work is linear in the input and output: each code writes one string of at most 4096 bytes,
//!   copied from where the output already holds it.

use std::fmt;

/// The most codes a table holds: 12-bit codes (ISO 32000-2 §7.4.4.2, `GIF89a` appendix F).
const MAX_CODES: usize = 4096;
/// The widest code, in bits.
const MAX_WIDTH: u32 = 12;

/// Which LZW: how codes are packed, how many literals there are, and when codes widen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Variant {
    /// Codes packed most significant bit first (PDF, TIFF); least significant first (GIF).
    pub msb_first: bool,
    /// Bits of a literal: codes `0..2^literal_bits` stand for themselves. 2 to 8.
    pub literal_bits: u8,
    /// Codes widen one code early (PDF's `EarlyChange` 1, the default, and TIFF).
    pub early_change: bool,
}

impl Variant {
    /// PDF's `LZWDecode` (ISO 32000-2 §7.4.4), with its `EarlyChange` parameter.
    #[must_use]
    pub const fn pdf(early_change: bool) -> Self {
        Self { msb_first: true, literal_bits: 8, early_change }
    }

    /// GIF's image data, whose LZW minimum code size is `min_code_size`: `None` outside 2 to 8.
    #[must_use]
    pub const fn gif(min_code_size: u8) -> Option<Self> {
        if min_code_size < 2 || min_code_size > 8 {
            return None;
        }
        Some(Self { msb_first: false, literal_bits: min_code_size, early_change: false })
    }

    /// The code that clears the table: the first past the literals.
    fn clear(self) -> u16 {
        1u16.checked_shl(u32::from(self.literal_bits.clamp(2, 8))).unwrap_or(256)
    }
}

/// Why decoding stopped before a clean end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The data ended without its end code; everything before it was kept.
    MissingEnd,
    /// A code that names no table entry, at this bit of the input.
    BadCode { at: usize },
    /// The output reached the caller's limit.
    OutputLimit { limit: usize },
    /// Memory for the output could not be reserved.
    AllocationFailed,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingEnd => f.write_str("the data ended without its end code"),
            Self::BadCode { at } => write!(f, "an invalid LZW code at bit {at}"),
            Self::OutputLimit { limit } => write!(f, "the output reached its limit of {limit}"),
            Self::AllocationFailed => f.write_str("memory for the output could not be reserved"),
        }
    }
}

impl std::error::Error for Error {}

/// The output of a decode: every byte decoded, and why decoding stopped early, if it did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    pub data: Vec<u8>,
    pub problem: Option<Error>,
}

/// A string of the table. Every string but a literal was written once already, when its code was
/// defined, so it is kept as a place in the output, not as a chain of codes to walk: writing it
/// costs its length and nothing more.
#[derive(Clone, Copy)]
struct Entry {
    /// Its first [`WORD`] bytes, the first in the low byte; zeros past its end.
    head: u64,
    /// Where it begins in the output (nothing for a literal, which `head` holds whole), and its
    /// length in the low [`LEN_BITS`] bits.
    place: u64,
}

/// The bytes of a string its entry holds itself.
const WORD: usize = 8;
/// Enough for the longest string: one byte more for each code of the table.
const LEN_BITS: u32 = 13;
/// The longest string copied a word at a time; a longer one is copied as one slice.
const SHORT: usize = 32;

impl Entry {
    const NONE: Self = Self { head: 0, place: 0 };

    fn new(head: u64, start: usize, len: usize) -> Self {
        let start = u64::try_from(start).unwrap_or(0).wrapping_shl(LEN_BITS);
        Self { head, place: start | u64::try_from(len).unwrap_or(0) }
    }

    #[inline]
    fn len(self) -> usize {
        usize::try_from(self.place & 1u64.wrapping_shl(LEN_BITS).wrapping_sub(1)).unwrap_or(0)
    }

    #[inline]
    fn start(self) -> usize {
        usize::try_from(self.place.wrapping_shr(LEN_BITS)).unwrap_or(usize::MAX)
    }

    /// This string, last written at `start`, extended by the byte `last`: which is what the
    /// output holds from there once the next string is written.
    #[inline]
    fn extended(self, start: usize, last: u8) -> Self {
        let len = self.len();
        let shift = u32::try_from(len.wrapping_mul(8)).unwrap_or(u32::MAX);
        let head = self.head | u64::from(last).checked_shl(shift).unwrap_or(0);
        Self::new(head, start, len.wrapping_add(1))
    }
}

/// Output capped at a limit, grown fallibly: a buffer zeroed ahead of the writing, and the
/// position written up to.
struct Output {
    buf: Vec<u8>,
    pos: usize,
    limit: usize,
}

impl Output {
    /// Appends `entry`'s string, as much of it as the limit allows; an error if not all of it fit.
    #[inline]
    fn string(&mut self, entry: Entry) -> Result<(), Error> {
        let len = entry.len();
        if len <= WORD
            && let Some(to) = self.buf.get_mut(self.pos..).and_then(<[u8]>::first_chunk_mut)
        {
            // Zeros past its end: the next string overwrites them, or `finish` cuts them.
            *to = entry.head.to_le_bytes();
            self.pos = self.pos.wrapping_add(len);
            return Ok(());
        }
        self.long(entry, len)
    }

    fn long(&mut self, entry: Entry, len: usize) -> Result<(), Error> {
        let fits = len.min(self.limit.saturating_sub(self.pos));
        let end = self.pos.saturating_add(fits);
        let ahead = end.saturating_add(WORD);
        if ahead > self.buf.len() && self.buf.len() < self.limit {
            let wanted = ahead.max(self.buf.len().saturating_mul(2)).max(1024).min(self.limit);
            let extra = wanted.saturating_sub(self.buf.len());
            self.buf.try_reserve(extra).map_err(|_ignored| Error::AllocationFailed)?;
            self.buf.resize(wanted, 0);
        }
        if len <= WORD {
            let to = self.buf.get_mut(self.pos..end).unwrap_or_default();
            for (to, from) in to.iter_mut().zip(entry.head.to_le_bytes()) {
                *to = from;
            }
        } else {
            self.copy(entry.start(), end, ahead);
        }
        self.pos = end;
        if fits < len { Err(Error::OutputLimit { limit: self.limit }) } else { Ok(()) }
    }

    /// Writes from `pos` to `end` what the output holds from `start`, which is a word or more
    /// back: a string longer than a word begins at least its length less one back.
    fn copy(&mut self, start: usize, end: usize, ahead: usize) {
        let len = end.saturating_sub(self.pos);
        if len <= SHORT && ahead <= self.buf.len() {
            let mut at = 0usize;
            while at < len {
                let Some((head, tail)) = self.buf.split_at_mut_checked(self.pos.saturating_add(at))
                else {
                    return;
                };
                let from = head.get(start.saturating_add(at)..).and_then(<[u8]>::first_chunk);
                let (Some(from), Some(to)) = (from, tail.first_chunk_mut::<WORD>()) else { return };
                *to = *from;
                at = at.saturating_add(WORD);
            }
            return;
        }
        // At most one byte of the string is not written yet when its copy begins: the last, which
        // is its first (the code being defined).
        let Some((head, tail)) = self.buf.split_at_mut_checked(self.pos) else { return };
        let from = head.get(start..).unwrap_or_default();
        let to = tail.get_mut(..len).unwrap_or_default();
        for (to, &from) in to.iter_mut().zip(from) {
            *to = from;
        }
        if let (Some(to), Some(&first)) = (to.get_mut(from.len()), from.first()) {
            *to = first;
        }
    }

    fn finish(mut self, problem: Option<Error>) -> Decoded {
        self.buf.truncate(self.pos);
        Decoded { data: self.buf, problem }
    }
}

/// A reader of variable-width codes, most (`MSB`) or least significant bit first.
struct Codes<'a, const MSB: bool> {
    input: &'a [u8],
    /// The next byte to read into `buf`.
    pos: usize,
    /// Bits read ahead, the next one highest (`MSB`) or lowest. Past `count` of them may be more,
    /// the same ones the next refill puts there again.
    buf: u64,
    count: u32,
}

impl<const MSB: bool> Codes<'_, MSB> {
    /// The next code of `width` bits (1 to 12), or `None` when the input has fewer left.
    #[inline]
    fn read(&mut self, width: u32) -> Option<u16> {
        if self.count < width {
            self.refill();
            if self.count < width {
                return None;
            }
        }
        let code = if MSB {
            let code = self.buf.wrapping_shr(64u32.wrapping_sub(width));
            self.buf = self.buf.wrapping_shl(width);
            code
        } else {
            let code = self.buf & 1u64.wrapping_shl(width).wrapping_sub(1);
            self.buf = self.buf.wrapping_shr(width);
            code
        };
        self.count = self.count.wrapping_sub(width);
        u16::try_from(code & 0xFFFF).ok()
    }

    /// Reads whole bytes until 56 bits or more are there, or the input ends.
    #[inline]
    fn refill(&mut self) {
        if let Some(&word) = self.input.get(self.pos..).and_then(<[u8]>::first_chunk) {
            self.buf |= if MSB {
                u64::from_be_bytes(word).wrapping_shr(self.count)
            } else {
                u64::from_le_bytes(word).wrapping_shl(self.count)
            };
            let bytes = 63u32.wrapping_sub(self.count) / 8;
            self.pos = self.pos.wrapping_add(usize::try_from(bytes).unwrap_or(0));
            // Every whole byte there was room for: 56 to 63 bits.
            self.count = (self.count % 8).wrapping_add(56);
            return;
        }
        while self.count < 56
            && let Some(&byte) = self.input.get(self.pos)
        {
            let byte = u64::from(byte);
            self.buf |= if MSB {
                byte.wrapping_shl(56u32.wrapping_sub(self.count))
            } else {
                byte.wrapping_shl(self.count)
            };
            self.pos = self.pos.wrapping_add(1);
            self.count = self.count.wrapping_add(8);
        }
    }

    /// Where the last code read, of `width` bits, began, in bits.
    fn last(&self, width: u32) -> usize {
        let ahead = usize::try_from(self.count.saturating_add(width)).unwrap_or(0);
        self.pos.saturating_mul(8).saturating_sub(ahead)
    }
}

/// Decodes LZW `input` of `variant`, keeping at most `limit` bytes of output.
#[must_use]
pub fn decode(input: &[u8], variant: Variant, limit: usize) -> Decoded {
    if variant.msb_first {
        run::<true>(input, variant, limit)
    } else {
        run::<false>(input, variant, limit)
    }
}

fn run<const MSB: bool>(input: &[u8], variant: Variant, limit: usize) -> Decoded {
    let mut out = Output { buf: Vec::new(), pos: 0, limit };
    let mut entries = Vec::new();
    if entries.try_reserve_exact(MAX_CODES).is_err() {
        return out.finish(Some(Error::AllocationFailed));
    }
    let clear = variant.clear();
    let early = u32::from(variant.early_change);
    let first_code = clear.saturating_add(2);
    let first_width = u32::from(variant.literal_bits.clamp(2, 8)).saturating_add(1);
    // As many entries as there are codes of the width reached, no more: a file may hold a great many
    // images of a pixel each, and clearing the whole table for each would cost far more than they do.
    entries.resize(codes_of(first_width), Entry::NONE);
    for (byte, entry) in (0..u64::from(clear)).zip(entries.iter_mut()) {
        *entry = Entry::new(byte, 0, 1);
    }
    // The next code to be defined, and the width of the one to be read.
    let (mut next, mut width) = (first_code, first_width);
    // The string written last, and where; none (of no length) after a clear code.
    let (mut previous, mut start) = (Entry::NONE, 0usize);
    let mut codes = Codes::<MSB> { input, pos: 0, buf: 0, count: 0 };
    loop {
        let Some(code) = codes.read(width) else {
            return out.finish(Some(Error::MissingEnd));
        };
        // The clear code is a power of two, and the end code the one after it.
        if code & !1 == clear {
            if code != clear {
                return out.finish(None);
            }
            (next, width) = (first_code, first_width);
            previous = Entry::NONE;
            continue;
        }
        let defined = previous.len() > 0;
        if code > next || (code == next && !defined) {
            return out.finish(Some(Error::BadCode { at: codes.last(width) }));
        }
        if defined && usize::from(next) < MAX_CODES {
            // The previous string plus the first byte of this one; when this one is the string
            // being defined (the KwKwK case), its first byte is the previous one's.
            let of = if code == next { previous } else { entry(&entries, code) };
            if let Some(slot) = entries.get_mut(usize::from(next)) {
                *slot = previous.extended(start, of.head.to_le_bytes()[0]);
            }
            next = next.wrapping_add(1);
            // Codes widen when the next one needs it.
            if u32::from(next).wrapping_add(early) >= 1u32.wrapping_shl(width) && width < MAX_WIDTH
            {
                width = width.wrapping_add(1);
                if entries.len() < codes_of(width) {
                    entries.resize(codes_of(width), Entry::NONE);
                }
            }
        }
        previous = entry(&entries, code);
        start = out.pos;
        if let Err(e) = out.string(previous) {
            return out.finish(Some(e));
        }
    }
}

/// How many codes there are of `width` bits, at most [`MAX_CODES`].
fn codes_of(width: u32) -> usize {
    1usize.wrapping_shl(width).min(MAX_CODES)
}

/// The entry of `code`.
#[inline]
fn entry(table: &[Entry], code: u16) -> Entry {
    table.get(usize::from(code)).copied().unwrap_or(Entry::NONE)
}
