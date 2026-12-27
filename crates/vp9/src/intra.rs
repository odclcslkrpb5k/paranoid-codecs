//! Samples that are predicted from those above and at the left (§8.5.1).

use crate::frame::Sample;
use crate::make::Plane;

/// The largest square's side, and what is needed of what is above it: the corner, and twice as many samples.
const SIDE: usize = 32;
/// See [`SIDE`].
const OVER: usize = 2 * SIDE + 1;
/// Room for a line that all lines of a square are parts of.
const LONG: usize = 3 * SIDE;

/// A square to be predicted.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    /// Where it is in the plane that it is made in.
    pub(crate) x: usize,
    pub(crate) y: usize,
    /// Its side, as a power of two.
    pub(crate) log2: u32,
    pub(crate) has_left: bool,
    pub(crate) has_above: bool,
    /// So are the samples above, but further right than it is.
    pub(crate) has_more: bool,
    /// How many samples there are from its corner to the frame's edges.
    pub(crate) rest: (usize, usize),
}

/// What a square is predicted from.
struct Around<T> {
    /// The corner, and what is after it.
    above: [T; OVER],
    left: [T; SIDE],
}

/// Predicts a square; `middle` is that of all levels, and `most` the highest.
pub(crate) fn predict<T: Sample>(
    plane: &mut Plane<T>,
    spot: Place,
    mode: u8,
    (middle, most): (i16, i16),
) {
    match spot.log2 {
        2 => side::<T, 4>(plane, spot, mode, (middle, most)),
        3 => side::<T, 8>(plane, spot, mode, (middle, most)),
        4 => side::<T, 16>(plane, spot, mode, (middle, most)),
        _ => side::<T, SIDE>(plane, spot, mode, (middle, most)),
    }
}

fn around<T: Sample, const N: usize>(plane: &Plane<T>, spot: Place, middle: i16) -> Around<T> {
    let less = T::cut(middle.wrapping_sub(1));
    let more = T::cut(middle.wrapping_add(1));
    let mut own = Around { above: [less; OVER], left: [more; SIDE] };
    if spot.has_above {
        let count = if spot.has_more { N.wrapping_mul(2) } else { N };
        let line = spot.y.wrapping_sub(1);
        let from = plane.line(spot.x, line, count.min(spot.rest.0));
        let (corner, above) = own.above.split_at_mut(1);
        // (What is not there is as the last that is.)
        above.fill(from.last().copied().unwrap_or(less));
        for (to, from) in above.iter_mut().zip(from) {
            *to = *from;
        }
        let before = plane.line(spot.x.wrapping_sub(1), line, 1);
        let before = before.first().copied().filter(|_| spot.has_left);
        corner.fill(before.unwrap_or(more));
    }
    if spot.has_left {
        let mut last = more;
        for (row, to) in (0..N).zip(&mut own.left) {
            if row < spot.rest.1 {
                let from = plane.line(spot.x.wrapping_sub(1), spot.y.wrapping_add(row), 1);
                last = from.first().copied().unwrap_or(more);
            }
            *to = last;
        }
    }
    own
}

/// The mean of each two that are next to each other.
#[inline]
fn halves<T: Sample>(own: &[T], to: &mut [T]) {
    let next = own.get(1..).unwrap_or_default();
    for (to, (a, b)) in to.iter_mut().zip(own.iter().zip(next)) {
        *to = T::cut(a.wide().wrapping_add(b.wide()).wrapping_add(1).wrapping_shr(1));
    }
}

/// The mean of each three, the middle one counting twice.
#[inline]
fn smooth<T: Sample>(own: &[T], to: &mut [T]) {
    let next = own.get(1..).unwrap_or_default();
    let last = own.get(2..).unwrap_or_default();
    for (to, ((a, b), c)) in to.iter_mut().zip(own.iter().zip(next).zip(last)) {
        let sum = a.wide().wrapping_add(b.wide().wrapping_mul(2)).wrapping_add(c.wide());
        *to = T::cut(sum.wrapping_add(2).wrapping_shr(2));
    }
}

