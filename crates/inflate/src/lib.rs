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
//! Copied from <https://github.com/odclcslkrpb5k/mainsheet/blob/ef1998bbcdab5b9c58c600640dc524f044f2bb8c/crates/flate/src/lib.rs>
//! (MIT, the same owner), and adapted (docs/provenance.md): the crate renamed; its documentation
//! made general (any caller, not only PDF).
//!
//! Inflate (RFC 1951) and the zlib wrapper (RFC 1950), written for untrusted input
//! (docs/plan.md §3).
//!
//! - Output is capped by the caller's `limit`; a stream that would exceed it stops there.
//! - A broken stream keeps everything decoded before the break: streams are often truncated or
//!   carry a wrong checksum, and readers show what decodes. [`Decoded::problem`] says why it
//!   stopped, if it did not end cleanly.
//! - Memory is reserved with `try_reserve`, so an allocation failure is an error, not an abort.
//!
//! Huffman codes of up to 10 bits are decoded through a 1024-entry table, by a fast loop while
//! the input and output have room and a checked step otherwise; longer codes canonically, bit by
//! bit. Table building is cheap and fixed in cost, so no stream can buy work out of proportion to
//! its size.

mod crc;

pub use crc::crc32;
use std::fmt;

/// Why decoding stopped before a clean end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The input ended inside the stream.
    Truncated,
    /// A block header named block type 3, which does not exist.
    BadBlockType,
    /// A stored block's length and its complement disagree.
    StoredLengthMismatch,
    /// The code lengths describe no valid Huffman code (over-subscribed, or a repeat with
    /// nothing to repeat, or more lengths than symbols).
    BadCodeLengths,
    /// The input holds a bit pattern that no symbol has, or a symbol outside the alphabet.
    BadSymbol,
    /// A back-reference reaches before the start of the output.
    DistanceTooFar { distance: usize, available: usize },
    /// The output reached the caller's limit.
    OutputLimit { limit: usize },
    /// Memory for the output could not be reserved.
    AllocationFailed,
    /// The zlib header is not one (wrong method, window or check bits).
    BadZlibHeader,
    /// The zlib stream needs a preset dictionary, which PDF never supplies.
    PresetDictionary,
    /// The zlib checksum of the output does not match the stream's.
    ChecksumMismatch { expected: u32, computed: u32 },
    /// The blocks read cost more than the caller's allowance ([`inflate_metered`]).
    WorkLimit,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the compressed data ended early"),
            Self::BadBlockType => f.write_str("a block of the reserved type 3"),
            Self::StoredLengthMismatch => f.write_str("a stored block's length check failed"),
            Self::BadCodeLengths => f.write_str("the Huffman code lengths are invalid"),
            Self::BadSymbol => f.write_str("a code that names no symbol"),
            Self::DistanceTooFar { distance, available } => {
                write!(f, "a back-reference of {distance} with only {available} bytes before it")
            }
            Self::OutputLimit { limit } => write!(f, "the output reached its limit of {limit}"),
            Self::AllocationFailed => f.write_str("memory for the output could not be reserved"),
            Self::BadZlibHeader => f.write_str("the zlib header is invalid"),
            Self::PresetDictionary => f.write_str("the zlib stream needs a preset dictionary"),
            Self::ChecksumMismatch { expected, computed } => {
                write!(f, "the Adler-32 checksum is {computed:08x}, not {expected:08x}")
            }
            Self::WorkLimit => f.write_str("the blocks cost more work than allowed"),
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

/// Units of work charged for each stored or fixed-Huffman block, before it is read: its header.
pub const BLOCK_WORK: u64 = 16;
/// Units of work charged for each dynamic-Huffman block, before its tables are built: three
/// tables of up to 1024 fast entries each, about 1.5 microseconds. A stream of nothing but empty
/// dynamic blocks spends about 11 bytes on each, so the per-block charge, not one per byte, is
/// what keeps such a stream's cost in proportion to what it is charged.
pub const DYNAMIC_BLOCK_WORK: u64 = 1536;

/// Inflates a raw deflate stream (no zlib header), keeping at most `limit` bytes of output.
#[must_use]
pub fn inflate(input: &[u8], limit: usize) -> Decoded {
    inflate_metered(input, limit, u64::MAX, &mut 0)
}

/// [`inflate`], charging each block before it is read ([`BLOCK_WORK`], [`DYNAMIC_BLOCK_WORK`])
/// against `max_work`, and adding what was charged to `work` whatever the outcome. Past the
/// allowance it stops with [`Error::WorkLimit`], keeping what it decoded. The output itself is
/// the caller's to pay for: it is bounded by `limit`, and costs about as much a byte whatever the
/// stream.
#[must_use]
pub fn inflate_metered(input: &[u8], limit: usize, max_work: u64, work: &mut u64) -> Decoded {
    inflate_parts(&[input], Raw { limit, reserve: 0, max_work }, work, false).0
}

/// How [`inflate_used`] inflates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Raw {
    /// The most bytes of output kept.
    pub limit: usize,
    /// Bytes of output to reserve before inflating (at most `limit`), for a caller that was told the size, as a zip's is.
    pub reserve: usize,
    /// The work allowance for the blocks ([`inflate_metered`]).
    pub max_work: u64,
}

/// [`inflate_metered`], and how many bytes of `input` the stream used: whole ones, the last counted if any bit of it was read. What lies behind
/// them is no part of the stream, and a container that has room for nothing else, as a zip entry, can refuse it. After a problem, it is how
/// far the stream was read.
#[must_use]
pub fn inflate_used(input: &[u8], how: Raw, work: &mut u64) -> (Decoded, usize) {
    inflate_parts(&[input], how, work, false)
}

/// [`inflate_used`] for deflate64 (method 9 of zip, and a method of 7z): deflate that reaches 64 KB back, and may repeat as much at once.
///
/// # Examples
/// ```
/// use paranoid_inflate::{Raw, inflate64_used};
/// // One fixed block: an `a`, and 65,538 more from one byte back.
/// let how = Raw { limit: 1 << 20, reserve: 0, max_work: 1000 };
/// let (out, used) = inflate64_used(&[0x4B, 0x1C, 0xFD, 0xFF, 0x03, 0x00], how, &mut 0);
/// assert_eq!((out.data.len(), out.problem, used), (65_539, None, 6));
/// ```
#[must_use]
pub fn inflate64_used(input: &[u8], how: Raw, work: &mut u64) -> (Decoded, usize) {
    inflate_parts(&[input], how, work, true)
}

/// [`inflate_used`] over a stream split into `parts`, read in order as if joined. (The bytes used are those of the last part that was read.)
fn inflate_parts(parts: &[&[u8]], how: Raw, work: &mut u64, is_64: bool) -> (Decoded, usize) {
    let out = match Output::new(how.limit, how.reserve) {
        Ok(out) => out,
        Err(e) => return (Decoded { data: Vec::new(), problem: Some(e) }, 0),
    };
    let mut inflater = Inflater::new(parts, out, how.max_work, is_64);
    let problem = inflater.run().err();
    let used = inflater.bits.used();
    *work = work.saturating_add(inflater.spent);
    (Decoded { data: inflater.out.finish(), problem }, used)
}

