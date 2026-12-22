//! Huffman decoding (T.81 Annex C and F.2.2): tables from DHT segments, and a bit reader over
//! entropy-coded data that undoes byte stuffing and stops at markers.
//!
//! The reader keeps up to 64 bits buffered. Codes of up to [`LOOKAHEAD`] bits decode with one
//! table lookup; longer ones walk the canonical code lengths (F.2.2.3). Past the end of the
//! data, or at a marker, the reader supplies zero bits, as libjpeg does, and remembers that it
//! did: a truncated image decodes to the end, grey where data is missing, and says so.

use crate::markers::code::{RST0, RST7, SOF0};
use crate::{Error, repeated};

/// Bits decoded by one lookup: a code this long or shorter needs no loop, and an AC code with
/// its value bits this long decodes in one step (the fast AC table). Measured (docs/speed.txt,
/// 2026-12-20): 11 bits took 4.5% fewer instructions at half scale than 9; 12 gained 0.2% more
/// for twice the table. Two 2048-entry tables per Huffman table, 12 KiB.
const LOOKAHEAD: u32 = 11;

/// The entries in the lookahead tables (2^11).
const LOOKAHEAD_SIZE: usize = 1 << LOOKAHEAD;

/// The longest Huffman code (T.81 C.2: 16 bits).
const MAX_CODE_LEN: usize = 16;

/// A Huffman table ready for decoding.
pub(crate) struct Table {
    /// For each LOOKAHEAD-bit prefix: the symbol and the code's length (0: longer).
    lookahead: Box<[(u8, u8); LOOKAHEAD_SIZE]>,
    /// For an AC table, each LOOKAHEAD-bit prefix that holds a whole run/size code and its value bits:
    /// the value, the run, and the bits used (0: not such a prefix). One lookup decodes a
    /// coefficient (`stb_image`'s and jpeg-decoder's "fast AC").
    fast_ac: Box<[(i16, u8, u8); LOOKAHEAD_SIZE]>,
    /// For each code length 1..=16: the largest code of that length, or -1 for none (F.2.2.3).
    maxcode: [i32; MAX_CODE_LEN + 1],
    /// For each code length: the first symbol index minus the first code of that length.
    valoffset: [i32; MAX_CODE_LEN + 1],
    /// Every symbol is below 16: a size with no run, as a DC table's must be.
    sizes_only: bool,
    /// The symbols, in code order: at most 256.
    values: [u8; 256],
}

impl std::fmt::Debug for Table {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Table").field("maxcode", &self.maxcode).finish_non_exhaustive()
    }
}

impl Table {
    /// A table from a DHT segment's code counts per length (16 bytes) and symbols.
    ///
    /// # Errors
    /// [`Error::Corrupt`] when the counts describe more codes than fit their lengths, or more
    /// symbols than 256; [`Error::OutOfMemory`].
    pub(crate) fn new(counts: &[u8; MAX_CODE_LEN], values: &[u8]) -> Result<Self, Error> {
        let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
        if total > 256 || total != values.len() {
            return Err(Error::Corrupt("a Huffman table's counts and symbols disagree"));
        }
        let mut maxcode = [-1i32; MAX_CODE_LEN + 1];
        let mut valoffset = [0i32; MAX_CODE_LEN + 1];
        let mut lookahead = boxed::<_, LOOKAHEAD_SIZE>((0u8, 0u8))?;
        // Canonical codes (C.2): each length's codes follow the last length's, shifted left.
        let mut code = 0i32;
        let mut index = 0i32;
        for (len, &count) in (1u32..=16).zip(counts.iter()) {
            let count = i32::from(count);
            let len_index = usize::try_from(len).map_err(|_e| Error::Corrupt("length"))?;
            if count > 0 {
                if let Some(v) = valoffset.get_mut(len_index) {
                    *v = index.wrapping_sub(code);
                }
                // The codes of this length must fit in `len` bits.
                let last = code.wrapping_add(count).wrapping_sub(1);
                if last >= 1i32.wrapping_shl(len) {
                    return Err(Error::Corrupt("a Huffman table with more codes than fit"));
                }
                if let Some(m) = maxcode.get_mut(len_index) {
                    *m = last;
                }
                if len <= LOOKAHEAD {
                    // Every LOOKAHEAD-bit prefix that starts with one of these codes.
                    let spare = LOOKAHEAD.wrapping_sub(len);
                    for c in code..code.wrapping_add(count) {
                        let symbol_at = usize::try_from(index.wrapping_add(c.wrapping_sub(code)))
                            .map_err(|_e| Error::Corrupt("symbol"))?;
                        let symbol = *values.get(symbol_at).ok_or(Error::Corrupt("symbol"))?;
                        let first =
                            usize::try_from(c).map_err(|_e| Error::Corrupt("code"))? << spare;
                        let n = 1usize << spare;
                        let end = first.saturating_add(n);
                        let length = u8::try_from(len).map_err(|_e| Error::Corrupt("length"))?;
                        for slot in lookahead.get_mut(first..end).unwrap_or_default() {
                            *slot = (symbol, length);
                        }
                    }
                }
                code = code.wrapping_add(count);
                index = index.wrapping_add(count);
            }
            code = code.wrapping_shl(1);
        }
        let mut fast_ac = boxed::<_, LOOKAHEAD_SIZE>((0i16, 0u8, 0u8))?;
        for (prefix, (slot, &(symbol, len))) in
            (0u32..).zip(fast_ac.iter_mut().zip(lookahead.iter()))
        {
            let (run, size) = (symbol >> 4, u32::from(symbol & 0x0F));
            let used = u32::from(len).saturating_add(size);
            if len == 0 || size == 0 || used > LOOKAHEAD {
                continue;
            }
            // The value bits follow the code within the prefix.
            let bits = (prefix >> LOOKAHEAD.saturating_sub(used))
                & (1u32.wrapping_shl(size).wrapping_sub(1));
            let value = extend(i32::try_from(bits).unwrap_or(0), size);
            *slot = (i16::try_from(value).unwrap_or(0), run, u8::try_from(used).unwrap_or(0));
        }
        // Symbols past those given are never reached: no code names them (`maxcode`).
        let mut symbols = [0u8; 256];
        for (slot, &v) in symbols.iter_mut().zip(values) {
            *slot = v;
        }
        let sizes_only = values.iter().all(|&v| v < 16);
        Ok(Self { lookahead, fast_ac, maxcode, valoffset, sizes_only, values: symbols })
    }

