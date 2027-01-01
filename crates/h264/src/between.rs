//! Parts that are made of other pictures (§8.4.2).

use crate::frame::{Sample, Shape, Sheets, each, short};
use crate::header::Lines;

/// A plane of another picture, or of one field of it.
#[derive(Clone, Copy)]
pub(crate) struct View<'a, T> {
    sheets: &'a Sheets<T>,
    plane: usize,
    lines: Lines,
    /// Of this frame only one field is there, which stands for both.
    only: Option<Lines>,
    wide: usize,
    high: usize,
}

/// The largest part there is.
pub(crate) const SIDE: usize = 16;
/// A part with what is needed around it: two samples before and three after.
const ROOM: usize = SIDE + 5;

/// A part, a row being [`SIDE`].
pub(crate) type Part<T> = [[T; SIDE]; SIDE];

/// Room for parts while they are made. (It is kept from one to the next: to clear it each time took a good part of the work.)
pub(crate) struct Room<T> {
    /// What is taken from the two pictures.
    pub(crate) parts: [Part<T>; 2],
    /// The other of two that one of these is the mean of.
    other: Part<T>,
    /// Samples around a part, where some are past an edge.
    beyond: [T; ROOM * ROOM],
}

impl<T: Sample> Default for Room<T> {
    fn default() -> Self {
        let part = [[T::default(); SIDE]; SIDE];
        Self { parts: [part; 2], other: part, beyond: [T::default(); ROOM * ROOM] }
    }
}

/// What a part is made of: a row after the other, from its first sample on.
type Rows<'a, T> = [&'a [T]; ROOM];

impl<'a, T: Sample> View<'a, T> {
    pub(crate) fn new(
        (sheets, only): (&'a Sheets<T>, Option<Lines>),
        (shape, plane): (&Shape, usize),
        lines: Lines,
    ) -> Self {
        let (wide, high) = shape.plane(plane);
        let high = if lines == Lines::All { high } else { high.wrapping_div(2) };
        Self { sheets, plane, lines, only, wide, high }
    }

    /// From a line on as many as are there one after the other, and how many there are from one of these to the next.
    #[inline]
    fn some(&self, y: usize) -> (&'a [T], usize) {
        let field = |lower: usize| if lower == 1 { Lines::Lower } else { Lines::Upper };
        match (self.sheets, self.lines) {
            (Sheets::Whole(own), Lines::All) => (own.lines(self.plane, y), 1),
            (Sheets::Whole(own), Lines::Upper) => (own.lines(self.plane, y.wrapping_mul(2)), 2),
            (Sheets::Whole(own), Lines::Lower) => {
                (own.lines(self.plane, y.wrapping_mul(2).wrapping_add(1)), 2)
            }
            (Sheets::Fields(_), Lines::All) => {
                let own = self.sheets.of(self.only.unwrap_or(field(y & 1)));
                // (The next line is one of the other field.)
                let own = own.lines(self.plane, y.wrapping_shr(1));
                (own.get(..self.wide).unwrap_or(own), 1)
            }
            (Sheets::Fields(_), lines) => {
                (self.sheets.of(self.only.unwrap_or(lines)).lines(self.plane, y), 1)
            }
        }
    }

    /// One line, or nothing if there is no such.
    pub(crate) fn line(&self, y: usize) -> &'a [T] {
        self.some(y).0.get(..self.wide).unwrap_or_default()
    }

