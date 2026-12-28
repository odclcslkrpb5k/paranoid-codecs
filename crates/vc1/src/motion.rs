//! What a block is made of in other pictures (§8.3.6.5).

/// What each sample is seen as, if a picture is made of another in another light.
pub(crate) type Light = [u8; 256];

/// Samples of a picture, or of every other line of one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct View<'a> {
    /// All lines, one after the other, and how far each is from the next.
    pub(crate) data: &'a [u8],
    pub(crate) step: usize,
    /// How much of it there is: beyond that, all is as the last.
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// It is of two fields: beyond it lines go on as the last of their own.
    pub(crate) by_lines: bool,
    /// Only the lines of one field are seen: of the second, or of the first.
    pub(crate) field: Option<bool>,
    /// How even lines are seen, and how odd ones.
    pub(crate) light: [Option<&'a Light>; 2],
}

impl View<'_> {
    /// Only one field of it.
    pub(crate) fn of(self, field: Option<bool>) -> Self {
        Self { field, ..self }
    }

    /// How many lines are seen, which is the first, and how far each is from the next.
    #[inline]
    fn lines(&self) -> (usize, usize, usize) {
        match self.field {
            None => (self.height, 0, 1),
            Some(is_second) => (
                self.height.saturating_add(usize::from(!is_second)).wrapping_shr(1),
                is_second.into(),
                2,
            ),
        }
    }

    /// Which line of the picture is seen as one that may be beyond it.
    fn line(&self, y: i32) -> usize {
        let y = match self.field {
            None => y,
            Some(is_second) => y.wrapping_mul(2).wrapping_add(is_second.into()),
        };
        let last = i32::try_from(self.height).unwrap_or(0).wrapping_sub(1).max(0);
        let own = if !self.by_lines {
            y.max(0).min(last)
        } else if y < 0 {
            y & 1
        } else if y > last {
            last.wrapping_sub(last.wrapping_sub(y) & 1)
        } else {
            y
        };
        usize::try_from(own).unwrap_or(0)
    }
}

/// The largest block, and one more before and two after for samples between others.
const MOST: usize = 19;
type Square = [u8; MOST * MOST];

/// Where a block is taken from, in quarters of a sample, from the first of the picture on; and how many lines it has.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) lines: usize,
}

/// How a block is put where it is to go.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Put {
    /// What is taken off before a mean is cut off: 0 or 1.
    pub(crate) less: i16,
    /// It is the mean of it and of what is there.
    pub(crate) mix: bool,
}

/// Whole samples of a picture, from a place on; and how far a line is from the next.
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
    let (all, first, by) = from.lines();
    if from.light[0].is_none()
        && from.light[1].is_none()
        && let (Some(x), Some(y)) = (within(x, wide, from.width), within(y, high, all))
    {
        let line = y.saturating_mul(by).saturating_add(first);
        let at = line.saturating_mul(from.step).saturating_add(x);
        return (from.data.get(at..).unwrap_or_default(), from.step.saturating_mul(by));
    }
    outside(from, (x, y), (wide, high), own);
    (own, MOST)
}

/// The samples of a block that is not all in the picture, or is seen in another light.
fn outside(from: View<'_>, (x, y): (i32, i32), (wide, high): (usize, usize), to: &mut Square) {
    let within = |v: i32, all: usize| usize::try_from(v).unwrap_or(0).min(all.saturating_sub(1));
    let first = within(x, from.width);
    let is_inside = x >= 0 && first.saturating_add(wide) <= from.width;
    for (line, i) in to.as_chunks_mut::<MOST>().0.iter_mut().zip(0..i32::MAX).take(high) {
        let whole = from.line(y.saturating_add(i));
        let at = whole.saturating_mul(from.step);
        let own = from.data.get(at..).unwrap_or_default();
        if is_inside {
            for (to, own) in line.iter_mut().take(wide).zip(own.get(first..).unwrap_or_default()) {
                *to = *own;
            }
        } else {
            for (to, i) in line.iter_mut().take(wide).zip(0..i32::MAX) {
                *to = own.get(within(x.saturating_add(i), from.width)).copied().unwrap_or(0);
            }
        }
        let [upper, lower] = from.light;
        let light = if whole & 1 == 1 { lower } else { upper };
        if let Some(light) = light {
            for own in line.iter_mut().take(wide) {
                *own = light.get(usize::from(*own)).copied().unwrap_or(0);
            }
        }
    }
}

/// Puts a line where it belongs.
#[inline]
fn give<const W: usize>(to: &mut [u8], own: &[u8; W], put: Put) {
    let Some(to) = to.first_chunk_mut::<W>() else { return };
    if put.mix {
        for (to, own) in to.iter_mut().zip(own) {
            let sum = u16::from(*to).wrapping_add((*own).into()).wrapping_add(1);
            *to = u8::try_from(sum.wrapping_shr(1)).unwrap_or(0);
        }
    } else {
        *to = *own;
    }
}

/// The nearest value a sample can have.
#[inline]
pub(crate) fn within(v: i32) -> u8 {
    #[expect(clippy::as_conversions, clippy::cast_sign_loss, reason = "0 to 255")]
    let v = v.clamp(0, 255) as u8;
    v
}

