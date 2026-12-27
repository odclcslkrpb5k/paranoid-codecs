//! Elements, which Matroska and `WebM` are made of (RFC 8794): a number that says which it is, its length, and what it holds, which may
//! be more elements. The highest byte of a number comes first.

use crate::boxes::Span;

/// The longest header of an element: a number of 4 bytes and a length of 8.
pub(crate) const HEADER: usize = 12;

/// What an element says it is: how long its header is, its number, and how long what it holds is, which is `None` where it is not known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Head {
    pub(crate) before: usize,
    pub(crate) id: u32,
    pub(crate) length: Option<u64>,
}

/// A number whose first byte says by its zeros how many more there are, up to `most` in all: how many bytes it has, and its value,
/// with the bit that ends the zeros.
fn number(data: &[u8], most: u32) -> Option<(usize, u64)> {
    let first = *data.first()?;
    let more = first.leading_zeros();
    if more >= most {
        return None;
    }
    let length = usize::try_from(more).ok()?.checked_add(1)?;
    let value =
        data.get(..length)?.iter().fold(0u64, |all, own| all.wrapping_shl(8) | u64::from(*own));
    Some((length, value))
}

/// The bits of the value of a number of so many bytes: 7 of each.
fn bits(length: usize) -> u64 {
    let by = u32::try_from(length).unwrap_or(8).saturating_mul(7).min(56);
    1u64.wrapping_shl(by).wrapping_sub(1)
}

/// A length, or another number of its kind: how many bytes it has, and its value, or `None` if all its bits are set.
pub(crate) fn long(data: &[u8]) -> Option<(usize, Option<u64>)> {
    let (length, value) = number(data, 8)?;
    let all = bits(length);
    let value = value & all;
    Some((length, (value != all).then_some(value)))
}

/// A difference to the number before, as laces have it: as many below 0 as above.
pub(crate) fn far(data: &[u8]) -> Option<(usize, i64)> {
    let (length, value) = number(data, 8)?;
    let all = bits(length);
    let value = i64::try_from(value & all).ok()?;
    Some((length, value.checked_sub(i64::try_from(all.wrapping_shr(1)).ok()?)?))
}

/// The header that `data` begins with: `None` if it is cut off, or none.
pub(crate) fn header(data: &[u8]) -> Option<Head> {
    let (first, id) = number(data, 4)?;
    let (second, length) = long(data.get(first..)?)?;
    Some(Head { before: first.checked_add(second)?, id: u32::try_from(id).ok()?, length })
}

/// The elements of some data, one after the other. One that says it is longer than the data has what there is.
#[derive(Clone, Debug)]
pub(crate) struct Elements<'a> {
    data: &'a [u8],
    at: usize,
    end: usize,
}

/// The elements that lie in a part of `data`.
pub(crate) fn elements(data: &[u8], span: Span) -> Elements<'_> {
    Elements { data, at: span.from, end: span.to.min(data.len()) }
}

/// The first element of a number in a part of `data`.
pub(crate) fn first(data: &[u8], span: Span, id: u32) -> Option<Span> {
    elements(data, span).find(|own| own.0 == id).map(|own| own.1)
}

impl Iterator for Elements<'_> {
    type Item = (u32, Span);

    fn next(&mut self) -> Option<Self::Item> {
        let Head { before, id, length } = header(self.data.get(self.at..self.end)?)?;
        let from = self.at.saturating_add(before);
        let length = length.and_then(|own| usize::try_from(own).ok()).unwrap_or(usize::MAX);
        let to = from.saturating_add(length).min(self.end);
        self.at = to;
        Some((id, Span { from, to }))
    }
}

/// A number of up to eight bytes, which may be none.
pub(crate) fn whole(own: &[u8]) -> Option<u64> {
    (own.len() <= 8)
        .then(|| own.iter().fold(0u64, |all, own| all.wrapping_shl(8) | u64::from(*own)))
}

/// The same with a sign.
pub(crate) fn signed(own: &[u8]) -> Option<i64> {
    let bits = u32::try_from(own.len()).ok()?.checked_mul(8)?;
    let value = whole(own)?;
    let by = 64u32.checked_sub(bits)?;
    // (Its highest bit is put to the top, and copied on the way back. Of no bytes it is 0.)
    Some(value.checked_shl(by).unwrap_or(0).cast_signed().wrapping_shr(by.min(63)))
}

/// A number with a point, in four or eight bytes, or 0 in none.
pub(crate) fn broken(own: &[u8]) -> Option<f64> {
    match own.len() {
        0 => Some(0.0),
        4 => own.first_chunk().map(|own| f64::from(f32::from_be_bytes(*own))),
        8 => own.first_chunk().map(|own| f64::from_be_bytes(*own)),
        _ => None,
    }
}

/// Such a number without what comes after its point; `None` below 0, and from 2^52 on.
pub(crate) fn floor(own: f64) -> Option<u64> {
    let bits = own.to_bits();
    // The sign, 11 bits that say how far the point is moved (1023 for not at all), and 52 bits after the point, before which is 1.
    let far = bits.wrapping_shr(52);
    let Some(far) = far.checked_sub(1023) else { return Some(0) };
    let by = u32::try_from(52u64.checked_sub(far)?).ok()?;
    Some((bits & ((1 << 52) - 1) | 1 << 52).wrapping_shr(by))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_as_they_are_written() {
        assert_eq!(
            header(&[0x1A, 0x45, 0xDF, 0xA3, 0x84]),
            Some(Head { before: 5, id: 0x1A45_DFA3, length: Some(4) })
        );
        assert_eq!(
            header(&[0xEC, 0x40, 0x02]),
            Some(Head { before: 3, id: 0xEC, length: Some(2) })
        );
        assert_eq!(
            header(&[0x1F, 0x43, 0xB6, 0x75, 1, 255, 255, 255, 255, 255, 255, 255]).unwrap().length,
            None
        );
        for own in
            [&[][..], &[0, 1, 2, 3], &[0x08, 0, 0, 0, 0, 0x81], &[0xEC], &[0xEC, 0x40], &[0xEC, 0]]
        {
            assert_eq!(header(own), None, "{own:?}");
        }
        assert_eq!(
            (far(&[0xBF]), far(&[0x80]), far(&[0xFE])),
            (Some((1, 0)), Some((1, -63)), Some((1, 63)))
        );
        assert_eq!(far(&[0x5F, 0xFF]), Some((2, 0)));
        assert_eq!(
            (signed(&[]), signed(&[0xFF]), signed(&[0xFF, 0x38])),
            (Some(0), Some(-1), Some(-200))
        );
        assert_eq!((signed(&[0x80, 0, 0, 0, 0, 0, 0, 0]), signed(&[0; 9])), (Some(i64::MIN), None));
        assert_eq!((whole(&[]), whole(&[1, 2]), whole(&[0; 9])), (Some(0), Some(258), None));
    }

    #[test]
    fn numbers_with_a_point_lose_what_is_after_it() {
        for (own, wanted) in [
            (0.0, Some(0)),
            (0.9, Some(0)),
            (44_100.0, Some(44_100)),
            (1.999, Some(1)),
            (4_503_599_627_370_495.5, Some(4_503_599_627_370_495)),
            (-1.0, None),
            (1e18, None),
            (f64::NAN, None),
            (f64::INFINITY, None),
        ] {
            assert_eq!(floor(own), wanted, "{own}");
        }
        assert_eq!(broken(&44_100f32.to_be_bytes()).and_then(floor), Some(44_100));
        assert_eq!((broken(&[]).and_then(floor), broken(&[1])), (Some(0), None));
    }
}
