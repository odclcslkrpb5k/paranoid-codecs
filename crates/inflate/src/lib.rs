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
//! Huffman codes of up to 9 bits are decoded through a 512-entry table; longer ones canonically,
//! bit by bit. Table building is cheap and fixed in cost, so no stream can buy work out of
//! proportion to its size.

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
    let mut inflater = Inflater::new(input, limit, max_work);
    let problem = inflater.run().err();
    *work = work.saturating_add(inflater.spent);
    Decoded { data: inflater.out, problem }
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
    zlib_with(input, Options { limit, max_work, reserve: 0, verify: true }, work)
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
}

/// A zlib stream inflated with `options`, its blocks' work added to `work`. As [`zlib`]
/// otherwise: a raw deflate stream is accepted, ignoring `reserve`.
#[must_use]
pub fn zlib_with(input: &[u8], options: Options, work: &mut u64) -> Decoded {
    let Options { limit, max_work, reserve, verify } = options;
    let header = input.get(..2).and_then(|h| <[u8; 2]>::try_from(h).ok());
    let Some([cmf, flg]) = header else {
        return Decoded { data: Vec::new(), problem: Some(Error::Truncated) };
    };
    let check = u16::from(cmf).wrapping_mul(256).wrapping_add(u16::from(flg));
    let is_zlib = cmf & 0x0f == 8 && cmf >> 4 <= 7 && check % 31 == 0;
    if !is_zlib {
        let raw = inflate_metered(input, limit, max_work, work);
        return match raw.problem {
            None => raw,
            Some(_) => Decoded { data: raw.data, problem: Some(Error::BadZlibHeader) },
        };
    }
    if flg & 0x20 != 0 {
        return Decoded { data: Vec::new(), problem: Some(Error::PresetDictionary) };
    }
    let body = input.get(2..).unwrap_or_default();
    let mut inflater = Inflater::new(body, limit, max_work);
    if inflater.out.try_reserve_exact(reserve.min(limit)).is_err() {
        return Decoded { data: Vec::new(), problem: Some(Error::AllocationFailed) };
    }
    let ran = inflater.run();
    *work = work.saturating_add(inflater.spent);
    if let Err(problem) = ran {
        return Decoded { data: inflater.out, problem: Some(problem) };
    }
    let end = inflater.bits.byte_position();
    let trailer =
        body.get(end..).and_then(|t| t.get(..4)).and_then(|t| <[u8; 4]>::try_from(t).ok());
    let problem = match trailer {
        None => Some(Error::Truncated),
        Some(_) if !verify => None,
        Some(bytes) => {
            let expected = u32::from_be_bytes(bytes);
            let computed = adler32(&inflater.out);
            (expected != computed).then_some(Error::ChecksumMismatch { expected, computed })
        }
    };
    Decoded { data: inflater.out, problem }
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

/// LSB-first bit reader over the input.
struct Bits<'a> {
    input: &'a [u8],
    /// The next input byte not yet in `buf`.
    pos: usize,
    buf: u64,
    count: u32,
}

impl<'a> Bits<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self { input, pos: 0, buf: 0, count: 0 }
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

    /// Refills when fewer than 48 bits are buffered: then three fast-table codes (11 bits each)
    /// can be read before the next refill.
    #[inline]
    fn top_up(&mut self) {
        if self.count < 48 {
            self.refill();
        }
    }

    /// Up to 15 bits of lookahead, zero-padded past the end, and how many of them are real.
    fn peek15(&mut self) -> (usize, u32) {
        if self.count < 15 {
            self.refill();
        }
        let bits = usize::try_from(self.buf & 0x7fff).unwrap_or(0);
        (bits, self.count.min(15))
    }

    /// Drops the bits up to the next byte boundary and returns any whole bytes still buffered
    /// to the input, so byte-aligned reads continue from `pos`.
    fn align_to_byte(&mut self) {
        let partial = self.count % 8;
        self.consume(partial);
        let whole = usize::try_from(self.count / 8).unwrap_or(0);
        self.pos = self.pos.saturating_sub(whole);
        self.buf = 0;
        self.count = 0;
    }

    /// The position of the first byte not consumed by a byte-aligned reader.
    fn byte_position(&self) -> usize {
        let buffered = usize::try_from(self.count / 8).unwrap_or(0);
        self.pos.saturating_sub(buffered)
    }
}

