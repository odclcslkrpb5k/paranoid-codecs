//! Codes of several lengths, and the bits that they are read from.

use crate::Error;

/// Codes up to so many bits are found at once.
const FAST: u32 = 11;
/// The longest that a code can be, and one more.
const LONGEST: usize = 32;

/// One code: the bits, moved up to the highest of 32, how many they are, and what it means.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct One {
    pub(crate) bits: u32,
    pub(crate) long: u8,
    pub(crate) means: u16,
}

/// A table of codes.
#[derive(Clone, Debug)]
pub(crate) struct Code {
    /// What the next bits mean, and how many of them. No bits where the code is longer.
    fast: Vec<(u16, u8)>,
    /// All, by their bits.
    all: Vec<One>,
}

impl Code {
    /// By how long the code of each number is, or 0 for one that has none. The longest are first, from 0 up.
    pub(crate) fn new(long: &[u8]) -> Result<Self, Error> {
        let mut counts = [0u32; LONGEST];
        for own in long {
            if let Some(count) = counts.get_mut(usize::from(*own)) {
                *count = count.saturating_add(1);
            }
        }
        let mut next = [0u32; LONGEST];
        let mut first = 0u32;
        // (Of no bits there is no code.)
        for (to, count) in next.iter_mut().rev().zip(counts.iter().rev()).take(LONGEST - 1) {
            *to = first;
            let end = first.saturating_add(*count);
            if end & 1 > 0 {
                return Err(Error::Corrupt("codes that do not fit into each other"));
            }
            first = end >> 1;
        }
        // (Of the shortest, one bit long, there are two at the most.)
        if first > 1 {
            return Err(Error::Corrupt("more codes than there is room for"));
        }
        let mut all = Vec::new();
        all.try_reserve_exact(long.len()).map_err(|_e| Error::OutOfMemory)?;
        for (own, means) in long.iter().zip(0..=u16::MAX) {
            let Some(next) = next.get_mut(usize::from(*own)).filter(|_| *own > 0) else { continue };
            let up = 32u32.saturating_sub(u32::from(*own));
            all.push(One { bits: next.wrapping_shl(up), long: *own, means });
            *next = next.saturating_add(1);
        }
        Self::of(all)
    }

    /// Of codes that are told.
    pub(crate) fn of(mut all: Vec<One>) -> Result<Self, Error> {
        all.sort_unstable();
        let mut fast = crate::many(1usize.wrapping_shl(FAST), (0u16, 0u8))?;
        for own in all.iter().filter(|own| u32::from(own.long) <= FAST) {
            let from = own.bits.wrapping_shr(32u32.saturating_sub(FAST));
            let count = 1usize.wrapping_shl(FAST.saturating_sub(own.long.into()));
            for to in fast.iter_mut().skip(crate::size(from)).take(count) {
                *to = (own.means, own.long);
            }
        }
        Ok(Self { fast, all })
    }

    /// What code begins with these bits.
    fn find(&self, bits: u32) -> Option<(u16, u8)> {
        let place = crate::size(bits.wrapping_shr(32u32.saturating_sub(FAST)));
        if let Some(own @ (_, 1..)) = self.fast.get(place) {
            return Some(*own);
        }
        let after = self.all.partition_point(|own| own.bits <= bits);
        let own = self.all.get(after.checked_sub(1)?)?;
        let is_own = (own.bits ^ bits).leading_zeros() >= u32::from(own.long);
        is_own.then_some((own.means, own.long))
    }
}

/// The bytes of whole fours, each four from its last to its first.
pub(crate) fn turned(data: &[u8]) -> impl Iterator<Item = u8> {
    data.as_chunks().0.iter().flat_map(|[a, b, c, d]| [*d, *c, *b, *a])
}

/// Bits of numbers of 32, whose lowest byte is stored first: the highest bit first.
pub(crate) struct Bits<'a> {
    data: std::slice::Iter<'a, [u8; 4]>,
    /// The next ones, from the highest on.
    now: u64,
    left: u32,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data: data.as_chunks().0.iter(), now: 0, left: 0 }
    }

    #[inline]
    fn fill(&mut self) {
        if self.left < 32
            && let Some(own) = self.data.next()
        {
            let up = 32u32.wrapping_sub(self.left);
            self.now |= u64::from(u32::from_le_bytes(*own)).wrapping_shl(up);
            self.left = self.left.wrapping_add(32);
        }
    }

    fn take(&mut self, count: u32) {
        self.now = self.now.wrapping_shl(count);
        self.left = self.left.saturating_sub(count);
    }

    /// Goes on by so many bytes.
    pub(crate) fn skip(&mut self, count: usize) {
        for _ in 0..count {
            self.fill();
            self.take(8);
        }
    }

    /// The next four bytes, if there are so many.
    pub(crate) fn four(&mut self) -> Option<[u8; 4]> {
        self.fill();
        let [a, b, c, d, ..] = self.now.to_be_bytes();
        let own = [a, b, c, d];
        let is_there = self.left >= 32;
        self.take(32);
        is_there.then_some(own)
    }

    /// Two bits. (Those that are missing are 0.)
    pub(crate) fn two(&mut self) -> u16 {
        self.fill();
        let own = u16::from(self.now.to_be_bytes()[0] >> 6);
        self.take(2);
        own
    }

    #[inline]
    pub(crate) fn next(&mut self, code: &Code) -> Option<u16> {
        self.fill();
        let (own, long) = code.find(u32::try_from(self.now >> 32).unwrap_or(0))?;
        let long = u32::from(long);
        if long > self.left {
            return None;
        }
        self.take(long);
        Some(own)
    }
}
