//! What a macroblock is made of in other pictures (§7.6.4).

/// Samples of a picture, or of every other line of one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct View<'a> {
    pub(crate) data: &'a [u8],
    /// How far a line is from the next, of all lines there are.
    pub(crate) step: usize,
    pub(crate) width: usize,
    /// How many lines it has.
    pub(crate) height: usize,
}

/// The largest block, and one more on each side for samples between two.
const MOST: usize = 17;

/// Where a block is taken from: in halves of a sample, from the first of the picture on; and how many lines it has.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) lines: usize,
}

/// A block of `W` samples a line out of a picture, put where it is to go or, if `mix`, the mean of it and what is there. What is
/// outside of the picture is as the nearest sample in it: the format does not allow it, but films have it.
#[inline]
pub(crate) fn fetch<const W: usize>(
    from: View<'_>,
    place: Place,
    to: &mut [u8],
    step: usize,
    mix: bool,
) {
    let (half_x, half_y) = (place.x & 1, place.y & 1);
    let (x, y) = (place.x.wrapping_shr(1), place.y.wrapping_shr(1));
    let whole = |v: i32| usize::try_from(v).ok();
    let more = |v: usize, half: i32| v.saturating_add(usize::from(half == 1));
    let fits = |at: Option<usize>, long: usize, all: usize| {
        at.is_some_and(|at| at.checked_add(long).is_some_and(|end| end <= all))
    };
    let mut own = [0; MOST * MOST];
    let (data, by) = if fits(whole(x), more(W, half_x), from.width)
        && fits(whole(y), more(place.lines, half_y), from.height)
    {
        let line = whole(y).unwrap_or(0).saturating_mul(from.step);
        (from.data.get(line.saturating_add(whole(x).unwrap_or(0))..).unwrap_or_default(), from.step)
    } else {
        outside(from, (x, y), &mut own);
        (&own[..], MOST)
    };
    let lines = data.chunks(by.max(1));
    let to = to.chunks_mut(step.max(1)).take(place.lines);
    // (Each of these is a loop of its own for the compiler to put into vectors.)
    match (half_x == 1, half_y == 1, mix) {
        (false, false, false) => copy::<W>(lines, to, |own, _| own),
        (false, false, true) => copy::<W>(lines, to, mean),
        (true, false, false) => across::<W>(lines, to, |own, _| own),
        (true, false, true) => across::<W>(lines, to, mean),
        (false, true, false) => down::<W>(lines, to, |own, _| own),
        (false, true, true) => down::<W>(lines, to, mean),
        (true, true, false) => both::<W>(lines, to, |own, _| own),
        (true, true, true) => both::<W>(lines, to, mean),
    }
}

/// The samples of a block that is not all in the picture.
#[cold]
fn outside(from: View<'_>, (x, y): (i32, i32), to: &mut [u8; MOST * MOST]) {
    let within = |v: i32, all: usize| usize::try_from(v).unwrap_or(0).min(all.saturating_sub(1));
    for (line, i) in to.as_chunks_mut::<MOST>().0.iter_mut().zip(0..i32::MAX) {
        let at = within(y.saturating_add(i), from.height).saturating_mul(from.step);
        let own = from.data.get(at..).unwrap_or_default();
        for (to, i) in line.iter_mut().zip(0..i32::MAX) {
            *to = own.get(within(x.saturating_add(i), from.width)).copied().unwrap_or(0);
        }
    }
}

/// The mean of two, and of two that differ by one the larger.
#[inline]
fn mean(a: u8, b: u8) -> u8 {
    low(u16::from(a).wrapping_add(b.into()).wrapping_add(1).wrapping_shr(1))
}

#[inline]
fn low(v: u16) -> u8 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a mean of samples"
    )]
    let v = v as u8;
    v
}

type From<'a> = std::slice::Chunks<'a, u8>;
type To<'a> = std::iter::Take<std::slice::ChunksMut<'a, u8>>;

#[inline]
fn copy<const W: usize>(from: From<'_>, to: To<'_>, put: impl Fn(u8, u8) -> u8) {
    for (from, to) in from.zip(to) {
        let (Some(from), Some(to)) = (from.first_chunk::<W>(), to.first_chunk_mut::<W>()) else {
            return;
        };
        for (to, from) in to.iter_mut().zip(from) {
            *to = put(*from, *to);
        }
    }
}

#[inline]
fn across<const W: usize>(from: From<'_>, to: To<'_>, put: impl Fn(u8, u8) -> u8) {
    for (from, to) in from.zip(to) {
        let next = from.get(1..).unwrap_or_default().first_chunk::<W>();
        let (Some(from), Some(next)) = (from.first_chunk::<W>(), next) else { return };
        let Some(to) = to.first_chunk_mut::<W>() else { return };
        for ((to, a), b) in to.iter_mut().zip(from).zip(next) {
            *to = put(mean(*a, *b), *to);
        }
    }
}

#[inline]
fn down<const W: usize>(from: From<'_>, to: To<'_>, put: impl Fn(u8, u8) -> u8) {
    for ((from, next), to) in from.clone().zip(from.skip(1)).zip(to) {
        let (Some(from), Some(next)) = (from.first_chunk::<W>(), next.first_chunk::<W>()) else {
            return;
        };
        let Some(to) = to.first_chunk_mut::<W>() else { return };
        for ((to, a), b) in to.iter_mut().zip(from).zip(next) {
            *to = put(mean(*a, *b), *to);
        }
    }
}

#[inline]
fn both<const W: usize>(from: From<'_>, to: To<'_>, put: impl Fn(u8, u8) -> u8) {
    /// The sums of each sample of a line and the one after it.
    fn sums<const W: usize>(line: &[u8]) -> Option<[u16; W]> {
        let (a, b) = (line.first_chunk::<W>()?, line.get(1..)?.first_chunk::<W>()?);
        let mut own = [0; W];
        for ((own, a), b) in own.iter_mut().zip(a).zip(b) {
            *own = u16::from(*a).wrapping_add((*b).into());
        }
        Some(own)
    }
    let mut from = from;
    let Some(mut last) = from.next().and_then(sums::<W>) else { return };
    for (from, to) in from.zip(to) {
        let (Some(own), Some(to)) = (sums::<W>(from), to.first_chunk_mut::<W>()) else { return };
        for ((to, a), b) in to.iter_mut().zip(&last).zip(&own) {
            *to = put(low(a.wrapping_add(*b).wrapping_add(2).wrapping_shr(2)), *to);
        }
        last = own;
    }
}
