//! Squares that are made of what is next to them in their own picture (§8.3).

use crate::frame::{each, short};

/// What is next to a square: whether it is there to the left, above, above to the right, and at the corner.
#[derive(Clone, Copy, Debug, Default)]
#[expect(clippy::struct_excessive_bools, reason = "four sides, each there or not")]
pub(crate) struct There {
    pub(crate) left: bool,
    pub(crate) above: bool,
    pub(crate) right: bool,
    pub(crate) corner: bool,
}

/// The samples of a square, a row after the other.
pub(crate) type Square<const N: usize> = [[u16; N]; N];

/// Along the edge of a square: from the lowest on the left up to the corner, and on to the right. `N` on the left, the corner, and
/// twice `N` above.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Edge<const N: usize> {
    /// The first is at the top.
    pub(crate) left: [u16; N],
    pub(crate) corner: u16,
    pub(crate) above: [u16; N],
    pub(crate) right: [u16; N],
}

fn total<const N: usize>(own: &[u16; N]) -> i32 {
    own.iter().fold(0, |sum, own| sum.wrapping_add((*own).into()))
}

/// (Four samples of 14 bits are 16.)
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
fn three(a: u16, b: u16, c: u16) -> u16 {
    a.wrapping_add(b.wrapping_mul(2)).wrapping_add(c).wrapping_add(2).wrapping_shr(2)
}

#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
fn two(a: u16, b: u16) -> u16 {
    a.wrapping_add(b).wrapping_add(1).wrapping_shr(1)
}

/// The mean of what is there, of `N` samples on each side.
fn mean<const N: usize>(edge: &Edge<N>, there: There, most: u16) -> u16 {
    let half = i32::try_from(N).unwrap_or(4);
    let shift = N.trailing_zeros();
    let one = |own: i32| own.wrapping_add(half.wrapping_shr(1)).wrapping_shr(shift);
    let own = match (there.left, there.above) {
        (true, true) => total(&edge.left)
            .wrapping_add(total(&edge.above))
            .wrapping_add(half)
            .wrapping_shr(shift.wrapping_add(1)),
        (true, false) => one(total(&edge.left)),
        (false, true) => one(total(&edge.above)),
        (false, false) => return most.wrapping_shr(1).wrapping_add(1),
    };
    u16::try_from(own).unwrap_or(most)
}

/// Where the corner is among the samples along an edge.
const CORNER: usize = 16;
/// How many samples there are along an edge, with room on both sides: for squares of 8 by 8 there are 25.
const LINE: usize = 40;

/// A square of 4 by 4, or of 8 by 8 whose edge was smoothed, by one of nine ways (§8.3.1.2, §8.3.2.2). What is not there counts as
/// the middle of all values.
pub(crate) fn square<const N: usize>(
    mode: u8,
    edge: &Edge<N>,
    there: There,
    most: u16,
) -> Square<N> {
    match mode {
        0 => return [edge.above; N],
        1 => return edge.left.map(|own| [own; N]),
        2 => return [[mean(edge, there, most); N]; N],
        _ => {}
    }
    let side = isize::try_from(N).unwrap_or(4);
    // Samples along the edge: lower ones than the corner are on the left, higher ones above; before the first there is the first
    // again, and after the last the last.
    let [.., lowest] = edge.left[..] else { return [[0; N]; N] };
    let [.., highest] = edge.right[..] else { return [[0; N]; N] };
    let mut line = [lowest; LINE];
    if let Some((left, from)) = line.split_at_mut_checked(CORNER) {
        for (to, from) in left.iter_mut().rev().zip(&edge.left) {
            *to = *from;
        }
        from.fill(highest);
        let edge = [edge.corner].into_iter().chain(edge.above).chain(edge.right);
        for (to, from) in from.iter_mut().zip(edge) {
            *to = from;
        }
    }
    // Each smoothed with those on both sides, and the mean of each and the next.
    let (mut soft, mut half) = ([0u16; LINE], [0u16; LINE]);
    let to = soft.iter_mut().zip(&mut half).skip(1);
    for ((soft, half), [a, b, c]) in to.zip(line.array_windows()) {
        (*soft, *half) = (three(*a, *b, *c), two(*b, *c));
    }
    // `N` in a row from one of them on, counted from the corner.
    let row = |of: &[u16; LINE], by: isize| -> [u16; N] {
        let own = of.get(CORNER.wrapping_add_signed(by)..).and_then(|own| own.first_chunk());
        own.copied().unwrap_or([0; N])
    };
    let get =
        |of: &[u16; LINE], by: isize| of.get(CORNER.wrapping_add_signed(by)).copied().unwrap_or(0);
    let mut own = [[0; N]; N];
    let rows = own.iter_mut().zip(0isize..);
    match mode {
        // Down to the left.
        3 => rows.for_each(|(to, y)| *to = row(&soft, y.wrapping_add(2))),
        // Down to the right.
        4 => rows.for_each(|(to, y)| *to = row(&soft, y.wrapping_neg())),
        // The same, steeper: rows in turn of both kinds, and at the left what is beside them.
        5 => rows.for_each(|(to, y)| {
            let down = y.wrapping_shr(1);
            *to = row(if y & 1 == 0 { &half } else { &soft }, down.wrapping_neg());
            for (to, x) in to.iter_mut().zip(0..down) {
                *to = get(&soft, x.wrapping_mul(2).wrapping_sub(y).wrapping_add(1));
            }
        }),
        // Down to the left, steeper.
        7 => rows.for_each(|(to, y)| {
            let by = y.wrapping_shr(1).wrapping_add(1);
            *to = if y & 1 == 0 { row(&half, by) } else { row(&soft, by.wrapping_add(1)) };
        }),
        // Flatter ones are all along one line, of both kinds in turn: each row begins two further on. Down to the right:
        6 => {
            let mut all = [0; LINE];
            for (to, by) in all.iter_mut().zip(-16isize..) {
                *to = match by {
                    2.. => get(&soft, by.wrapping_sub(1)),
                    _ if by & 1 == 0 => get(&half, by.wrapping_shr(1).wrapping_sub(1)),
                    _ => get(&soft, by.wrapping_shr(1)),
                };
            }
            rows.for_each(|(to, y)| *to = row(&all, y.wrapping_mul(-2)));
        }
        // And up to the right.
        _ => {
            let mut all = [lowest; LINE];
            let end = side.wrapping_mul(2).wrapping_sub(2);
            for (to, by) in all.iter_mut().skip(CORNER).zip(0..end) {
                let at = by.wrapping_shr(1).wrapping_add(2).wrapping_neg();
                *to = get(if by & 1 == 0 { &half } else { &soft }, at);
            }
            rows.for_each(|(to, y)| *to = row(&all, y.wrapping_mul(2)));
        }
    }
    own
}

