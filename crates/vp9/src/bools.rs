//! The bits that all else is stored as, each with how likely it is to be 0 (§9.2).

/// How many bits are held.
const HELD: i32 = 64;
/// Past the end there are zeros without an end: that many bits are said to be there, so that none are looked for again.
const ENDLESS: i32 = 1 << 30;

#[derive(Clone)]
pub(crate) struct Bools<'a> {
    data: &'a [u8],
    /// What is left of what was read, at the top.
    value: u64,
    range: u32,
    /// How many bits are held after the first eight: fewer than none, if there are not even those.
    more: i32,
}

/// Where one is, for one who goes on later: how many bytes are left, and what was read of those before.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Held {
    rest: usize,
    value: u64,
    range: u32,
    more: i32,
}

impl<'a> Bools<'a> {
    pub(crate) fn held(&self) -> Held {
        let Self { data, value, range, more } = *self;
        Held { rest: data.len(), value, range, more }
    }

    /// Goes on with the same data.
    pub(crate) fn again(data: &'a [u8], own: Held) -> Self {
        let Held { rest, value, range, more } = own;
        let data = data.get(data.len().saturating_sub(rest)..).unwrap_or_default();
        Self { data, value, range, more }
    }

    /// `None` if there is nothing, or its first bit is not 0 as it has to be.
    pub(crate) fn new(data: &'a [u8]) -> Option<Self> {
        if data.is_empty() {
            return None;
        }
        let mut own = Self { data, value: 0, range: 255, more: -8 };
        (!own.read(128)).then_some(own)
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

    /// Whether more was read than there is.
    pub(crate) fn is_over(&self) -> bool {
        self.data.is_empty() && self.more > HELD && self.more < ENDLESS
    }
}

#[cfg(test)]
#[expect(clippy::arithmetic_side_effects, reason = "a small writer")]
mod tests {
    use super::Bools;

    /// The same, a bit at a time, as §9.2.2 has it.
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
            probs in proptest::collection::vec(1u8.., 1..400),
        ) {
            let mut plain = Plain { data: &data, at: 0, value: 0, range: 255 };
            for _ in 0..8 {
                plain.value = plain.value * 2 + plain.bit();
            }
            let is_wrong = plain.read(128);
            let own = Bools::new(&data);
            assert_eq!(own.is_none(), is_wrong);
            let Some(mut own) = own else { return Ok(()) };
            for prob in probs {
                assert_eq!(own.read(prob), plain.read(prob));
                assert_eq!(own.is_over(), plain.at > data.len() * 8 && own.is_over());
            }
            assert!(plain.at <= data.len() * 8 + 8 || own.is_over());
        }
    }

    #[test]
    fn nothing_is_not_read() {
        assert!(Bools::new(&[]).is_none());
        assert!(Bools::new(&[0x80]).is_none());
        assert!(Bools::new(&[0x7F]).is_some());
    }
}