/// Inflates a zlib stream, keeping at most `limit` bytes of output, and checks its Adler-32.
///
/// A stream whose two header bytes are not a zlib header is inflated as raw deflate, as other
/// PDF readers do; if that fails too, the problem reported is [`Error::BadZlibHeader`].
#[must_use]
pub fn zlib(input: &[u8], limit: usize) -> Decoded {
    zlib_metered(input, limit, u64::MAX, &mut 0)
}

/// [`zlib`], metered as [`inflate_metered`] is.
#[must_use]
pub fn zlib_metered(input: &[u8], limit: usize, max_work: u64, work: &mut u64) -> Decoded {
    zlib_with(input, Options { limit, max_work, reserve: 0, verify: true, accept_raw: true }, work)
}

/// How [`zlib_with`] inflates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// The most bytes of output kept.
    pub limit: usize,
    /// The work allowance for the blocks ([`inflate_metered`]).
    pub max_work: u64,
    /// Bytes of output to reserve before inflating (at most `limit`): a caller that knows the
    /// size exactly (PNG does, from its header) saves the output's growth, copy by copy.
    pub reserve: usize,
    /// Compute the Adler-32 and report a mismatch. A caller that treats a wrong checksum on whole
    /// data as no damage (PNG, as the png crate and browsers do) saves a pass over the output.
    pub verify: bool,
    /// Inflate a stream with no zlib header as raw deflate, as PDF readers do. Without it such a
    /// stream is [`Error::BadZlibHeader`] with nothing decoded, as libpng has it.
    pub accept_raw: bool,
}

/// A zlib stream inflated with `options`, its blocks' work added to `work`. As [`zlib`]
/// otherwise; a raw deflate stream, where it is accepted, ignores `reserve`.
#[must_use]
pub fn zlib_with(input: &[u8], options: Options, work: &mut u64) -> Decoded {
    zlib_parts(&[input], options, work)
}

/// [`zlib_with`] over a stream split into `parts` (a PNG's image-data chunks), read in order as
/// if joined, without joining them: a large image's compressed data is not copied, nor its
/// memory faulted in a second time.
#[must_use]
pub fn zlib_parts(parts: &[&[u8]], options: Options, work: &mut u64) -> Decoded {
    let Options { limit, max_work, reserve, verify, accept_raw } = options;
    let mut first = parts.iter().flat_map(|part| part.iter().copied());
    let (Some(cmf), Some(flg)) = (first.next(), first.next()) else {
        return Decoded { data: Vec::new(), problem: Some(Error::Truncated) };
    };
    let check = u16::from(cmf).wrapping_mul(256).wrapping_add(u16::from(flg));
    let is_zlib = cmf & 0x0f == 8 && cmf >> 4 <= 7 && check % 31 == 0;
    if !is_zlib && !accept_raw {
        return Decoded { data: Vec::new(), problem: Some(Error::BadZlibHeader) };
    }
    if !is_zlib {
        let raw = inflate_parts(parts, Raw { limit, reserve: 0, max_work }, work, false).0;
        return match raw.problem {
            None => raw,
            Some(_) => Decoded { data: raw.data, problem: Some(Error::BadZlibHeader) },
        };
    }
    if flg & 0x20 != 0 {
        return Decoded { data: Vec::new(), problem: Some(Error::PresetDictionary) };
    }
    let out = match Output::new(limit, reserve) {
        Ok(out) => out,
        Err(e) => return Decoded { data: Vec::new(), problem: Some(e) },
    };
    let mut inflater = Inflater::new(parts, out, max_work, false);
    // The two header bytes, read above.
    let ran = inflater.bits.take(16).and_then(|_header| inflater.run());
    *work = work.saturating_add(inflater.spent);
    if let Err(problem) = ran {
        return Decoded { data: inflater.out.finish(), problem: Some(problem) };
    }
    // The trailer: the Adler-32, most significant byte first, from the next whole byte.
    inflater.bits.drop_to_byte();
    let trailer = inflater.bits.take(16).and_then(|high| Ok((high, inflater.bits.take(16)?)));
    let problem = match trailer {
        Err(_) => Some(Error::Truncated),
        Ok(_) if !verify => None,
        Ok((high, low)) => {
            // Each half's two bytes arrive low byte first: swapped, they read most significant
            // first.
            let swap = |v: u32| u32::from(u16::try_from(v).unwrap_or(0).swap_bytes());
            let expected = swap(high).wrapping_shl(16) | swap(low);
            let computed = adler32(inflater.out.written());
            (expected != computed).then_some(Error::ChecksumMismatch { expected, computed })
        }
    };
    Decoded { data: inflater.out.finish(), problem }
}

/// Adler-32 (RFC 1950) of `data`.
///
/// Sixteen lanes at a time, which the compiler vectorises: for a block of `m` sixteen-byte
/// chunks, lane `j` keeps `s[j]` (`sums`), the sum of its bytes, and `t[j]` (`runs`), the sum of
/// `s[j]` after each chunk. Then, exactly, `a' = a + Σs[j]` and
/// `b' = b + 16·m·a + 16·Σt[j] − Σ j·s[j]` (each byte adds to `b` the running `a` from where it
/// stands; the identity regroups those sums by lane).
/// Blocks are short enough that no lane overflows, and the sums are reduced after each.
#[must_use]
pub fn adler32(data: &[u8]) -> u32 {
    // Adler-32's modulus, fixed by RFC 1950: the largest prime below 2^16.
    const MOD: u64 = 65521;
    // Chunks a block: 5552 bytes (zlib's NMAX, the most summed before 32-bit sums can overflow)
    // rounded down to whole chunks. A lane's t stays below 255·m(m+1)/2 ≈ 1.5e7 < 2^32.
    const BLOCK_CHUNKS: usize = 5552 / 16;
    let (mut a, mut b) = (1u64, 0u64);
    let (chunks, tail) = data.as_chunks::<16>();
    for block in chunks.chunks(BLOCK_CHUNKS) {
        let (mut sums, mut runs) = ([0u32; 16], [0u32; 16]);
        for chunk in block {
            for ((sum, run), &byte) in sums.iter_mut().zip(runs.iter_mut()).zip(chunk) {
                *sum = sum.wrapping_add(u32::from(byte));
                *run = run.wrapping_add(*sum);
            }
        }
        let chunk_count = u64::try_from(block.len()).unwrap_or(0);
        let mut bytes_total = 0u64;
        let mut runs_total = 0u64;
        let mut weighted = 0u64;
        let mut lane = 0u64;
        for (&sum, &run) in sums.iter().zip(&runs) {
            bytes_total = bytes_total.wrapping_add(u64::from(sum));
            runs_total = runs_total.wrapping_add(u64::from(run));
            weighted = weighted.wrapping_add(lane.wrapping_mul(u64::from(sum)));
            lane = lane.wrapping_add(1);
        }
        // b grows by 16·m·a + 16·Σt − Σ j·s, modulo MOD: a multiple of MOD at least the weighted
        // sum is added before it is taken away, so nothing goes below zero.
        let grow =
            chunk_count.wrapping_mul(16).wrapping_mul(a).wrapping_add(runs_total.wrapping_mul(16));
        b = (b
            .wrapping_add(grow)
            .wrapping_add(MOD.wrapping_mul(weighted.div_ceil(MOD)))
            .wrapping_sub(weighted))
            % MOD;
        a = a.wrapping_add(bytes_total) % MOD;
    }
    for &byte in tail {
        a = a.wrapping_add(u64::from(byte)) % MOD;
        b = b.wrapping_add(a) % MOD;
    }
    u32::try_from(b.wrapping_shl(16) | a).unwrap_or(0)
}

