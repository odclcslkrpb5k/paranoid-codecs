//! Codes as short as deflate allows, by how often each number is there.

use crate::ways::Bits;

/// The longest code of deflate.
pub(crate) const LONGEST: usize = 15;

/// The longest code that [`code_lengths`] can be asked for, and one more.
const MOST: usize = 17;

/// For each number how long its code is, by how often the number is there: the shortest codes that `longest` allows, which is 16 at the most, or nearly. It is 0 for a number
/// that is never there, and the rarest have the longest ones. (As deflate has codes, and JPEG too.)
#[must_use]
pub fn code_lengths<const N: usize>(counts: &[u32; N], longest: usize) -> [u8; N] {
    let longest = longest.clamp(1, MOST.saturating_sub(1));
    let mut own = [0u8; N];
    // How often, and which: rarest first, and all different.
    let mut order = [(0u32, 0usize); N];
    let mut used = 0usize;
    for (own, count) in (0..usize::MAX).zip(counts.iter()).filter(|own| *own.1 > 0) {
        if let Some(to) = order.get_mut(used) {
            *to = (*count, own);
            used = used.saturating_add(1);
        }
    }
    let order = order.get_mut(..used).unwrap_or_default();
    order.sort_unstable();
    let mut many = many_of_each::<N>(order, longest);
    // The longest codes are for the rarest.
    let mut long = longest;
    for (_, number) in order {
        while long > 1 && many.get(long).is_none_or(|own| *own == 0) {
            long = long.saturating_sub(1);
        }
        if let (Some(many), Some(to)) = (many.get_mut(long), own.get_mut(*number)) {
            *many = many.saturating_sub(1);
            *to = u8::try_from(long).unwrap_or(0);
        }
    }
    own
}

/// How many codes there are of each length.
fn many_of_each<const N: usize>(order: &[(u32, usize)], longest: usize) -> [u32; MOST] {
    let mut many = [0u32; MOST];
    if order.len() < 2 {
        // (One alone needs a code too.)
        many[1] = u32::from(!order.is_empty());
        return many;
    }
    // Two lists, both with the rarest first: the numbers, and pairs made of what is rarest. Of each pair is known which one it is part of.
    let mut pairs = [(0u32, usize::MAX); N];
    let mut above = [usize::MAX; N];
    let (mut leaf, mut pair) = (0usize, 0usize);
    let last = order.len().saturating_sub(1);
    for made in 0..last {
        let mut sum = 0u32;
        for _ in 0..2 {
            let one = order.get(leaf).map(|own| own.0);
            let two = pairs.get(pair).filter(|_| pair < made).map(|own| own.0);
            if two.is_none_or(|two| one.is_some_and(|one| one <= two)) {
                sum = sum.saturating_add(one.unwrap_or(0));
                if let Some(to) = above.get_mut(leaf) {
                    *to = made;
                }
                leaf = leaf.saturating_add(1);
            } else {
                sum = sum.saturating_add(two.unwrap_or(0));
                if let Some(to) = pairs.get_mut(pair) {
                    to.1 = made;
                }
                pair = pair.saturating_add(1);
            }
        }
        if let Some(to) = pairs.get_mut(made) {
            to.0 = sum;
        }
    }
    // From the last pair, which all are part of, to the first; then the numbers.
    let mut deep = [0usize; N];
    for own in (0..last.saturating_sub(1)).rev() {
        let up = pairs.get(own).and_then(|own| deep.get(own.1)).copied().unwrap_or(0);
        if let Some(to) = deep.get_mut(own) {
            *to = up.saturating_add(1);
        }
    }
    for up in above.iter().take(order.len()) {
        let long = deep.get(*up).copied().unwrap_or(0).saturating_add(1).min(longest);
        if let Some(to) = many.get_mut(long) {
            *to = to.saturating_add(1);
        }
    }
    shorten(&mut many, longest);
    many
}

