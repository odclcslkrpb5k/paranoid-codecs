//! What a block is made of in other pictures (§7.5, §7.7).

/// Samples of a picture, or of every other line of one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct View<'a> {
    /// All lines, one after the other.
    pub(crate) data: &'a [u8],
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// Which line comes first, and how much further the next is: 1, or 2 for those of a field.
    pub(crate) first: usize,
    pub(crate) skip: usize,
}

/// The largest block, and one more on each side for samples between two.
const MOST: usize = 17;
type Square = [u8; MOST * MOST];

/// Where a block is taken from: in halves or quarters of a sample, from the first of the picture on; and how many lines it has.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) lines: usize,
}

/// How a block is put where it is to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Put {
    Plain,
    /// Means are made less by a half before they are cut off.
    Less,
    /// The mean of it and of what is there.
    Mix,
}

/// Whole samples of a picture, from a place on, `lines` and `W` and one more of each; and how far a line is from the next. What is outside of the
/// picture is as the nearest sample in it.
#[inline]
fn samples<'a>(
    from: View<'a>,
    (x, y): (i32, i32),
    (wide, high): (usize, usize),
    own: &'a mut Square,
) -> (&'a [u8], usize) {
    let within = |at: i32, long: usize, all: usize| {
        usize::try_from(at).ok().filter(|at| at.checked_add(long).is_some_and(|end| end <= all))
    };
    let lines = from.height.checked_div(from.skip).unwrap_or(0);
    if let (Some(x), Some(y)) = (within(x, wide, from.width), within(y, high, lines)) {
        let line = y.saturating_mul(from.skip).saturating_add(from.first);
        let at = line.saturating_mul(from.width).saturating_add(x);
        return (from.data.get(at..).unwrap_or_default(), from.width.saturating_mul(from.skip));
    }
    outside(from, (x, y), own);
    (own, MOST)
}

/// The samples of a block that is not all in the picture. Beyond that a field too has the first or the last line of the whole picture, of
/// whichever field that is (§7.5.9).
#[cold]
fn outside(from: View<'_>, (x, y): (i32, i32), to: &mut Square) {
    let within = |v: i32, all: usize| usize::try_from(v).unwrap_or(0).min(all.saturating_sub(1));
    let of = |v: usize| i32::try_from(v).unwrap_or(1);
    for (line, i) in to.as_chunks_mut::<MOST>().0.iter_mut().zip(0..i32::MAX) {
        let y = y.saturating_add(i).saturating_mul(of(from.skip)).saturating_add(of(from.first));
        let at = within(y, from.height).saturating_mul(from.width);
        let own = from.data.get(at..).unwrap_or_default();
        for (to, i) in line.iter_mut().zip(0..i32::MAX) {
            *to = own.get(within(x.saturating_add(i), from.width)).copied().unwrap_or(0);
        }
    }
}

/// A block of `W` samples a line, of halves of samples (§7.5.2).
#[inline]
pub(crate) fn halves<const W: usize>(
    from: View<'_>,
    place: Place,
    to: &mut [u8],
    step: usize,
    put: Put,
) {
    let (half_x, half_y) = (place.x & 1 == 1, place.y & 1 == 1);
    let whole = (place.x.wrapping_shr(1), place.y.wrapping_shr(1));
    let size = (W.saturating_add(half_x.into()), place.lines.saturating_add(half_y.into()));
    let mut own = [0; MOST * MOST];
    let (data, by) = samples(from, whole, size, &mut own);
    let lines = data.chunks(by.max(1));
    let to = to.chunks_mut(step.max(1)).take(place.lines);
    // (Each of these is a loop of its own for the compiler to put into vectors.)
    match (half_x, half_y, put) {
        (false, false, Put::Plain | Put::Less) => copy::<W>(lines, to, |own, _| own),
        (false, false, Put::Mix) => copy::<W>(lines, to, mean),
        (true, false, Put::Plain) => across::<W>(lines, to, |a, b, _| mean(a, b)),
        (true, false, Put::Less) => across::<W>(lines, to, |a, b, _| less(a, b)),
        (true, false, Put::Mix) => across::<W>(lines, to, |a, b, to| mean(mean(a, b), to)),
        (false, true, Put::Plain) => down::<W>(lines, to, |a, b, _| mean(a, b)),
        (false, true, Put::Less) => down::<W>(lines, to, |a, b, _| less(a, b)),
        (false, true, Put::Mix) => down::<W>(lines, to, |a, b, to| mean(mean(a, b), to)),
        (true, true, Put::Plain) => both::<W>(lines, to, 2, |own, _| own),
        (true, true, Put::Less) => both::<W>(lines, to, 1, |own, _| own),
        (true, true, Put::Mix) => both::<W>(lines, to, 2, mean),
    }
}

/// The mean of two, and of two that differ by one the larger.
#[inline]
fn mean(a: u8, b: u8) -> u8 {
    low(u16::from(a).wrapping_add(b.into()).wrapping_add(1).wrapping_shr(1))
}

