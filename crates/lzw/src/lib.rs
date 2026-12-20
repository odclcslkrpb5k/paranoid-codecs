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
//! - Work is linear in the input and output: each code costs at most one string of at most
//!   4096 bytes (a longer chain would mean a cycle, and is refused), written to the output.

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

/// Output capped at a limit, grown fallibly.
struct Output {
    data: Vec<u8>,
    limit: usize,
}

impl Output {
    /// Appends as much of `bytes` as the limit allows; an error if not all of it fit.
    fn extend(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let room = self.limit.saturating_sub(self.data.len());
        let fits = bytes.get(..room).unwrap_or(bytes);
        let wanted = self.data.len().saturating_add(fits.len());
        if wanted > self.data.capacity() {
            let target =
                wanted.max(self.data.capacity().saturating_mul(2)).max(1024).min(self.limit);
            let extra = target.saturating_sub(self.data.len());
            self.data.try_reserve(extra).map_err(|_ignored| Error::AllocationFailed)?;
        }
        self.data.extend_from_slice(fits);
        if fits.len() < bytes.len() {
            Err(Error::OutputLimit { limit: self.limit })
        } else {
            Ok(())
        }
    }

    fn finish(self, problem: Option<Error>) -> Decoded {
        Decoded { data: self.data, problem }
    }
}

/// One table entry: the code of the string it extends (none for literals) and its last byte.
#[derive(Clone, Copy)]
struct Entry {
    prefix: Option<u16>,
    last: u8,
}

struct Table {
    entries: Vec<Entry>,
    width: u32,
    early: u16,
    clear: u16,
    initial_width: u32,
}

impl Table {
    fn new(variant: Variant) -> Self {
        let clear = variant.clear();
        let mut entries = Vec::with_capacity(MAX_CODES);
        entries
            .extend((0..clear).map(|c| Entry { prefix: None, last: u8::try_from(c).unwrap_or(0) }));
        // Placeholders for the clear and end codes: never valid string codes.
        entries.extend([Entry { prefix: None, last: 0 }; 2]);
        let initial_width = u32::from(variant.literal_bits.clamp(2, 8)).saturating_add(1);
        Self {
            entries,
            width: initial_width,
            early: u16::from(variant.early_change),
            clear,
            initial_width,
        }
    }

    fn end(&self) -> u16 {
        self.clear.saturating_add(1)
    }

    fn reset(&mut self) {
        self.entries.truncate(usize::from(self.clear.saturating_add(2)));
        self.width = self.initial_width;
    }

    fn next(&self) -> u16 {
        u16::try_from(self.entries.len()).unwrap_or(u16::MAX)
    }

    fn add(&mut self, prefix: u16, last: u8) {
        if self.entries.len() < MAX_CODES {
            self.entries.push(Entry { prefix: Some(prefix), last });
        }
        let threshold = 1u32.wrapping_shl(self.width);
        if u32::from(self.next().saturating_add(self.early)) >= threshold && self.width < MAX_WIDTH
        {
            self.width = self.width.saturating_add(1);
        }
    }

    /// Writes the string for `code` into `scratch`, in order. None for a code with no string.
    fn string(&self, code: u16, scratch: &mut Vec<u8>) -> Option<()> {
        scratch.clear();
        let mut at = Some(code);
        while let Some(c) = at {
            if c == self.clear || c == self.end() {
                return None;
            }
            let entry = self.entries.get(usize::from(c))?;
            scratch.push(entry.last);
            // A chain never exceeds the table size; a longer one would mean a cycle.
            if scratch.len() > MAX_CODES {
                return None;
            }
            at = entry.prefix;
        }
        scratch.reverse();
        Some(())
    }
}

/// A reader of variable-width codes, most or least significant bit first.
struct Codes<'a> {
    input: &'a [u8],
    msb_first: bool,
    pos: usize,
    buf: u32,
    count: u32,
    /// Bits consumed, for error positions.
    consumed: usize,
}

impl Codes<'_> {
    fn read(&mut self, width: u32) -> Option<u16> {
        while self.count < width {
            let byte = u32::from(*self.input.get(self.pos)?);
            self.pos = self.pos.saturating_add(1);
            if self.msb_first {
                self.buf = self.buf.wrapping_shl(8) | byte;
            } else {
                self.buf |= byte.wrapping_shl(self.count);
            }
            self.count = self.count.saturating_add(8);
        }
        let mask = 1u32.wrapping_shl(width).wrapping_sub(1);
        let code = if self.msb_first {
            let shift = self.count.saturating_sub(width);
            let code = self.buf.checked_shr(shift).unwrap_or(0) & mask;
            self.buf &= 1u32.wrapping_shl(shift).wrapping_sub(1);
            code
        } else {
            let code = self.buf & mask;
            self.buf = self.buf.checked_shr(width).unwrap_or(0);
            code
        };
        self.count = self.count.saturating_sub(width);
        self.consumed = self.consumed.saturating_add(usize::try_from(width).unwrap_or(0));
        u16::try_from(code).ok()
    }
}

/// Decodes LZW `input` of `variant`, keeping at most `limit` bytes of output.
#[must_use]
pub fn decode(input: &[u8], variant: Variant, limit: usize) -> Decoded {
    let mut out = Output { data: Vec::new(), limit };
    let mut table = Table::new(variant);
    let mut codes =
        Codes { input, msb_first: variant.msb_first, pos: 0, buf: 0, count: 0, consumed: 0 };
    let mut previous: Option<u16> = None;
    let mut string = Vec::with_capacity(MAX_CODES);
    let mut prior = Vec::with_capacity(MAX_CODES);
    loop {
        let at = codes.consumed;
        let Some(code) = codes.read(table.width) else {
            return out.finish(Some(Error::MissingEnd));
        };
        if code == table.clear {
            table.reset();
            previous = None;
            continue;
        }
        if code == table.end() {
            return out.finish(None);
        }
        let next = table.next();
        if code > next {
            return out.finish(Some(Error::BadCode { at }));
        }
        if code < next {
            if table.string(code, &mut string).is_none() {
                return out.finish(Some(Error::BadCode { at }));
            }
            if let (Some(p), Some(&first)) = (previous, string.first()) {
                table.add(p, first);
            }
        } else {
            // The code being defined (the KwKwK case): the previous string plus its own first
            // byte.
            let Some(p) = previous else { return out.finish(Some(Error::BadCode { at })) };
            if table.string(p, &mut prior).is_none() {
                return out.finish(Some(Error::BadCode { at }));
            }
            let Some(&first) = prior.first() else {
                return out.finish(Some(Error::BadCode { at }));
            };
            string.clear();
            string.extend_from_slice(&prior);
            string.push(first);
            table.add(p, first);
        }
        if let Err(e) = out.extend(&string) {
            return out.finish(Some(e));
        }
        previous = Some(code);
    }
}