/// LSB-first bit reader over the input, which may come in parts, read in order as if joined.
/// The 8-byte refill (and the fast loop) reads within the current part; the byte-at-a-time refill
/// steps into the next part when this one is spent.
struct Bits<'a> {
    /// The parts after the current one.
    rest: &'a [&'a [u8]],
    /// The current part.
    input: &'a [u8],
    /// The next byte of `input` not yet in `buf`.
    pos: usize,
    buf: u64,
    count: u32,
}

impl<'a> Bits<'a> {
    fn new(parts: &'a [&'a [u8]]) -> Self {
        let (input, rest) = parts.split_first().map_or((&[][..], &[][..]), |(f, r)| (*f, r));
        Self { rest, input, pos: 0, buf: 0, count: 0 }
    }

    /// Moves past spent parts to one with a byte left; false when none has.
    fn next_part(&mut self) -> bool {
        while self.pos >= self.input.len() {
            let Some((&next, rest)) = self.rest.split_first() else { return false };
            (self.input, self.rest, self.pos) = (next, rest, 0);
        }
        true
    }

    fn refill(&mut self) {
        // Eight bytes at once where the input has them: the whole bytes that fit are counted;
        // the bits of the next byte that also land in `buf` are its true bits, so loading them
        // again later changes nothing.
        if self.count <= 56
            && let Some(word) = self.input.get(self.pos..).and_then(<[u8]>::first_chunk::<8>)
        {
            self.buf |= u64::from_le_bytes(*word).wrapping_shl(self.count);
            // count <= 56: 1 to 7 whole bytes fit below bit 64.
            let bytes = 63u32.saturating_sub(self.count) / 8;
            self.count = self.count.saturating_add(bytes.saturating_mul(8));
            self.pos = self.pos.saturating_add(usize::try_from(bytes).unwrap_or(0));
            return;
        }
        while self.count <= 56 {
            if !self.next_part() {
                break;
            }
            let Some(&byte) = self.input.get(self.pos) else { break };
            self.buf |= u64::from(byte).wrapping_shl(self.count);
            // Bounded: count <= 56 here, and pos < input.len().
            self.count = self.count.saturating_add(8);
            self.pos = self.pos.saturating_add(1);
        }
    }

    /// The next `n` (<= 32) bits, consumed.
    fn take(&mut self, n: u32) -> Result<u32, Error> {
        if self.count < n {
            self.refill();
            if self.count < n {
                return Err(Error::Truncated);
            }
        }
        let mask = 1u64.wrapping_shl(n).wrapping_sub(1);
        let value = u32::try_from(self.buf & mask).map_err(|_ignored| Error::BadSymbol)?;
        self.consume(n);
        Ok(value)
    }

    /// Drops `n` (at most `count`, and below 64) bits.
    #[inline]
    fn consume(&mut self, n: u32) {
        // Every caller drops at most 32 bits it has counted: the shift never wraps.
        self.buf = self.buf.wrapping_shr(n);
        self.count = self.count.saturating_sub(n);
    }

    /// The next `n` (at most 16) extra bits, as a number: read straight from the buffer when it
    /// holds them, as it does after a refill; otherwise through [`Bits::take`].
    #[inline]
    fn extra(&mut self, n: u32) -> Result<usize, Error> {
        if n <= self.count {
            let value = self.buf & 1u64.wrapping_shl(n).wrapping_sub(1);
            self.consume(n);
            return Ok(usize::try_from(value).unwrap_or(0));
        }
        Ok(usize::try_from(self.take(n)?).unwrap_or(0))
    }

    /// Up to 15 bits of lookahead, zero-padded past the end, and how many of them are real.
    fn peek15(&mut self) -> (usize, u32) {
        if self.count < 15 {
            self.refill();
        }
        let bits = usize::try_from(self.buf & 0x7fff).unwrap_or(0);
        (bits, self.count.min(15))
    }

    /// Drops the bits up to the next byte boundary: what is buffered is whole bytes after it.
    fn drop_to_byte(&mut self) {
        self.consume(self.count % 8);
    }

    /// Bytes of the current part that are read: without the whole ones that are only buffered.
    fn used(&self) -> usize {
        self.pos.saturating_sub(usize::try_from(self.count / 8).unwrap_or(0))
    }
}

/// A decoding table entry, or a decoded code: what the code means, ready to use.
///
/// - Bits 0–3: the code's length in bits (1 to 15).
/// - Bits 4–6: its kind ([`LITERAL`], [`LENGTH`], [`END`], [`DISTANCE`], [`SYMBOL`] or [`LONG`]).
/// - Bits 8–12: the extra bits a length or distance takes.
/// - Bits 16–31: the literal's byte, the length's or distance's base, or the symbol.
///
/// Zero is no entry: the code is longer than the fast table, or no symbol has it, or its symbol
/// is outside the alphabet (literal/length 286 and 287, distance 30 and 31). Holding the base and
/// extra bits in the entry saves the block loop a second lookup for each length and distance.
type Entry = u32;
/// The entry's code length.
const CODE_BITS: Entry = 0x0f;
/// The entry's kind.
const KIND: Entry = 0x70;
/// A literal byte.
const LITERAL: Entry = 0x10;
/// A match length: base and extra bits.
const LENGTH: Entry = 0x20;
/// The end of the block.
const END: Entry = 0x30;
/// A match distance: base and extra bits.
const DISTANCE: Entry = 0x40;
/// A plain symbol (the code-length alphabet's).
const SYMBOL: Entry = 0x50;
/// A length or distance that takes more extra bits than the fast loop keeps, as only deflate64 has: left to the checked step.
const LONG: Entry = 0x60;
/// The last length code of deflate64: from 3, with 16 extra bits.
const LENGTH_64: Entry = LONG | 3 << 16 | 16 << 8;
/// The two distance codes that only deflate64 has: from 32,769 and from 49,153, with 14 extra bits.
const DISTANCES_64: [Entry; 2] = [LONG | 32_769 << 16 | 14 << 8, LONG | 49_153 << 16 | 14 << 8];

/// The bits of `entry`'s code.
#[inline]
fn code_bits(entry: Entry) -> u32 {
    entry & CODE_BITS
}

/// The extra bits `entry` (a length or distance) takes.
#[inline]
fn extra_bits(entry: Entry) -> u32 {
    entry.wrapping_shr(8) & 0x1f
}

/// `entry`'s value: a literal's byte, a length's or distance's base, a symbol.
#[inline]
fn value(entry: Entry) -> usize {
    usize::try_from(entry.wrapping_shr(16)).unwrap_or(0)
}