/// And here the smaller.
#[inline]
fn less(a: u8, b: u8) -> u8 {
    low(u16::from(a).wrapping_add(b.into()).wrapping_shr(1))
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
fn across<const W: usize>(from: From<'_>, to: To<'_>, put: impl Fn(u8, u8, u8) -> u8) {
    for (from, to) in from.zip(to) {
        let next = from.get(1..).unwrap_or_default().first_chunk::<W>();
        let (Some(from), Some(next)) = (from.first_chunk::<W>(), next) else { return };
        let Some(to) = to.first_chunk_mut::<W>() else { return };
        for ((to, a), b) in to.iter_mut().zip(from).zip(next) {
            *to = put(*a, *b, *to);
        }
    }
}

#[inline]
fn down<const W: usize>(from: From<'_>, to: To<'_>, put: impl Fn(u8, u8, u8) -> u8) {
    for ((from, next), to) in from.clone().zip(from.skip(1)).zip(to) {
        let (Some(from), Some(next)) = (from.first_chunk::<W>(), next.first_chunk::<W>()) else {
            return;
        };
        let Some(to) = to.first_chunk_mut::<W>() else { return };
        for ((to, a), b) in to.iter_mut().zip(from).zip(next) {
            *to = put(*a, *b, *to);
        }
    }
}

#[inline]
fn both<const W: usize>(from: From<'_>, to: To<'_>, half: u16, put: impl Fn(u8, u8) -> u8) {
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
            *to = put(low(a.wrapping_add(*b).wrapping_add(half).wrapping_shr(2)), *to);
        }
        last = own;
    }
}

/// What lies in the middle between two samples, of the four on each side, each pair alike; 32 for one.
const MIDDLE: [i16; 4] = [20, -6, 3, -1];

/// A block of `N` by `N` samples (8 or 16), of quarters of samples: first across, and of that down. What a filter would need beyond the
/// block and the line after it is as in a mirror at its ends.
#[inline]
pub(crate) fn quarters<const N: usize>(
    from: View<'_>,
    place: Place,
    to: &mut [u8],
    step: usize,
    put: Put,
) {
    let whole = (place.x.wrapping_shr(2), place.y.wrapping_shr(2));
    let (part_x, part_y) = (place.x & 3, place.y & 3);
    let size = (N.saturating_add((part_x > 0).into()), N.saturating_add((part_y > 0).into()));
    let mut own = [0; MOST * MOST];
    let (data, by) = samples(from, whole, size, &mut own);
    let is_less = put == Put::Less;
    let mut lines = [[0u8; N]; MOST];
    let most = N.saturating_add((part_y > 0).into());
    for (to, from) in lines.iter_mut().zip(data.chunks(by.max(1))).take(most) {
        if part_x == 0 {
            let Some(from) = from.first_chunk::<N>() else { return };
            *to = *from;
            continue;
        }
        let next = from.get(1..).unwrap_or_default().first_chunk::<N>();
        let (Some(from), Some(next)) = (from.first_chunk::<N>(), next) else { return };
        *to = between(from, next, is_less);
        match part_x {
            1 => halfway(to, from, is_less),
            3 => halfway(to, next, is_less),
            _ => {}
        }
    }
    let mut out = to.chunks_mut(step.max(1));
    let mut give = |own: &[u8; N]| {
        let Some(to) = out.next().and_then(<[u8]>::first_chunk_mut::<N>) else { return };
        if put == Put::Mix {
            halfway(to, own, false);
        } else {
            *to = *own;
        }
    };
    if part_y == 0 {
        lines.iter().take(N).for_each(give);
        return;
    }
    // Lines as in a mirror: three before the first, and three after the last.
    let line = |at: usize| lines.get(at).unwrap_or(&[0; N]);
    for at in 0..N {
        let mut own = [16i16.wrapping_sub(is_less.into()); N];
        for (by, away) in MIDDLE.iter().zip(0..N) {
            // (Of a line so far before the first the one so far after it, and the first is there twice.)
            let before = at.checked_sub(away).unwrap_or(away.wrapping_sub(at).wrapping_sub(1));
            let after = at.wrapping_add(away).wrapping_add(1);
            let after = if after > N {
                N.wrapping_mul(2).wrapping_add(1).wrapping_sub(after)
            } else {
                after
            };
            for ((own, a), b) in own.iter_mut().zip(line(before)).zip(line(after)) {
                let sum = i16::from(*a).wrapping_add((*b).into());
                *own = own.wrapping_add(sum.wrapping_mul(*by));
            }
        }
        let mut own = own.map(|own| within(own.wrapping_shr(5)));
        match part_y {
            1 => halfway(&mut own, line(at), is_less),
            3 => halfway(&mut own, line(at.wrapping_add(1)), is_less),
            _ => {}
        }
        give(&own);
    }
}

/// The nearest value a sample can have.
#[inline]
fn within(v: i16) -> u8 {
    #[expect(clippy::as_conversions, clippy::cast_sign_loss, reason = "0 to 255")]
    let v = v.clamp(0, 255) as u8;
    v
}

