//! Bits of headers, the highest first (§4.10).

use crate::Error;

#[derive(Clone, Copy)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// How many bits were read.
    at: usize,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    pub(crate) fn flag(&mut self) -> Result<bool, Error> {
        let byte = self.data.get(self.at / 8).ok_or(Error::Truncated)?;
        let shift = 7u32.wrapping_sub(u32::try_from(self.at % 8).unwrap_or(0));
        self.at = self.at.saturating_add(1);
        Ok(byte.wrapping_shr(shift) & 1 == 1)
    }

    /// `f(n)`: a number of up to 32 bits.
    pub(crate) fn number(&mut self, count: u32) -> Result<u32, Error> {
        let mut v = 0u32;
        for _ in 0..count.min(32) {
            v = v.wrapping_shl(1) | u32::from(self.flag()?);
        }
        Ok(v)
    }

    pub(crate) fn small(&mut self, count: u32) -> Result<u8, Error> {
        Ok(u8::try_from(self.number(count.min(8))?).unwrap_or(u8::MAX))
    }

    /// `su(n)`: with a sign, which is the highest bit.
    pub(crate) fn signed(&mut self, count: u32) -> Result<i32, Error> {
        let spare = 32u32.wrapping_sub(count);
        Ok(self.number(count)?.wrapping_shl(spare).cast_signed().wrapping_shr(spare))
    }

    /// `ns(n)`: a number less than `most`, in no more bits than it takes.
    pub(crate) fn below(&mut self, most: u32) -> Result<u32, Error> {
        let bits = 32u32.wrapping_sub(most.leading_zeros());
        if bits == 0 {
            return Ok(0);
        }
        let short = 1u32.checked_shl(bits).unwrap_or(0).wrapping_sub(most);
        let v = self.number(bits.wrapping_sub(1))?;
        if v < short {
            return Ok(v);
        }
        let more = u32::from(self.flag()?);
        Ok(v.wrapping_mul(2).wrapping_sub(short).wrapping_add(more))
    }

    /// `uvlc()`: as many zeros as there are bits after the next one.
    pub(crate) fn long(&mut self) -> Result<u32, Error> {
        let mut zeros = 0u32;
        while !self.flag()? {
            zeros = zeros.wrapping_add(1);
        }
        if zeros >= 32 {
            return Ok(u32::MAX);
        }
        let v = self.number(zeros)?;
        Ok(v.wrapping_add(1u32.wrapping_shl(zeros)).wrapping_sub(1))
    }

    /// What is after the byte the last bit read was in.
    pub(crate) fn rest(&self) -> &'a [u8] {
        self.data.get(self.at.div_ceil(8)..).unwrap_or_default()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::Bits;

    /// Bits as they are told in words: `5:9` is a 9 in five bits, and all else is bits one by one. After them comes [`END`].
    pub(crate) fn written(text: &str) -> Vec<u8> {
        let mut all = String::new();
        for word in text.split_whitespace() {
            if let Some((count, v)) = word.split_once(':') {
                let (count, v): (usize, u64) = (count.parse().unwrap(), v.parse().unwrap());
                let digits = format!("{v:0count$b}");
                assert_eq!(digits.len(), count, "{word}");
                all.push_str(&digits);
            } else {
                all.push_str(word);
            }
        }
        let end = format!("{END:016b}0000000");
        all.push_str(&end);
        let (bytes, _) = all.as_bytes().as_chunks::<8>();
        bytes.iter().map(|own| own.iter().fold(0, |v, &bit| v << 1 | (bit & 1))).collect()
    }

    /// What comes after [`written`] bits. (None of it is the same when it is read a few bits early or late.)
    pub(crate) const END: u32 = 0xA5C3;

    /// Whether all that was [`written`] is read, and no more.
    pub(crate) fn is_at_end(bits: &mut Bits<'_>) -> bool {
        bits.number(16) == Ok(END)
    }

    /// A number less than `most`, as the encoder writes it (§4.10.7): the first few have one bit less.
    #[expect(clippy::arithmetic_side_effects, reason = "a test: numbers of a few bits")]
    pub(crate) fn below(most: u32, v: u32) -> String {
        let count = most.checked_ilog2().map_or(0, |own| own + 1);
        let short = (1u64 << count) - u64::from(most);
        let v = u64::from(v);
        if v >= short {
            format!("{count}:{}", v + short)
        } else if count > 1 {
            format!("{}:{v}", count - 1)
        } else {
            String::new()
        }
    }

    #[test]
    fn numbers_below_another_take_no_more_bits_than_they_need() {
        for most in (0..70u32).chain([1000, 0x8000_0001, u32::MAX]) {
            for v in (0..most.min(70)).chain(most.checked_sub(1)) {
                let data = written(&below(most, v));
                let mut bits = Bits::new(&data);
                assert_eq!(bits.below(most), Ok(v), "of {most}");
                assert!(is_at_end(&mut bits), "{v} of {most}");
            }
        }
    }

    #[test]
    fn long_numbers_say_how_long_they_are() {
        for v in [0, 1, 2, 6, 7, 254, 255, 0xFFFF_FFFE] {
            let digits = format!("{:b}", u64::from(v) + 1);
            let data = written(&format!("{}{digits}", "0".repeat(digits.len() - 1)));
            let mut bits = Bits::new(&data);
            assert_eq!(bits.long(), Ok(v));
            assert!(is_at_end(&mut bits), "{v}");
        }
        // After 32 zeros or more there is only the one.
        for zeros in [32, 33, 60] {
            let data = written(&format!("{}1", "0".repeat(zeros)));
            let mut bits = Bits::new(&data);
            assert_eq!(bits.long(), Ok(u32::MAX));
            assert!(is_at_end(&mut bits), "{zeros}");
        }
    }
}