/// Codes that were too long now have the longest that is allowed, and are too many: others become longer for them, until all fit.
fn shorten(many: &mut [u32; MOST], longest: usize) {
    let room = 1u32.wrapping_shl(u32::try_from(longest).unwrap_or(0));
    let mut taken = (0..MOST).zip(many.iter()).fold(0u32, |sum, (long, many)| {
        let each = longest.checked_sub(long).and_then(|own| u32::try_from(own).ok());
        sum.saturating_add(each.map_or(0, |own| many.wrapping_shl(own)))
    });
    while taken > room {
        // One of the longest goes to where one was that is shorter, which has two codes below it now.
        let Some(from) = (1..longest).rev().find(|own| many.get(*own).is_some_and(|own| *own > 0))
        else {
            return;
        };
        for (at, more) in [(longest, 0), (from, 0), (from.saturating_add(1), 2)] {
            if let Some(own) = many.get_mut(at) {
                *own = if more == 0 { own.saturating_sub(1) } else { own.saturating_add(more) };
            }
        }
        taken = taken.saturating_sub(1);
    }
}

/// The codes of numbers by their lengths (RFC 1951, 3.2.2), as they are written: the first bit lowest.
pub(crate) fn codes<const N: usize>(lengths: &[u8; N]) -> [Bits; N] {
    let mut many = [0u16; 16];
    for long in lengths.iter().filter(|own| **own > 0) {
        if let Some(to) = many.get_mut(usize::from(*long)) {
            *to = to.saturating_add(1);
        }
    }
    let mut next = [0u16; 16];
    let mut code = 0u16;
    for (to, many) in next.iter_mut().zip(many) {
        code = code.wrapping_shl(1);
        *to = code;
        code = code.wrapping_add(many);
    }
    let mut own = [Bits::default(); N];
    for (to, long) in own.iter_mut().zip(lengths).filter(|own| *own.1 > 0) {
        if let Some(next) = next.get_mut(usize::from(*long)) {
            let turned = next.reverse_bits().wrapping_shr(16u32.wrapping_sub(u32::from(*long)));
            *to = Bits { own: turned.into(), count: (*long).into() };
            *next = next.wrapping_add(1);
        }
    }
    own
}

#[cfg(test)]
#[expect(clippy::arithmetic_side_effects, reason = "the numbers of tests are small")]
mod tests {
    use super::*;

    /// Whether codes of these lengths use all there are.
    fn is_whole(own: &[u8]) -> bool {
        let used = own.iter().filter(|own| **own > 0).map(|own| 1u32 << (16 - own));
        used.sum::<u32>() == 1 << 16
    }

    fn size(counts: &[u32], own: &[u8]) -> u32 {
        counts.iter().zip(own).map(|(count, own)| count * u32::from(*own)).sum()
    }

    #[test]
    fn the_shortest_codes() {
        assert_eq!(code_lengths(&[0, 0, 0], 15), [0, 0, 0]);
        assert_eq!(code_lengths(&[0, 9, 0], 15), [0, 1, 0]);
        assert_eq!(code_lengths(&[1, 9, 0], 15), [1, 1, 0]);
        assert_eq!(code_lengths(&[1, 1, 1, 1], 15), [2; 4]);
        // (Huffman's own: 45, 13, 12, 16, 9, 5 take 224 bits.)
        let counts = [45, 13, 12, 16, 9, 5];
        let own = code_lengths(&counts, 15);
        assert!(is_whole(&own) && size(&counts, &own) == 224, "{own:?}");
    }

    /// Each as often as the two before it together has codes as long as they can be.
    #[test]
    fn no_code_is_too_long() {
        let mut counts = [1u32; 30];
        for at in 2..30 {
            counts[at] = counts[at - 1] + counts[at - 2];
        }
        for longest in [5, 7, 10, 15, 16] {
            let own = code_lengths(&counts, longest);
            assert!(is_whole(&own), "{own:?}");
            assert_eq!(own.iter().copied().max(), u8::try_from(longest).ok());
            assert!(own.is_sorted_by(|one, two| one >= two));
        }
    }

    /// The example of RFC 1951, 3.2.2, whose codes are written from their first bit on here.
    #[test]
    fn codes_by_their_lengths() {
        let own = codes(&[3, 3, 3, 3, 3, 2, 4, 4]).map(|own| (own.own, own.count));
        let wanted = [0b010, 0b110, 0b001, 0b101, 0b011, 0b00, 0b0111, 0b1111];
        assert_eq!(own.map(|own| own.0), wanted);
        assert_eq!(own.map(|own| own.1), [3, 3, 3, 3, 3, 2, 4, 4]);
    }
}