/// An alphabet: what each of its symbols' entries holds.
trait Alphabet {
    /// The entry of `symbol`, whose code is `len` bits; zero if the symbol is outside the
    /// alphabet. `is_64`: of [`inflate64_used`].
    fn entry(symbol: usize, len: u32, is_64: bool) -> Entry;
}

/// Literal/length symbols (RFC 1951 §3.2.5): 0–255 literals, 256 the end, 257–285 lengths.
struct LiteralLength;
/// Distance symbols 0–29.
struct Distance;
/// The code-length alphabet of a dynamic block's header (RFC 1951 §3.2.7).
struct CodeLength;

/// `base` and `extra` as an entry's value and extra-bits fields.
fn based(base: u16, extra: u8) -> Entry {
    Entry::from(base).wrapping_shl(16) | Entry::from(extra).wrapping_shl(8)
}

impl Alphabet for LiteralLength {
    fn entry(symbol: usize, len: u32, is_64: bool) -> Entry {
        let kind = match symbol {
            0..=255 => LITERAL | Entry::try_from(symbol).unwrap_or(0).wrapping_shl(16),
            256 => END,
            285 if is_64 => LENGTH_64,
            _ => match symbol.checked_sub(257).and_then(|i| LENGTHS.get(i)) {
                Some(&(base, extra)) => LENGTH | based(base, extra),
                None => return 0,
            },
        };
        kind | len
    }
}

impl Alphabet for Distance {
    fn entry(symbol: usize, len: u32, is_64: bool) -> Entry {
        match DISTANCES.get(symbol) {
            Some(&(base, extra)) => DISTANCE | based(base, extra) | len,
            None if is_64 => {
                let entry = symbol.checked_sub(30).and_then(|at| DISTANCES_64.get(at));
                entry.map_or(0, |entry| entry | len)
            }
            None => 0,
        }
    }
}

impl Alphabet for CodeLength {
    fn entry(symbol: usize, len: u32, _: bool) -> Entry {
        SYMBOL | Entry::try_from(symbol).unwrap_or(0).wrapping_shl(16) | len
    }
}

/// A Huffman decoding table for alphabet `A`. Codes of up to `log2(FAST)` bits are found in one
/// step through a fast table indexed by the next input bits (LSB-first), whose entries are ready
/// to use ([`Entry`]). Longer codes, rare in practice, are decoded canonically, one bit at a time,
/// from the counts of codes per length.
///
/// Building a table costs a fixed number of steps however the lengths are chosen, and allocates
/// nothing. A stream of nothing but empty dynamic blocks still costs some 50 times more a byte
/// than an ordinary one: [`DYNAMIC_BLOCK_WORK`] charges each block for that.
struct Table<A, const FAST: usize> {
    fast: [Entry; FAST],
    /// How many codes have each length, 0..=15.
    count: [u16; 16],
    /// Symbols in canonical order: by code length, then by symbol. At most 288 (the fixed
    /// literal/length code's); a table holds no heap memory, so building one allocates nothing.
    symbols: [u16; MAX_SYMBOLS],
    is_64: bool,
    alphabet: std::marker::PhantomData<A>,
}

/// The most symbols a code has: the literal/length alphabet, 288 with its two unused codes
/// (RFC 1951 §3.2.6).
const MAX_SYMBOLS: usize = 288;

/// Entries of a literal/length table: 2^10. Widths of 9 to 12 bits measured within 1% of each
/// other on photographs and screenshots (C6, 2026-12-20, and on a real photo's wall time,
/// 2026-12-21); a code past the fast table is walked a bit at a time; 1024 four-byte entries
/// (4 KiB) build quickly and sit in L1 cache.
const LITERAL_FAST: usize = 1 << 10;
/// Entries of a distance table: as many.
const DISTANCE_FAST: usize = LITERAL_FAST;
/// Entries of a code-length table: its codes are at most 7 bits (RFC 1951 §3.2.7).
const CODE_LENGTH_FAST: usize = 1 << 7;
// The longest Huffman code DEFLATE allows (RFC 1951 §3.2.7).
const MAX_BITS: u32 = 15;

/// A block's literal/length table.
type Literals = Table<LiteralLength, LITERAL_FAST>;
/// A block's distance table.
type Distances = Table<Distance, DISTANCE_FAST>;

impl<A: Alphabet, const FAST: usize> Table<A, FAST> {
    /// The bits the fast table covers.
    const BITS: u32 = FAST.trailing_zeros();

    /// Builds the canonical Huffman code for `lengths` (RFC 1951 §3.2.2). Incomplete codes are
    /// allowed (the spec permits them, e.g. a single distance code); a pattern no symbol has
    /// fails as [`Error::BadSymbol`] if it ever appears. Over-subscribed codes are refused.
    fn build(lengths: &[u8], is_64: bool) -> Result<Self, Error> {
        let mut count = [0u16; 16];
        for &len in lengths {
            let slot = count.get_mut(usize::from(len)).ok_or(Error::BadCodeLengths)?;
            *slot = slot.checked_add(1).ok_or(Error::BadCodeLengths)?;
        }
        if let Some(zero) = count.get_mut(0) {
            *zero = 0;
        }
        // Over-subscription: the code space left must never go negative.
        let mut left: i64 = 1;
        for len in 1..16usize {
            left = left.checked_mul(2).ok_or(Error::BadCodeLengths)?;
            left = left
                .checked_sub(i64::from(count.get(len).copied().unwrap_or(0)))
                .ok_or(Error::BadCodeLengths)?;
            if left < 0 {
                return Err(Error::BadCodeLengths);
            }
        }
        // Canonical order, and each length's first code.
        let mut offsets = [0usize; 16];
        let mut next = [0u32; 16];
        let mut code = 0u32;
        let mut offset = 0usize;
        for len in 1..16usize {
            let previous = u32::from(count.get(len.saturating_sub(1)).copied().unwrap_or(0));
            code = code
                .checked_add(previous)
                .and_then(|c| c.checked_mul(2))
                .ok_or(Error::BadCodeLengths)?;
            if let Some(slot) = next.get_mut(len) {
                *slot = code;
            }
            if let Some(slot) = offsets.get_mut(len) {
                *slot = offset;
            }
            offset = offset.saturating_add(usize::from(count.get(len).copied().unwrap_or(0)));
        }
        if offset > MAX_SYMBOLS {
            return Err(Error::BadCodeLengths);
        }
        let mut symbols = [0u16; MAX_SYMBOLS];
        let mut fast = [0; FAST];
        for (symbol, &len) in lengths.iter().enumerate() {
            if len == 0 {
                continue;
            }
            let at = offsets.get_mut(usize::from(len)).ok_or(Error::BadCodeLengths)?;
            *symbols.get_mut(*at).ok_or(Error::BadCodeLengths)? =
                u16::try_from(symbol).map_err(|_ignored| Error::BadCodeLengths)?;
            *at = at.saturating_add(1);
            let slot = next.get_mut(usize::from(len)).ok_or(Error::BadCodeLengths)?;
            let code = *slot;
            *slot = code.checked_add(1).ok_or(Error::BadCodeLengths)?;
            let bits = u32::from(len);
            if bits > Self::BITS {
                continue;
            }
            let reversed = code.reverse_bits().checked_shr(32u32.saturating_sub(bits)).unwrap_or(0);
            let entry = A::entry(symbol, bits, is_64);
            let step = 1usize.checked_shl(bits).ok_or(Error::BadCodeLengths)?;
            let start = usize::try_from(reversed).map_err(|_ignored| Error::BadCodeLengths)?;
            // Every index whose low `bits` bits are the code: `start`, then every `step`.
            let mut index = start;
            while let Some(slot) = fast.get_mut(index) {
                *slot = entry;
                index = index.saturating_add(step);
            }
        }
        Ok(Self { fast, count, symbols, is_64, alphabet: std::marker::PhantomData })
    }

