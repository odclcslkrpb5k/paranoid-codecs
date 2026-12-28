//! Bits, the highest first, and the units that a stream is made of (§7.3.1, §9.1, Annex B).

use crate::Error;

/// Where two zeros are with such a byte after them.
fn find(data: &[u8], is_it: impl Fn(u8) -> bool) -> Option<usize> {
    let mut from = 0usize;
    loop {
        // (Nearly all of it has no zeros, or few: so they are looked for in many bytes at once.)
        let rest = data.get(from..)?;
        let far = rest
            .as_chunks::<32>()
            .0
            .iter()
            .position(|own| own.iter().fold(u8::MAX, |least, own| least.min(*own)) == 0);
        let far = far.unwrap_or(rest.as_chunks::<32>().0.len()).saturating_mul(32);
        from = from.saturating_add(far);
        // Those that begin in these 32, or in what is left.
        let near = data.get(from..)?;
        let near = near.get(..34).unwrap_or(near);
        let is = |own: &[u8]| matches!(own, [0, 0, own] if is_it(*own));
        if let Some(at) = near.windows(3).position(is) {
            return Some(from.saturating_add(at));
        }
        if near.len() < 34 {
            return None;
        }
        from = from.saturating_add(32);
    }
}

/// What a unit holds, without the bytes that keep it from looking like the start of another (§7.4.1): 3 after two zeros.
pub(crate) fn plain(unit: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
    out.clear();
    out.try_reserve(unit.len()).map_err(|_e| Error::OutOfMemory)?;
    let mut rest = unit;
    // (Nearly all of it is copied in large pieces.)
    while let Some(at) = find(rest, |own| own == 3) {
        let (own, after) = rest.split_at_checked(at.saturating_add(3)).unwrap_or((rest, &[]));
        out.extend_from_slice(own.split_last().map_or(own, |own| own.1));
        rest = after;
    }
    out.extend_from_slice(rest);
    Ok(())
}

/// A unit in a sample: where it is, and its bytes from its first on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Unit<'a> {
    pub(crate) at: usize,
    pub(crate) data: &'a [u8],
}

/// Goes from unit to unit: each with its length before it in so many bytes, or, if none, with a start code (Annex B).
#[derive(Clone, Debug)]
pub(crate) struct Units<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) at: usize,
    pub(crate) long: usize,
}

impl<'a> Iterator for Units<'a> {
    type Item = Unit<'a>;

    fn next(&mut self) -> Option<Unit<'a>> {
        let rest = self.data.get(self.at..)?;
        if self.long > 0 {
            let head = rest.get(..self.long)?;
            let size = head.iter().fold(0usize, |v, own| v.wrapping_shl(8) | usize::from(*own));
            let at = self.at.saturating_add(self.long);
            let rest = self.data.get(at..)?;
            // (The last may be cut off.)
            let data = rest.get(..size).unwrap_or(rest);
            self.at = at.saturating_add(size);
            return Some(Unit { at, data });
        }
        let from = find(rest, |own| own == 1)?.saturating_add(3);
        let rest = rest.get(from..)?;
        let end = find(rest, |own| own <= 1).unwrap_or(rest.len());
        let at = self.at.saturating_add(from);
        self.at = at.saturating_add(end);
        Some(Unit { at, data: rest.get(..end)? })
    }
}

