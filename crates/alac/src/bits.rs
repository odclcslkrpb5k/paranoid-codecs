//! Bits, the first of each byte first.

/// Bits that are held at once, after [`Bits::fill`] never fewer than [`FILLED`].
const HELD: u32 = 64;
/// The most that can be asked for in one step.
pub(crate) const FILLED: u32 = 56;

/// The most ones there are before what is stored in another way.
pub(crate) const ONES: u32 = 9;

#[derive(Clone)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// The next byte that is not counted among those held.
    next: usize,
    /// The bits that come next, from the top. (Below those that are counted may be some that are not yet: they come again, and are the same.)
    held: u64,
    count: u32,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, next: 0, held: 0, count: 0 }
    }

    /// Past the end there are zeros.
    #[inline]
    fn fill(&mut self) {
        let rest = self.data.get(self.next..).unwrap_or_default();
        let own = rest.first_chunk::<8>().map_or_else(
            || {
                let mut own = [0; 8];
                for (to, from) in own.iter_mut().zip(rest) {
                    *to = *from;
                }
                u64::from_be_bytes(own)
            },
            |own| u64::from_be_bytes(*own),
        );
        self.held |= own.wrapping_shr(self.count);
        let bytes = HELD.wrapping_sub(1).wrapping_sub(self.count).wrapping_shr(3);
        self.next = self.next.saturating_add(usize::try_from(bytes).unwrap_or(0));
        self.count = self.count.wrapping_add(bytes.wrapping_mul(8));
    }

    #[inline]
    fn drop(&mut self, count: u32) {
        self.held = self.held.wrapping_shl(count);
        self.count = self.count.wrapping_sub(count);
    }

    /// So many bits, [`FILLED`] at the most, as a number.
    #[inline]
    pub(crate) fn long(&mut self, count: u32) -> u64 {
        if count == 0 {
            return 0;
        }
        if self.count < count {
            self.fill();
        }
        let own = self.held.wrapping_shr(HELD.wrapping_sub(count));
        self.drop(count);
        own
    }

    /// The same of 32 at the most.
    pub(crate) fn get(&mut self, count: u32) -> u32 {
        let [_, _, _, _, a, b, c, d] = self.long(count.min(32)).to_be_bytes();
        u32::from_be_bytes([a, b, c, d])
    }

    /// The same of a number with a sign.
    pub(crate) fn signed(&mut self, count: u32) -> i32 {
        let up = 32u32.saturating_sub(count).min(31);
        self.get(count).wrapping_shl(up).cast_signed().wrapping_shr(up)
    }

    pub(crate) fn flag(&mut self) -> bool {
        self.long(1) == 1
    }

    /// How many ones come next, nine at the most: that many are read, and the nought after fewer than nine.
    #[inline]
    pub(crate) fn ones(&mut self) -> u32 {
        if self.count < FILLED {
            self.fill();
        }
        let own = self.held.leading_ones().min(ONES);
        self.drop(if own < ONES { own.wrapping_add(1) } else { own });
        own
    }

    /// The next bits, that may be read after it or not.
    #[inline]
    pub(crate) fn peek(&mut self, count: u32) -> u64 {
        if self.count < count {
            self.fill();
        }
        self.held.wrapping_shr(1).wrapping_shr(HELD.wrapping_sub(1).wrapping_sub(count))
    }

    /// Goes past so many bits.
    pub(crate) fn skip(&mut self, count: usize) {
        let own = u32::try_from(count).unwrap_or(u32::MAX);
        if own <= self.count {
            self.drop(own);
            return;
        }
        let more = count.saturating_sub(usize::try_from(self.count).unwrap_or(0));
        (self.held, self.count) = (0, 0);
        self.next = self.next.saturating_add(more >> 3);
        self.long(u32::try_from(more & 7).unwrap_or(0));
    }

    /// Goes on to the next whole byte.
    pub(crate) fn align(&mut self) {
        self.drop(self.count & 7);
    }

    /// How many bytes were read, with one that was only begun.
    pub(crate) fn read(&self) -> usize {
        self.next.saturating_sub(usize::try_from(self.count.wrapping_shr(3)).unwrap_or(0))
    }

    /// More was read than there is.
    pub(crate) fn is_over(&self) -> bool {
        self.read() > self.data.len()
    }
}
