//! Parts that are made of other pictures (§8.4.2).

use crate::frame::{Sample, each, short};
use crate::header::Lines;

/// A plane of another picture, or of one field of it.
#[derive(Clone, Copy)]
pub(crate) struct View<'a, T> {
    samples: &'a [T],
    /// From one line to the next.
    step: usize,
    wide: usize,
    high: usize,
}

/// The largest part there is.
pub(crate) const SIDE: usize = 16;
/// A part with what is needed around it: two samples before and three after.
const ROOM: usize = SIDE + 5;

/// What a part is made of, before it is weighed: a row being [`SIDE`].
pub(crate) type Part = [[u16; SIDE]; SIDE];

impl<'a, T: Sample> View<'a, T> {
    pub(crate) fn new(samples: &'a [T], (wide, high): (usize, usize), lines: Lines) -> Self {
        match lines {
            Lines::All => Self { samples, step: wide, wide, high },
            Lines::Upper | Lines::Lower => {
                let first = if lines == Lines::Lower { wide } else { 0 };
                let samples = samples.get(first..).unwrap_or_default();
                let step = wide.saturating_mul(2);
                Self { samples, step, wide, high: high.wrapping_div(2) }
            }
        }
    }

    /// So many samples across and down from a place on, as rows. What is past an edge is what is at it (8-239, 8-240).
    #[inline]
    fn window<'b>(
        &self,
        (x, y): (i32, i32),
        (across, down): (usize, usize),
        room: &'b mut [T; ROOM * ROOM],
    ) -> (&'b [T], usize)
    where
        'a: 'b,
    {
        let is_in = |from: i32, count: usize, all: usize| {
            let from = usize::try_from(from).ok()?;
            (from.checked_add(count)? <= all).then_some(from)
        };
        if let (Some(x), Some(y)) = (is_in(x, across, self.wide), is_in(y, down, self.high)) {
            let from = y.wrapping_mul(self.step).wrapping_add(x);
            return (self.samples.get(from..).unwrap_or_default(), self.step);
        }
        let near = |from: i32, by: usize, all: usize| {
            let own = i64::from(from).wrapping_add(i64::try_from(by).unwrap_or(0));
            usize::try_from(own).unwrap_or(0).min(all.saturating_sub(1))
        };
        for (to, by) in room.as_chunks_mut::<ROOM>().0.iter_mut().take(down).zip(0..) {
            let from = near(y, by, self.high).wrapping_mul(self.step);
            let row = self.samples.get(from..).and_then(|own| own.get(..self.wide));
            let row = row.unwrap_or_default();
            for (to, by) in to.iter_mut().take(across).zip(0..) {
                *to = row.get(near(x, by, self.wide)).copied().unwrap_or_default();
            }
        }
        (&room[..], ROOM)
    }
}

