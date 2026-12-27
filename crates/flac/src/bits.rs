//! Bits, the first of each byte first (RFC 9639, 5).

/// Bits that are held at once, after [`Bits::fill`] never fewer than [`FILLED`].
const HELD: u32 = 64;
/// The most that can be asked for in one step.
pub(crate) const FILLED: u32 = 56;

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
    pub(crate) fn signed(&mut self, count: u32) -> i64 {
        if count == 0 {
            return 0;
        }
        let up = HELD.wrapping_sub(count);
        self.long(count).wrapping_shl(up).cast_signed().wrapping_shr(up)
    }

    pub(crate) fn flag(&mut self) -> bool {
        self.long(1) == 1
    }

    /// How many zeros there are before a one, which is read too.
    pub(crate) fn zeros(&mut self) -> u32 {
        let mut all = 0u32;
        loop {
            let own = self.held.leading_zeros();
            if own < self.count {
                self.drop(own.wrapping_add(1));
                return all.wrapping_add(own);
            }
            all = all.wrapping_add(self.count);
            (self.held, self.count) = (0, 0);
            if self.is_over() || self.next >= self.data.len() {
                // (So that it is known.)
                self.next = usize::MAX;
                return all;
            }
            self.fill();
        }
    }

    /// A number of what is left after a prediction (RFC 9639, 9.2.7.2): its high part as so many zeros, `low` bits below it, and its sign last.
    #[inline]
    pub(crate) fn rice(&mut self, low: u32) -> i32 {
        if self.count < FILLED {
            self.fill();
        }
        let zeros = self.held.leading_zeros();
        let long = zeros.wrapping_add(1).wrapping_add(low);
        let own = if long <= self.count {
            // (All at once, as nearly always: the one before the low bits is taken away again.)
            let own = self.held.wrapping_shr(HELD.wrapping_sub(long)).to_le_bytes();
            self.drop(long);
            let own = u32::from_le_bytes([own[0], own[1], own[2], own[3]]);
            own.wrapping_add(zeros.wrapping_sub(1).wrapping_shl(low))
        } else {
            let high = self.zeros();
            high.wrapping_shl(low) | self.get(low)
        };
        own.wrapping_shr(1).cast_signed() ^ (own & 1).cast_signed().wrapping_neg()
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