    /// The fast-table entry for the next bits of `buf` (zero for a code longer than the table, or
    /// none).
    #[inline]
    fn entry(&self, buf: u64) -> Entry {
        // The index is masked to the table's size, so the lookup is never out of range.
        let index = usize::try_from(buf & u64::try_from(FAST.wrapping_sub(1)).unwrap_or(0));
        self.fast.get(index.unwrap_or(0)).copied().unwrap_or(0)
    }

    /// The next code's entry, consumed: through the fast table when it holds it, otherwise
    /// canonically, as zlib's puff decodes. Fails for a pattern no symbol has, a symbol outside
    /// the alphabet, or input that ends first.
    #[inline]
    fn decode(&self, bits: &mut Bits<'_>) -> Result<Entry, Error> {
        let (lookahead, available) = bits.peek15();
        let entry = self.fast.get(lookahead & FAST.wrapping_sub(1)).copied().unwrap_or(0);
        let len = code_bits(entry);
        if entry != 0 && len <= available {
            bits.consume(len);
            return Ok(entry);
        }
        // Canonical decoding: the code's bits arrive most significant first.
        let mut code = 0u32;
        let mut first = 0u32;
        let mut index = 0usize;
        for len in 1..=MAX_BITS {
            if len > available {
                return Err(Error::Truncated);
            }
            let bit = u32::try_from(lookahead.checked_shr(len.saturating_sub(1)).unwrap_or(0) & 1)
                .unwrap_or(0);
            code |= bit;
            let count =
                u32::from(self.count.get(usize::try_from(len).unwrap_or(0)).copied().unwrap_or(0));
            if let Some(position) = code.checked_sub(first).filter(|&p| p < count) {
                let at = index.saturating_add(usize::try_from(position).unwrap_or(usize::MAX));
                let symbol = self.symbols.get(at).copied().ok_or(Error::BadSymbol)?;
                let entry = A::entry(usize::from(symbol), len, self.is_64);
                if entry == 0 {
                    return Err(Error::BadSymbol);
                }
                bits.consume(len);
                return Ok(entry);
            }
            index = index.saturating_add(usize::try_from(count).unwrap_or(0));
            first = first.saturating_add(count).wrapping_shl(1);
            code = code.wrapping_shl(1);
        }
        Err(Error::BadSymbol)
    }
}

/// Base lengths and extra bits for length symbols 257..=285.
const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] =
    [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
/// Base distances and extra bits for distance symbols 0..=29.
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// Each length symbol's base and extra bits, together: one lookup in the block loop.
const LENGTHS: [(u16, u8); 29] = pair(LENGTH_BASE, LENGTH_EXTRA);
/// Each distance symbol's base and extra bits, together.
const DISTANCES: [(u16, u8); 30] = pair(DIST_BASE, DIST_EXTRA);

/// `bases` and `extras` side by side, built at compile time.
const fn pair<const N: usize>(bases: [u16; N], extras: [u8; N]) -> [(u16, u8); N] {
    let mut out = [(0u16, 0u8); N];
    let mut i = 0usize;
    while i < N {
        #[expect(clippy::indexing_slicing, reason = "i < N, every array's length, in a const fn")]
        {
            out[i] = (bases[i], extras[i]);
        }
        i = i.wrapping_add(1);
    }
    out
}

/// The order in which code-length code lengths are stored (RFC 1951 §3.2.7).
const CODE_LENGTH_ORDER: [usize; 19] =
    [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

struct Inflater<'a> {
    bits: Bits<'a>,
    out: Output,
    /// The fixed-code tables, built at most once per stream.
    fixed: Option<(Literals, Distances)>,
    /// Work charged for blocks, and the allowance.
    spent: u64,
    max_work: u64,
    is_64: bool,
}

impl<'a> Inflater<'a> {
    fn new(parts: &'a [&'a [u8]], out: Output, max_work: u64, is_64: bool) -> Self {
        Self { bits: Bits::new(parts), out, fixed: None, spent: 0, max_work, is_64 }
    }

    /// Charges `units` before the step they pay for.
    fn spend(&mut self, units: u64) -> Result<(), Error> {
        self.spent = self.spent.saturating_add(units);
        if self.spent > self.max_work { Err(Error::WorkLimit) } else { Ok(()) }
    }

    fn run(&mut self) -> Result<(), Error> {
        loop {
            let last = self.bits.take(1)? == 1;
            match self.bits.take(2)? {
                0 => {
                    self.spend(BLOCK_WORK)?;
                    self.stored()?;
                }
                1 => {
                    self.spend(BLOCK_WORK)?;
                    self.fixed()?;
                }
                2 => {
                    self.spend(DYNAMIC_BLOCK_WORK)?;
                    self.dynamic()?;
                }
                _ => return Err(Error::BadBlockType),
            }
            if last {
                return Ok(());
            }
        }
    }

    /// A stored block (RFC 1951 §3.2.4): from the next whole byte, its length and the length's
    /// complement (each low byte first), then that many bytes as they are. The bytes still
    /// buffered come first, through the bit reader; the rest are copied from the input's parts
    /// directly, as much as there is (and the limit allows) before an error.
    fn stored(&mut self) -> Result<(), Error> {
        self.bits.drop_to_byte();
        let len = self.bits.take(16)?;
        let complement = self.bits.take(16)?;
        if len != !complement & 0xffff {
            return Err(Error::StoredLengthMismatch);
        }
        let mut left = usize::try_from(len).unwrap_or(0);
        while left > 0 && self.bits.count >= 8 {
            let byte = u8::try_from(self.bits.take(8)?).unwrap_or(0);
            self.out.push(byte)?;
            left = left.saturating_sub(1);
        }
        if left == 0 {
            return Ok(());
        }
        // Nothing is buffered now; the bits past the count (the next bytes, read ahead) are the
        // bytes about to be copied, so they go: a later refill must not find them again.
        self.bits.buf = 0;
        while left > 0 {
            if !self.bits.next_part() {
                return Err(Error::Truncated);
            }
            let available = self.bits.input.get(self.bits.pos..).unwrap_or_default();
            let take = left.min(available.len());
            let copy = take.min(self.out.limit.saturating_sub(self.out.pos));
            self.bits.pos = self.bits.pos.saturating_add(copy);
            self.out.extend(available.get(..take).unwrap_or_default())?;
            left = left.saturating_sub(take);
        }
        Ok(())
    }

    /// How many distance codes there are.
    const fn distances(&self) -> usize {
        if self.is_64 { 32 } else { 30 }
    }

    fn fixed(&mut self) -> Result<(), Error> {
        let tables = if let Some(tables) = self.fixed.take() {
            tables
        } else {
            let mut lengths = [0u8; 288];
            for (symbol, len) in lengths.iter_mut().enumerate() {
                *len = match symbol {
                    144..=255 => 9,
                    256..=279 => 7,
                    _ => 8,
                };
            }
            let all = [5u8; 32];
            let own = all.get(..self.distances()).unwrap_or_default();
            let distances = Distances::build(own, self.is_64)?;
            (Literals::build(&lengths, self.is_64)?, distances)
        };
        let result = self.codes(&tables.0, &tables.1);
        self.fixed = Some(tables);
        result
    }

    fn dynamic(&mut self) -> Result<(), Error> {
        let literal_count = usize::try_from(self.bits.take(5)?).unwrap_or(0).saturating_add(257);
        let distance_count = usize::try_from(self.bits.take(5)?).unwrap_or(0).saturating_add(1);
        let code_length_count = usize::try_from(self.bits.take(4)?).unwrap_or(0).saturating_add(4);
        if literal_count > 286 || distance_count > self.distances() {
            return Err(Error::BadCodeLengths);
        }
        let mut code_lengths = [0u8; 19];
        for &position in CODE_LENGTH_ORDER.iter().take(code_length_count) {
            let len = u8::try_from(self.bits.take(3)?).map_err(|_ignored| Error::BadCodeLengths)?;
            if let Some(slot) = code_lengths.get_mut(position) {
                *slot = len;
            }
        }
        let code_length_table = Table::<CodeLength, CODE_LENGTH_FAST>::build(&code_lengths, false)?;

        let total = literal_count.saturating_add(distance_count);
        // At most 286 + 32 lengths, on the stack: an empty block allocates nothing.
        let mut all = [0u8; 318];
        let mut filled = 0usize;
        while filled < total {
            let symbol = value(code_length_table.decode(&mut self.bits)?);
            let (value, repeat) = match symbol {
                0..=15 => (u8::try_from(symbol).map_err(|_ignored| Error::BadSymbol)?, 1),
                16 => {
                    let previous = filled
                        .checked_sub(1)
                        .and_then(|i| all.get(i).copied())
                        .ok_or(Error::BadCodeLengths)?;
                    (
                        previous,
                        3usize.saturating_add(usize::try_from(self.bits.take(2)?).unwrap_or(0)),
                    )
                }
                17 => (0, 3usize.saturating_add(usize::try_from(self.bits.take(3)?).unwrap_or(0))),
                18 => (0, 11usize.saturating_add(usize::try_from(self.bits.take(7)?).unwrap_or(0))),
                _ => return Err(Error::BadSymbol),
            };
            let end = filled.saturating_add(repeat);
            if end > total {
                return Err(Error::BadCodeLengths);
            }
            all.get_mut(filled..end).ok_or(Error::BadCodeLengths)?.fill(value);
            filled = end;
        }
        let lengths = all.get(..total).ok_or(Error::BadCodeLengths)?;
        let (literal_lengths, distance_lengths) = lengths.split_at(literal_count);
        // The end-of-block symbol must have a code, or the block could never end.
        if literal_lengths.get(256).copied().unwrap_or(0) == 0 {
            return Err(Error::BadCodeLengths);
        }
        let literals = Literals::build(literal_lengths, self.is_64)?;
        let distances = Distances::build(distance_lengths, self.is_64)?;
        self.codes(&literals, &distances)
    }

    fn codes(&mut self, literals: &Literals, distances: &Distances) -> Result<(), Error> {
        codes(&mut self.out, &mut self.bits, literals, distances)
    }
}

