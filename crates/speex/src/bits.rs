//! Reads the bits of a packet, the highest of each byte first.

#[derive(Clone, Debug)]
pub(crate) struct Bits<'a> {
    own: &'a [u8],
    /// The next bit.
    at: usize,
    /// More was asked for than there is: from then on all are 0.
    is_over: bool,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(own: &'a [u8]) -> Self {
        Self { own, at: 0, is_over: false }
    }

    pub(crate) fn is_over(&self) -> bool {
        self.is_over
    }

    /// How many are left.
    pub(crate) fn left(&self) -> usize {
        if self.is_over { 0 } else { self.own.len().saturating_mul(8).saturating_sub(self.at) }
    }

    /// Whether all that is left is what fills the last byte: less than a frame begins with, and a 0 and nothing but 1 after it, or nothing.
    pub(crate) fn is_filled(&self) -> bool {
        let mut rest = self.clone();
        let is_first = rest.left() == 0 || !rest.flag();
        !self.is_over && self.left() < 5 && is_first && (0..rest.left()).all(|_| rest.flag())
    }

    /// Passes so many over.
    pub(crate) fn skip(&mut self, count: usize) {
        self.is_over |= count > self.left();
        self.at = self.at.saturating_add(count);
    }

    /// The next, of which there are at most 8.
    pub(crate) fn get(&mut self, count: u8) -> usize {
        let from = self.at;
        self.skip(count.into());
        if self.is_over {
            return 0;
        }
        let byte = |at: usize| self.own.get(at).copied().unwrap_or(0);
        let first = from.wrapping_shr(3);
        let two = u16::from_be_bytes([byte(first), byte(first.saturating_add(1))]);
        let shift = u32::try_from(from & 7).unwrap_or(0);
        let all = two.wrapping_shl(shift).wrapping_shr(16u32.saturating_sub(count.into()) & 15);
        if count == 0 { 0 } else { all.into() }
    }

    pub(crate) fn flag(&mut self) -> bool {
        self.get(1) == 1
    }

    /// Whether the next is 1, which is left where it is.
    pub(crate) fn is_next(&self) -> bool {
        self.clone().flag()
    }
}