    /// Whether this can be a DC table (F.1.2.1.1; libjpeg refuses one with a symbol above 15).
    pub(crate) fn for_dc(&self) -> bool {
        self.sizes_only
    }
}

/// A boxed array of `N` copies of `value`, failing instead of aborting when memory is short (as
/// `Box::new` would).
fn boxed<T: Clone, const N: usize>(value: T) -> Result<Box<[T; N]>, Error> {
    repeated(N, value)?.into_boxed_slice().try_into().map_err(|_e| Error::OutOfMemory)
}

/// `v`, `size` bits read as a coefficient difference (F.2.2.1, EXTEND): a value whose top bit
/// is 0 is negative, v - (2^size - 1).
fn extend(v: i32, size: u32) -> i32 {
    if size == 0 {
        return 0;
    }
    if v < 1i32.wrapping_shl(size.saturating_sub(1)) {
        v.wrapping_sub(1i32.wrapping_shl(size)).wrapping_add(1)
    } else {
        v
    }
}

/// How many bytes of `word` (big-endian: from its top) come before its first 0xFF, 1 to 8;
/// `None` when the first byte is 0xFF. Exact per byte (no borrow between bytes): the high bit
/// of each byte of `!word` that is zero.
fn bytes_before_ff(word: u64) -> Option<u32> {
    /// Each byte's low seven bits.
    const LOW7: u64 = 0x7F7F_7F7F_7F7F_7F7F;
    let x = !word;
    let zero = !((x & LOW7).wrapping_add(LOW7) | x | LOW7);
    let clear = zero.leading_zeros() / 8;
    (clear > 0).then_some(clear)
}

