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
//! - Work is linear in the input and output: each code writes one string of at most 4096 bytes
//!   straight into the output, back to front along its chain (each entry knows its length and
//!   first byte, and extends an earlier one, so chains are short and never loop).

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

/// One table entry: the code of the string it extends (none for literals), its last byte, its
/// first byte, and its length (0 for the clear and end codes, which have no string).
#[derive(Clone, Copy)]
struct Entry {
    prefix: Option<u16>,
    last: u8,
    first: u8,
    len: u16,
}

struct Table {
    entries: Vec<Entry>,
    width: u32,
    early: u16,
    clear: u16,
    initial_width: u32,
}

impl Table {
    fn new(variant: Variant) -> Result<Self, Error> {
        let clear = variant.clear();
        let mut entries = Vec::new();
        entries.try_reserve_exact(MAX_CODES).map_err(|_ignored| Error::AllocationFailed)?;
        entries.extend((0..clear).map(|c| {
            let byte = u8::try_from(c).unwrap_or(0);
            Entry { prefix: None, last: byte, first: byte, len: 1 }
        }));
        // Placeholders for the clear and end codes: never valid string codes.
        entries.extend([Entry { prefix: None, last: 0, first: 0, len: 0 }; 2]);
        let initial_width = u32::from(variant.literal_bits.clamp(2, 8)).saturating_add(1);
        Ok(Self {
            entries,
            width: initial_width,
            early: u16::from(variant.early_change),
            clear,
            initial_width,
        })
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

    /// Adds the string of `prefix` extended by `last`, and widens codes when the next one needs
    /// it. A string is at most one byte longer than its prefix, and the prefix is an earlier
    /// entry: no chain is longer than the table, and none loops.
    fn add(&mut self, prefix: u16, last: u8) {
        if self.entries.len() < MAX_CODES
            && let Some(&p) = self.entries.get(usize::from(prefix))
        {
            let len = p.len.saturating_add(1);
            self.entries.push(Entry { prefix: Some(prefix), last, first: p.first, len });
        }
        let threshold = 1u32.wrapping_shl(self.width);
        if u32::from(self.next().saturating_add(self.early)) >= threshold && self.width < MAX_WIDTH
        {
            self.width = self.width.saturating_add(1);
        }
    }
}

/// Output capped at a limit, grown fallibly.
struct Output {
    data: Vec<u8>,
    limit: usize,
}

impl Output {
    /// Appends the string of `code`, written from its last byte back along its chain, as much
    /// of it as the limit allows; an error if not all of it fit, or if `code` has no string.
    fn string(&mut self, table: &Table, code: u16, at: usize) -> Result<(), Error> {
        let entry = table.entries.get(usize::from(code)).ok_or(Error::BadCode { at })?;
        if entry.len == 0 {
            return Err(Error::BadCode { at });
        }
        // A literal, with room already reserved: one byte, pushed.
        if entry.len == 1 && self.data.len() < self.data.capacity() && self.data.len() < self.limit
        {
            self.data.push(entry.last);
            return Ok(());
        }
        let len = usize::from(entry.len);
        let room = self.limit.saturating_sub(self.data.len());
        let fits = len.min(room);
        let start = self.data.len();
        let wanted = start.saturating_add(fits);
        if wanted > self.data.capacity() {
            let target =
                wanted.max(self.data.capacity().saturating_mul(2)).max(1024).min(self.limit);
            let extra = target.saturating_sub(start);
            self.data.try_reserve(extra).map_err(|_ignored| Error::AllocationFailed)?;
        }
        self.data.resize(wanted, 0);
        let written = self.data.get_mut(start..).unwrap_or_default();
        // Positions len - 1 down to 0; those past what fits are walked, not written.
        let mut position = len;
        let mut walk = Some(code);
        while let Some(c) = walk {
            let Some(e) = table.entries.get(usize::from(c)) else { break };
            position = position.saturating_sub(1);
            if let Some(slot) = written.get_mut(position) {
                *slot = e.last;
            }
            walk = e.prefix;
        }
        if fits < len { Err(Error::OutputLimit { limit: self.limit }) } else { Ok(()) }
    }

    fn finish(self, problem: Option<Error>) -> Decoded {
        Decoded { data: self.data, problem }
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
    let mut table = match Table::new(variant) {
        Ok(table) => table,
        Err(e) => return out.finish(Some(e)),
    };
    let mut codes =
        Codes { input, msb_first: variant.msb_first, pos: 0, buf: 0, count: 0, consumed: 0 };
    let mut previous: Option<u16> = None;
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
            let first = table.entries.get(usize::from(code)).map(|e| e.first);
            if let Err(e) = out.string(&table, code, at) {
                return out.finish(Some(e));
            }
            if let (Some(p), Some(first)) = (previous, first) {
                table.add(p, first);
            }
        } else {
            // The code being defined (the KwKwK case): the previous string plus its own first
            // byte, added first and then written like any other.
            let Some(p) = previous else { return out.finish(Some(Error::BadCode { at })) };
            let Some(first) = table.entries.get(usize::from(p)).map(|e| e.first) else {
                return out.finish(Some(Error::BadCode { at }));
            };
            table.add(p, first);
            if let Err(e) = out.string(&table, code, at) {
                return out.finish(Some(e));
            }
        }
        previous = Some(code);
    }
}
