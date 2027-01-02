//! The range coder of LZMA (its specification, "Range Decoder"): bits that are likely take less than one.

/// A chance: of 2048, how often a bit is 0.
pub(crate) type Chance = u16;
/// What each begins as: one half.
pub(crate) const EVEN: Chance = 1 << 10;
/// The bits of a chance.
const CHANCE_BITS: u32 = 11;
/// How slowly a chance follows what comes: by 1 of 32.
const SLOWNESS: u32 = 5;
/// Below this, the next byte is taken in.
const TOP: u32 = 1 << 24;

/// One long number, of which a bit after the other is taken.
#[derive(Debug)]
pub(crate) struct Range<'a> {
    rest: &'a [u8],
    width: u32,
    code: u32,
    /// How many bytes were asked for that are not there.
    missing: usize,
}

impl<'a> Range<'a> {
    /// None if there are no five bytes, of which the first is 0.
    pub(crate) fn new(data: &'a [u8]) -> Option<Self> {
        let ([0, code @ ..], rest) = data.split_first_chunk::<5>()? else { return None };
        Some(Self { rest, width: u32::MAX, code: u32::from_be_bytes(*code), missing: 0 })
    }

    /// Whether all was taken as it was written: then nothing is left over, and nothing was missing.
    pub(crate) fn is_done(&self) -> bool {
        self.code == 0 && self.missing == 0
    }

    /// What was not read, or None if more was asked for than there is.
    pub(crate) fn rest(&self) -> Option<&'a [u8]> {
        (self.missing == 0).then_some(self.rest)
    }

    #[inline]
    fn normalize(&mut self) {
        if self.width < TOP {
            let byte = if let Some((&byte, rest)) = self.rest.split_first() {
                self.rest = rest;
                byte
            } else {
                self.missing = self.missing.saturating_add(1);
                0
            };
            self.width = self.width.wrapping_shl(8);
            self.code = self.code.wrapping_shl(8) | u32::from(byte);
        }
    }

    /// A bit with this chance, which learns from it.
    #[inline]
    pub(crate) fn bit(&mut self, chance: &mut Chance) -> bool {
        let own = u32::from(*chance);
        let bound = self.width.wrapping_shr(CHANCE_BITS).wrapping_mul(own);
        let is_one = self.code >= bound;
        if is_one {
            *chance = chance.wrapping_sub(chance.wrapping_shr(SLOWNESS));
            self.code = self.code.wrapping_sub(bound);
            self.width = self.width.wrapping_sub(bound);
        } else {
            *chance = chance.wrapping_add(
                (1u16.wrapping_shl(CHANCE_BITS)).wrapping_sub(*chance).wrapping_shr(SLOWNESS),
            );
            self.width = bound;
        }
        self.normalize();
        is_one
    }

    /// `count` bits that are as often 0 as 1.
    pub(crate) fn even(&mut self, count: u32) -> u32 {
        let mut out = 0u32;
        for _ in 0..count {
            self.width = self.width.wrapping_shr(1);
            let is_one = self.code >= self.width;
            if is_one {
                self.code = self.code.wrapping_sub(self.width);
            }
            self.normalize();
            out = out.wrapping_shl(1) | u32::from(is_one);
        }
        out
    }

    /// A number of as many bits as the tree of chances is high, the highest first: a tree has a power of 2 of places, of which
    /// the first is not used.
    #[inline]
    pub(crate) fn tree<const N: usize>(&mut self, chances: &mut [Chance; N]) -> usize {
        let mut at = 1usize;
        while at < N {
            let Some(chance) = chances.get_mut(at) else { break };
            at = at.wrapping_mul(2).wrapping_add(usize::from(self.bit(chance)));
        }
        at.wrapping_sub(N)
    }

    /// A number of `count` bits, the lowest first.
    pub(crate) fn tree_back(&mut self, chances: &mut [Chance], count: u32) -> u32 {
        let (mut at, mut out) = (1usize, 0u32);
        for i in 0..count {
            let Some(chance) = chances.get_mut(at) else { break };
            let is_one = self.bit(chance);
            at = at.wrapping_mul(2).wrapping_add(usize::from(is_one));
            out |= u32::from(is_one).wrapping_shl(i);
        }
        out
    }
}