/// The output: a buffer grown ahead of the writing (zeroed when grown, never past the limit),
/// and the position written up to. A literal is one bounds-checked store at `pos`; nothing is
/// pushed, so there is no length and capacity bookkeeping per byte.
struct Output {
    buf: Vec<u8>,
    pos: usize,
    limit: usize,
}

impl Output {
    /// An output of at most `limit` bytes, with room for `reserve` of them (at most `limit`)
    /// allocated now: the memory once, the zeroing as the writing reaches it.
    fn new(limit: usize, reserve: usize) -> Result<Self, Error> {
        let mut buf = Vec::new();
        buf.try_reserve_exact(reserve.min(limit)).map_err(|_ignored| Error::AllocationFailed)?;
        Ok(Self { buf, pos: 0, limit })
    }

    /// Makes the buffer `len` bytes long (no longer than the limit), fallibly.
    fn grow_to(&mut self, len: usize) -> Result<(), Error> {
        let extra = len.saturating_sub(self.buf.len());
        if extra > 0 {
            self.buf.try_reserve_exact(extra).map_err(|_ignored| Error::AllocationFailed)?;
            self.buf.resize(len, 0);
        }
        Ok(())
    }

    /// Room for `n` more bytes after `pos`: the buffer grown (geometrically, never past the
    /// limit) if it is short. An error when the limit leaves no room for all `n`.
    fn ensure(&mut self, n: usize) -> Result<(), Error> {
        let limit = self.limit;
        let wanted = self.pos.checked_add(n).ok_or(Error::OutputLimit { limit })?;
        if wanted > limit {
            return Err(Error::OutputLimit { limit });
        }
        if wanted > self.buf.len() {
            // Within the capacity, 64 KiB at a time, so the zeroing stays in cache just ahead
            // of the writing; past it, geometrically. Never past the limit.
            let step = if wanted <= self.buf.capacity() {
                self.buf.len().saturating_add(OUTPUT_STEP).min(self.buf.capacity())
            } else {
                self.buf.len().saturating_mul(2)
            };
            self.grow_to(wanted.max(step).max(4096).min(limit))?;
        }
        Ok(())
    }

    /// Appends one byte.
    #[inline]
    fn push(&mut self, byte: u8) -> Result<(), Error> {
        if let Some(slot) = self.buf.get_mut(self.pos) {
            *slot = byte;
            self.pos = self.pos.wrapping_add(1);
            return Ok(());
        }
        self.ensure(1)?;
        let slot = self.buf.get_mut(self.pos).ok_or(Error::OutputLimit { limit: self.limit })?;
        *slot = byte;
        self.pos = self.pos.wrapping_add(1);
        Ok(())
    }

    /// Appends as much of `bytes` as the limit allows; an error if not all of it fit.
    fn extend(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let fits = bytes.len().min(self.limit.saturating_sub(self.pos));
        self.ensure(fits)?;
        let end = self.pos.saturating_add(fits);
        if let (Some(to), Some(from)) = (self.buf.get_mut(self.pos..end), bytes.get(..fits)) {
            copy_bytes(to, from);
        }
        self.pos = end;
        if fits < bytes.len() { Err(Error::OutputLimit { limit: self.limit }) } else { Ok(()) }
    }