/// The mean of each with another.
#[inline]
fn halfway<const N: usize>(to: &mut [u8; N], other: &[u8; N], is_less: bool) {
    if is_less {
        for (to, own) in to.iter_mut().zip(other) {
            *to = less(*to, *own);
        }
    } else {
        for (to, own) in to.iter_mut().zip(other) {
            *to = mean(*to, *own);
        }
    }
}

/// What lies in the middle between the samples of a line of `N` and one more, which `next` begins one later.
#[inline]
fn between<const N: usize>(from: &[u8; N], next: &[u8; N], is_less: bool) -> [u8; N] {
    // The line with three as in a mirror before it, and three after: 24 at the most.
    let mut long = [0i16; 32];
    let (first, last) = (from.first_chunk::<3>(), next.last_chunk::<3>());
    let mut to = long.iter_mut();
    for (to, own) in to.by_ref().take(3).zip(first.into_iter().flatten().rev()) {
        *to = (*own).into();
    }
    for (to, own) in to.by_ref().take(1).zip(from) {
        *to = (*own).into();
    }
    for (to, own) in to.by_ref().take(N).zip(next) {
        *to = (*own).into();
    }
    for (to, own) in to.zip(last.into_iter().flatten().rev()) {
        *to = (*own).into();
    }
    let mut own = [16i16.wrapping_sub(is_less.into()); N];
    for (by, away) in MIDDLE.iter().zip(0usize..4) {
        let before = long.get(3usize.wrapping_sub(away)..).unwrap_or_default();
        let after = long.get(4usize.wrapping_add(away)..).unwrap_or_default();
        for ((own, a), b) in own.iter_mut().zip(before).zip(after) {
            *own = own.wrapping_add(a.wrapping_add(*b).wrapping_mul(*by));
        }
    }
    own.map(|own| within(own.wrapping_shr(5)))
}

/// A way across a picture: where its first sample is, how far it goes with each sample of a line, and how far with each line; in
/// parts of a sample, of which there are 2 to the power of `bits` and that of `finer`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Way {
    pub(crate) first: [i64; 2],
    pub(crate) across: [i64; 2],
    pub(crate) down: [i64; 2],
    /// Of the parts of samples, the lowest bits, that are left off.
    pub(crate) bits: u32,
    /// How finely samples are weighed.
    pub(crate) finer: u32,
}

impl Way {
    /// From some sample of the picture on.
    pub(crate) fn at(&self, x: usize, y: usize) -> Self {
        let (x, y) = (i64::try_from(x).unwrap_or(0), i64::try_from(y).unwrap_or(0));
        let mut own = *self;
        for ((to, across), down) in own.first.iter_mut().zip(self.across).zip(self.down) {
            let far = across.wrapping_mul(x).wrapping_add(down.wrapping_mul(y));
            *to = to.wrapping_add(far);
        }
        own
    }
}

/// A block of `N` by `N` samples along a way (§7.7.6).
pub(crate) fn warped<const N: usize>(
    from: View<'_>,
    way: Way,
    to: &mut [u8],
    step: usize,
    is_less: bool,
) {
    let one = 1i32.wrapping_shl(way.finer);
    let half = 1i32.wrapping_shl(way.finer.wrapping_mul(2).wrapping_sub(1));
    let half = half.wrapping_sub(is_less.into());
    let most = |all: usize| i64::try_from(all).unwrap_or(0).wrapping_sub(1);
    let sample = |x: i64, y: i64| {
        let at = |v: i64, all: usize| usize::try_from(v.min(most(all)).max(0)).unwrap_or(0);
        let at = at(y, from.height).saturating_mul(from.width).saturating_add(at(x, from.width));
        i32::from(from.data.get(at).copied().unwrap_or(0))
    };
    let part = |v: i64| {
        let own = v.wrapping_shr(way.bits);
        let low = own & i64::from(one.wrapping_sub(1));
        (own.wrapping_shr(way.finer), i32::try_from(low).unwrap_or(0))
    };
    let mut line = way.first;
    for to in to.chunks_mut(step.max(1)).take(N) {
        let Some(to) = to.first_chunk_mut::<N>() else { return };
        let mut at = line;
        for to in to {
            let [x, y] = at;
            let ((x, i), (y, j)) = (part(x), part(y));
            let (next_x, next_y) = (x.wrapping_add(1), y.wrapping_add(1));
            let mix = |a: i32, b: i32, by: i32| {
                a.wrapping_mul(one.wrapping_sub(by)).wrapping_add(b.wrapping_mul(by))
            };
            let above = mix(sample(x, y), sample(next_x, y), i);
            let below = mix(sample(x, next_y), sample(next_x, next_y), i);
            let own = mix(above, below, j).wrapping_add(half);
            *to = u8::try_from(own.wrapping_shr(way.finer.wrapping_mul(2))).unwrap_or(0);
            for (at, by) in at.iter_mut().zip(way.across) {
                *at = at.wrapping_add(by);
            }
        }
        for (at, by) in line.iter_mut().zip(way.down) {
            *at = at.wrapping_add(by);
        }
    }
}
