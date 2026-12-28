//! Bits, the first of a byte being its highest; and the parts that a film of the advanced profile is cut into.

use crate::Error;

/// Bits of data that go on without end: past what there is they are 0.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// How many bits were read.
    at: usize,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// The next 32 bits, the first the highest, and none of them read.
    #[inline]
    pub(crate) fn next(&self) -> u32 {
        let rest = self.data.get(self.at.wrapping_shr(3)..).unwrap_or_default();
        let eight =
            rest.first_chunk::<8>().map_or_else(|| last(rest), |own| u64::from_be_bytes(*own));
        let eight = eight.wrapping_shl(u32::try_from(self.at & 7).unwrap_or(0));
        u32::try_from(eight.wrapping_shr(32)).unwrap_or(0)
    }

    #[inline]
    pub(crate) fn skip(&mut self, bits: u32) {
        self.at = self.at.saturating_add(usize::try_from(bits).unwrap_or(usize::MAX));
    }

    /// The number that the next bits are: 1 to 32 of them.
    #[inline]
    pub(crate) fn read(&mut self, bits: u32) -> u32 {
        let own = self.next().wrapping_shr(32u32.wrapping_sub(bits));
        self.skip(bits);
        own
    }

    /// The same for up to 16 bits, none of them among those, as a number that can be less than others.
    #[inline]
    pub(crate) fn number(&mut self, bits: u32) -> i32 {
        if bits == 0 { 0 } else { i32::try_from(self.read(bits)).unwrap_or(0) }
    }

    /// The same for up to 8 bits.
    #[inline]
    pub(crate) fn small(&mut self, bits: u32) -> u8 {
        u8::try_from(self.read(bits)).unwrap_or(u8::MAX)
    }

    #[inline]
    pub(crate) fn flag(&mut self) -> bool {
        self.read(1) == 1
    }

    /// How many bits are 1 before one that is 0, or before so many of them are.
    pub(crate) fn ones(&mut self, most: u32) -> u32 {
        let own = self.next().leading_ones();
        self.skip(own.saturating_add(1).min(most));
        own.min(most)
    }

    /// The same for bits that are 0.
    pub(crate) fn zeros(&mut self, most: u32) -> u32 {
        let own = self.next().leading_zeros();
        self.skip(own.saturating_add(1).min(most));
        own.min(most)
    }

    /// Goes on to where a byte begins.
    pub(crate) fn align(&mut self) {
        self.at = self.at.saturating_add(7) & !7;
    }

    #[cfg(test)]
    pub(crate) fn at(&self) -> usize {
        self.at
    }

    /// Whether more was read than there was.
    pub(crate) fn is_over(&self) -> bool {
        self.at > self.data.len().saturating_mul(8)
    }
}

/// The last bytes, fewer than 8, and then zeros.
#[cold]
fn last(rest: &[u8]) -> u64 {
    let mut eight = [0; 8];
    for (to, from) in eight.iter_mut().zip(rest) {
        *to = *from;
    }
    u64::from_be_bytes(eight)
}

/// What begins with a start code (annex E): the last byte of the code, where that ends, and all after it up to the next.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Unit<'a> {
    pub(crate) kind: u8,
    pub(crate) at: usize,
    pub(crate) rest: &'a [u8],
}

/// All parts of some data from a place on, in their order.
#[derive(Clone, Debug)]
pub(crate) struct Units<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) at: usize,
}

/// Where the next start code begins, from a place on.
pub(crate) fn code(data: &[u8], mut at: usize) -> Option<usize> {
    while let Some(&[a, b, c, ..]) = data.get(at..) {
        if c > 1 {
            at = at.saturating_add(3);
        } else if (a, b, c) == (0, 0, 1) {
            return Some(at);
        } else {
            at = at.saturating_add(1);
        }
    }
    None
}

impl<'a> Iterator for Units<'a> {
    type Item = Unit<'a>;

    fn next(&mut self) -> Option<Unit<'a>> {
        let own = code(self.data, self.at)?.saturating_add(3);
        let kind = *self.data.get(own)?;
        let at = own.saturating_add(1);
        self.at = code(self.data, at).unwrap_or(self.data.len());
        Some(Unit { kind, at, rest: self.data.get(at..self.at)? })
    }
}

/// The data of a part without the bytes that only keep it from looking like a start code (§E.2): each 3 after two zeros.
pub(crate) fn plain(data: &[u8]) -> Result<Vec<u8>, Error> {
    let mut all = Vec::new();
    all.try_reserve_exact(data.len()).map_err(|_e| Error::OutOfMemory)?;
    let mut rest = data;
    // (What is between two such bytes, and then the zeros before the second.)
    loop {
        let found = rest.windows(3).position(|own| own == [0, 0, 3]);
        let Some(at) = found.map(|own| own.saturating_add(2)) else { break };
        all.extend_from_slice(rest.get(..at).unwrap_or_default());
        rest = rest.get(at.saturating_add(1)..).unwrap_or_default();
    }
    all.extend_from_slice(rest);
    Ok(all)
}