    /// Appends `length` bytes repeating the output from `distance` back: a back-reference, as
    /// much of it as the limit allows; an error if not all of it fit.
    ///
    /// A copy that does not overlap itself is one slice copy (a short one, a plain loop). One
    /// that does (the distance shorter than the length) repeats the period from its start,
    /// copied whole periods at a time, each pass twice the last: the output from there repeats
    /// with that period, so a source a whole number of periods back holds the same bytes.
    #[inline]
    fn copy_match(&mut self, distance: usize, length: usize) -> Result<(), Error> {
        let available = self.pos;
        let start = available
            .checked_sub(distance)
            .filter(|_| distance > 0)
            .ok_or(Error::DistanceTooFar { distance, available })?;
        let copy = length.min(self.limit.saturating_sub(available));
        self.ensure(copy)?;
        let end = available.saturating_add(copy);
        if distance >= WORD && copy <= SHORT_MATCH && end.saturating_add(WORD) <= self.buf.len() {
            // A short match whole words at a time, the last one running past the end into
            // the zeroed room ahead, which later output overwrites (and `finish` cuts). Each
            // word's source lies wholly in output already written: the distance is a word or
            // more.
            let mut at = 0usize;
            while at < copy {
                let here = available.saturating_add(at);
                let Some((head, tail)) = self.buf.split_at_mut_checked(here) else {
                    return Err(Error::BadSymbol);
                };
                let from = head.get(start.saturating_add(at)..).and_then(<[u8]>::first_chunk);
                let (Some(from), Some(to)) = (from, tail.first_chunk_mut::<WORD>()) else {
                    return Err(Error::BadSymbol);
                };
                *to = *from;
                at = at.saturating_add(WORD);
            }
            self.pos = end;
            return if copy < length {
                Err(Error::OutputLimit { limit: self.limit })
            } else {
                Ok(())
            };
        }
        let Some((head, tail)) = self.buf.split_at_mut_checked(available) else {
            return Err(Error::BadSymbol);
        };
        if distance >= copy {
            let (Some(from), Some(to)) =
                (head.get(start..start.saturating_add(copy)), tail.get_mut(..copy))
            else {
                return Err(Error::BadSymbol);
            };
            copy_bytes(to, from);
        } else {
            let mut filled = available;
            while filled < end {
                let Some((head, tail)) = self.buf.split_at_mut_checked(filled) else {
                    return Err(Error::BadSymbol);
                };
                let source = head.get(start..).unwrap_or_default();
                let n = end.saturating_sub(filled).min(source.len());
                let (Some(to), Some(from)) = (tail.get_mut(..n), source.get(..n)) else {
                    return Err(Error::BadSymbol);
                };
                if n == 0 {
                    return Err(Error::BadSymbol);
                }
                copy_bytes(to, from);
                filled = filled.saturating_add(n);
            }
        }
        self.pos = end;
        if copy < length { Err(Error::OutputLimit { limit: self.limit }) } else { Ok(()) }
    }

    /// The bytes written.
    fn written(&self) -> &[u8] {
        self.buf.get(..self.pos).unwrap_or_default()
    }

    /// The bytes written, as the result.
    fn finish(mut self) -> Vec<u8> {
        self.buf.truncate(self.pos);
        self.buf
    }
}

/// Copies `from` into `to`, as far as the shorter goes (both are one length wherever it is
/// called): the compiler makes a `memcpy` of the loop, without `copy_from_slice`'s panic for
/// lengths that differ.
#[inline]
fn copy_bytes(to: &mut [u8], from: &[u8]) {
    for (t, f) in to.iter_mut().zip(from) {
        *t = *f;
    }
}

/// The bytes a short match copies at once: one 64-bit word.
const WORD: usize = 8;
/// The longest match copied a word at a time: past it, one `memcpy` (or the doubling copy of an
/// overlapping match) costs less than the words.
const SHORT_MATCH: usize = 32;

/// How far the output's zeroed length runs ahead of the writing within its capacity: 64 KiB,
/// small enough to stay in cache until written.
const OUTPUT_STEP: usize = 64 << 10;

/// The literal/length and distance codes of a Huffman block, to its end-of-block code: the fast
/// loop ([`fast_codes`]) while it can, and a checked step for whatever it leaves (a code longer
/// than the fast tables, the block's end, a bad code, or the last bytes of the input or the
/// output). The output and the bit reader are separate arguments, so the compiler knows writing
/// one leaves the other.
fn codes(
    out: &mut Output,
    bits: &mut Bits<'_>,
    literals: &Literals,
    distances: &Distances,
) -> Result<(), Error> {
    loop {
        fast_codes(out, bits, literals, distances)?;
        let entry = literals.decode(bits)?;
        match entry & KIND {
            LITERAL => out.push(u8::try_from(value(entry)).map_err(|_e| Error::BadSymbol)?)?,
            LENGTH | LONG => {
                let length = value(entry).saturating_add(bits.extra(extra_bits(entry))?);
                let entry = distances.decode(bits)?;
                let distance = value(entry).saturating_add(bits.extra(extra_bits(entry))?);
                out.copy_match(distance, length)?;
            }
            END => return Ok(()),
            _ => return Err(Error::BadSymbol),
        }
    }
}

/// Output room the fast loop keeps ahead of its writing for one pass: its literals, the longest
/// match (258 bytes) and the most a match's last chunk runs past it (16). (Without the literals,
/// a match after them could run out of room: found by fuzzing, 2026-12-21.)
const FAST_ROOM: usize = LITERALS_PER_REFILL + 258 + COPY_OVERRUN;
/// The most a match's last chunk runs past the match: a chunk is at most 16 bytes.
const COPY_OVERRUN: usize = 16;
/// The most bits one literal/length code, its extra bits, a distance code and its extra bits
/// take from the fast tables: 10 + 5 + 10 + 13. The fast loop refills before a match when fewer
/// are buffered.
const MATCH_BITS: u32 = LITERAL_BITS + 5 + DISTANCE_FAST.trailing_zeros() + 13;
/// The most bits a code from the literal/length fast table takes.
const LITERAL_BITS: u32 = LITERAL_FAST.trailing_zeros();
/// The bit count after a refill of a count `c` of at most 63: `c` plus its whole bytes' worth
/// up to 63, which is `c | 56` (`0b11_1000`) for every such `c`.
const REFILLED: u32 = 0b11_1000;
/// Literals decoded per refill: a refill leaves at least 56 bits, and a fast code is at most 10.
const LITERALS_PER_REFILL: usize = 4;