/// Fills the lines of a square, each from its own place of a longer one on.
fn lines<T: Sample, const N: usize>(
    plane: &mut Plane<T>,
    spot: Place,
    from: impl Fn(usize) -> (usize, usize),
    long: [&[T]; 2],
) {
    for row in 0..N {
        let (which, at) = from(row);
        let own = long.get(which).and_then(|own| own.get(at..)?.first_chunk::<N>());
        let to = plane.row(spot.x, spot.y.wrapping_add(row), N).first_chunk_mut::<N>();
        if let (Some(own), Some(to)) = (own, to) {
            *to = *own;
        }
    }
}

fn mean<T: Sample, const N: usize>(own: &Around<T>, spot: Place, middle: i16) -> T {
    let sum = |own: &[T]| {
        own.iter()
            .take(N)
            .fold(0u32, |sum, own| sum.wrapping_add(own.wide().cast_unsigned().into()))
    };
    let half = 1u32.wrapping_shl(spot.log2.wrapping_sub(1));
    let above = sum(own.above.get(1..).unwrap_or_default());
    let left = sum(&own.left);
    let own = match (spot.has_above, spot.has_left) {
        (true, true) => {
            let sum = above.wrapping_add(left).wrapping_add(half.wrapping_mul(2));
            sum.wrapping_shr(spot.log2.wrapping_add(1))
        }
        (true, false) => above.wrapping_add(half).wrapping_shr(spot.log2),
        (false, true) => left.wrapping_add(half).wrapping_shr(spot.log2),
        (false, false) => return T::cut(middle),
    };
    T::cut(i16::try_from(own).unwrap_or(0))
}

fn side<T: Sample, const N: usize>(
    plane: &mut Plane<T>,
    spot: Place,
    mode: u8,
    (middle, most): (i16, i16),
) {
    let own = around::<T, N>(plane, spot, middle);
    let after = own.above.get(1..).unwrap_or_default();
    let rows = |plane: &mut Plane<T>, one: &dyn Fn(usize, &mut [T])| {
        for row in 0..N {
            one(row, plane.row(spot.x, spot.y.wrapping_add(row), N));
        }
    };
    match mode {
        1 => {
            let above = after.first_chunk::<N>().copied().unwrap_or([T::default(); N]);
            rows(plane, &|_, to| {
                if let Some(own) = above.get(..to.len()) {
                    to.copy_from_slice(own);
                }
            });
        }
        2 => rows(plane, &|row, to| to.fill(crate::at(&own.left, row))),
        3 => {
            // All lines are parts of one, each a sample further.
            let after = after.get(..N.wrapping_mul(2)).unwrap_or_default();
            let last = after.last().copied().unwrap_or_default();
            let mut long = [last; LONG];
            smooth(after, &mut long);
            lines::<T, N>(plane, spot, |row| (0, row), [&long, &[]]);
        }
        8 => {
            let (mut even, mut odd) = ([T::default(); LONG], [T::default(); LONG]);
            halves(after, &mut even);
            smooth(after, &mut odd);
            lines::<T, N>(plane, spot, |row| (row & 1, row / 2), [&even, &odd]);
        }
        7 => down::<T, N>(plane, spot, &own),
        4..=6 => through::<T, N>(plane, spot, mode, &own),
        9 => {
            let corner = own.above[0].wide();
            let edge = after.first_chunk::<N>().copied().unwrap_or([T::default(); N]);
            rows(plane, &|row, to| {
                let by = crate::at(&own.left, row).wide().wrapping_sub(corner);
                for (to, own) in to.iter_mut().zip(&edge) {
                    *to = T::cut(own.wide().wrapping_add(by).max(0).min(most));
                }
            });
        }
        _ => {
            let mean = mean::<T, N>(&own, spot, middle);
            rows(plane, &|_, to| to.fill(mean));
        }
    }
}

