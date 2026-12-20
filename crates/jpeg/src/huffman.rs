//! Huffman decoding (T.81 Annex C and F.2.2): tables from DHT segments, and a bit reader over
//! entropy-coded data that undoes byte stuffing and stops at markers.
//!
//! The reader keeps up to 64 bits buffered. Codes of up to [`LOOKAHEAD`] bits decode with one
//! table lookup; longer ones walk the canonical code lengths (F.2.2.3). Past the end of the
//! data, or at a marker, the reader supplies zero bits, as libjpeg does, and remembers that it
//! did: a truncated image decodes to the end, grey where data is missing, and says so.

use crate::Error;

/// Bits decoded by one lookup: a code this long or shorter needs no loop. 9 covers almost every
/// code in practice (libjpeg-turbo uses 8; 9 costs a 512-entry table per Huffman table).
const LOOKAHEAD: u32 = 9;

/// The entries in the lookahead table (2^9).
const LOOKAHEAD_SIZE: usize = 1 << LOOKAHEAD;

/// The longest Huffman code (T.81 C.2: 16 bits).
const MAX_CODE_LEN: usize = 16;

/// A Huffman table ready for decoding.
#[derive(Clone)]
pub(crate) struct Table {
    /// For each 9-bit prefix: the symbol and the code's length (0: longer than 9 bits).
    lookahead: Box<[(u8, u8); LOOKAHEAD_SIZE]>,
    /// For each code length 1..=16: the largest code of that length, or -1 for none (F.2.2.3).
    maxcode: [i32; MAX_CODE_LEN + 1],
    /// For each code length: the first symbol index minus the first code of that length.
    valoffset: [i32; MAX_CODE_LEN + 1],
    /// The symbols, in code order.
    values: Vec<u8>,
}

impl std::fmt::Debug for Table {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Table").field("symbols", &self.values.len()).finish_non_exhaustive()
    }
}

