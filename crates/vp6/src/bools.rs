//! The bits that nearly all else is stored as, each with how likely it is to be 0 (7.3); and those that are as they are (7.2).

/// How many bits are held.
const HELD: i32 = 64;
/// Past the end there are zeros without an end: that many bits are said to be there, so that none are looked for again.
const ENDLESS: i32 = 1 << 30;

#[derive(Clone, Default)]
pub(crate) struct Bools<'a> {
    data: &'a [u8],
    /// What is left of what was read, at the top.
    value: u64,
    range: u32,
    /// How many bits are held after the first eight: fewer than none, if there are not even those.
    more: i32,
}

/// Where one was in what it reads, to go on from there later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    /// How many bytes were not looked at yet.
    left: usize,
    value: u64,
    range: u32,
    more: i32,
}

impl<'a> Bools<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, value: 0, range: 255, more: -8 }
    }

    pub(crate) fn place(&self) -> Place {
        Place { left: self.data.len(), value: self.value, range: self.range, more: self.more }
    }

    /// One that goes on in the same data.
    pub(crate) fn back(data: &'a [u8], place: Place) -> Self {
        let from = data.len().saturating_sub(place.left);
        let data = data.get(from..).unwrap_or_default();
        Self { data, value: place.value, range: place.range, more: place.more }
    }

    fn fill(&mut self) {
        // (Where the next byte goes is so far from the lowest bit.)
        let mut shift = HELD.wrapping_sub(16).wrapping_sub(self.more);
        if let Some((next, _)) = self.data.split_first_chunk::<8>() {
            let bytes = shift.wrapping_shr(3).wrapping_add(1);
            let bits = bytes.wrapping_mul(8);
            let own = u64::from_be_bytes(*next);
            let own = own.wrapping_shr(HELD.wrapping_sub(bits).cast_unsigned());
            let up = shift.wrapping_sub(bits).wrapping_add(8);
            self.value |= own.wrapping_shl(up.cast_unsigned());
            self.more = self.more.wrapping_add(bits);
            let bytes = usize::try_from(bytes).unwrap_or(0);
            self.data = self.data.get(bytes..).unwrap_or_default();
            return;
        }
        while shift >= 0 {
            let Some((&own, rest)) = self.data.split_first() else {
                self.more = self.more.wrapping_add(ENDLESS);
                return;
            };
            self.data = rest;
            self.value |= u64::from(own).wrapping_shl(shift.cast_unsigned());
            shift = shift.wrapping_sub(8);
            self.more = self.more.wrapping_add(8);
        }
    }

    /// One bit, `prob` of 256 times 0.
    #[inline]
    pub(crate) fn read(&mut self, prob: u8) -> bool {
        if self.more < 0 {
            self.fill();
        }
        let less = self.range.wrapping_sub(1).wrapping_mul(prob.into()).wrapping_shr(8);
        let split = less.wrapping_add(1);
        let top = u64::from(split).wrapping_shl(56);
        let is_set = self.value >= top;
        if is_set {
            self.range = self.range.wrapping_sub(split);
            self.value = self.value.wrapping_sub(top);
        } else {
            self.range = split;
        }
        // (It is at least 1, and less than 256.)
        let shift = self.range.leading_zeros().wrapping_sub(24);
        self.range = self.range.wrapping_shl(shift);
        self.value = self.value.wrapping_shl(shift);
        self.more = self.more.wrapping_sub_unsigned(shift);
        is_set
    }

    /// So many bits that are as often 0 as 1.
    pub(crate) fn number(&mut self, bits: u32) -> u32 {
        (0..bits).fold(0, |own, _| own.wrapping_shl(1) | u32::from(self.read(128)))
    }

    pub(crate) fn flag(&mut self) -> bool {
        self.read(128)
    }

    /// A new probability: seven bits, twice as much, and never 0.
    pub(crate) fn prob(&mut self) -> u8 {
        let [low, ..] = self.number(7).wrapping_shl(1).max(1).to_le_bytes();
        low
    }

    /// Whether more was read than there is.
    pub(crate) fn is_over(&self) -> bool {
        self.data.is_empty() && self.more > HELD && self.more < ENDLESS
    }
}

/// Bits as they are, the first of each byte first. Past the end there are zeros.
#[derive(Clone, Default)]
pub(crate) struct Plain<'a> {
    data: &'a [u8],
    /// How many were read.
    at: usize,
}

impl<'a> Plain<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// So many, 11 at the most.
    #[inline]
    pub(crate) fn number(&mut self, bits: u32) -> u32 {
        let rest = self.data.get(self.at.wrapping_shr(3)..).unwrap_or_default();
        let own = rest.first_chunk::<4>().copied().unwrap_or_else(|| {
            let mut own = [0; 4];
            for (to, from) in own.iter_mut().zip(rest) {
                *to = *from;
            }
            own
        });
        let [low, ..] = self.at.to_le_bytes();
        self.at = self.at.saturating_add(usize::try_from(bits).unwrap_or(0));
        // (In two steps, as there may be none.)
        let own = u32::from_be_bytes(own).wrapping_shl(u32::from(low & 7));
        own.wrapping_shr(1).wrapping_shr(31u32.wrapping_sub(bits))
    }

    pub(crate) fn is_over(&self) -> bool {
        self.at > self.data.len().saturating_mul(8)
    }
}

#[cfg(test)]
#[expect(clippy::arithmetic_side_effects, reason = "a small writer")]
mod tests {
    use super::Bools;

    /// The same, a bit at a time, as 7.3 has it.
    struct Plain<'a> {
        data: &'a [u8],
        at: usize,
        value: u32,
        range: u32,
    }

    impl Plain<'_> {
        fn bit(&mut self) -> u32 {
            let own = self.data.get(self.at / 8).map_or(0, |own| own >> (7 - self.at % 8) & 1);
            self.at += 1;
            own.into()
        }

        fn read(&mut self, prob: u8) -> bool {
            let split = 1 + (((self.range - 1) * u32::from(prob)) >> 8);
            let is_set = self.value >= split;
            if is_set {
                self.range -= split;
                self.value -= split;
            } else {
                self.range = split;
            }
            while self.range < 128 {
                self.range *= 2;
                self.value = self.value * 2 + self.bit();
            }
            is_set
        }
    }

    proptest::proptest! {
        #[test]
        fn bits_are_those_of_the_specification(
            data in proptest::collection::vec(0u8.., 1..40),
            probs in proptest::collection::vec(0u8.., 1..400),
        ) {
            // (No writer begins with 255: that is not below the range, as what is read has to be.)
            let mut data = data;
            data[0] = data[0].min(254);
            let mut plain = Plain { data: &data, at: 0, value: 0, range: 255 };
            for _ in 0..8 {
                plain.value = plain.value * 2 + plain.bit();
            }
            let mut own = Bools::new(&data);
            // (Now and then it is left, and gone back to.)
            for (at, prob) in probs.into_iter().enumerate() {
                if at % 7 == 3 {
                    own = Bools::back(&data, own.place());
                }
                assert_eq!(own.read(prob), plain.read(prob));
                assert_eq!(own.is_over(), plain.at > data.len() * 8 && own.is_over());
            }
            assert!(plain.at <= data.len() * 8 + 8 || own.is_over());
        }
    }

    #[test]
    fn nothing_is_zeros() {
        let mut own = Bools::new(&[]);
        assert_eq!(own.number(16), 0);
        assert!(own.is_over());
    }
}