/// A Huffman decoding table. Codes of up to [`FAST_BITS`] bits are found in one step through a
/// 2^9-entry table indexed by the next input bits (LSB-first); an entry holds
/// `(symbol << 4) | length`, or 0 for a longer code or no code. Longer codes, rare in practice,
/// are decoded canonically, one bit at a time, from the counts of codes per length.
///
/// Building a table costs about 800 steps however the lengths are chosen, and allocates nothing.
/// A stream of nothing but empty dynamic blocks still costs some 50 times more a byte than an
/// ordinary one: [`DYNAMIC_BLOCK_WORK`] charges each block for that.
struct Table<const FAST: usize = LITERAL_FAST> {
    fast: [u16; FAST],
    /// How many codes have each length, 0..=15.
    count: [u16; 16],
    /// Symbols in canonical order: by code length, then by symbol. At most 288 (the fixed
    /// literal/length code's); a table holds no heap memory, so building one allocates nothing.
    symbols: [u16; MAX_SYMBOLS],
}

/// The most symbols a code has: the literal/length alphabet, 288 with its two unused codes
/// (RFC 1951 §3.2.6).
const MAX_SYMBOLS: usize = 288;

// Codes of up to 9 bits decode in one table step (zlib uses the same root size): the commonest
// literal and length codes are the short ones, and 512 two-byte entries stay in L1 cache.
const FAST_BITS: u32 = 10;
/// Entries of a literal/length or distance table: 2^10. Widths of 9 to 12 bits measured within 1%
/// of each other on photographs and screenshots (C6, 2026-12-20); a code past the fast table is
/// walked a bit at a time; 1024 two-byte entries (2 KiB) build quickly and sit in L1 cache.
const LITERAL_FAST: usize = 1 << FAST_BITS;
/// Entries of a code-length table: its codes are at most 7 bits (RFC 1951 §3.2.7).
const CODE_LENGTH_FAST: usize = 1 << 7;
// The longest Huffman code DEFLATE allows (RFC 1951 §3.2.7).
const MAX_BITS: u32 = 15;

impl<const FAST: usize> Table<FAST> {
    /// The bits the fast table covers.
    const BITS: u32 = FAST.trailing_zeros();

    /// Builds the canonical Huffman code for `lengths` (RFC 1951 §3.2.2). Incomplete codes are
    /// allowed (the spec permits them, e.g. a single distance code); a pattern no symbol has
    /// fails as [`Error::BadSymbol`] if it ever appears. Over-subscribed codes are refused.
    fn build(lengths: &[u8]) -> Result<Self, Error> {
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
        let mut fast = [0u16; FAST];
        for (symbol, &len) in lengths.iter().enumerate() {
            if len == 0 {
                continue;
            }
            let symbol = u16::try_from(symbol).map_err(|_ignored| Error::BadCodeLengths)?;
            let at = offsets.get_mut(usize::from(len)).ok_or(Error::BadCodeLengths)?;
            *symbols.get_mut(*at).ok_or(Error::BadCodeLengths)? = symbol;
            *at = at.saturating_add(1);
            let slot = next.get_mut(usize::from(len)).ok_or(Error::BadCodeLengths)?;
            let code = *slot;
            *slot = code.checked_add(1).ok_or(Error::BadCodeLengths)?;
            let bits = u32::from(len);
            if bits > Self::BITS {
                continue;
            }
            let reversed = code.reverse_bits().checked_shr(32u32.saturating_sub(bits)).unwrap_or(0);
            let entry =
                symbol.checked_shl(4).map(|s| s | u16::from(len)).ok_or(Error::BadCodeLengths)?;
            let step = 1usize.checked_shl(bits).ok_or(Error::BadCodeLengths)?;
            let start = usize::try_from(reversed).map_err(|_ignored| Error::BadCodeLengths)?;
            for slot in fast.iter_mut().skip(start).step_by(step) {
                *slot = entry;
            }
        }
        Ok(Self { fast, count, symbols })
    }

    /// The fast-table entry for the next bits of `buf`.
    #[inline]
    fn entry(&self, buf: u64) -> u16 {
        let index = usize::try_from(buf & u64::try_from(FAST.wrapping_sub(1)).unwrap_or(0));
        self.fast.get(index.unwrap_or(0)).copied().unwrap_or(0)
    }