/// Reads bits from entropy-coded data.
#[derive(Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    /// Buffered bits, the next one at bit 63.
    buffer: u64,
    /// How many bits of `buffer` are filled, from data or supplied zeros.
    count: u32,
    /// How many of those (the last) are supplied zeros: only after the data's end.
    padding: u32,
    /// The data ran out, or reached a marker: zeros are supplied from here on.
    exhausted: bool,
    /// The data had run out before the last restart, which found no marker to go on from: the
    /// blocks up to the next restart have none either (libjpeg's `insufficient_data`, kept over).
    starved: bool,
    /// Something was wrong since the start: a code no table defines, data that ran out, a restart
    /// marker that was not where or which it should be.
    damaged: bool,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            at: 0,
            buffer: 0,
            count: 0,
            padding: 0,
            exhausted: false,
            starved: false,
            damaged: false,
        }
    }

    /// Fills the buffer: the common case inline (the next bytes, up to the first 0xFF, in one
    /// load), the rest out of line.
    #[inline]
    fn refill(&mut self) {
        if !self.exhausted
            && let Some(word) = self.data.get(self.at..self.at.saturating_add(8))
            && let Ok(word) = <[u8; 8]>::try_from(word)
            && let word = u64::from_be_bytes(word)
            && let Some(clear) = bytes_before_ff(word)
        {
            let take = ((64u32.saturating_sub(self.count)) / 8).min(clear);
            let bits = take.saturating_mul(8);
            self.buffer |= word
                .wrapping_shr(64u32.saturating_sub(bits))
                .wrapping_shl(64u32.saturating_sub(self.count).saturating_sub(bits));
            self.at = self.at.saturating_add(usize::try_from(take).unwrap_or(0));
            self.count = self.count.saturating_add(bits);
            if self.count > 56 {
                return;
            }
        }
        self.refill_slow();
    }

    /// Fills the buffer to at least 57 bits: eight bytes at a time where none is 0xFF, else byte
    /// by byte, undoing stuffing and stopping at a marker.
    #[cold]
    fn refill_slow(&mut self) {
        while self.count <= 56 {
            if self.exhausted {
                self.count = self.count.saturating_add(8);
                self.padding = self.padding.saturating_add(8);
                continue;
            }
            if let Some(word) = self.data.get(self.at..self.at.saturating_add(8))
                && let Ok(word) = <[u8; 8]>::try_from(word)
                && let word = u64::from_be_bytes(word)
                && let Some(clear) = bytes_before_ff(word)
            {
                // As many whole bytes as fit (1 to 8), and none from the first 0xFF on: that one
                // is a marker or a stuffed byte, for the careful path below.
                let take = ((64u32.saturating_sub(self.count)) / 8).min(clear);
                let bits = take.saturating_mul(8);
                self.buffer |= word
                    .wrapping_shr(64u32.saturating_sub(bits))
                    .wrapping_shl(64u32.saturating_sub(self.count).saturating_sub(bits));
                self.at = self.at.saturating_add(usize::try_from(take).unwrap_or(0));
                self.count = self.count.saturating_add(bits);
                continue;
            }
            let byte = match self.data.get(self.at) {
                None => {
                    self.exhausted = true;
                    continue;
                }
                Some(0xFF) => {
                    // Then a stuffed zero is the byte 0xFF (fill between them passed over, as
                    // libjpeg does); anything else is a marker (or the end): no more data here.
                    let rest = self.data.get(self.at..).unwrap_or_default();
                    let fill = rest.iter().take_while(|&&b| b == 0xFF).count();
                    if rest.get(fill) != Some(&0x00) {
                        // Left at the last 0xFF: a run of fill is read once, not again at every
                        // restart (1 MiB of it took 8.6 s in a 1024-square image; found by
                        // tests/meter.rs).
                        self.at = self.at.saturating_add(fill.saturating_sub(1));
                        self.exhausted = true;
                        continue;
                    }
                    self.at = self.at.saturating_add(fill).saturating_add(1);
                    0xFF
                }
                Some(&b) => {
                    self.at = self.at.saturating_add(1);
                    b
                }
            };
            self.buffer |= u64::from(byte).wrapping_shl(56u32.saturating_sub(self.count));
            self.count = self.count.saturating_add(8);
        }
    }

    /// Takes `n` bits out of the buffer. Every caller refills first to at least `n` bits, so the
    /// count cannot go below zero (and if it did, it would wrap high and stop refills: zeros,
    /// never a panic).
    #[inline]
    fn consume(&mut self, n: u32) {
        self.buffer = self.buffer.wrapping_shl(n);
        self.count = self.count.wrapping_sub(n);
    }

    /// Whether anything was wrong with the data so far.
    pub(crate) fn damaged(&self) -> bool {
        self.damaged || self.insufficient()
    }

    /// Notes damage the caller found.
    pub(crate) fn damage(&mut self) {
        self.damaged = true;
    }

    /// Whether a supplied zero has been used: the data ended before its MCUs did. The
    /// padding sits at the end of the buffered bits, and once the data has ended padding and
    /// count grow together, so "more padding than buffered bits" stays true once it is: it is
    /// asked here rather than checked on every consume.
    pub(crate) fn insufficient(&self) -> bool {
        self.starved || self.padding > self.count
    }

    /// The next `n` bits (0..=16), as an unsigned number.
    pub(crate) fn bits(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        if self.count < n {
            self.refill();
        }
        let v = self.buffer.wrapping_shr(64u32.saturating_sub(n));
        self.consume(n);
        u32::try_from(v).unwrap_or(0)
    }

    /// One bit (refinement scans read many).
    #[inline]
    pub(crate) fn bit(&mut self) -> u32 {
        if self.count == 0 {
            self.refill();
        }
        let v = self.buffer >> 63;
        self.consume(1);
        u32::try_from(v).unwrap_or(0)
    }

    /// The next LOOKAHEAD bits, unconsumed (the buffer refilled first if it holds fewer than 16).
    #[inline]
    fn peek(&mut self) -> usize {
        if self.count < 16 {
            self.refill();
        }
        usize::try_from(self.buffer >> (64 - LOOKAHEAD)).unwrap_or(0)
    }

    /// A whole AC coefficient from `table`'s fast table, as (run, value), when the next bits
    /// hold one; else nothing is consumed.
    #[inline]
    pub(crate) fn fast_ac(&mut self, table: &Table) -> Option<(u8, i16)> {
        let peek = self.peek();
        let &(value, run, used) = table.fast_ac.get(peek)?;
        if used == 0 {
            return None;
        }
        self.consume(u32::from(used));
        Some((run, value))
    }

    /// The next Huffman symbol of `table`: one lookup for a code of up to `LOOKAHEAD` bits,
    /// else the canonical walk, kept out of line. A code the table does not define is damage, and
    /// reads as symbol 0, as in libjpeg.
    #[inline]
    pub(crate) fn symbol(&mut self, table: &Table) -> u8 {
        let peek = self.peek();
        if let Some(&(symbol, len)) = table.lookahead.get(peek)
            && len > 0
        {
            self.consume(u32::from(len));
            return symbol;
        }
        self.symbol_slow(table)
    }

    /// A code longer than the lookahead: the canonical walk (F.2.2.3), one length at a time.
    #[cold]
    fn symbol_slow(&mut self, table: &Table) -> u8 {
        let mut code = 0i32;
        for len in 1..=MAX_CODE_LEN {
            code = code.wrapping_shl(1) | i32::try_from(self.bit()).unwrap_or(0);
            let max = table.maxcode.get(len).copied().unwrap_or(-1);
            if code <= max {
                let offset = table.valoffset.get(len).copied().unwrap_or(0);
                let at = usize::try_from(code.wrapping_add(offset)).unwrap_or(usize::MAX);
                return table.values.get(at).copied().unwrap_or(0);
            }
        }
        // No code of 16 bits either. libjpeg finds that out one bit later (jdhuff.c,
        // `jpeg_huff_decode`: its sentinel is a code of length 17): what follows is read from
        // the same bit as there.
        let _seventeenth = self.bit();
        self.damaged = true;
        0
    }

    /// `size` bits as a signed coefficient difference (F.2.2.1, EXTEND).
    pub(crate) fn receive_extend(&mut self, size: u8) -> i32 {
        let size = u32::from(size.min(16));
        let v = i32::try_from(self.bits(size)).unwrap_or(0);
        extend(v, size)
    }

    /// Starts afresh after a restart interval (F.2.2.5): the buffered bits are dropped, and the
    /// reader moves past the restart marker due, number `due` (0 to 7). The reader never reads
    /// past a marker, so the next one is at or after `at`; bytes before it are skipped.
    ///
    /// When the next marker is another, this decides as libjpeg does (jdmarker.c,
    /// `jpeg_resync_to_restart`), so that the data after the damage lands in its place as often
    /// as it can: a restart marker one or two ahead of the one due is left for its own turn, and
    /// this interval has no data; one or two behind is passed over; any other is taken for the
    /// one due. A marker no JPEG has is passed over, and one that ends the scan is left.
    pub(crate) fn restart(&mut self, due: u8) {
        let starved = self.insufficient();
        self.damaged |= starved;
        self.buffer = 0;
        self.count = 0;
        self.padding = 0;
        loop {
            let rest = self.data.get(self.at..).unwrap_or_default();
            let skipped = rest.iter().take_while(|&&b| b != 0xFF).count();
            let fill = rest.iter().skip(skipped).take_while(|&&b| b == 0xFF).count();
            self.damaged |= skipped > 0;
            let after = self.at.saturating_add(skipped).saturating_add(fill).saturating_add(1);
            let marker = rest.get(skipped.saturating_add(fill)).copied();
            let ahead = match marker {
                // How far ahead of the one due, around the cycle of 8.
                Some(m @ RST0..=RST7) => m.wrapping_sub(RST0).wrapping_sub(due) & 7,
                // Stuffing, or no JPEG marker: passed over.
                Some(0..SOF0) => {
                    self.damaged = true;
                    self.at = after;
                    continue;
                }
                // The end, or a marker of another kind: no data until something follows it.
                Some(_) | None => 1,
            };
            self.damaged |= ahead != 0;
            match ahead {
                1 | 2 => {
                    // At the marker's own 0xFF, the fill before it read once and for all.
                    self.at =
                        self.at.saturating_add(skipped).saturating_add(fill.saturating_sub(1));
                    self.exhausted = true;
                    self.starved = starved;
                    return;
                }
                6 | 7 => self.at = after,
                _ => {
                    self.at = after;
                    self.exhausted = false;
                    self.starved = false;
                    return;
                }
            }
        }
    }
}