/// From what is at the left, and further down (`D207_PRED`): lines are parts of one, each two samples further.
fn down<T: Sample, const N: usize>(plane: &mut Plane<T>, spot: Place, own: &Around<T>) {
    let last = crate::at(&own.left, N.wrapping_sub(1));
    let mut left = [last; SIDE + 2];
    for (to, own) in left.iter_mut().zip(&own.left).take(N) {
        *to = *own;
    }
    let (mut even, mut odd) = ([last; SIDE], [last; SIDE]);
    halves(&left, &mut even);
    smooth(&left, &mut odd);
    let mut long = [last; LONG];
    let pairs = long.as_chunks_mut::<2>().0.iter_mut().zip(even.iter().zip(&odd));
    for (to, (even, odd)) in pairs.take(N) {
        *to = [*even, *odd];
    }
    lines::<T, N>(plane, spot, |row| (0, row.wrapping_mul(2)), [&long, &[]]);
}

/// From the left and above, through the corner: `D135_PRED`, `D117_PRED` and `D153_PRED`.
fn through<T: Sample, const N: usize>(
    plane: &mut Plane<T>,
    spot: Place,
    mode: u8,
    own: &Around<T>,
) {
    // What is round the square, from its lowest left sample to its last above; and each with those next to it.
    let mut edge = [T::default(); OVER];
    let (left, above) = edge.split_at_mut(N);
    for (to, own) in left.iter_mut().zip(own.left.iter().take(N).rev()) {
        *to = *own;
    }
    for (to, own) in above.iter_mut().zip(&own.above).take(N.wrapping_add(1)) {
        *to = *own;
    }
    let (mut three, mut two) = ([T::default(); OVER], [T::default(); OVER]);
    smooth(&edge, three.get_mut(1..).unwrap_or_default());
    halves(&edge, &mut two);
    match mode {
        4 => lines::<T, N>(plane, spot, |row| (0, N.wrapping_sub(row)), [&three, &[]]),
        5 => {
            // Two lines, for even rows and odd ones, each a sample further back than the one before it.
            let half = N / 2;
            let (mut even, mut odd) = ([T::default(); LONG], [T::default(); LONG]);
            for back in 0..half {
                let from = N.wrapping_sub(back.wrapping_mul(2));
                let to = half.wrapping_sub(back);
                if let Some(to) = odd.get_mut(to) {
                    *to = crate::at(&three, from);
                }
                if let Some(to) = even.get_mut(to.wrapping_sub(1)) {
                    *to = crate::at(&three, from.wrapping_sub(1));
                }
            }
            for i in 0..N {
                let (from, to) = (N.wrapping_add(i), half.wrapping_add(i));
                if let (Some(even), Some(odd)) = (even.get_mut(to), odd.get_mut(to)) {
                    (*even, *odd) = (crate::at(&two, from), crate::at(&three, from));
                }
            }
            let from = |row: usize| (row & 1, half.wrapping_sub(row / 2));
            lines::<T, N>(plane, spot, from, [&even, &odd]);
        }
        _ => {
            let mut long = [T::default(); LONG];
            for (to, i) in long.as_chunks_mut::<2>().0.iter_mut().zip(0..N) {
                *to = [crate::at(&two, i), crate::at(&three, i.wrapping_add(1))];
            }
            let rest = long.get_mut(N.wrapping_mul(2)..).unwrap_or_default();
            for (to, i) in rest.iter_mut().zip(N..).take(N) {
                *to = crate::at(&three, i.wrapping_add(1));
            }
            let from = |row: usize| (0, N.wrapping_sub(1).wrapping_sub(row).wrapping_mul(2));
            lines::<T, N>(plane, spot, from, [&long, &[]]);
        }
    }
}