    /// So many samples across and down from a place on. What is past an edge is what is at it (8-239, 8-240).
    #[inline]
    fn window<'b>(
        &self,
        (x, y): (i32, i32),
        (across, down): (usize, usize),
        room: &'b mut [T; ROOM * ROOM],
        rows: &mut Rows<'b, T>,
    ) where
        'a: 'b,
    {
        let last = self.high.saturating_sub(1);
        let from = usize::try_from(x).ok();
        let from = from.filter(|own| own.saturating_add(across) <= self.wide);
        let first = usize::try_from(y).ok();
        let first = first.filter(|own| own.saturating_add(down) <= self.high);
        if let (Some(from), Some(first)) = (from, first) {
            // Nearly always all of it is there, in one or two pieces.
            let (mut rest, mut step): (&'a [T], usize) = (&[], 0);
            let mut at = 0usize;
            for (to, y) in rows.iter_mut().zip(first..first.saturating_add(down)) {
                let mut own = rest.get(at..at.wrapping_add(across));
                if own.is_none() {
                    (rest, step) = self.some(y);
                    step = step.wrapping_mul(self.wide);
                    at = from;
                    own = rest.get(at..at.wrapping_add(across));
                }
                *to = own.unwrap_or_default();
                at = at.wrapping_add(step);
            }
            return;
        }
        let spare = room.as_chunks_mut::<ROOM>().0.iter_mut();
        for ((to, y), room) in rows.iter_mut().take(down).zip(i64::from(y)..).zip(spare) {
            // (Those before the first line are as that, and those after the last as that one.)
            let own = self.line(usize::try_from(y).unwrap_or(0).min(last));
            *to = match from {
                Some(from) => own.get(from..).unwrap_or_default(),
                None => beyond(own, x, room.get_mut(..across).unwrap_or_default()),
            };
        }
    }
}

/// Samples of a line from `x` on, where some are past its edges.
fn beyond<'a, T: Sample>(own: &[T], x: i32, to: &'a mut [T]) -> &'a [T] {
    let last = i64::try_from(own.len()).unwrap_or(0).wrapping_sub(1);
    for (to, x) in to.iter_mut().zip(i64::from(x)..) {
        let at = usize::try_from(x.max(0).min(last)).unwrap_or(0);
        *to = own.get(at).copied().unwrap_or_default();
    }
    to
}

/// Samples that parts can be made of.
pub(crate) trait Blend: Sample {
    /// Brightness, `x` and `y` being in quarters of a sample (§8.4.2.2.1): puts it into the one or the other of the parts there is room for.
    fn light(
        view: &View<'_, Self>,
        place: (i32, i32),
        size: (usize, usize),
        most: i32,
        to: (&mut Room<Self>, usize),
    );
    /// Colour, `x` and `y` being in eighths of a sample (§8.4.2.2.2).
    fn colour(
        view: &View<'_, Self>,
        place: (i32, i32),
        size: (usize, usize),
        to: (&mut Room<Self>, usize),
    );
    /// One, multiplied, and with something added (8-274, 8-275).
    fn weighed(part: &mut Part<Self>, high: usize, bits: u32, by: (i32, i32), most: i32);
    /// The mean of two (8-261 and those after it, 8-273).
    fn mean(to: &mut Part<Self>, other: &Part<Self>, high: usize);
}