/// Smooths the edge of a square of 8 by 8 (§8.3.2.2.1).
pub(crate) fn smooth(edge: &Edge<8>, there: There) -> Edge<8> {
    let mut own = *edge;
    // (Before the first is the corner, or the first itself; after the last the last itself.)
    let [first, ..] = edge.above;
    let [.., last] = edge.right;
    let mut above = [last; 18];
    above[0] = if there.corner { edge.corner } else { first };
    for (to, from) in above.iter_mut().skip(1).zip(edge.above.iter().chain(&edge.right)) {
        *to = *from;
    }
    let to = own.above.iter_mut().chain(&mut own.right);
    for (to, [a, b, c]) in to.zip(above.array_windows()) {
        *to = three(*a, *b, *c);
    }
    let [first, .., last] = edge.left;
    let mut left = [last; 10];
    left[0] = if there.corner { edge.corner } else { first };
    for (to, from) in left.iter_mut().skip(1).zip(&edge.left) {
        *to = *from;
    }
    for (to, [a, b, c]) in own.left.iter_mut().zip(left.array_windows()) {
        *to = three(*a, *b, *c);
    }
    own.corner = match (there.above, there.left) {
        (true, true) => three(edge.left[0], edge.corner, edge.above[0]),
        (true, false) => {
            edge.corner.wrapping_mul(3).wrapping_add(edge.above[0]).wrapping_add(2).wrapping_shr(2)
        }
        (false, true) => {
            edge.corner.wrapping_mul(3).wrapping_add(edge.left[0]).wrapping_add(2).wrapping_shr(2)
        }
        (false, false) => edge.corner,
    };
    own
}

/// A slope through what is left and above (§8.3.3.4, §8.3.4.4).
pub(crate) fn slope<const W: usize, const H: usize>(
    (left, above): (&[u16; H], &[u16; W]),
    corner: u16,
    most: u16,
) -> [[u16; W]; H] {
    let (over, down) = (rise(above, corner), rise(left, corner));
    let last = |own: &[u16]| i32::from(own.last().copied().unwrap_or(0));
    let start = last(left).wrapping_add(last(above)).wrapping_mul(16).wrapping_add(16);
    let middle = |own: usize| i32::try_from(own.wrapping_div(2)).unwrap_or(4).wrapping_sub(1);
    let mut first =
        start.wrapping_sub(over.wrapping_mul(middle(W))).wrapping_sub(down.wrapping_mul(middle(H)));
    let mut steps = [0i32; W];
    for (to, by) in steps.iter_mut().zip(0i32..) {
        *to = over.wrapping_mul(by);
    }
    let mut own = [[0; W]; H];
    for row in &mut own {
        *row = each(&steps, |step| {
            short(first.wrapping_add(step).wrapping_shr(5).max(0).min(most.into()))
        });
        first = first.wrapping_add(down);
    }
    own
}

/// How much a line rises: from its middle on, each step counts as much as it is long.
fn rise<const N: usize>(own: &[u16; N], corner: u16) -> i32 {
    let half = N.wrapping_div(2);
    // (Before the first is the corner.)
    let before = own.iter().take(half.wrapping_sub(1)).rev().chain([&corner]);
    let sum = own.iter().skip(half).zip(before).zip(1i32..).fold(0i32, |sum, ((a, b), by)| {
        sum.wrapping_add(i32::from(*a).wrapping_sub((*b).into()).wrapping_mul(by))
    });
    // (5 and 34 for lines of 16 and of 8: 8-117, 8-151.)
    let by = if half == 8 { 5 } else { 34 };
    sum.wrapping_mul(by).wrapping_add(32).wrapping_shr(6)
}
