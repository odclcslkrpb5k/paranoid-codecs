//! Blocks guessed from the samples beside them.
#![expect(
    clippy::many_single_char_names,
    reason = "samples beside a block: `a` and so on above it, `i` and so on left of it, `m` at the corner"
)]

/// How a block is guessed. The numbers are those of the format.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Way {
    #[default]
    Mean,
    /// As the samples above it.
    Down,
    /// As those left of it.
    Across,
    DownRight,
    DownLeft,
    /// Between those of both: steeper, and flatter.
    SteepRight,
    SteepLeft,
    FlatUp,
    FlatDown,
}

impl Way {
    #[expect(clippy::as_conversions, reason = "the numbers above")]
    pub(crate) fn number(self) -> usize {
        self as usize
    }

    /// All of them, by number.
    pub(crate) const ALL: [Self; 9] = [
        Self::Mean,
        Self::Down,
        Self::Across,
        Self::DownRight,
        Self::DownLeft,
        Self::SteepRight,
        Self::SteepLeft,
        Self::FlatUp,
        Self::FlatDown,
    ];
}

/// Which of the samples beside a block are there: of the same piece, and read already.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Has {
    pub(crate) above: bool,
    pub(crate) left: bool,
}

/// Which of the four further on are there.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Further {
    pub(crate) above: bool,
    pub(crate) left: bool,
}

/// What a sample is where the picture has none.
const GREY: u8 = 128;

/// What is beside a block, `N` samples above it and left of it, and as many further on.
#[derive(Clone, Copy, Debug)]
struct Beside<const N: usize> {
    corner: i32,
    above: [i32; N],
    left: [i32; N],
}

impl<const N: usize> Beside<N> {
    /// Of the block whose first sample is at `x` and `y` of a plane whose rows are `step` samples.
    #[inline]
    fn of(plane: &[u8], step: usize, (x, y): (usize, usize)) -> Self {
        let mut own = Self { corner: GREY.into(), above: [GREY.into(); N], left: [GREY.into(); N] };
        let at = y.saturating_mul(step).saturating_add(x);
        if let Some(from) = at.checked_sub(step) {
            let row = plane.get(from..).unwrap_or_default();
            for (to, own) in own.above.iter_mut().zip(row.iter().take(step.saturating_sub(x))) {
                *to = (*own).into();
            }
            if x > 0 {
                own.corner = from
                    .checked_sub(1)
                    .and_then(|at| plane.get(at))
                    .copied()
                    .unwrap_or(GREY)
                    .into();
            }
        }
        if x > 0 {
            let column = plane.get(at.saturating_sub(1)..).unwrap_or_default();
            for (to, own) in own.left.iter_mut().zip(column.chunks(step.max(1))) {
                *to = own.first().copied().unwrap_or(GREY).into();
            }
        }
        own
    }
}

/// The nearest value a sample can have.
#[inline]
fn within(v: i32) -> u8 {
    u8::try_from(v.clamp(0, 255)).unwrap_or(0)
}

/// The sum of numbers that are small.
#[inline]
fn sum(own: impl IntoIterator<Item = i32>) -> i32 {
    own.into_iter().fold(0, i32::wrapping_add)
}

/// Sums of samples, divided by a power of 2 to the nearest.
#[inline]
fn part(own: i32, down: u32) -> u8 {
    within(own.wrapping_add(1i32.wrapping_shl(down.wrapping_sub(1))).wrapping_shr(down))
}

/// One, and the one between both others twice.
#[inline]
fn three(a: i32, b: i32, c: i32) -> i32 {
    a.wrapping_add(b).wrapping_add(b).wrapping_add(c)
}

