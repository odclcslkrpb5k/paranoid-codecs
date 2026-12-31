//! Golomb-Rice codes (3.8.2), for samples of 8 bits.

/// Bits, the highest of each byte first. Those after the end are 0.
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    now: u64,
    left: u32,
    /// Bytes that were not there.
    missing: u32,
}

/// Zeros before the first 1 of a number that is stored in another way: as it is, less 11.
const ESCAPE: u32 = 12;
/// How many bits say how long a run is, by how long those before were (3.8.2.2.1).
const RUNS: [u8; 41] = [
    0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 9, 10, 11, 12, 13,
    14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
];

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, now: 0, left: 0, missing: 0 }
    }

    /// At least 32 bits, and no more than 64.
    #[inline]
    fn fill(&mut self) {
        while self.left <= 56 {
            let own = if let Some((own, rest)) = self.data.split_first() {
                self.data = rest;
                *own
            } else {
                self.missing = self.missing.saturating_add(1);
                0
            };
            self.now |= u64::from(own).wrapping_shl(56u32.wrapping_sub(self.left));
            self.left = self.left.wrapping_add(8);
        }
    }

    /// The next bits, up to 32. (None at all are 0.)
    #[inline]
    fn take(&mut self, count: u32) -> u32 {
        if self.left < 32 {
            self.fill();
        }
        let own = (self.now >> 1).wrapping_shr(63u32.wrapping_sub(count));
        self.now = self.now.wrapping_shl(count);
        self.left = self.left.saturating_sub(count);
        u32::try_from(own).unwrap_or(0)
    }

    /// Whether all that was taken was there.
    pub(crate) fn is_sound(&self) -> bool {
        self.missing.saturating_mul(8) <= self.left
    }

    /// A number with so many bits below its first part; `bits` are those of one that is stored as it is.
    #[inline]
    fn number(&mut self, low: u32, bits: u32) -> i32 {
        if self.left < 32 {
            self.fill();
        }
        let zeros = self.now.leading_zeros();
        let own = if zeros < ESCAPE {
            let _one = self.take(zeros.wrapping_add(1));
            self.take(low).wrapping_add(zeros.wrapping_shl(low))
        } else {
            let _zeros = self.take(ESCAPE);
            self.take(bits).wrapping_add(11)
        };
        let half = (own >> 1).cast_signed();
        if own & 1 > 0 { half.wrapping_neg().wrapping_sub(1) } else { half }
    }

    /// How long a run is, and whether another one follows it where it ends. `room` is how many samples are left in the line.
    pub(crate) fn run(&mut self, index: &mut usize, room: usize) -> (u32, bool) {
        let long = u32::from(RUNS.get(*index).copied().unwrap_or(24));
        if self.take(1) > 0 {
            let own = 1u32.wrapping_shl(long);
            if crate::size(own) <= room {
                *index = index.saturating_add(1).min(40);
            }
            return (own, true);
        }
        let own = self.take(long);
        *index = index.saturating_sub(1);
        (own, false)
    }
}

/// What a context has learnt: how large differences are, and to which side of 0 they lean (3.8.2.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mean {
    drift: i32,
    sum: i32,
    lean: i32,
    count: i32,
}

impl Mean {
    /// At first (3.8.2.5).
    pub(crate) const FRESH: Self = Self { drift: 0, sum: 4, lean: 0, count: 1 };

    #[inline]
    pub(crate) fn read(&mut self, bits: &mut Bits<'_>, long: u32) -> i32 {
        let mut low = 0u32;
        let mut count = self.count;
        while count < self.sum && low < 24 {
            low = low.wrapping_add(1);
            count = count.wrapping_add(count);
        }
        let mut own = bits.number(low, long);
        if self.drift.wrapping_mul(2) < self.count.wrapping_neg() {
            own = !own;
        }
        // (Cut to its bits, the highest of which is the sign.)
        let up = 32u32.saturating_sub(long);
        let result = own.wrapping_add(self.lean).wrapping_shl(up).wrapping_shr(up);
        self.sum = self.sum.saturating_add(own.saturating_abs());
        self.drift = self.drift.saturating_add(own);
        if self.count == 128 {
            self.count >>= 1;
            self.drift >>= 1;
            self.sum >>= 1;
        }
        self.count = self.count.wrapping_add(1);
        if self.drift <= self.count.wrapping_neg() {
            self.lean = self.lean.wrapping_sub(1).max(-128);
            self.drift = self.drift.saturating_add(self.count).max(1i32.wrapping_sub(self.count));
        } else if self.drift > 0 {
            self.lean = self.lean.wrapping_add(1).min(127);
            self.drift = self.drift.saturating_sub(self.count).min(0);
        }
        result
    }
}
