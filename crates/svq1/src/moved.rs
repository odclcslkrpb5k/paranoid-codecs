//! What a block is made of in other pictures.

/// One plane of a picture, a row after the other.
#[derive(Clone, Copy, Debug)]
pub(crate) struct View<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) width: usize,
}

#[inline]
fn low(v: u32) -> u8 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a mean of samples"
    )]
    let v = v as u8;
    v
}

/// The mean of two rows.
#[inline]
fn mean<const N: usize>(a: &[u8; N], b: &[u8; N]) -> [u8; N] {
    let mut to = [0; N];
    for ((to, a), b) in to.iter_mut().zip(a).zip(b) {
        *to = low(u32::from(*a).wrapping_add((*b).into()).wrapping_add(1).wrapping_shr(1));
    }
    to
}

/// A block as it is in another picture, by a motion in halves of samples that does not lead out of it. `None` if it does.
#[inline]
pub(crate) fn block<const N: usize>(
    from: View<'_>,
    place: (usize, usize),
    [right, below]: [i16; 2],
) -> Option<[[u8; N]; N]> {
    let at = |own: usize, by: i16| own.checked_add_signed(by.wrapping_shr(1).into());
    let first = at(place.1, below)?.checked_mul(from.width)?.checked_add(at(place.0, right)?)?;
    let mut lines = from.data.get(first..)?.chunks(from.width.max(1));
    // (At the edges there is nothing beside or below; and nothing of it is needed then.)
    let pair = |line: Option<&[u8]>| -> Option<([u8; N], [u8; N])> {
        let line = line?;
        let own = *line.first_chunk()?;
        Some((own, line.get(1..).and_then(<[u8]>::first_chunk).copied().unwrap_or(own)))
    };
    let (mut a, mut b) = pair(lines.next())?;
    let mut to = [[0; N]; N];
    for to in &mut to {
        // (Of four samples the upper two, and the lower two.)
        let (c, d) = pair(lines.next()).unwrap_or((a, b));
        *to = match (right & 1, below & 1) {
            (0, 0) => a,
            (_, 0) => mean(&a, &b),
            (0, _) => mean(&a, &c),
            (_, _) => four([&a, &b, &c, &d]),
        };
        (a, b) = (c, d);
    }
    Some(to)
}

/// The mean of four rows.
#[inline]
fn four<const N: usize>([a, b, c, d]: [&[u8; N]; 4]) -> [u8; N] {
    let mut to = [0; N];
    for (((to, a), b), (c, d)) in to.iter_mut().zip(a).zip(b).zip(c.iter().zip(d)) {
        let sum = u32::from(*a).wrapping_add((*b).into()).wrapping_add((*c).into());
        *to = low(sum.wrapping_add((*d).into()).wrapping_add(2).wrapping_shr(2));
    }
    to
}
