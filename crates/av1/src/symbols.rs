//! Values that take less than a bit when they are likely (§8.2).

/// So many bits of what a range is are above those of a likelihood, and the least a value has.
const LEAST: u32 = 4;

pub(crate) struct Symbols<'a> {
    data: &'a [u8],
    /// How many bytes were taken.
    at: usize,
    /// What was read but not yet told apart, upside down: 16 bits, the highest being 0, and then those after them.
    value: u64,
    /// How many of those after them there are.
    have: i32,
    range: u32,
    /// Likelihoods stay as they are.
    still: bool,
}

impl<'a> Symbols<'a> {
    pub(crate) fn new(data: &'a [u8], still: bool) -> Self {
        let mut own = Self { data, at: 0, value: 0, have: -15, range: 1 << 15, still };
        own.fill();
        own
    }

    /// The same place in the same data, without holding it: [`Self::on`] goes on with that.
    pub(crate) fn left(self) -> Symbols<'static> {
        Symbols { data: &[], ..self }
    }

    pub(crate) fn on(self, data: &[u8]) -> Symbols<'_> {
        Symbols { data, ..self }
    }

    fn fill(&mut self) {
        let rest = self.data.get(self.at..).unwrap_or_default();
        if let Some(&next) = rest.first_chunk::<8>() {
            // As many whole bytes as there is room for: what is left of the last is put there again next time.
            let shift = self.have.wrapping_add(15).cast_unsigned();
            self.value |= (!u64::from_be_bytes(next)).wrapping_shr(1).wrapping_shr(shift);
            let bytes = 48i32.wrapping_sub(self.have) / 8;
            self.at = self.at.wrapping_add(usize::try_from(bytes).unwrap_or(0));
            self.have = self.have.wrapping_add(bytes.wrapping_mul(8));
            return;
        }
        while self.have <= 40 {
            // (After the last there are zeros.)
            let byte = self.data.get(self.at).copied().unwrap_or(0);
            self.at = self.at.wrapping_add(1);
            let shift = 40i32.wrapping_sub(self.have).cast_unsigned();
            self.value |= u64::from(!byte).wrapping_shl(shift);
            self.have = self.have.wrapping_add(8);
        }
    }

    /// How many bits were used.
    fn used(&self) -> usize {
        let have = usize::try_from(self.have.wrapping_add(15)).unwrap_or(0);
        self.at.saturating_mul(8).saturating_sub(have)
    }

    /// Goes on with what is between two bounds.
    fn narrow(&mut self, above: u32, below: u32) {
        let range = above.wrapping_sub(below).max(1);
        self.value = self.value.wrapping_sub(u64::from(below).wrapping_shl(48));
        let bits = range.leading_zeros().wrapping_sub(16);
        self.range = range.wrapping_shl(bits);
        self.value = self.value.wrapping_shl(bits);
        self.have = self.have.wrapping_sub(bits.cast_signed());
        if self.have < 0 {
            self.fill();
        }
    }

    fn top(&self) -> u32 {
        u32::try_from(self.value.wrapping_shr(48)).unwrap_or(0)
    }

    /// The next value, of as many as there are likelihoods; these then change.
    pub(crate) fn read<const N: usize>(&mut self, code: &mut [u16; N]) -> u8 {
        self.read_some(code)
    }

    /// [`Self::read`], where it is only known now how many there are.
    #[inline]
    pub(crate) fn read_some(&mut self, code: &mut [u16]) -> u8 {
        let Some((often, likely)) = code.split_last_mut() else { return 0 };
        let count = u32::try_from(likely.len()).unwrap_or(0);
        let (top, eighth) = (self.top(), self.range.wrapping_shr(8));
        let (mut above, mut below) = (self.range, self.range);
        let mut value = 0u32;
        for (&own, left) in likely.iter().zip((0..count).rev()) {
            above = below;
            let rest = 32_768u32.wrapping_sub(own.into()).wrapping_shr(6);
            below =
                eighth.wrapping_mul(rest).wrapping_shr(1).wrapping_add(LEAST.wrapping_mul(left));
            if top >= below {
                value = count.wrapping_sub(1).wrapping_sub(left);
                break;
            }
        }
        self.narrow(above, below);
        if !self.still {
            let rate = 3u32
                .wrapping_add(u32::from(*often > 15))
                .wrapping_add(u32::from(*often > 31))
                .wrapping_add(count.checked_ilog2().unwrap_or(0).min(2));
            for (own, i) in likely.iter_mut().zip(0u32..).take(likely_but_last(count)) {
                if i >= value {
                    *own = own.wrapping_add(32_768u16.wrapping_sub(*own).wrapping_shr(rate));
                } else {
                    *own = own.wrapping_sub(own.wrapping_shr(rate));
                }
            }
            *often = often.wrapping_add(u16::from(*often < 32));
        }
        u8::try_from(value).unwrap_or(0)
    }

    pub(crate) fn yes(&mut self, code: &mut [u16; 3]) -> bool {
        self.read(code) == 1
    }

    /// One of two, of which the first is so likely, of 32768; and that does not change.
    pub(crate) fn either(&mut self, first: u16) -> bool {
        let rest = 32_768u32.wrapping_sub(first.into()).wrapping_shr(6);
        let below =
            self.range.wrapping_shr(8).wrapping_mul(rest).wrapping_shr(1).wrapping_add(LEAST);
        let second = self.top() < below;
        if second {
            self.narrow(below, 0);
        } else {
            self.narrow(self.range, below);
        }
        second
    }

    /// `L(1)`: whether a bit is set, as likely as not; so nothing here depends on it by a branch, which could not be
    /// foretold.
    #[inline]
    pub(crate) fn bit(&mut self) -> bool {
        let below = self.range.wrapping_shr(8).wrapping_shl(7).wrapping_add(LEAST);
        let second = self.top() < below;
        // All bits, or none.
        let mask = u32::from(second).wrapping_neg();
        let above = below & mask | self.range & !mask;
        self.narrow(above, below & !mask);
        second
    }

    /// `L(n)`: bits, each as likely as not.
    pub(crate) fn bits(&mut self, count: u32) -> u32 {
        (0..count).fold(0u32, |v, _| v.wrapping_mul(2) | u32::from(self.bit()))
    }

    /// `NS(n)`: a number less than `most`.
    pub(crate) fn below(&mut self, most: u32) -> u32 {
        let Some(bits) = most.checked_ilog2() else { return 0 };
        let short = 2u32.wrapping_shl(bits).wrapping_sub(most);
        let v = self.bits(bits);
        if v < short {
            return v;
        }
        v.wrapping_mul(2).wrapping_sub(short).wrapping_add(self.bits(1))
    }

    /// Whether more was read than there is.
    pub(crate) fn is_over(&self) -> bool {
        self.used() / 8 >= self.data.len()
    }

    /// Whether it ended where it is to (§8.2.4): with a 1, and then only zeros.
    pub(crate) fn ended(&self) -> bool {
        let (byte, bit) = (self.used() / 8, self.used() % 8);
        let Some((&last, rest)) = self.data.get(byte..).and_then(<[u8]>::split_first) else {
            return false;
        };
        let bit = u32::try_from(bit).unwrap_or(0);
        last.wrapping_shl(bit) == 0x80 && rest.iter().all(|&v| v == 0)
    }
}

/// All likelihoods change but the last, which is all there is.
fn likely_but_last(count: u32) -> usize {
    usize::try_from(count.wrapping_sub(1)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::Symbols;

    #[test]
    fn after_the_last_value_there_is_a_one_and_only_zeros() {
        let mut ended = 0;
        for v in 0..=u16::MAX {
            let data = [v.to_be_bytes()[0], v.to_be_bytes()[1], 0];
            let mut own = Symbols::new(&data, true);
            own.bits(3);
            let used = own.used();
            assert!((3..=6).contains(&used), "{used}");
            assert_eq!(own.ended(), v << used == 0x8000, "{v:016b} after {used}");
            ended += u32::from(own.ended());
            let more = [data[0], data[1], 1];
            let mut own = Symbols::new(&more, true);
            own.bits(3);
            assert!(!own.ended());
        }
        assert!(ended >= 8);
        // Nothing is left of what is used up.
        let mut own = Symbols::new(&[0x55], true);
        own.bits(9);
        assert!(!own.ended());
    }
}