/// Samples that parts can be made of.
pub(crate) trait Blend: Sample {
    /// Brightness, `x` and `y` being in quarters of a sample (§8.4.2.2.1).
    fn light(
        view: &View<'_, Self>,
        place: (i32, i32),
        size: (usize, usize),
        most: i32,
        to: &mut Part,
    );
    /// Colour, `x` and `y` being in eighths of a sample (§8.4.2.2.2).
    fn colour(view: &View<'_, Self>, place: (i32, i32), size: (usize, usize), to: &mut Part);
}

/// For samples of a type: `$small` holds the sum of six of them, weighed, and `$sum` 64 times one.
macro_rules! blend {
    ($sample:ty, $small:ty, $sum:ty, $short:expr) => {
        impl Blend for $sample {
            fn light(
                view: &View<'_, Self>,
                place: (i32, i32),
                (wide, high): (usize, usize),
                most: i32,
                to: &mut Part,
            ) {
                match wide {
                    16 => Self::part::<16>(view, place, high, most, to),
                    8 => Self::part::<8>(view, place, high, most, to),
                    _ => Self::part::<4>(view, place, high, most, to),
                }
            }

            fn colour(
                view: &View<'_, Self>,
                place: (i32, i32),
                (wide, high): (usize, usize),
                to: &mut Part,
            ) {
                match wide {
                    8 => Self::tint::<8>(view, place, high, to),
                    4 => Self::tint::<4>(view, place, high, to),
                    _ => Self::tint::<2>(view, place, high, to),
                }
            }
        }

        impl Steps for $sample {
            #[inline]
            fn part<const W: usize>(
                view: &View<'_, Self>,
                (x, y): (i32, i32),
                high: usize,
                most: i32,
                to: &mut Part,
            ) {
                let (part_x, part_y) = (x & 3, y & 3);
                let (x, y) = (x.wrapping_shr(2), y.wrapping_shr(2));
                let mut room = [0; ROOM * ROOM];
                if part_x == 0 && part_y == 0 {
                    let (own, step) = view.window((x, y), (W, high), &mut room);
                    return plain::<Self, W>(own, step, high, to);
                }
                let from = (x.wrapping_sub(2), y.wrapping_sub(2));
                let size = (W.wrapping_add(5), high.wrapping_add(5));
                let (own, step) = view.window(from, size, &mut room);
                let at = |over: usize, down: usize| {
                    let from = down.wrapping_mul(step).wrapping_add(over);
                    own.get(from..).unwrap_or_default()
                };
                // The samples themselves, those halfway to the next one across or down, and those halfway between four.
                let whole = |over: usize, down: usize, to: &mut Part| {
                    plain::<Self, W>(
                        at(over.wrapping_add(2), down.wrapping_add(2)),
                        step,
                        high,
                        to,
                    );
                };
                let across = |down: usize, to: &mut Part| {
                    Self::across::<W>(at(0, down.wrapping_add(2)), step, high, most, to);
                };
                let down = |over: usize, to: &mut Part| {
                    Self::down::<W>(at(over.wrapping_add(2), 0), step, high, most, to);
                };
                let mut other = [[0; SIDE]; SIDE];
                match (part_x, part_y) {
                    (2, 0) => return across(0, to),
                    (0, 2) => return down(0, to),
                    (2, 2) => return Self::middle::<W>(own, step, high, most, to),
                    (_, 0) => {
                        across(0, to);
                        whole(usize::from(part_x == 3), 0, &mut other);
                    }
                    (0, _) => {
                        down(0, to);
                        whole(0, usize::from(part_y == 3), &mut other);
                    }
                    (2, _) => {
                        Self::middle::<W>(own, step, high, most, to);
                        across(usize::from(part_y == 3), &mut other);
                    }
                    (_, 2) => {
                        Self::middle::<W>(own, step, high, most, to);
                        down(usize::from(part_x == 3), &mut other);
                    }
                    _ => {
                        across(usize::from(part_y == 3), to);
                        down(usize::from(part_x == 3), &mut other);
                    }
                }
                mean(to, &other, high);
            }

            #[inline]
            fn across<const W: usize>(
                own: &[Self],
                step: usize,
                high: usize,
                most: i32,
                to: &mut Part,
            ) {
                let most = <$small>::try_from(most).unwrap_or(<$small>::MAX);
                for (to, row) in to.iter_mut().take(high).zip(own.chunks(step.max(1))) {
                    let Some(to) = to.first_chunk_mut::<W>() else { return };
                    let own = [0usize, 1, 2, 3, 4, 5].map(|by| Self::some::<W>(row, by));
                    *to = each(&Self::six(own), |own| Self::round(own, most));
                }
            }

            #[inline]
            fn down<const W: usize>(
                own: &[Self],
                step: usize,
                high: usize,
                most: i32,
                to: &mut Part,
            ) {
                let most = <$small>::try_from(most).unwrap_or(<$small>::MAX);
                let mut rows = own.chunks(step.max(1)).map(|own| Self::some::<W>(own, 0));
                let mut next = || rows.next().unwrap_or([0; W]);
                let mut last = [next(), next(), next(), next(), next(), [0; W]];
                for to in to.iter_mut().take(high) {
                    let Some(to) = to.first_chunk_mut::<W>() else { return };
                    last[5] = next();
                    *to = each(&Self::six(last), |own| Self::round(own, most));
                    last.rotate_left(1);
                }
            }

            /// First across and then down.
            #[inline]
            fn middle<const W: usize>(
                own: &[Self],
                step: usize,
                high: usize,
                most: i32,
                to: &mut Part,
            ) {
                let mut rows = own.chunks(step.max(1)).map(|row| {
                    Self::six([0usize, 1, 2, 3, 4, 5].map(|by| Self::some::<W>(row, by)))
                });
                let mut next = || rows.next().unwrap_or([0; W]);
                let mut last = [next(), next(), next(), next(), next(), [0; W]];
                for to in to.iter_mut().take(high) {
                    last[5] = next();
                    let [a, b, c, d, e, f] = &last;
                    let rows = a.iter().zip(b).zip(c).zip(d).zip(e).zip(f);
                    for (to, (((((a, b), c), d), e), f)) in to.iter_mut().zip(rows) {
                        let [a, b, c, d, e, f] = [a, b, c, d, e, f].map(|own| i32::from(*own));
                        let near = c.wrapping_add(d).wrapping_mul(20);
                        let far = b.wrapping_add(e).wrapping_mul(5);
                        let own = a.wrapping_add(f).wrapping_add(near).wrapping_sub(far);
                        *to = short(own.wrapping_add(512).wrapping_shr(10).max(0).min(most));
                    }
                    last.rotate_left(1);
                }
            }

            #[inline]
            fn tint<const W: usize>(
                view: &View<'_, Self>,
                (x, y): (i32, i32),
                high: usize,
                to: &mut Part,
            ) {
                let eighth = |own: i32| <$sum>::try_from(own & 7).unwrap_or(0);
                let (right, below) = (eighth(x), eighth(y));
                let (left, above) = (right.abs_diff(8), below.abs_diff(8));
                let mut room = [0; ROOM * ROOM];
                let size = (W.wrapping_add(1), high.wrapping_add(1));
                let from = (x.wrapping_shr(3), y.wrapping_shr(3));
                let (own, step) = view.window(from, size, &mut room);
                let by = [
                    left.wrapping_mul(above),
                    right.wrapping_mul(above),
                    left.wrapping_mul(below),
                    right.wrapping_mul(below),
                ];
                // (Of each line the samples, and those one further on.)
                let mut rows = own.chunks(step.max(1)).map_while(|own| {
                    Some((own.first_chunk::<W>()?, own.get(1..)?.first_chunk::<W>()?))
                });
                let Some(mut last) = rows.next() else { return };
                for (to, next) in to.iter_mut().take(high).zip(rows) {
                    let Some(to) = to.first_chunk_mut::<W>() else { return };
                    let ((a, b), (c, d)) = (last, next);
                    for ((((to, a), b), c), d) in to.iter_mut().zip(a).zip(b).zip(c).zip(d) {
                        let [a, b, c, d] = [*a, *b, *c, *d].map(<$sum>::from);
                        let sum = a
                            .wrapping_mul(by[0])
                            .wrapping_add(b.wrapping_mul(by[1]))
                            .wrapping_add(c.wrapping_mul(by[2]))
                            .wrapping_add(d.wrapping_mul(by[3]));
                        let sum = sum.wrapping_add(32).wrapping_shr(6);
                        *to = $short(sum);
                    }
                    last = next;
                }
            }
        }

        impl Six<$small> for $sample {
            /// `W` samples, from so many on.
            #[inline(always)]
            fn some<const W: usize>(own: &[Self], from: usize) -> [$small; W] {
                let own = own.get(from..).and_then(|own| own.first_chunk::<W>());
                own.map_or([0; W], |own| each(own, <$small>::from))
            }

            #[inline(always)]
            fn six<const W: usize>(own: [[$small; W]; 6]) -> [$small; W] {
                let [mut a, b, c, d, e, f] = own;
                for (((((a, b), c), d), e), f) in a.iter_mut().zip(b).zip(c).zip(d).zip(e).zip(f) {
                    let near = c.wrapping_add(d).wrapping_mul(20);
                    let far = b.wrapping_add(e).wrapping_mul(5);
                    *a = a.wrapping_add(f).wrapping_add(near).wrapping_sub(far);
                }
                a
            }

            #[inline(always)]
            fn round(own: $small, most: $small) -> u16 {
                let own = own.wrapping_add(16).wrapping_shr(5).max(0).min(most);
                let [low, high, ..] = own.to_le_bytes();
                u16::from_le_bytes([low, high])
            }
        }
    };
}

/// The steps of [`Blend`], for parts `W` wide.
trait Steps: Sample {
    fn part<const W: usize>(
        view: &View<'_, Self>,
        place: (i32, i32),
        high: usize,
        most: i32,
        to: &mut Part,
    );
    fn across<const W: usize>(own: &[Self], step: usize, high: usize, most: i32, to: &mut Part);
    fn down<const W: usize>(own: &[Self], step: usize, high: usize, most: i32, to: &mut Part);
    fn middle<const W: usize>(own: &[Self], step: usize, high: usize, most: i32, to: &mut Part);
    fn tint<const W: usize>(view: &View<'_, Self>, place: (i32, i32), high: usize, to: &mut Part);
}

/// Six samples in a line, weighed 1, -5, 20, 20, -5, 1: what is in the middle of them, 32 times (8-241, 8-242).
trait Six<L>: Sample {
    fn some<const W: usize>(own: &[Self], from: usize) -> [L; W];
    fn six<const W: usize>(own: [[L; W]; 6]) -> [L; W];
    fn round(own: L, most: L) -> u16;
}

blend!(u8, i16, u16, |own: u16| own);
blend!(u16, i32, u32, |own: u32| short(own.cast_signed()));

fn plain<T: Sample, const W: usize>(own: &[T], step: usize, high: usize, to: &mut Part) {
    for (to, row) in to.iter_mut().take(high).zip(own.chunks(step.max(1))) {
        if let (Some(to), Some(row)) = (to.first_chunk_mut::<W>(), row.first_chunk::<W>()) {
            *to = each(row, T::wide);
        }
    }
}

/// The mean of two (8-261 and those after it, 8-273).
pub(crate) fn mean(to: &mut Part, other: &Part, high: usize) {
    for (to, from) in to.iter_mut().zip(other).take(high) {
        for (to, from) in to.iter_mut().zip(from) {
            *to = to.wrapping_add(*from).wrapping_add(1).wrapping_shr(1);
        }
    }
}

/// One, multiplied, and with something added (8-274, 8-275).
pub(crate) fn weighed(part: &mut Part, high: usize, bits: u32, (by, add): (i32, i32), most: i32) {
    let half = if bits > 0 { 1i32.wrapping_shl(bits.wrapping_sub(1)) } else { 0 };
    let by = i16::try_from(by).unwrap_or(0);
    for own in part.iter_mut().take(high) {
        *own = each(own, |own| {
            let sum = times(own, by).wrapping_add(half).wrapping_shr(bits);
            short(sum.wrapping_add(add).max(0).min(most))
        });
    }
}

/// Two, each multiplied by its own (8-276).
pub(crate) fn both(
    (to, other): (&mut Part, &Part),
    high: usize,
    bits: u32,
    (by, add): ([i32; 2], i32),
    most: i32,
) {
    let half = 1i32.wrapping_shl(bits);
    let bits = bits.wrapping_add(1);
    let [first, second] = by.map(|own| i16::try_from(own).unwrap_or(0));
    for (to, from) in to.iter_mut().zip(other).take(high) {
        let mut sums = [0i32; SIDE];
        for ((sum, a), b) in sums.iter_mut().zip(&*to).zip(from) {
            *sum = times(*a, first).wrapping_add(times(*b, second));
        }
        *to = each(&sums, |sum| {
            let own = sum.wrapping_add(half).wrapping_shr(bits).wrapping_add(add);
            short(own.max(0).min(most))
        });
    }
}

/// A sample, of at most 14 bits, by a weight: of two numbers of 16 bits, as there is an instruction for those.
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
fn times(own: u16, by: i16) -> i32 {
    i32::from(own.cast_signed()).wrapping_mul(i32::from(by))
}