/// Guesses a block of 4 by 4 samples.
pub(crate) fn four(
    plane: &mut [u8],
    step: usize,
    (x, y): (usize, usize),
    way: Way,
    (has, further): (Has, Further),
) {
    let mut own = Beside::<8>::of(plane, step, (x, y));
    let [_, _, _, last, more @ ..] = &mut own.above;
    if !further.above {
        *more = [*last; 4];
    }
    let [_, _, _, last, more @ ..] = &mut own.left;
    if !further.left {
        *more = [*last; 4];
    }
    let way = match (way, has.above, has.left) {
        (_, false, false) => Way::Mean,
        (Way::Down, false, _) => Way::Across,
        (Way::Across, _, false) => Way::Down,
        _ => way,
    };
    let to = guessed(&own, way, has);
    let at = y.saturating_mul(step).saturating_add(x);
    let rows = plane.get_mut(at..).unwrap_or_default().chunks_mut(step.max(1));
    for (to, own) in rows.zip(to) {
        if let Some(to) = to.first_chunk_mut::<4>() {
            *to = own;
        }
    }
}

fn guessed(own: &Beside<8>, way: Way, has: Has) -> [[u8; 4]; 4] {
    let m = own.corner;
    let [a, b, c, d, e, f, g, h] = own.above;
    let [i, j, k, l, n, o, p, q] = own.left;
    let all = |own: [i32; 4]| sum(own);
    let add = i32::wrapping_add;
    match way {
        Way::Mean => {
            let (above, left) = (all([a, b, c, d]), all([i, j, k, l]));
            let one = match (has.above, has.left) {
                (true, true) => part(add(above, left), 3),
                (true, false) => part(above, 2),
                (false, true) => part(left, 2),
                (false, false) => GREY,
            };
            [[one; 4]; 4]
        }
        Way::Down => [[a, b, c, d].map(within); 4],
        Way::Across => [i, j, k, l].map(|own| [within(own); 4]),
        Way::DownRight => {
            // From the lowest on the left up, and on to the right.
            let own = [three(l, k, j), three(k, j, i), three(j, i, m), three(i, m, a)];
            let [s, t, u, v] = own.map(|own| part(own, 2));
            let [w, x, y] =
                [three(m, a, b), three(a, b, c), three(b, c, d)].map(|own| part(own, 2));
            [[v, w, x, y], [u, v, w, x], [t, u, v, w], [s, t, u, v]]
        }
        Way::DownLeft => {
            let two = |above: [i32; 3], left: [i32; 3]| {
                let ([a, b, c], [i, j, k]) = (above, left);
                part(add(three(a, b, c), three(i, j, k)), 3)
            };
            let s = two([a, b, c], [i, j, k]);
            let t = two([b, c, d], [j, k, l]);
            let u = two([c, d, e], [k, l, n]);
            let v = two([d, e, f], [l, n, o]);
            let w = two([e, f, g], [n, o, p]);
            let x = two([f, g, h], [o, p, q]);
            let y = part(all([g, h, p, q]), 2);
            [[s, t, u, v], [t, u, v, w], [u, v, w, x], [v, w, x, y]]
        }
        Way::SteepRight => {
            let [s, t, u, v] = [add(m, a), add(a, b), add(b, c), add(c, d)].map(|own| part(own, 1));
            let own = [three(i, m, a), three(m, a, b), three(a, b, c), three(b, c, d)];
            let [w, x, y, z] = own.map(|own| part(own, 2));
            let (low, lower) = (part(three(m, i, j), 2), part(three(i, j, k), 2));
            [[s, t, u, v], [w, x, y, z], [low, s, t, u], [lower, w, x, y]]
        }
        Way::SteepLeft => {
            let s = part(add(add(a, b).wrapping_mul(2), three(j, k, l)), 3);
            let [t, u, v, w] = [add(b, c), add(c, d), add(d, e), add(e, f)].map(|own| part(own, 1));
            let r = part(add(three(a, b, c), three(k, l, n)), 3);
            let own = [three(b, c, d), three(c, d, e), three(d, e, f), three(e, f, g)];
            let [x, y, z, last] = own.map(|own| part(own, 2));
            [[s, t, u, v], [r, x, y, z], [t, u, v, w], [x, y, z, last]]
        }
        Way::FlatUp => {
            let twice = |a: i32, b: i32| add(a, b).wrapping_mul(2);
            let s = part(add(three(b, c, d), twice(i, j)), 3);
            let t = part(add(three(c, d, e), three(i, j, k)), 3);
            let u = part(add(three(d, e, f), twice(j, k)), 3);
            let v = part(add(three(e, f, g), three(j, k, l)), 3);
            let w = part(add(three(f, g, h), twice(k, l)), 3);
            let x = part(add(three(g, h, h), three(k, l, l)), 3);
            let y = part(all([g, h, l, n]), 2);
            let z = part(three(l, n, o), 2);
            let (one, last) = (part(add(n, o), 1), part(three(n, o, p), 2));
            [[s, t, u, v], [u, v, w, x], [w, x, y, z], [y, z, one, last]]
        }
        Way::FlatDown => {
            let [s, t, u, v] = [add(m, i), add(i, j), add(j, k), add(k, l)].map(|own| part(own, 1));
            let own = [three(i, m, a), three(m, i, j), three(i, j, k), three(j, k, l)];
            let [w, x, y, z] = own.map(|own| part(own, 2));
            let (high, higher) = (part(three(m, a, b), 2), part(three(a, b, c), 2));
            [[s, w, high, higher], [t, x, s, w], [u, y, t, x], [v, z, u, y]]
        }
    }
}

