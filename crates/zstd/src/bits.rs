//! Bits read from the last to the first, as packed data of Zstandard is (RFC 8878, 3.1.1.3.2.1.2 and 4.2.2).

/// A stream of bits that is read from its end.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Back<'a> {
    data: &'a [u8],
    /// The next bits, from the highest. At least 57 after [`Back::fill`]; below the stream's first bit there are zeros.
    hold: u64,
    /// How many bits are not read; below zero if more were asked for than there are.
    left: i64,
}

impl<'a> Back<'a> {
    /// None if there is no mark of the end: the highest bit that is set in the last byte.
    pub(crate) fn new(data: &'a [u8]) -> Option<Self> {
        let last = data.last().filter(|last| **last != 0)?;
        let left = i64::try_from(data.len()).ok()?.checked_mul(8)?;
        let left = left.wrapping_sub(i64::from(last.leading_zeros())).wrapping_sub(1);
        let mut out = Self { data, hold: 0, left };
        out.fill();
        Some(out)
    }

    /// Makes at least 57 bits ready.
    #[inline]
    pub(crate) fn fill(&mut self) {
        let Ok(left) = usize::try_from(self.left) else {
            self.hold = 0;
            return;
        };
        let end = left.wrapping_add(7) / 8;
        let word = match end
            .checked_sub(8)
            .and_then(|from| self.data.get(from..))
            .and_then(<[u8]>::first_chunk::<8>)
        {
            Some(word) => u64::from_le_bytes(*word),
            None => self.last_word(end),
        };
        // What is above the next bit was read.
        let read = end.wrapping_mul(8).wrapping_sub(left);
        self.hold = word.wrapping_shl(u32::try_from(read).unwrap_or(0));
    }

    /// The first `end` bytes, fewer than 8, at the top of a word.
    #[cold]
    fn last_word(&self, end: usize) -> u64 {
        let first = self.data.get(..end).unwrap_or_default();
        first.iter().fold(0, |word, &byte| word.wrapping_shr(8) | u64::from(byte).wrapping_shl(56))
    }

    /// The next `count` bits, 0 to 56 of them, without going on.
    #[inline]
    pub(crate) fn peek(&self, count: u32) -> u64 {
        self.hold.wrapping_shr(1).wrapping_shr(63u32.wrapping_sub(count))
    }

    /// Goes on by `count` bits.
    #[inline]
    pub(crate) fn skip(&mut self, count: u32) {
        self.hold = self.hold.wrapping_shl(count);
        self.left = self.left.wrapping_sub(count.into());
    }

    /// The next `count` bits. Between two calls of [`Back::fill`], no more than 56 in all.
    #[inline]
    pub(crate) fn take(&mut self, count: u32) -> u64 {
        let out = self.peek(count);
        self.skip(count);
        out
    }

    /// How many bits are not read; below zero if more were asked for than there are.
    #[inline]
    pub(crate) fn left(&self) -> i64 {
        self.left
    }
}

#[cfg(test)]
mod tests {
    use super::Back;

    #[test]
    fn bits_from_the_end() {
        assert!(Back::new(&[]).is_none() && Back::new(&[1, 0]).is_none());
        // The example of RFC 8878, 4.2.2: 1, 01, 0001, 0000.
        let mut bits = Back::new(&[0b0001_0000, 0b0000_1101]).unwrap();
        assert_eq!(
            (bits.left(), bits.take(1), bits.take(2), bits.take(4), bits.take(0)),
            (11, 1, 1, 1, 0)
        );
        assert_eq!((bits.take(4), bits.left()), (0, 0));
        assert_eq!((bits.take(3), bits.left()), (0, -3));
        bits.fill();
        assert_eq!(bits.take(56), 0);
    }

    #[test]
    fn long_streams_are_read_to_the_first_bit() {
        let data: Vec<u8> = (1..=40).collect();
        for step in 1..=56u32 {
            // All bits below the mark, the highest first.
            let mut wanted = (0..40 * 8 - 3).rev().map(|at| data[at / 8] >> (at % 8) & 1);
            let mut bits = Back::new(&data).unwrap();
            assert_eq!(bits.left(), 40 * 8 - 3);
            while bits.left() > 0 {
                let own =
                    (0..step).fold(0, |sum, _| sum * 2 + u64::from(wanted.next().unwrap_or(0)));
                assert_eq!(bits.take(step), own, "{step}");
                bits.fill();
            }
        }
    }
}
