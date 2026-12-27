//! Bits of headers, the highest first, and the units they are in (§7.3.1, §9.2).

use crate::{Error, many};

/// What a unit holds, without the bytes that keep it from looking like the start of another (§7.3.1.1): 3 after two zeros.
pub(crate) fn plain(unit: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out: Vec<u8> = many(0, 0)?;
    out.try_reserve_exact(unit.len()).map_err(|_e| Error::OutOfMemory)?;
    let mut zeros = 0u8;
    for &byte in unit {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros.saturating_add(1) } else { 0 };
        out.push(byte);
    }
    Ok(out)
}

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

    /// `u(n)`: a number of up to 32 bits.
    pub(crate) fn number(&mut self, count: u32) -> Result<u32, Error> {
        let mut v = 0u32;
        for _ in 0..count.min(32) {
            v = v.wrapping_shl(1) | u32::from(self.flag()?);
        }
        Ok(v)
    }

    pub(crate) fn byte(&mut self, count: u32) -> Result<u8, Error> {
        Ok(u8::try_from(self.number(count.min(8))?).unwrap_or(u8::MAX))
    }

    pub(crate) fn skip(&mut self, count: u32) -> Result<(), Error> {
        for _ in 0..count {
            self.flag()?;
        }
        Ok(())
    }

    /// `ue(v)`: as many zeros as there are bits after the next one.
    pub(crate) fn long(&mut self) -> Result<u32, Error> {
        let mut zeros = 0u32;
        while !self.flag()? {
            zeros = zeros.wrapping_add(1);
            if zeros > 31 {
                return Err(Error::Corrupt("a number in a header that is too large"));
            }
        }
        let v = self.number(zeros)?;
        Ok(v.wrapping_add(1u32.wrapping_shl(zeros)).wrapping_sub(1))
    }

    /// [`Self::long`], which is to be no more than `most`.
    pub(crate) fn most(&mut self, most: u32, wrong: &'static str) -> Result<u32, Error> {
        let v = self.long()?;
        if v > most { Err(Error::Corrupt(wrong)) } else { Ok(v) }
    }

    /// `se(v)`, which is to be within `least` and `most`.
    pub(crate) fn signed(
        &mut self,
        (least, most): (i32, i32),
        wrong: &'static str,
    ) -> Result<i32, Error> {
        let v = self.long()?;
        let size = v.wrapping_add(1).wrapping_shr(1).cast_signed();
        let v = if v & 1 == 1 { size } else { size.wrapping_neg() };
        if v < least || v > most { Err(Error::Corrupt(wrong)) } else { Ok(v) }
    }

    /// How many bits were read.
    pub(crate) fn at(&self) -> usize {
        self.at
    }

    /// Goes on so many bits further.
    pub(crate) fn pass(&mut self, count: usize) {
        self.at = self.at.saturating_add(count);
    }

    /// The byte after the one the last bit read was in.
    pub(crate) fn next_byte(&self) -> usize {
        self.at.div_ceil(8)
    }
}

#[cfg(test)]
#[expect(clippy::arithmetic_side_effects, reason = "a test: small numbers made here")]
pub(crate) mod tests {
    use super::Bits;

    /// Bits as they are told in words: `u7` and `s-3` are numbers as [`Bits::long`] and [`Bits::signed`] read them, `5:9` is a 9 in
    /// five bits, and all else is bits one by one. After them comes [`END`].
    pub(crate) fn written(text: &str) -> Vec<u8> {
        let mut all = String::new();
        let long = |v: u64| {
            let digits = format!("{:b}", v + 1);
            format!("{}{digits}", "0".repeat(digits.len() - 1))
        };
        for word in text.split_whitespace() {
            let bits = if let Some(v) = word.strip_prefix('u') {
                long(v.parse().unwrap())
            } else if let Some(v) = word.strip_prefix('s') {
                let v: i64 = v.parse().unwrap();
                long(if v > 0 { v.unsigned_abs() * 2 - 1 } else { v.unsigned_abs() * 2 })
            } else if let Some((count, v)) = word.split_once(':') {
                let (count, v): (usize, u32) = (count.parse().unwrap(), v.parse().unwrap());
                format!("{v:0count$b}")
            } else {
                word.to_string()
            };
            all.push_str(&bits);
        }
        let end = format!("{END:016b}0000000");
        all.push_str(&end);
        let (bytes, _) = all.as_bytes().as_chunks::<8>();
        bytes.iter().map(|own| own.iter().fold(0, |v, &bit| v << 1 | (bit - b'0'))).collect()
    }

    /// What comes after [`written`] bits. (None of it is the same when it is read a few bits early or late.)
    pub(crate) const END: u32 = 0xA5C3;

    /// Whether all that was [`written`] is read, and no more.
    pub(crate) fn is_at_end(bits: &mut Bits<'_>) -> bool {
        bits.number(16) == Ok(END)
    }

    #[test]
    fn numbers_have_a_largest() {
        for v in [0, 1, 2, 7, 254, 255, 0xFFFF_FFFE] {
            let data = written(&format!("u{v}"));
            let mut bits = Bits::new(&data);
            assert_eq!(bits.long(), Ok(v));
            assert!(is_at_end(&mut bits), "{v}");
        }
        assert!(Bits::new(&written("u4294967295")).long().is_err());
        for (v, wanted) in [(-7, false), (-6, true), (0, true), (5, true), (6, false)] {
            let data = written(&format!("s{v}"));
            let found = Bits::new(&data).signed((-6, 5), "x");
            assert_eq!(found.ok(), wanted.then_some(v));
        }
    }
}
