//! What a block is made of in other pictures.
#![expect(clippy::many_single_char_names, reason = "places, and samples side by side")]

use crate::head::Version;
use crate::tables::bias;

/// One plane of a picture, a row after the other.
#[derive(Clone, Copy, Debug)]
pub(crate) struct View<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) width: usize,
    pub(crate) height: usize,
}

/// The largest block, and what filters need around it: two before and three after.
const MOST: usize = 21;
type Square = [u8; MOST * MOST];
/// How many samples filters need before a block.
const BEFORE: usize = 2;

/// Rows of samples from two before a block on: of each `N` and five more, so that all filters have what they need. What is outside of the picture is as
/// the nearest sample in it.
#[inline]
fn samples<'a>(
    from: View<'a>,
    (x, y): (i32, i32),
    long: usize,
    own: &'a mut Square,
) -> (&'a [u8], usize) {
    let two = i32::try_from(BEFORE).unwrap_or(0);
    let (x, y) = (x.saturating_sub(two), y.saturating_sub(two));
    let within = |at: i32, all: usize| {
        usize::try_from(at).ok().filter(|at| at.checked_add(long).is_some_and(|end| end <= all))
    };
    if let (Some(x), Some(y)) = (within(x, from.width), within(y, from.height)) {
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

/// A block of samples as it was found.
pub(crate) type Block<const N: usize> = [[u8; N]; N];

/// The nearest value a sample can have.
#[inline]
fn within(v: i16) -> u8 {
    #[expect(clippy::as_conversions, clippy::cast_sign_loss, reason = "0 to 255")]
    let v = v.clamp(0, 255) as u8;
    v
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

/// The rows of `N` samples that begin at some place of each, `None` past the end.
#[inline]
fn row<const N: usize>(line: Option<&[u8]>, at: usize) -> Option<&[u8; N]> {
    line?.get(at..)?.first_chunk::<N>()
}

/// Six samples in a row weighed, with one more between the middle two for each quarter: what the outer four count is the same for all.
#[inline]
fn six<const N: usize>(rows: [&[u8; N]; 6], part: usize) -> [u8; N] {
    let [a, b, c, d, e, f] = rows;
    let (near, far, down) = match part {
        1 => (52i16, 20i16, 6),
        2 => (20, 20, 5),
        _ => (20, 52, 6),
    };
    let half = 1i16.wrapping_shl(down).wrapping_shr(1);
    let mut to = [0; N];
    for (((((to, a), b), c), d), (e, f)) in
        to.iter_mut().zip(a).zip(b).zip(c).zip(d).zip(e.iter().zip(f))
    {
        let outer = i16::from(*a).wrapping_add((*f).into());
        let inner = i16::from(*b).wrapping_add((*e).into()).wrapping_mul(5);
        let own = i16::from(*c)
            .wrapping_mul(near)
            .wrapping_add(i16::from(*d).wrapping_mul(far))
            .wrapping_add(outer)
            .wrapping_sub(inner)
            .wrapping_add(half);
        *to = within(own.wrapping_shr(down));
    }
    to
}

/// A block of brightness `N` by `N` in quarters of samples, as `RealVideo` 4 has them: across first, and of that down.
fn quarters<const N: usize>(from: View<'_>, (x, y): (i32, i32)) -> Option<Block<N>> {
    let part = |v: i32| usize::try_from(v & 3).unwrap_or(0);
    let (part_x, part_y) = (part(x), part(y));
    let mut own = [0; MOST * MOST];
    let whole = (x.wrapping_shr(2), y.wrapping_shr(2));
    let (data, step) = samples(from, whole, N.saturating_add(BEFORE + 3), &mut own);
    let mut lines = data.chunks(step.max(1));
    let mut to = [[0; N]; N];
    if part_x == 3 && part_y == 3 {
        // (A mean of four, and not what it should be: so the format is.)
        let mut lines = lines.skip(BEFORE);
        let pairs = |line: Option<&[u8]>| -> Option<[u16; N]> {
            let (a, b) = (row::<N>(line, BEFORE)?, row::<N>(line, BEFORE + 1)?);
            let mut to = [0; N];
            for ((to, a), b) in to.iter_mut().zip(a).zip(b) {
                *to = u16::from(*a).wrapping_add((*b).into());
            }
            Some(to)
        };
        let mut last = pairs(lines.next())?;
        for to in &mut to {
            let next = pairs(lines.next())?;
            for ((to, a), b) in to.iter_mut().zip(last).zip(next) {
                *to = low(a.wrapping_add(b).wrapping_add(2).wrapping_shr(2));
            }
            last = next;
        }
        return Some(to);
    }
    let across = |line: Option<&[u8]>| -> Option<[u8; N]> {
        if part_x == 0 {
            return row::<N>(line, BEFORE).copied();
        }
        let at = |more: usize| row::<N>(line, more);
        Some(six([at(0)?, at(1)?, at(2)?, at(3)?, at(4)?, at(5)?], part_x))
    };
    if part_y == 0 {
        for (to, line) in to.iter_mut().zip(lines.skip(BEFORE)) {
            *to = across(Some(line))?;
        }
        return Some(to);
    }
    let mut six_of = [[0; N]; 6];
    for to in six_of.iter_mut().skip(1) {
        *to = across(lines.next())?;
    }
    for to in &mut to {
        let [_, b, c, d, e, f] = six_of;
        six_of = [b, c, d, e, f, across(lines.next())?];
        let [a, b, c, d, e, f] = &six_of;
        *to = six([a, b, c, d, e, f], part_y);
    }
    Some(to)
}

/// Four samples in a row weighed, for the first or the second third between the middle two, in 16ths.
#[inline]
fn thirds_of<const N: usize>(rows: [&[i16; N]; 4], part: i32) -> [i32; N] {
    let [a, b, c, d] = rows;
    let (near, far) = if part == 1 { (12, 6) } else { (6, 12) };
    let mut to = [0i32; N];
    for ((((to, a), b), c), d) in to.iter_mut().zip(a).zip(b).zip(c).zip(d) {
        let inner = i32::from(*b).wrapping_mul(near).wrapping_add(i32::from(*c).wrapping_mul(far));
        *to = inner.wrapping_sub(i32::from(*a)).wrapping_sub(i32::from(*d));
    }
    to
}

/// The same in thirds, as `RealVideo` 3 has them: of both ways at once, and only then cut off.
fn thirds<const N: usize>(from: View<'_>, (x, y): (i32, i32)) -> Option<Block<N>> {
    let whole = (x.div_euclid(3), y.div_euclid(3));
    let (part_x, part_y) = (x.rem_euclid(3), y.rem_euclid(3));
    let mut own = [0; MOST * MOST];
    let (data, step) = samples(from, whole, N.saturating_add(BEFORE + 3), &mut own);
    let lines = data.chunks(step.max(1));
    let mut to = [[0; N]; N];
    if part_x == 0 && part_y == 0 {
        for (to, line) in to.iter_mut().zip(lines.skip(BEFORE)) {
            *to = *row::<N>(Some(line), BEFORE)?;
        }
        return Some(to);
    }
    let is_mean = part_x == 2 && part_y == 2;
    let wide = |own: &[u8; N]| own.map(i16::from);
    // (Each line in 16ths.)
    let across = |line: Option<&[u8]>| -> Option<[i16; N]> {
        let at = |more: usize| row::<N>(line, more).map(wide);
        let mut to = [0i16; N];
        if part_x == 0 {
            return Some(at(BEFORE)?.map(|own| own.wrapping_mul(16)));
        }
        if is_mean {
            // (Three samples, and all of them more than nothing.)
            let (a, b, c) = (at(2)?, at(3)?, at(4)?);
            for (((to, a), b), c) in to.iter_mut().zip(a).zip(b).zip(c) {
                *to = a.wrapping_mul(6).wrapping_add(b.wrapping_mul(9)).wrapping_add(c);
            }
            return Some(to);
        }
        let own = thirds_of([&at(1)?, &at(2)?, &at(3)?, &at(4)?], part_x);
        for (to, own) in to.iter_mut().zip(own) {
            *to = narrow(own);
        }
        Some(to)
    };
    let mut lines = lines.skip(1);
    let mut four = [[0i16; N]; 4];
    for to in four.iter_mut().skip(1) {
        *to = across(lines.next())?;
    }
    for to in &mut to {
        let [_, b, c, d] = four;
        four = [b, c, d, across(lines.next())?];
        let [a, b, c, d] = &four;
        let own = if part_y == 0 {
            b.map(|own| i32::from(own).wrapping_mul(16))
        } else if is_mean {
            let mut to = [0i32; N];
            for (((to, a), b), c) in to.iter_mut().zip(b).zip(c).zip(d) {
                let two = i32::from(*a).wrapping_mul(6).wrapping_add(i32::from(*b).wrapping_mul(9));
                *to = two.wrapping_add((*c).into());
            }
            to
        } else {
            thirds_of([a, b, c, d], part_y)
        };
        for (to, own) in to.iter_mut().zip(own) {
            *to = within(narrow(own.wrapping_add(128).wrapping_shr(8)));
        }
    }
    Some(to)
}

/// The lowest 16 bits, of numbers that have no more.
#[inline]
fn narrow(v: i32) -> i16 {
    #[expect(clippy::as_conversions, clippy::cast_possible_truncation, reason = "18 samples")]
    let v = v as i16;
    v
}

/// A block of brightness, by a motion in thirds or quarters.
pub(crate) fn light<const N: usize>(
    from: View<'_>,
    version: Version,
    (x, y): (i32, i32),
    [right, down]: [i16; 2],
) -> Block<N> {
    let own = match version {
        Version::Third => {
            let at = |v: i32, by: i16| v.saturating_mul(3).saturating_add(by.into());
            thirds(from, (at(x, right), at(y, down)))
        }
        Version::Fourth => {
            let at = |v: i32, by: i16| v.saturating_mul(4).saturating_add(by.into());
            quarters(from, (at(x, right), at(y, down)))
        }
    };
    own.unwrap_or([[0; N]; N])
}

/// A block of colour, by the motion of the brightness there: each sample weighed out of four, in eighths.
pub(crate) fn colour<const N: usize>(
    from: View<'_>,
    version: Version,
    (x, y): (i32, i32),
    motion: [i16; 2],
) -> Block<N> {
    // (Half of it, and cut off towards none.)
    let [right, down] =
        motion.map(|own| i32::from(own).wrapping_add(i32::from(own < 0)).wrapping_shr(1));
    let part = |v: i32| match version {
        Version::Third => {
            let eighths = [0, 3, 5];
            let own = usize::try_from(v.rem_euclid(3)).unwrap_or(0);
            (v.div_euclid(3), eighths.get(own).copied().unwrap_or(0))
        }
        Version::Fourth => (v.wrapping_shr(2), u16::try_from(v & 3).unwrap_or(0).wrapping_mul(2)),
    };
    let ((right, mut i), (down, mut j)) = (part(right), part(down));
    if version == Version::Fourth && (i, j) == (6, 6) {
        // (So the format is: of three quarters both ways it takes the half.)
        (i, j) = (4, 4);
    }
    let half = match version {
        Version::Third => 32,
        Version::Fourth => bias(i.wrapping_shr(1).into(), j.wrapping_shr(1).into()),
    };
    let mut own = [0; MOST * MOST];
    let place = (x.saturating_add(right), y.saturating_add(down));
    let (data, step) = samples(from, place, N.saturating_add(BEFORE + 3), &mut own);
    let mut lines = data.chunks(step.max(1)).skip(BEFORE);
    let across = |line: Option<&[u8]>| -> [u16; N] {
        let mut to = [0; N];
        let (a, b) = (row::<N>(line, BEFORE), row::<N>(line, BEFORE + 1));
        for ((to, a), b) in to.iter_mut().zip(a.into_iter().flatten()).zip(b.into_iter().flatten())
        {
            let near = u16::from(*a).wrapping_mul(8u16.wrapping_sub(i));
            *to = near.wrapping_add(u16::from(*b).wrapping_mul(i));
        }
        to
    };
    let mut to = [[0; N]; N];
    let mut last = across(lines.next());
    for to in &mut to {
        let next = across(lines.next());
        for ((to, a), b) in to.iter_mut().zip(last).zip(next) {
            let own = a.wrapping_mul(8u16.wrapping_sub(j)).wrapping_add(b.wrapping_mul(j));
            *to = low(own.wrapping_add(half).wrapping_shr(6));
        }
        last = next;
    }
    to
}

/// How much each of two pictures counts in what lies between them, of 16384; `None` for a mean.
pub(crate) type Weights = Option<[u32; 2]>;

/// Mixes the second of two blocks into the first.
#[inline]
pub(crate) fn mix<const N: usize>(to: &mut Block<N>, other: &Block<N>, weights: Weights) {
    for (to, other) in to.iter_mut().zip(other) {
        match weights {
            None => {
                for (to, own) in to.iter_mut().zip(other) {
                    let own = u16::from(*to).wrapping_add((*own).into()).wrapping_add(1);
                    *to = low(own.wrapping_shr(1));
                }
            }
            Some([one, two]) => {
                for (to, own) in to.iter_mut().zip(other) {
                    let part = |own: u8, by: u32| u32::from(own).wrapping_mul(by).wrapping_shr(9);
                    let own = part(*to, one).wrapping_add(part(*own, two)).wrapping_add(16);
                    let [own, ..] = own.wrapping_shr(5).to_le_bytes();
                    *to = own;
                }
            }
        }
    }
}

/// Puts a block where it belongs.
#[inline]
pub(crate) fn put<const N: usize>(own: &Block<N>, to: &mut [u8], step: usize) {
    for (to, own) in to.chunks_mut(step.max(1)).zip(own) {
        if let Some(to) = to.first_chunk_mut::<N>() {
            *to = *own;
        }
    }
}