    #[inline]
    fn decode(&self, bits: &mut Bits<'_>) -> Result<usize, Error> {
        let (lookahead, available) = bits.peek15();
        let entry = self.fast.get(lookahead & FAST.wrapping_sub(1)).copied().unwrap_or(0);
        let len = u32::from(entry & 0x0f);
        if entry != 0 && len <= available {
            bits.consume(len);
            return Ok(usize::from(entry >> 4));
        }
        // Canonical decoding (as in zlib's puff): the code's bits arrive most significant first.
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
                bits.consume(len);
                return Ok(usize::from(symbol));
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
/// The order in which code-length code lengths are stored (RFC 1951 §3.2.7).
const CODE_LENGTH_ORDER: [usize; 19] =
    [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

struct Inflater<'a> {
    bits: Bits<'a>,
    out: Vec<u8>,
    limit: usize,
    /// The fixed-code tables, built at most once per stream.
    fixed: Option<(Table, Table)>,
    /// Work charged for blocks, and the allowance.
    spent: u64,
    max_work: u64,
}

impl<'a> Inflater<'a> {
    fn new(input: &'a [u8], limit: usize, max_work: u64) -> Self {
        Self { bits: Bits::new(input), out: Vec::new(), limit, fixed: None, spent: 0, max_work }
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

    /// Room for `n` more bytes within the limit, reserved without aborting.
    fn reserve(&mut self, n: usize) -> Result<(), Error> {
        reserve(&mut self.out, self.limit, n)
    }

    fn stored(&mut self) -> Result<(), Error> {
        self.bits.align_to_byte();
        let header = self.bits.input.get(self.bits.pos..).and_then(|r| r.get(..4));
        let Some(&[l0, l1, n0, n1]) = header else { return Err(Error::Truncated) };
        let len = u16::from_le_bytes([l0, l1]);
        if len != !u16::from_le_bytes([n0, n1]) {
            return Err(Error::StoredLengthMismatch);
        }
        let start = self.bits.pos.saturating_add(4);
        let len = usize::from(len);
        let available = self.bits.input.get(start..).unwrap_or_default();
        let take = len.min(available.len());
        let room = self.limit.saturating_sub(self.out.len());
        let copy = take.min(room);
        self.reserve(copy)?;
        self.out.extend_from_slice(available.get(..copy).unwrap_or_default());
        self.bits.pos = start.saturating_add(copy);
        if copy < take {
            return Err(Error::OutputLimit { limit: self.limit });
        }
        if take < len {
            return Err(Error::Truncated);
        }
        Ok(())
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
            (Table::<LITERAL_FAST>::build(&lengths)?, Table::<LITERAL_FAST>::build(&[5u8; 30])?)
        };
        let result = self.codes(&tables.0, &tables.1);
        self.fixed = Some(tables);
        result
    }

    fn dynamic(&mut self) -> Result<(), Error> {
        let literal_count = usize::try_from(self.bits.take(5)?).unwrap_or(0).saturating_add(257);
        let distance_count = usize::try_from(self.bits.take(5)?).unwrap_or(0).saturating_add(1);
        let code_length_count = usize::try_from(self.bits.take(4)?).unwrap_or(0).saturating_add(4);
        if literal_count > 286 || distance_count > 30 {
            return Err(Error::BadCodeLengths);
        }
        let mut code_lengths = [0u8; 19];
        for &position in CODE_LENGTH_ORDER.iter().take(code_length_count) {
            let len = u8::try_from(self.bits.take(3)?).map_err(|_ignored| Error::BadCodeLengths)?;
            if let Some(slot) = code_lengths.get_mut(position) {
                *slot = len;
            }
        }
        let code_length_table = Table::<CODE_LENGTH_FAST>::build(&code_lengths)?;

        let total = literal_count.saturating_add(distance_count);
        // At most 286 + 30 lengths, on the stack: an empty block allocates nothing.
        let mut all = [0u8; 316];
        let mut filled = 0usize;
        while filled < total {
            let symbol = code_length_table.decode(&mut self.bits)?;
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
        let literals = Table::<LITERAL_FAST>::build(literal_lengths)?;
        let distances = Table::<LITERAL_FAST>::build(distance_lengths)?;
        self.codes(&literals, &distances)
    }

    fn codes(&mut self, literals: &Table, distances: &Table) -> Result<(), Error> {
        codes(&mut self.out, self.limit, &mut self.bits, literals, distances)
    }
}

/// Room for `n` more bytes in `out` within `limit`, reserved without aborting.
fn reserve(out: &mut Vec<u8>, limit: usize, n: usize) -> Result<(), Error> {
    let wanted = out.len().checked_add(n).ok_or(Error::OutputLimit { limit })?;
    if wanted > limit {
        return Err(Error::OutputLimit { limit });
    }
    if wanted > out.capacity() {
        // Grow geometrically, never past the limit.
        let target = wanted.max(out.capacity().saturating_mul(2)).max(4096).min(limit);
        let extra = target.saturating_sub(out.len());
        out.try_reserve(extra).map_err(|_ignored| Error::AllocationFailed)?;
    }
    Ok(())
}

/// Appends `copy` bytes repeating `out` from `start`: a back-reference. When it overlaps itself
/// (the distance shorter than the length), the source is the period from `start`, copied whole
/// periods at a time, each pass twice the last: the output from `start` repeats with that
/// period, so a source a whole number of periods back is the same bytes.
fn copy_match(out: &mut Vec<u8>, limit: usize, start: usize, copy: usize) -> Result<(), Error> {
    reserve(out, limit, copy)?;
    let available = out.len();
    let end = available.saturating_add(copy);
    out.resize(end, 0);
    let mut filled = available;
    while filled < end {
        let Some((head, tail)) = out.split_at_mut_checked(filled) else {
            return Err(Error::BadSymbol);
        };
        let source = head.get(start..).unwrap_or_default();
        let n = end.saturating_sub(filled).min(source.len());
        if n == 0 {
            return Err(Error::BadSymbol);
        }
        for (to, from) in tail.iter_mut().zip(source).take(n) {
            *to = *from;
        }
        filled = filled.saturating_add(n);
    }
    Ok(())
}

/// The literal/length and distance codes of a Huffman block, to its end-of-block code. The output
/// and the bit reader are separate arguments, so the compiler knows writing one leaves the other.
fn codes(
    out: &mut Vec<u8>,
    limit: usize,
    bits: &mut Bits<'_>,
    literals: &Table,
    distances: &Table,
) -> Result<(), Error> {
    loop {
        bits.top_up();
        // The fast table first, inline; a longer code, or the input's end, takes the
        // general path.
        let entry = literals.entry(bits.buf);
        let len = u32::from(entry & 0x0f);
        let symbol = if entry != 0 && len <= bits.count {
            bits.consume(len);
            usize::from(entry >> 4)
        } else {
            literals.decode(bits)?
        };
        if let Ok(byte) = u8::try_from(symbol) {
            if out.len() >= out.capacity() || out.len() >= limit {
                reserve(out, limit, 1)?;
            }
            out.push(byte);
            continue;
        }
        if symbol == 256 {
            return Ok(());
        }
        let index = symbol.checked_sub(257).ok_or(Error::BadSymbol)?;
        let base = LENGTH_BASE.get(index).copied().ok_or(Error::BadSymbol)?;
        let extra = LENGTH_EXTRA.get(index).copied().ok_or(Error::BadSymbol)?;
        let length = usize::from(base)
            .saturating_add(usize::try_from(bits.take(u32::from(extra))?).unwrap_or(0));

        let dist_symbol = distances.decode(bits)?;
        let base = DIST_BASE.get(dist_symbol).copied().ok_or(Error::BadSymbol)?;
        let extra = DIST_EXTRA.get(dist_symbol).copied().ok_or(Error::BadSymbol)?;
        let distance = usize::from(base)
            .saturating_add(usize::try_from(bits.take(u32::from(extra))?).unwrap_or(0));

        let available = out.len();
        let start =
            available.checked_sub(distance).ok_or(Error::DistanceTooFar { distance, available })?;
        let room = limit.saturating_sub(available);
        let copy = length.min(room);
        copy_match(out, limit, start, copy)?;
        if copy < length {
            return Err(Error::OutputLimit { limit });
        }
    }
}
