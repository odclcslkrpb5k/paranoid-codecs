//! The range decoder: values by their odds from the front of a frame, and plain bits from its end (RFC 6716, 4.1).

/// The range is never less than this after a value: 8 bits are read until it is more.
const LEAST: u32 = 1 << 23;
/// Bits that a value holds: 31.
const HELD: u32 = 0x7fff_ffff;

/// A frame, partly read.
#[derive(Clone, Debug)]
pub(crate) struct Range<'a> {
    bytes: &'a [u8],
    /// Bytes read from the front, and from the end.
    front: usize,
    back: usize,
    /// Bits of the end that were read but not yet given, and how many.
    window: u32,
    waiting: u32,
    /// Bits read, with those that the range holds.
    total: u32,
    pub(crate) span: u32,
    value: u32,
    /// The byte of which the last bit is not yet in the value.
    rest: u32,
    /// What one part of the odds is worth.
    part: u32,
}

/// The number of bits that a value has.
pub(crate) fn width(own: u32) -> u32 {
    32u32.wrapping_sub(own.leading_zeros())
}

impl<'a> Range<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        let mut own = Self {
            bytes,
            front: 0,
            back: 0,
            window: 0,
            waiting: 0,
            total: 9,
            span: 128,
            value: 0,
            rest: 0,
            part: 0,
        };
        own.rest = own.next();
        own.value = 127u32.wrapping_sub(own.rest >> 1);
        own.fill();
        own
    }

    fn next(&mut self) -> u32 {
        let own = self.bytes.get(self.front).copied().unwrap_or(0);
        self.front = self.front.saturating_add(1);
        u32::from(own)
    }

    fn fill(&mut self) {
        while self.span <= LEAST {
            self.total = self.total.saturating_add(8);
            self.span = self.span.max(1).wrapping_shl(8);
            let before = self.rest;
            self.rest = self.next();
            let own = (before.wrapping_shl(8) | self.rest) >> 1;
            self.value = self.value.wrapping_shl(8).wrapping_add(255 & !own) & HELD;
        }
    }

    /// Bits of the frame.
    pub(crate) fn bits_of_all(&self) -> u32 {
        u32::try_from(self.bytes.len()).unwrap_or(0).saturating_mul(8)
    }

    /// Takes so many bytes away from the end.
    pub(crate) fn shorten(&mut self, count: usize) {
        self.bytes = self.bytes.get(..self.bytes.len().saturating_sub(count)).unwrap_or_default();
    }

    /// Bits used.
    pub(crate) fn told(&self) -> u32 {
        self.total.wrapping_sub(width(self.span))
    }

    /// Bits used, in 1/8.
    pub(crate) fn told_finely(&self) -> i32 {
        /// Where in a doubling the next 1/8 of a bit begins, of 32,768 to 65,536.
        const EIGHTHS: [u32; 8] = [35733, 38967, 42495, 46340, 50535, 55109, 60097, 65535];
        let width = width(self.span);
        let own = self.span.wrapping_shr(width.wrapping_sub(16));
        let near = (own >> 12) & 7;
        let edge = EIGHTHS.iter().zip(0..8u32).find(|one| one.1 == near).map_or(0, |one| *one.0);
        let part = near.wrapping_add(u32::from(own > edge));
        let all = self.total.wrapping_mul(8);
        all.wrapping_sub(width.wrapping_mul(8).wrapping_add(part)).cast_signed()
    }

    /// Says that all bits are used.
    pub(crate) fn finish(&mut self) {
        self.total = self.total.wrapping_add(self.bits_of_all().wrapping_sub(self.told()));
    }

    /// Where the next value is in odds of so many parts. (`take` has to follow.)
    pub(crate) fn place(&mut self, parts: u32) -> u32 {
        self.part = self.span.checked_div(parts).unwrap_or(1).max(1);
        let own = self.value.checked_div(self.part).unwrap_or(0);
        parts.wrapping_sub(own.saturating_add(1).min(parts))
    }

    /// The same of a power of two.
    pub(crate) fn place_of(&mut self, bits: u32) -> u32 {
        self.place(1u32.wrapping_shl(bits))
    }

    /// Takes the value whose parts are these.
    pub(crate) fn take(&mut self, from: u32, to: u32, parts: u32) {
        let after = self.part.wrapping_mul(parts.wrapping_sub(to));
        self.value = self.value.wrapping_sub(after);
        self.span = if from > 0 {
            self.part.wrapping_mul(to.wrapping_sub(from))
        } else {
            self.span.wrapping_sub(after)
        };
        self.fill();
    }

    /// Whether what happens once in 2 to the `bits` does.
    pub(crate) fn chance(&mut self, bits: u32) -> bool {
        let part = self.span.wrapping_shr(bits);
        let is = self.value < part;
        if is {
            self.span = part;
        } else {
            self.value = self.value.wrapping_sub(part);
            self.span = self.span.wrapping_sub(part);
        }
        self.fill();
        is
    }

    /// Which value, of a list of how many of 2 to the `bits` parts are after each: it ends with 0.
    pub(crate) fn pick(&mut self, odds: &[u8], bits: u32) -> usize {
        let part = self.span.wrapping_shr(bits);
        let mut above = self.span;
        for (at, after) in (0..usize::MAX).zip(odds) {
            let own = part.wrapping_mul(u32::from(*after));
            if self.value >= own {
                self.value = self.value.wrapping_sub(own);
                self.span = above.wrapping_sub(own);
                self.fill();
                return at;
            }
            above = own;
        }
        0
    }

    /// The same of 256 parts, as a number.
    pub(crate) fn value(&mut self, odds: &[u8]) -> i32 {
        i32::try_from(self.pick(odds, 8)).unwrap_or(0)
    }

    /// One of so many values that are as likely, of two at least.
    pub(crate) fn even(&mut self, count: u32) -> u32 {
        let last = count.saturating_sub(1);
        let low = width(last).saturating_sub(8);
        let parts = last.wrapping_shr(low).saturating_add(1);
        let own = self.place(parts);
        self.take(own, own.saturating_add(1), parts);
        if low == 0 { own } else { (own.wrapping_shl(low) | self.bits(low)).min(last) }
    }

    /// Plain bits from the end, 25 at the most.
    pub(crate) fn bits(&mut self, count: u32) -> u32 {
        while self.waiting < count {
            let place = self.bytes.len().checked_sub(self.back.saturating_add(1));
            let own = place.and_then(|at| self.bytes.get(at)).copied().unwrap_or(0);
            self.back = self.back.saturating_add(1);
            self.window |= u32::from(own).wrapping_shl(self.waiting);
            self.waiting = self.waiting.saturating_add(8);
        }
        let own = self.window & 1u32.wrapping_shl(count).wrapping_sub(1);
        self.window = self.window.wrapping_shr(count);
        self.waiting = self.waiting.saturating_sub(count);
        self.total = self.total.saturating_add(count);
        own
    }
}
