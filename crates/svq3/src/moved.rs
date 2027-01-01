//! What a block is made of in other pictures.

/// One plane of a picture, a row after the other.
#[derive(Clone, Copy, Debug)]
pub(crate) struct View<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) width: usize,
    pub(crate) height: usize,
}

/// How finely a motion is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Parts {
    Whole,
    Halves,
    Thirds,
}

impl Parts {
    /// The samples of a motion, and what is left of it in parts.
    #[inline]
    pub(crate) fn split(self, own: i32) -> (i32, i32) {
        match self {
            Self::Whole => (own, 0),
            Self::Halves => (own.wrapping_shr(1), own & 1),
            Self::Thirds => (own.div_euclid(3), own.rem_euclid(3)),
        }
    }

    /// How many sixths of a sample each part is.
    pub(crate) fn sixths(self) -> i32 {
        match self {
            Self::Whole => 6,
            Self::Halves => 3,
            Self::Thirds => 2,
        }
    }

    /// The nearest to so many sixths, and of two as near the greater.
    pub(crate) fn nearest(self, sixths: i32) -> i32 {
        match self {
            Self::Whole => sixths.wrapping_add(3).div_euclid(6),
            Self::Halves => sixths.wrapping_add(1).div_euclid(3),
            Self::Thirds => sixths.wrapping_add(1).wrapping_shr(1),
        }
    }

    /// The motion of colours: half as many samples, cut off towards none, and the same parts.
    pub(crate) fn of_colour(self, own: [i32; 2]) -> [i32; 2] {
        own.map(|own| {
            let (whole, part) = self.split(own);
            let many = match self {
                Self::Whole => 1,
                Self::Halves => 2,
                Self::Thirds => 3,
            };
            whole.wrapping_div(2).wrapping_mul(many).wrapping_add(part)
        })
    }
}

/// The largest block, and one more sample that means need.
const MOST: usize = 17;
type Square = [u8; MOST * MOST];

/// Rows of samples from a place on, `long` by `high` at least. What is outside of the picture is as the nearest sample in it.
#[inline]
fn samples<'a>(
    from: View<'a>,
    (x, y): (i32, i32),
    (long, high): (usize, usize),
    own: &'a mut Square,
) -> (&'a [u8], usize) {
    let within = |at: i32, long: usize, all: usize| {
        usize::try_from(at).ok().filter(|at| at.checked_add(long).is_some_and(|end| end <= all))
    };
    if let (Some(x), Some(y)) = (within(x, long, from.width), within(y, high, from.height)) {
        let at = y.saturating_mul(from.width).saturating_add(x);
        return (from.data.get(at..).unwrap_or_default(), from.width);
    }
    outside(from, (x, y), own);
    (own, MOST)
}