/// For samples of a type: `$small` holds the sum of six of them, weighed, and one by a weight; `$sum` 64 times one; `$cut` is the lowest bits of a
/// `$small` that is a sample, and `$short` of a `$sum`.
macro_rules! blend {
    ($sample:ty, $small:ty, $sum:ty, $cut:expr, $short:expr) => {
        impl Blend for $sample {
            fn light(
                view: &View<'_, Self>,
                place: (i32, i32),
                (wide, high): (usize, usize),
                most: i32,
                (room, which): (&mut Room<Self>, usize),
            ) {
                let Room { parts, other, beyond } = room;
                let Some(to) = parts.get_mut(which) else { return };
                let to = (to, other, beyond);
                match wide {
                    16 => Self::part::<16>(view, place, (high, most), to),
                    8 => Self::part::<8>(view, place, (high, most), to),
                    _ => Self::part::<4>(view, place, (high, most), to),
                }
            }

            fn colour(
                view: &View<'_, Self>,
                place: (i32, i32),
                (wide, high): (usize, usize),
                (room, which): (&mut Room<Self>, usize),
            ) {
                let Room { parts, beyond, .. } = room;
                let Some(to) = parts.get_mut(which) else { return };
                match wide {
                    8 => Self::tint::<8>(view, place, high, (to, beyond)),
                    4 => Self::tint::<4>(view, place, high, (to, beyond)),
                    _ => Self::tint::<2>(view, place, high, (to, beyond)),
                }
            }

            fn weighed(
                part: &mut Part<Self>,
                high: usize,
                bits: u32,
                (by, add): (i32, i32),
                most: i32,
            ) {
                // (Of 8 bits all is of 16: 127 times 255 at the most, and 64.)
                let half = if bits > 0 { 1i32.wrapping_shl(bits.wrapping_sub(1)) } else { 0 };
                let [by, add, half, most] =
                    [by, add, half, most].map(|own| <$small>::try_from(own).unwrap_or(0));
                for own in part.iter_mut().take(high) {
                    for own in own {
                        let sum = <$small>::from(*own).wrapping_mul(by).wrapping_add(half);
                        *own = $cut(sum.wrapping_shr(bits).wrapping_add(add).max(0).min(most));
                    }
                }
            }

            fn mean(to: &mut Part<Self>, other: &Part<Self>, high: usize) {
                for (to, from) in to.iter_mut().zip(other).take(high) {
                    for (to, from) in to.iter_mut().zip(from) {
                        let sum = <$sum>::from(*to).wrapping_add(<$sum>::from(*from));
                        *to = $short(sum.wrapping_add(1).wrapping_shr(1));
                    }
                }
            }
        }

        impl Steps<$small> for $sample {
            #[inline]
            fn part<const W: usize>(
                view: &View<'_, Self>,
                (x, y): (i32, i32),
                (high, most): (usize, i32),
                (to, other, room): (&mut Part<Self>, &mut Part<Self>, &mut [Self; ROOM * ROOM]),
            ) {
                let mut own: Rows<'_, Self> = [&[]; ROOM];
                let (part_x, part_y) = (x & 3, y & 3);
                let (x, y) = (x.wrapping_shr(2), y.wrapping_shr(2));
                if part_x == 0 && part_y == 0 {
                    view.window((x, y), (W, high), room, &mut own);
                    return plain::<Self, W>(&own, 0, high, to);
                }
                let most = <$small>::try_from(most).unwrap_or(<$small>::MAX);
                // (Only what is needed: a part that is moved along a line needs none of the lines around it.)
                let (left, wide) = if part_x == 0 { (0, W) } else { (2, W.wrapping_add(5)) };
                let (above, down) = if part_y == 0 { (0, high) } else { (2, high.wrapping_add(5)) };
                let from = (x.wrapping_sub(left), y.wrapping_sub(above));
                view.window(from, (wide, down), room, &mut own);
                let [left, above] = [part_x, part_y].map(|own| if own == 0 { 0usize } else { 2 });
                let rows = |down: usize| own.get(down..).unwrap_or_default();
                // The samples themselves, those halfway to the next one across or down, and those halfway between four: of which there is one
                // or the mean of two.
                let next_x = usize::from(part_x == 3);
                let next_y = usize::from(part_y == 3);
                let size = (high, most);
                match (part_x, part_y) {
                    (_, 0) => Self::across::<W>(&own, size, to),
                    (0, _) => Self::down::<W>(&own, 0, size, to),
                    (2, _) | (_, 2) => Self::middle::<W>(&own, size, to),
                    _ => Self::across::<W>(rows(above.wrapping_add(next_y)), size, to),
                }
                match (part_x, part_y) {
                    (2, 0 | 2) | (0, 2) => return,
                    (_, 0) => plain::<Self, W>(&own, left.wrapping_add(next_x), high, other),
                    (0, _) => plain::<Self, W>(rows(above.wrapping_add(next_y)), 0, high, other),
                    (2, _) => Self::across::<W>(rows(above.wrapping_add(next_y)), size, other),
                    _ => Self::down::<W>(&own, left.wrapping_add(next_x), size, other),
                }
                Self::mean(to, other, high);
            }

            #[inline]
            fn across<const W: usize>(
                own: &[&[Self]],
                (high, most): (usize, $small),
                to: &mut Part<Self>,
            ) {
                for (to, row) in to.iter_mut().take(high).zip(own) {
                    let Some(to) = to.first_chunk_mut::<W>() else { return };
                    let Some(own) = beside::<Self, W>(row) else { return };
                    Self::halfway(own, most, to);
                }
            }

            #[inline]
            fn down<const W: usize>(
                own: &[&[Self]],
                from: usize,
                (high, most): (usize, $small),
                to: &mut Part<Self>,
            ) {
                let mut rows = own.iter().map_while(|own| some::<Self, W>(own, from));
                let mut next = || rows.next();
                let first = (next(), next(), next(), next(), next());
                let (Some(mut a), Some(mut b), Some(mut c), Some(mut d), Some(mut e)) = first
                else {
                    return;
                };
                for (to, f) in to.iter_mut().take(high).zip(rows) {
                    let Some(to) = to.first_chunk_mut::<W>() else { return };
                    Self::halfway([a, b, c, d, e, f], most, to);
                    (a, b, c, d, e) = (b, c, d, e, f);
                }
            }

            /// First across and then down.
            #[inline]
            fn middle<const W: usize>(
                own: &[&[Self]],
                (high, most): (usize, $small),
                to: &mut Part<Self>,
            ) {
                let mut sums: [[$small; W]; ROOM] = [[0; W]; ROOM];
                for (to, row) in sums.iter_mut().zip(own).take(high.wrapping_add(5)) {
                    let Some([a, b, c, d, e, f]) = beside::<Self, W>(row) else { return };
                    let rows = a.iter().zip(b).zip(c).zip(d).zip(e).zip(f);
                    for (to, (((((a, b), c), d), e), f)) in to.iter_mut().zip(rows) {
                        *to = Self::six([*a, *b, *c, *d, *e, *f]);
                    }
                }
                for (to, rows) in to.iter_mut().take(high).zip(sums.windows(6)) {
                    let [a, b, c, d, e, f] = rows else { return };
                    let rows = a.iter().zip(b).zip(c).zip(d).zip(e).zip(f);
                    for (to, (((((a, b), c), d), e), f)) in to.iter_mut().zip(rows) {
                        // The outer ones, less 5 of the next ones, and 20 of the inner ones: 1024 times a sample, of which each step here takes
                        // some of what is cut off in the end. (What is cut off of a sum is the same if it is so in steps; and so 16 bits
                        // are enough for samples of 8.)
                        let [a, b, c] =
                            [a.wrapping_add(*f), b.wrapping_add(*e), c.wrapping_add(*d)];
                        let own = a.wrapping_sub(b).wrapping_shr(2);
                        let own = own.wrapping_sub(b).wrapping_add(c).wrapping_shr(2);
                        let own = own.wrapping_add(c).wrapping_add(32).wrapping_shr(6);
                        *to = $cut(own.max(0).min(most));
                    }
                }
            }

            #[inline(always)]
            fn halfway<const W: usize>(own: [&[Self; W]; 6], most: $small, to: &mut [Self; W]) {
                let [a, b, c, d, e, f] = own;
                let rows = a.iter().zip(b).zip(c).zip(d).zip(e).zip(f);
                for (to, (((((a, b), c), d), e), f)) in to.iter_mut().zip(rows) {
                    let own = Self::six([*a, *b, *c, *d, *e, *f]);
                    *to = $cut(own.wrapping_add(16).wrapping_shr(5).max(0).min(most));
                }
            }

            #[inline(always)]
            fn six(own: [Self; 6]) -> $small {
                let [a, b, c, d, e, f] = own;
                let near = <$small>::from(c).wrapping_add(d.into()).wrapping_mul(20);
                let far = <$small>::from(b).wrapping_add(e.into()).wrapping_mul(5);
                <$small>::from(a).wrapping_add(f.into()).wrapping_add(near).wrapping_sub(far)
            }

            #[inline]
            fn tint<const W: usize>(
                view: &View<'_, Self>,
                (x, y): (i32, i32),
                high: usize,
                (to, room): (&mut Part<Self>, &mut [Self; ROOM * ROOM]),
            ) {
                let mut own: Rows<'_, Self> = [&[]; ROOM];
                let from = (x.wrapping_shr(3), y.wrapping_shr(3));
                if (x | y).trailing_zeros() >= 3 {
                    view.window(from, (W, high), room, &mut own);
                    return plain::<Self, W>(&own, 0, high, to);
                }
                let eighth = |own: i32| <$sum>::try_from(own & 7).unwrap_or(0);
                let (right, below) = (eighth(x), eighth(y));
                let size = (W.wrapping_add(1), high.wrapping_add(1));
                view.window(from, size, room, &mut own);
                // First across, 8 times a sample, and then down, 64 times: of each two the one, and so many eighths of how far it is to the other.
                // (That can be less than 0; but not the sum, and so it is the same in numbers that have no sign.)
                let mut rows = own.iter().map_while(|own| {
                    let one = own.first_chunk::<W>()?;
                    let other = own.get(1..)?.first_chunk::<W>()?;
                    let mut sums: [$sum; W] = [0; W];
                    for ((to, a), b) in sums.iter_mut().zip(one).zip(other) {
                        let (a, b) = (<$sum>::from(*a), <$sum>::from(*b));
                        *to = a.wrapping_mul(8).wrapping_add(b.wrapping_sub(a).wrapping_mul(right));
                    }
                    Some(sums)
                });
                let Some(mut last) = rows.next() else { return };
                for (to, next) in to.iter_mut().take(high).zip(rows) {
                    let Some(to) = to.first_chunk_mut::<W>() else { return };
                    for ((to, a), b) in to.iter_mut().zip(&last).zip(&next) {
                        let own =
                            a.wrapping_mul(8).wrapping_add(b.wrapping_sub(*a).wrapping_mul(below));
                        *to = $short(own.wrapping_add(32).wrapping_shr(6));
                    }
                    last = next;
                }
            }
        }
    };
}