impl Table {
    /// A table from a DHT segment's code counts per length (16 bytes) and symbols.
    ///
    /// # Errors
    /// [`Error::Corrupt`] when the counts describe more codes than fit their lengths, or more
    /// symbols than 256.
    pub(crate) fn new(counts: &[u8; MAX_CODE_LEN], values: &[u8]) -> Result<Self, Error> {
        let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
        if total > 256 || total != values.len() {
            return Err(Error::Corrupt("a Huffman table's counts and symbols disagree"));
        }
        let mut maxcode = [-1i32; MAX_CODE_LEN + 1];
        let mut valoffset = [0i32; MAX_CODE_LEN + 1];
        let mut lookahead = Box::new([(0u8, 0u8); LOOKAHEAD_SIZE]);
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
                    // Every 9-bit prefix that starts with one of these codes.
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
        Ok(Self { lookahead, maxcode, valoffset, values: values.to_vec() })
    }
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
    /// How many of those came from data (they come first: zeros only follow the data's end).
    real: u32,
    /// The data ran out, or reached a marker: zeros are supplied from here on.
    exhausted: bool,
    /// A supplied zero was used: the scan's data ended before its MCUs did.
    pub(crate) insufficient: bool,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0, buffer: 0, count: 0, real: 0, exhausted: false, insufficient: false }
    }

    /// Fills the buffer to at least 57 bits.
    fn refill(&mut self) {
        while self.count <= 56 {
            if self.exhausted {
                self.count = self.count.saturating_add(8);
                continue;
            }
            let byte = match self.data.get(self.at) {
                None => {
                    self.exhausted = true;
                    continue;
                }
                Some(0xFF) => {
                    // A stuffed zero is the byte 0xFF; anything else is a marker (or the end):
                    // no more data in this segment.
                    if self.data.get(self.at.saturating_add(1)) != Some(&0x00) {
                        self.exhausted = true;
                        continue;
                    }
                    self.at = self.at.saturating_add(2);
                    0xFF
                }
                Some(&b) => {
                    self.at = self.at.saturating_add(1);
                    b
                }
            };
            self.buffer |= u64::from(byte) << (56u32.saturating_sub(self.count));
            self.count = self.count.saturating_add(8);
            self.real = self.real.saturating_add(8);
        }
    }

    /// Takes `n` bits out of the buffer (the caller has refilled it).
    fn consume(&mut self, n: u32) {
        self.buffer = self.buffer.checked_shl(n).unwrap_or(0);
        self.count = self.count.saturating_sub(n);
        if n > self.real {
            self.insufficient = true;
        }
        self.real = self.real.saturating_sub(n);
    }

    /// The next `n` bits (1..=16), as an unsigned number.
    pub(crate) fn bits(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        if self.count < n {
            self.refill();
        }
        let v = self.buffer >> (64u32.saturating_sub(n));
        self.consume(n);
        u32::try_from(v).unwrap_or(0)
    }

    pub(crate) fn bit(&mut self) -> u32 {
        self.bits(1)
    }

    /// The next Huffman symbol of `table`.
    ///
    /// # Errors
    /// [`Error::Corrupt`] for a code the table does not define.
    pub(crate) fn symbol(&mut self, table: &Table) -> Result<u8, Error> {
        if self.count < 16 {
            self.refill();
        }
        let peek = usize::try_from(self.buffer >> (64 - LOOKAHEAD)).unwrap_or(0);
        if let Some(&(symbol, len)) = table.lookahead.get(peek)
            && len > 0
        {
            self.consume(u32::from(len));
            return Ok(symbol);
        }
        // Longer than the lookahead: the canonical walk (F.2.2.3), one length at a time.
        let mut code = 0i32;
        for len in 1..=MAX_CODE_LEN {
            code = code.wrapping_shl(1) | i32::try_from(self.bit()).unwrap_or(0);
            let max = table.maxcode.get(len).copied().unwrap_or(-1);
            if code <= max {
                let offset = table.valoffset.get(len).copied().unwrap_or(0);
                let at = usize::try_from(code.wrapping_add(offset))
                    .map_err(|_e| Error::Corrupt("code"))?;
                return table
                    .values
                    .get(at)
                    .copied()
                    .ok_or(Error::Corrupt("a Huffman code past its table"));
            }
        }
        Err(Error::Corrupt("a Huffman code no table defines"))
    }

    /// `size` bits as a signed coefficient difference (F.2.2.1, EXTEND).
    pub(crate) fn receive_extend(&mut self, size: u8) -> i32 {
        let size = u32::from(size.min(16));
        if size == 0 {
            return 0;
        }
        let v = i32::try_from(self.bits(size)).unwrap_or(0);
        // A value whose top bit is 0 is negative: v - (2^size - 1).
        if v < 1i32.wrapping_shl(size.saturating_sub(1)) {
            v.wrapping_sub(1i32.wrapping_shl(size)).wrapping_add(1)
        } else {
            v
        }
    }

    /// Starts afresh after a restart interval (F.2.2.5): the buffered bits are dropped, and the
    /// reader moves past the next restart marker. The reader never reads past a marker, so the
    /// marker is at or after `at`; any bytes before it (corrupt data: an interval longer than
    /// its MCUs) are skipped, as libjpeg's resynchronisation does. Another marker first (EOI,
    /// a new scan) leaves the reader supplying zeros.
    pub(crate) fn restart(&mut self) {
        self.buffer = 0;
        self.count = 0;
        self.real = 0;
        let mut i = self.at;
        loop {
            match (self.data.get(i), self.data.get(i.saturating_add(1))) {
                (Some(0xFF), Some(0x00)) => i = i.saturating_add(2),
                (Some(0xFF), Some(0xFF)) => i = i.saturating_add(1),
                (Some(0xFF), Some(0xD0..=0xD7)) => {
                    self.at = i.saturating_add(2);
                    self.exhausted = false;
                    return;
                }
                // The end, or another marker first.
                (None | Some(0xFF), _) => {
                    self.at = i;
                    self.exhausted = true;
                    self.insufficient = true;
                    return;
                }
                (Some(_), _) => i = i.saturating_add(1),
            }
        }
    }
}