#[cold]
fn outside(from: View<'_>, (x, y): (i32, i32), to: &mut Square) {
    let within = |v: i32, all: usize| usize::try_from(v).unwrap_or(0).min(all.saturating_sub(1));
    for (line, i) in to.as_chunks_mut::<MOST>().0.iter_mut().zip(0..i32::MAX) {
        let at = within(y.saturating_add(i), from.height).saturating_mul(from.width);
        let own = from.data.get(at..).unwrap_or_default();
        for (to, i) in line.iter_mut().zip(0..i32::MAX) {
            *to = own.get(within(x.saturating_add(i), from.width)).copied().unwrap_or(0);
        }
    }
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

/// The rows of `N` samples that begin at some place of each, `None` past the end.
#[inline]
fn row<const N: usize>(line: Option<&[u8]>, at: usize) -> Option<&[u8; N]> {
    line?.get(at..)?.first_chunk::<N>()
}

/// A block as it is in another picture, at most 16 rows of `N`.
pub(crate) type Block<const N: usize> = [[u8; N]; 16];

/// The mean of two rows.
#[inline]
fn mean<const N: usize>(a: &[u8; N], b: &[u8; N]) -> [u8; N] {
    let mut to = [0; N];
    for ((to, a), b) in to.iter_mut().zip(a).zip(b) {
        *to = low(u32::from(*a).wrapping_add((*b).into()).wrapping_add(1).wrapping_shr(1));
    }
    to
}

/// Of two rows what lies a third of the way from the first to the other.
#[inline]
fn third<const N: usize>(near: &[u8; N], far: &[u8; N]) -> [u8; N] {
    let mut to = [0; N];
    for ((to, near), far) in to.iter_mut().zip(near).zip(far) {
        let sum = u32::from(*near).wrapping_mul(2).wrapping_add((*far).into()).wrapping_add(1);
        // (Divided by 3.)
        *to = low(sum.wrapping_mul(0x2AB).wrapping_shr(11));
    }
    to
}

/// The same of four, the nearest first and the farthest last.
#[inline]
fn corner<const N: usize>([a, b, c, d]: [&[u8; N]; 4]) -> [u8; N] {
    let mut to = [0; N];
    for (((to, a), b), (c, d)) in to.iter_mut().zip(a).zip(b).zip(c.iter().zip(d)) {
        let beside = u32::from(*b).wrapping_add((*c).into()).wrapping_mul(3);
        let sum = u32::from(*a).wrapping_mul(4).wrapping_add(beside);
        let sum = sum.wrapping_add(u32::from(*d).wrapping_mul(2)).wrapping_add(6);
        // (Divided by 12.)
        *to = low(sum.wrapping_mul(0xAAB).wrapping_shr(15));
    }
    to
}

/// `high` rows of a block whose place in the other picture is (x, y), and the parts of a sample after it.
#[inline]
pub(crate) fn block<const N: usize>(
    from: View<'_>,
    place: (i32, i32),
    high: usize,
    (parts, part_x, part_y): (Parts, i32, i32),
) -> Option<Block<N>> {
    let mut own = [0; MOST * MOST];
    let needs = (N.saturating_add(1), high.saturating_add(1));
    let (data, step) = samples(from, place, needs, &mut own);
    let mut lines = data.chunks(step.max(1));
    let mut to = [[0; N]; 16];
    let first = lines.next();
    let (mut a, mut b) = (row::<N>(first, 0)?, row::<N>(first, 1)?);
    for to in to.iter_mut().take(high) {
        let line = lines.next();
        // (Of four samples the upper two, and the lower two.)
        let (c, d) = (row::<N>(line, 0)?, row::<N>(line, 1)?);
        *to = match (parts, part_x, part_y) {
            (_, 0, 0) => *a,
            (Parts::Thirds, 1, 0) => third(a, b),
            (Parts::Thirds, _, 0) => third(b, a),
            (Parts::Thirds, 0, 1) => third(a, c),
            (Parts::Thirds, 0, _) => third(c, a),
            (Parts::Thirds, 1, 1) => corner([a, b, c, d]),
            (Parts::Thirds, _, 1) => corner([b, a, d, c]),
            (Parts::Thirds, 1, _) => corner([c, d, a, b]),
            (Parts::Thirds, _, _) => corner([d, c, b, a]),
            (_, _, 0) => mean(a, b),
            (_, 0, _) => mean(a, c),
            (_, _, _) => {
                let mut to = [0; N];
                for (((to, a), b), (c, d)) in to.iter_mut().zip(a).zip(b).zip(c.iter().zip(d)) {
                    let sum = u32::from(*a).wrapping_add((*b).into()).wrapping_add((*c).into());
                    let sum = sum.wrapping_add((*d).into()).wrapping_add(2);
                    *to = low(sum.wrapping_shr(2));
                }
                to
            }
        };
        (a, b) = (c, d);
    }
    Some(to)
}

/// Puts a block where it belongs; or the mean of it and of what is there.
#[inline]
pub(crate) fn put<const N: usize>(
    own: &Block<N>,
    high: usize,
    is_mean: bool,
    (to, step): (&mut [u8], usize),
) {
    let rows = to.chunks_mut(step.max(1)).filter_map(|row| row.first_chunk_mut::<N>());
    for (to, own) in rows.zip(own).take(high) {
        *to = if is_mean { mean(to, own) } else { *own };
    }
}