/// A block of `W` samples a line, those between others the mean of the four around them (§8.3.6.5.1).
#[inline]
pub(crate) fn plain<const W: usize>(
    from: View<'_>,
    place: Place,
    to: &mut [u8],
    step: usize,
    put: Put,
) {
    let mut own = [0; MOST * MOST];
    let whole = (place.x.wrapping_shr(2), place.y.wrapping_shr(2));
    let size = (W.saturating_add(1), place.lines.saturating_add(1));
    let (data, by) = samples(from, whole, size, &mut own);
    let to = to.chunks_mut(step.max(1)).take(place.lines);
    let low = |v: i32| i16::try_from(v & 3).unwrap_or(0);
    let (x, y) = (low(place.x), low(place.y));
    let lines = data.chunks(by.max(1));
    if (x, y) == (0, 0) {
        for (from, to) in lines.zip(to) {
            if let Some(from) = from.first_chunk::<W>() {
                give(to, from, put);
            }
        }
        return;
    }
    let half = 8i16.wrapping_sub(put.less);
    let (first_x, first_y) = (4i16.wrapping_sub(x), 4i16.wrapping_sub(y));
    // (Between two of a line first, 4 times as large.)
    let across = |line: &[u8]| {
        let mut own = [0i16; W];
        let next = line.get(1..).unwrap_or_default();
        for ((to, a), b) in own.iter_mut().zip(line).zip(next) {
            let a = i16::from(*a).wrapping_mul(first_x);
            *to = a.wrapping_add(i16::from(*b).wrapping_mul(x));
        }
        own
    };
    let mut lines = lines.map(across);
    let Some(mut above) = lines.next() else { return };
    for (below, to) in lines.zip(to) {
        let mut own = [0u8; W];
        for ((to, a), b) in own.iter_mut().zip(&above).zip(&below) {
            let sum = a.wrapping_mul(first_y).wrapping_add(b.wrapping_mul(y));
            *to = within(sum.wrapping_add(half).wrapping_shr(4).into());
        }
        give(to, &own, put);
        above = below;
    }
}

/// How samples between others are made of the two before and the two after: at a quarter, at a half, and at three quarters.
const PARTS: [[i32; 4]; 3] = [[-4, 53, 18, -3], [-1, 9, 9, -1], [-3, 18, 53, -4]];

/// The same block made more finely (§8.3.6.5.2): down first, and of that across. `N` is 3 more than `W`.
#[inline]
pub(crate) fn fine<const W: usize, const N: usize>(
    from: View<'_>,
    place: Place,
    to: &mut [u8],
    step: usize,
    put: Put,
) {
    let kind = |v: i32| usize::try_from((v & 3).wrapping_sub(1)).ok();
    let parts = |v: i32| kind(v).and_then(|own| PARTS.get(own)).copied();
    let (across, down) = (parts(place.x), parts(place.y));
    if across.is_none() && down.is_none() {
        plain::<W>(from, place, to, step, put);
        return;
    }
    let whole = (place.x.wrapping_shr(2).wrapping_sub(1), place.y.wrapping_shr(2).wrapping_sub(1));
    let mut own = [0; MOST * MOST];
    let size = (N, place.lines.saturating_add(3));
    let (data, by) = samples(from, whole, size, &mut own);
    // By how much sums are too large, as powers of 2: 4 for halves, and 6 for quarters.
    let shift = |v: i32| if v & 1 == 1 { 6u32 } else { 4 };
    // Of a sum that goes on to be one of others only so much is taken off that 7 are left.
    let first = if across.is_some() {
        shift(place.x).wrapping_add(shift(place.y)).wrapping_sub(7)
    } else {
        shift(place.y)
    };
    let less = i32::from(put.less);
    let half = |shift: u32| 1i32.wrapping_shl(shift.wrapping_sub(1));
    let half_down = half(first).wrapping_sub(1).wrapping_add(less);
    let last = if down.is_some() { 7 } else { shift(place.x) };
    let half_across = half(last).wrapping_sub(less);
    let mut lines = data.chunks(by.max(1)).map(|own| own.first_chunk::<N>().unwrap_or(&[0; N]));
    let mut next = || lines.next().unwrap_or(&[0; N]);
    let mut rows = [next(), next(), next(), next()];
    for to in to.chunks_mut(step.max(1)).take(place.lines) {
        let mut line = [0i16; N];
        if let Some(parts) = down {
            let mut own = [half_down; N];
            for (row, by) in rows.iter().zip(parts) {
                for (to, v) in own.iter_mut().zip(row.iter()) {
                    *to = to.wrapping_add(i32::from(*v).wrapping_mul(by));
                }
            }
            for (to, own) in line.iter_mut().zip(own) {
                *to = low(own.wrapping_shr(first));
            }
        } else {
            let [_, own, ..] = rows;
            for (to, own) in line.iter_mut().zip(own) {
                *to = (*own).into();
            }
        }
        let mut own = [0u8; W];
        if let Some(parts) = across {
            let mut sums = [half_across; W];
            for (by, at) in parts.into_iter().zip(0usize..4) {
                for (to, v) in sums.iter_mut().zip(line.get(at..).unwrap_or_default()) {
                    *to = to.wrapping_add(i32::from(*v).wrapping_mul(by));
                }
            }
            for (to, sum) in own.iter_mut().zip(sums) {
                *to = within(sum.wrapping_shr(last));
            }
        } else {
            for (to, v) in own.iter_mut().zip(line.get(1..).unwrap_or_default()) {
                *to = within((*v).into());
            }
        }
        give(to, &own, put);
        let [_, b, c, d] = rows;
        rows = [b, c, d, next()];
    }
}

/// The low half of a number that is no larger.
#[inline]
pub(crate) fn low(v: i32) -> i16 {
    #[expect(clippy::as_conversions, clippy::cast_possible_truncation, reason = "what is said")]
    let v = v as i16;
    v
}