/// The steps of [`Blend`], for parts `W` wide; `L` is a number that holds sums.
trait Steps<L>: Sample {
    fn part<const W: usize>(
        view: &View<'_, Self>,
        place: (i32, i32),
        size: (usize, i32),
        to: (&mut Part<Self>, &mut Part<Self>, &mut [Self; ROOM * ROOM]),
    );
    fn across<const W: usize>(own: &[&[Self]], size: (usize, L), to: &mut Part<Self>);
    fn down<const W: usize>(own: &[&[Self]], from: usize, size: (usize, L), to: &mut Part<Self>);
    fn middle<const W: usize>(own: &[&[Self]], size: (usize, L), to: &mut Part<Self>);
    /// Samples halfway between the two in the middle of six (8-243, 8-244).
    fn halfway<const W: usize>(own: [&[Self; W]; 6], most: L, to: &mut [Self; W]);
    /// Six samples in a line, weighed 1, -5, 20, 20, -5, 1: what is in the middle of them, 32 times (8-241, 8-242).
    fn six(own: [Self; 6]) -> L;
    fn tint<const W: usize>(
        view: &View<'_, Self>,
        place: (i32, i32),
        high: usize,
        to: (&mut Part<Self>, &mut [Self; ROOM * ROOM]),
    );
}