/// Guesses a block of `N` by `N` samples, 8 or 16, as a whole. A `Slope` is one that both sides together make.
pub(crate) fn whole<const N: usize>(
    plane: &mut [u8],
    step: usize,
    (x, y): (usize, usize),
    way: Whole,
    has: Has,
) {
    let own = Beside::<N>::of(plane, step, (x, y));
    let at = y.saturating_mul(step).saturating_add(x);
    let rows = plane.get_mut(at..).unwrap_or_default().chunks_mut(step.max(1));
    let rows = rows.take(N).filter_map(|row| row.first_chunk_mut::<N>());
    let way = match (way, has.above, has.left) {
        (_, false, false) => Whole::Mean,
        (Whole::Down | Whole::Slope, false, true) => Whole::Across,
        (Whole::Across | Whole::Slope, true, false) => Whole::Down,
        _ => way,
    };
    match way {
        Whole::Mean => {
            let long = N.trailing_zeros();
            let one = match (has.above, has.left) {
                (true, true) => {
                    part(sum(own.above).wrapping_add(sum(own.left)), long.wrapping_add(1))
                }
                (true, false) => part(sum(own.above), long),
                (false, true) => part(sum(own.left), long),
                (false, false) => GREY,
            };
            for to in rows {
                *to = [one; N];
            }
        }
        Whole::Down => {
            let own = own.above.map(within);
            for to in rows {
                *to = own;
            }
        }
        Whole::Across => {
            for (to, own) in rows.zip(own.left) {
                *to = [within(own); N];
            }
        }
        Whole::Slope => {
            let rise = |side: &[i32; N]| {
                // The one so far after the middle, less the one so far before it.
                let half = N.wrapping_shr(1);
                let (before, after) = side.split_at_checked(half).unwrap_or_default();
                let before = before.iter().rev().skip(1).chain([&own.corner]);
                let own = after.iter().zip(before).zip(1i32..).fold(0i32, |sum, ((a, b), by)| {
                    sum.wrapping_add(a.wrapping_sub(*b).wrapping_mul(by))
                });
                own.wrapping_add(own.wrapping_shr(2)).wrapping_shr(4)
            };
            let (across, down) = (rise(&own.above), rise(&own.left));
            let ends = [own.above.last(), own.left.last(), Some(&1)].into_iter().flatten().copied();
            let mut line =
                sum(ends).wrapping_mul(16).wrapping_sub(across.wrapping_add(down).wrapping_mul(7));
            for to in rows {
                let mut own = line;
                for to in to {
                    *to = within(own.wrapping_shr(5));
                    own = own.wrapping_add(across);
                }
                line = line.wrapping_add(down);
            }
        }
    }
}

/// How a whole macroblock is guessed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Whole {
    Mean,
    Down,
    Across,
    Slope,
}