/// Bits of what a unit holds. After the last there are zeros: [`Bits::is_over`] says whether any were read.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    /// Where the last bit is that is set, which comes after all that is meant.
    end: usize,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        let last = data.iter().rposition(|own| *own != 0);
        let end = last.map_or(0, |last| {
            let zeros = data.get(last).map_or(0, |own| own.trailing_zeros());
            let past = usize::try_from(zeros).unwrap_or(0).saturating_add(1);
            last.saturating_add(1).saturating_mul(8).saturating_sub(past)
        });
        Self { data, at: 0, end }
    }

    /// The same after so many bits, of which it is known where they end: see [`Self::kept`].
    pub(crate) fn again(data: &'a [u8], (at, end): (usize, usize)) -> Self {
        Self { data, at, end }
    }

    /// How far it is, to go on from there.
    pub(crate) fn kept(&self) -> (usize, usize) {
        (self.at, self.end)
    }

    /// The next 32 bits.
    #[inline]
    pub(crate) fn peek(&self) -> u32 {
        let from = self.at.wrapping_shr(3);
        let shift = u32::try_from(self.at & 7).unwrap_or(0);
        let rest = self.data.get(from..).unwrap_or_default();
        let eight = rest.first_chunk::<8>().map_or_else(
            || {
                let mut own = [0; 8];
                for (to, own) in own.iter_mut().zip(rest) {
                    *to = *own;
                }
                u64::from_be_bytes(own)
            },
            |own| u64::from_be_bytes(*own),
        );
        u32::try_from(eight.wrapping_shl(shift).wrapping_shr(32)).unwrap_or(0)
    }

    #[inline]
    pub(crate) fn skip(&mut self, count: u32) {
        self.at = self.at.saturating_add(usize::try_from(count).unwrap_or(usize::MAX));
    }

    #[inline]
    pub(crate) fn flag(&mut self) -> bool {
        self.number(1) == 1
    }

    /// `u(n)`: a number of up to 32 bits.
    #[inline]
    pub(crate) fn number(&mut self, count: u32) -> u32 {
        let own = self.peek().checked_shr(32u32.wrapping_sub(count)).unwrap_or(0);
        self.skip(count);
        own
    }

    pub(crate) fn byte(&mut self) -> u8 {
        u8::try_from(self.number(8)).unwrap_or(0)
    }

    /// `ue(v)`: as many zeros as there are bits after the next one. Of more than 31 it is the largest number there is, and is over.
    #[inline]
    pub(crate) fn long(&mut self) -> u32 {
        let zeros = self.peek().leading_zeros();
        if zeros > 31 {
            self.at = usize::MAX;
            return u32::MAX;
        }
        self.skip(zeros);
        let own = self.number(zeros.wrapping_add(1).min(32));
        own.wrapping_sub(1)
    }

    /// `se(v)`.
    #[inline]
    pub(crate) fn signed(&mut self) -> i32 {
        let own = self.long();
        let size = own.wrapping_add(1).wrapping_shr(1).cast_signed();
        if own & 1 == 1 { size } else { size.wrapping_neg() }
    }

    /// [`Self::long`], which is to be no more than `most`.
    pub(crate) fn most(&mut self, most: u32, wrong: &'static str) -> Result<u32, Error> {
        let own = self.long();
        if own <= most { Ok(own) } else { Err(self.wrong(wrong)) }
    }

    /// The same of a number that fits into a byte.
    pub(crate) fn small(&mut self, most: u8, wrong: &'static str) -> Result<u8, Error> {
        let own = u8::try_from(self.long()).ok().filter(|own| *own <= most);
        own.ok_or_else(|| self.wrong(wrong))
    }

    /// [`Self::signed`], which is to be within these two.
    pub(crate) fn within(
        &mut self,
        (least, most): (i8, i8),
        wrong: &'static str,
    ) -> Result<i8, Error> {
        let own = i8::try_from(self.signed()).ok().filter(|own| (least..=most).contains(own));
        own.ok_or_else(|| self.wrong(wrong))
    }

    /// What is wrong with a number: of one that is cut off, that.
    fn wrong(&self, wrong: &'static str) -> Error {
        if self.is_over() { Error::Truncated } else { Error::Corrupt(wrong) }
    }

    /// Whether more was read than there is.
    #[inline]
    pub(crate) fn is_over(&self) -> bool {
        self.at > self.end
    }

    /// Whether there is something left, but for what fills up the last byte (`more_rbsp_data`).
    #[inline]
    pub(crate) fn has_more(&self) -> bool {
        self.at < self.end
    }

    /// How many bits were read.
    pub(crate) fn at(&self) -> usize {
        self.at
    }

    /// Goes on at the next whole byte.
    pub(crate) fn align(&mut self) {
        self.at = self.at.saturating_add(7) & !7;
    }
}

#[test]
fn what_is_found_is_what_looking_at_each_finds() {
    // (Zeros at all places, alone, in twos and in threes, with the end near and far.)
    for size in [0, 1, 2, 3, 31, 32, 33, 34, 35, 64, 65, 66, 67, 100] {
        for at in 0..size {
            for zeros in 1..4 {
                for end in [0, 1, 3, 9] {
                    let mut data = vec![7u8; size];
                    data.iter_mut().skip(at).take(zeros).for_each(|own| *own = 0);
                    if let Some(own) = data.get_mut(at.saturating_add(zeros)) {
                        *own = end;
                    }
                    let plainly = data.windows(3).position(|own| own[..2] == [0, 0] && own[2] <= 1);
                    assert_eq!(find(&data, |own| own <= 1), plainly, "{data:?}");
                }
            }
        }
    }
}