blend!(u8, i16, u16, |own: i16| own.to_le_bytes()[0], |own: u16| own.to_le_bytes()[0]);
blend!(u16, i32, u32, short, |own: u32| short(own.cast_signed()));

/// `W` samples of a line, from its first on, from its second, and so on.
#[inline]
fn beside<T, const W: usize>(own: &[T]) -> Option<[&[T; W]; 6]> {
    let some = |from: usize| some(own, from);
    Some([some(0)?, some(1)?, some(2)?, some(3)?, some(4)?, some(5)?])
}

/// `W` samples of a line, from so many on.
#[inline]
fn some<T, const W: usize>(own: &[T], from: usize) -> Option<&[T; W]> {
    own.get(from..).and_then(|own| own.first_chunk())
}

fn plain<T: Sample, const W: usize>(own: &[&[T]], from: usize, high: usize, to: &mut Part<T>) {
    for (to, row) in to.iter_mut().take(high).zip(own) {
        let row = row.get(from..).and_then(|own| own.first_chunk::<W>());
        if let (Some(to), Some(row)) = (to.first_chunk_mut::<W>(), row) {
            *to = *row;
        }
    }
}

/// Two, each multiplied by its own (8-276).
pub(crate) fn both<T: Sample>(
    (to, other): (&mut Part<T>, &Part<T>),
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
            *sum = times(a.wide(), first).wrapping_add(times(b.wide(), second));
        }
        let own: [u16; SIDE] = each(&sums, |sum| {
            let own = sum.wrapping_add(half).wrapping_shr(bits).wrapping_add(add);
            short(own.max(0).min(most))
        });
        *to = each(&own, T::narrow);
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