/// The fast loop: codes decoded and written with nothing checked per symbol but what the input
/// itself decides. It runs while a whole 8-byte refill is left in the input and [`FAST_ROOM`] in
/// the output (grown ahead first), and leaves everything else to [`codes`]' checked step,
/// returning with the bit reader and output exactly where it stopped:
/// - a refill on every pass, with no branch on how many bits are left (as fdeflate's): the
///   word's bytes that fit are counted, and its bits past those are the next bytes' own;
/// - up to [`LITERALS_PER_REFILL`] literals from the fast table;
/// - a length and its distance decoded in full before anything is consumed, so a code it cannot
///   take (longer than the fast tables, the block's end, a bad code, a distance before the
///   start) leaves the reader untouched for the checked step;
/// - a match copied in chunks of 16 or 8 bytes, the last one running past its end into the room
///   kept, which later output overwrites ([`copy_fast`]).
fn fast_codes(
    out: &mut Output,
    bits: &mut Bits<'_>,
    literals: &Literals,
    distances: &Distances,
) -> Result<(), Error> {
    if out.limit.saturating_sub(out.pos) >= FAST_ROOM {
        out.ensure(FAST_ROOM)?;
    }
    let input = bits.input;
    let (mut pos, mut buf, mut count) = (bits.pos, bits.buf, bits.count);
    let o = out.buf.as_mut_slice();
    let mut at = out.pos;
    // The last position with the room kept after it; none in an output shorter than that.
    let Some(last) = o.len().checked_sub(FAST_ROOM) else { return Ok(()) };
    if at > last || !refill_word(input, &mut pos, &mut buf, &mut count) {
        return Ok(());
    }
    // The next code's entry, looked up while at least a fast code's bits are buffered: a refill
    // adds bits only above them, so it stays right across one, and the refill's load runs
    // beside the lookup instead of before it (as fdeflate's loop has it).
    let mut entry = literals.entry(buf);
    loop {
        for _ in 0..LITERALS_PER_REFILL {
            if entry & KIND != LITERAL {
                break;
            }
            if let Some(slot) = o.get_mut(at) {
                *slot = u8::try_from(value(entry) & 0xff).unwrap_or(0);
            }
            at = at.wrapping_add(1);
            let len = code_bits(entry);
            buf = buf.wrapping_shr(len);
            count = count.wrapping_sub(len);
            entry = literals.entry(buf);
        }
        match entry & KIND {
            LITERAL => {}
            LENGTH => {
                // A refill before the match unless enough is buffered for it and the next code
                // after it; the length's entry, from the low bits, stays as it is.
                if count < MATCH_BITS.wrapping_add(LITERAL_BITS)
                    && !refill_word(input, &mut pos, &mut buf, &mut count)
                {
                    break;
                }
                let Some(length) = fast_match(o, at, &mut buf, &mut count, entry, distances) else {
                    break;
                };
                at = at.wrapping_add(length);
                // At least a fast code's bits are left: the match took at most MATCH_BITS of
                // the 48 or more buffered. (After literals, `entry` is already the next code's.)
                entry = literals.entry(buf);
            }
            _ => break,
        }
        if at > last || !refill_word(input, &mut pos, &mut buf, &mut count) {
            break;
        }
    }
    (bits.pos, bits.buf, bits.count) = (pos, buf, count);
    out.pos = at;
    Ok(())
}

/// Refills `buf` from the 8 bytes of `input` at `pos`, with no branch on how many bits are
/// left: the whole bytes that fit are counted, and the word's bits past them are the next
/// bytes' own (a later refill puts the same bits there). False, and nothing read, when fewer
/// than 8 bytes are left.
#[inline]
fn refill_word(input: &[u8], pos: &mut usize, buf: &mut u64, count: &mut u32) -> bool {
    let Some(word) = input.get(*pos..).and_then(<[u8]>::first_chunk::<8>) else { return false };
    // count <= 63 here: 63 - count fits, and the bytes it allows are whole bytes.
    *buf |= u64::from_le_bytes(*word).wrapping_shl(*count);
    *pos = pos.wrapping_add(usize::try_from(63u32.wrapping_sub(*count) >> 3).unwrap_or(0));
    *count |= REFILLED;
    true
}

/// The match whose length code's entry is `entry`, at least [`MATCH_BITS`] buffered: its length,
/// distance and extra bits decoded in full, then consumed and copied to `at`. `None`, with
/// nothing consumed, when the fast loop cannot take it: a distance code past the fast table or
/// none, a distance before the start, or no room for the copy.
#[inline]
fn fast_match(
    o: &mut [u8],
    at: usize,
    buf: &mut u64,
    count: &mut u32,
    entry: Entry,
    distances: &Distances,
) -> Option<usize> {
    let b = *buf;
    let mut used = code_bits(entry);
    let extra = extra_bits(entry);
    let mask = |n: u32| 1u64.wrapping_shl(n).wrapping_sub(1);
    let length =
        value(entry).wrapping_add(usize::try_from(b.wrapping_shr(used) & mask(extra)).ok()?);
    used = used.wrapping_add(extra);
    let dist = distances.entry(b.wrapping_shr(used));
    if dist & KIND != DISTANCE {
        return None;
    }
    used = used.wrapping_add(code_bits(dist));
    let extra = extra_bits(dist);
    let distance =
        value(dist).wrapping_add(usize::try_from(b.wrapping_shr(used) & mask(extra)).ok()?);
    used = used.wrapping_add(extra);
    if distance > at {
        // Before the start: the checked step reports it.
        return None;
    }
    if at.saturating_add(length).saturating_add(COPY_OVERRUN) > o.len() {
        // No room for the copy's chunks (never, with FAST_ROOM kept; checked so that it
        // cannot cost output): the checked step copies it.
        return None;
    }
    *buf = b.wrapping_shr(used);
    *count = count.wrapping_sub(used);
    copy_fast(o, at, distance, length);
    Some(length)
}

/// Copies a match of `length` (at most 258) from `distance` (1 to `at`) back to `at`, in
/// chunks: 16 bytes for a distance of 16 or more, 8 for 8 to 15. A shorter distance repeats a
/// period of under 8 bytes: its first bytes are copied one at a time until a whole number of
/// periods, 8 bytes or more, lies behind, then 8 at a time from that far back, which holds the
/// same bytes. Each chunk's source is output already written. The last chunk runs up to 15 bytes
/// past the match, inside the room [`fast_codes`] keeps.
#[inline]
fn copy_fast(o: &mut [u8], at: usize, distance: usize, length: usize) {
    if distance >= 16 {
        copy_chunks::<16>(o, at, distance, 0, length);
    } else if distance >= 8 {
        copy_chunks::<8>(o, at, distance, 0, length);
    } else if distance > 0 {
        // The period's smallest multiple of 8 bytes or more: 8 to 14.
        let period = distance.wrapping_mul(8usize.div_ceil(distance));
        let head = period.wrapping_sub(distance).min(length);
        for i in 0..head {
            let from = at.wrapping_add(i).wrapping_sub(distance);
            let byte = o.get(from).copied().unwrap_or(0);
            if let Some(slot) = o.get_mut(at.wrapping_add(i)) {
                *slot = byte;
            }
        }
        copy_chunks::<8>(o, at, period, head, length);
    }
}

/// Copies `N`-byte chunks to `at + done`, `at + done + N`, ... up to `at + length`, each from
/// `distance` (at least `N`) back.
#[inline]
fn copy_chunks<const N: usize>(
    o: &mut [u8],
    at: usize,
    distance: usize,
    done: usize,
    length: usize,
) {
    let mut i = done;
    while i < length {
        let to = at.wrapping_add(i);
        let Some((head, tail)) = o.split_at_mut_checked(to) else { return };
        let from = head.get(to.wrapping_sub(distance)..).and_then(<[u8]>::first_chunk::<N>);
        let (Some(from), Some(to)) = (from, tail.first_chunk_mut::<N>()) else { return };
        *to = *from;
        i = i.wrapping_add(N);
    }
}
