//! Bits, the first of a byte being its lowest, and the codes that are made of them.

/// The most rows a book has.
pub(crate) const ROWS: usize = 15;

/// Bits of data that go on without end: past what there is they are 0.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// How many bits were read.
    at: usize,
}

/// Which bits are which symbol. Its first row has the symbols that begin with a 0, the next those with 1 and 0, and so on; those of the last begin with
/// ones only. In a row as many bits come after that as are given for it, the highest first, and tell which one of the row it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Book {
    /// How many bits come after, and the first symbol of the row.
    rows: [(u8, u32); ROWS],
    last: u32,
}

impl Book {
    /// `None` without rows, or with more than there can be.
    pub(crate) fn new(own: &[u8]) -> Option<Self> {
        let last = u32::try_from(own.len().checked_sub(1)?).ok()?;
        if own.len() > ROWS {
            return None;
        }
        let mut rows = [(0, 0); ROWS];
        let mut first = 0u32;
        for (to, &bits) in rows.iter_mut().zip(own) {
            *to = (bits & 15, first);
            first = first.saturating_add(1u32.wrapping_shl(u32::from(bits & 15)));
        }
        Some(Self { rows, last })
    }
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// The next 32 bits, the first the lowest, and none of them read.
    #[inline]
    fn next(&self) -> u32 {
        let rest = self.data.get(self.at.wrapping_shr(3)..).unwrap_or_default();
        let eight =
            rest.first_chunk::<8>().map_or_else(|| last(rest), |own| u64::from_le_bytes(*own));
        let eight = eight.wrapping_shr(u32::try_from(self.at & 7).unwrap_or(0));
        u32::try_from(eight & u64::from(u32::MAX)).unwrap_or(0)
    }

    #[inline]
    fn skip(&mut self, bits: u32) {
        self.at = self.at.saturating_add(usize::try_from(bits).unwrap_or(usize::MAX));
    }

    /// The number that the next bits are: 1 to 32 of them.
    #[inline]
    pub(crate) fn read(&mut self, bits: u32) -> u32 {
        let own = self.next() & u32::MAX.wrapping_shr(32u32.wrapping_sub(bits));
        self.skip(bits);
        own
    }

    /// The same, for no more than 8.
    pub(crate) fn small(&mut self, bits: u32) -> u8 {
        u8::try_from(self.read(bits) & 255).unwrap_or(0)
    }

    #[inline]
    pub(crate) fn flag(&mut self) -> bool {
        self.read(1) == 1
    }

    /// The next symbol.
    #[inline]
    pub(crate) fn code(&mut self, book: &Book) -> u32 {
        let next = self.next();
        let row = next.trailing_ones().min(book.last);
        let &(bits, first) =
            usize::try_from(row).ok().and_then(|own| book.rows.get(own)).unwrap_or(&(0, 0));
        // (The last has no 0 after its ones.)
        let before = row.wrapping_add(u32::from(row < book.last));
        let bits = u32::from(bits);
        self.skip(before.wrapping_add(bits));
        // (First all to the top, and then what was first is the highest: and none of 0 bits.)
        let own = next.wrapping_shr(before).reverse_bits().wrapping_shr(1);
        first.wrapping_add(own.wrapping_shr(31u32.wrapping_sub(bits)))
    }

    /// The same, as a number that can be less than 0: 0, 1, -1, 2 and so on.
    #[inline]
    pub(crate) fn signed(&mut self, book: &Book) -> i32 {
        signed(self.code(book))
    }

    /// Goes on to a whole byte.
    pub(crate) fn align(&mut self) {
        self.at = self.at.saturating_add(7) & !7;
    }

    /// How many bytes were begun.
    pub(crate) fn bytes(&self) -> usize {
        self.at.div_ceil(8)
    }

    /// Goes over so many bytes.
    pub(crate) fn pass(&mut self, bytes: usize) {
        self.at = self.at.saturating_add(bytes.saturating_mul(8));
    }

    /// Whether more was read than there was.
    pub(crate) fn is_over(&self) -> bool {
        self.at > self.data.len().saturating_mul(8)
    }
}

/// 0, 1, -1, 2 and so on.
#[inline]
pub(crate) fn signed(own: u32) -> i32 {
    let size = own.wrapping_add(1).wrapping_shr(1).cast_signed();
    if own & 1 == 1 { size } else { size.wrapping_neg() }
}

/// The last bytes, fewer than 8, and then zeros.
#[cold]
fn last(rest: &[u8]) -> u64 {
    let mut eight = [0; 8];
    for (to, from) in eight.iter_mut().zip(rest) {
        *to = *from;
    }
    u64::from_le_bytes(eight)
}
