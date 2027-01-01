//! The transform back: of four bands a picture twice as wide and high (SMPTE ST 2073-1, 11.3 and annex A).

/// Four bands of one size: what is low both ways, only down, only across, and neither.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bands<'a> {
    pub(crate) all: [&'a [i16]; 4],
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// How far it is from a line to the next.
    pub(crate) pitch: usize,
}

/// How a level was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// By lines and by columns.
    Both,
    /// By lines, and the sum and the difference of each two lines, which are of two fields.
    Fields,
}

/// Lines that are needed while two are made: two of low numbers and two of differences; and two that are twice as wide.
#[derive(Debug, Default)]
pub(crate) struct Lines {
    all: [Vec<i32>; 4],
    wide: [Vec<i32>; 2],
}

impl Lines {
    /// Room for lines of bands of this width; `None` if there is none.
    pub(crate) fn new(width: usize) -> Option<Self> {
        let mut own = Self::default();
        let wide = own.wide.iter_mut().map(|own| (own, width.saturating_mul(2)));
        for (line, width) in own.all.iter_mut().map(|own| (own, width)).chain(wide) {
            line.try_reserve_exact(width).ok()?;
            line.resize(width, 0);
        }
        Some(own)
    }
}

/// An average of two numbers of which the sum is there. All sums here are of few numbers of 16 bits.
const fn half(own: i32) -> i32 {
    own.wrapping_shr(1)
}

/// A number with which of the two around it is larger.
const fn leaning(before: i32, own: i32, after: i32) -> i32 {
    before.wrapping_sub(after).wrapping_add(4).wrapping_shr(3).wrapping_add(own)
}

/// At an edge: of the three numbers that are the nearest to it, the first and the second sample.
const fn edge([a, b, c]: [i32; 3]) -> (i32, i32) {
    let near = a.wrapping_mul(11).wrapping_sub(b.wrapping_mul(4)).wrapping_add(c);
    let next = a.wrapping_mul(5).wrapping_add(b.wrapping_mul(4)).wrapping_sub(c);
    (near.wrapping_add(4).wrapping_shr(3), next.wrapping_add(4).wrapping_shr(3))
}

/// Two lines of one: of low numbers, of which those of the lines before and after it are needed, and of differences.
fn down(lows: [&[i16]; 3], high: &[i16], place: Place, (one, other): (&mut [i32], &mut [i32])) {
    let [a, b, c] = lows;
    let lows = a.iter().zip(b).zip(c).zip(high);
    for (((((a, b), c), high), one), other) in lows.zip(one).zip(other) {
        let [a, b, c, high] = [*a, *b, *c, *high].map(i32::from);
        let (first, second) = match place {
            Place::First => edge([a, b, c]),
            Place::Inside => (leaning(a, b, c), leaning(c, b, a)),
            Place::Last => {
                let (second, first) = edge([c, b, a]);
                (first, second)
            }
        };
        *one = half(first.wrapping_add(high));
        *other = half(second.wrapping_sub(high));
    }
}

/// Where a line is: what is at an edge is made of the three that are nearest to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    First,
    Inside,
    Last,
}

/// A line of twice as many samples, each given to `put`.
#[inline]
fn across<T>(low: &[i32], high: &[i32], to: &mut [T], put: impl Fn(i32) -> T + Copy) {
    let two = |(first, second): (i32, i32), high: i32, to: &mut [T]| {
        if let Some(own) = to.first_mut() {
            *own = put(half(first.wrapping_add(high)));
        }
        if let Some(own) = to.get_mut(1) {
            *own = put(half(second.wrapping_sub(high)));
        }
    };
    let last = low.len().saturating_sub(1).saturating_mul(2);
    if let (Some(low), Some(high)) = (low.first_chunk::<3>(), high.first()) {
        two(edge(*low), *high, to);
    }
    if let (Some([c, b, a]), Some(high)) = (low.last_chunk::<3>(), high.last()) {
        let (second, first) = edge([*a, *b, *c]);
        two((first, second), *high, to.get_mut(last..).unwrap_or_default());
    }
    // (What is between: an odd one at the end is there if fewer are wanted than could be made.)
    let (inside, odd) = to.get_mut(2..).unwrap_or_default().as_chunks_mut::<2>();
    let highs = high.get(1..).unwrap_or_default();
    let count = inside.len();
    if let (Some(own), Some([a, b, c]), Some(high)) =
        (odd.first_mut(), low.array_windows::<3>().nth(count), highs.get(count))
    {
        *own = put(half(leaning(*a, *b, *c).wrapping_add(*high)));
    }
    for ((low, high), to) in low.array_windows::<3>().zip(highs).zip(inside) {
        let [a, b, c] = *low;
        *to = [
            put(half(leaning(a, b, c).wrapping_add(*high))),
            put(half(leaning(c, b, a).wrapping_sub(*high))),
        ];
    }
}

/// A line of one of the bands.
fn line<'a>(bands: &Bands<'a>, band: usize, row: usize) -> &'a [i16] {
    let from = row.saturating_mul(bands.pitch);
    let all = bands.all.get(band).copied().unwrap_or_default();
    all.get(from..from.saturating_add(bands.width)).unwrap_or_default()
}

/// The two lines of a level that are made of line `row` of its bands. Each may be shorter than twice what the bands are wide.
pub(crate) fn rows<T>(
    bands: &Bands<'_>,
    (way, row): (Way, usize),
    lines: &mut Lines,
    (one, other): (&mut [T], &mut [T]),
    put: impl Fn(i32) -> T + Copy,
) {
    // (They may have room for more: that of another channel.)
    let Lines { all: [a, b, c, d], wide: [sum, far] } = lines;
    let [a, b, c, d] = [a, b, c, d].map(|own| own.get_mut(..bands.width).unwrap_or_default());
    if way == Way::Fields {
        for (line, band) in [&mut *a, &mut *b, &mut *c, &mut *d].into_iter().zip(0..) {
            for (own, from) in line.iter_mut().zip(self::line(bands, band, row)) {
                *own = (*from).into();
            }
        }
        across(a, b, sum, |own| own);
        across(c, d, far, |own| own);
        for ((own, sum), far) in one.iter_mut().zip(&*sum).zip(&*far) {
            *own = put(half(sum.wrapping_sub(*far)));
        }
        for ((own, sum), far) in other.iter_mut().zip(&*sum).zip(&*far) {
            *own = put(half(sum.wrapping_add(*far)));
        }
        return;
    }
    let last = bands.height.saturating_sub(1);
    let (first, place) = match row {
        0 => (0, Place::First),
        _ if row >= last => (last.saturating_sub(2), Place::Last),
        _ => (row.saturating_sub(1), Place::Inside),
    };
    let three = |band| [0usize, 1, 2].map(|own| line(bands, band, first.saturating_add(own)));
    down(three(0), line(bands, 2, row), place, (a, b));
    down(three(1), line(bands, 3, row), place, (c, d));
    across(a, c, one, put);
    across(b, d, other, put);
}

#[cfg(test)]
mod tests {
    use super::{Bands, Lines, Way, rows};
    use crate::made::folds;

    /// What is folded comes back as it was but for what halving loses, which is no more than one; also if fewer samples are wanted than there are.
    #[test]
    fn what_was_folded_is_unfolded() {
        let (width, height) = (22usize, 14usize);
        let mut state = 7u32;
        let picture: Vec<i32> = (0..width * height)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
                i32::try_from(state >> 22).unwrap()
            })
            .collect();
        for way in [Way::Both, Way::Fields] {
            let narrow = width / 2;
            let parts = folds(&picture, width, way);
            let parts = parts.map(|own| -> Vec<i16> {
                own.iter().map(|own| i16::try_from(*own).unwrap()).collect()
            });
            let all = [0, 1, 2, 3].map(|own| &parts[own][..]);
            let bands = Bands { all, width: narrow, height: height / 2, pitch: narrow };
            let mut lines = Lines::new(narrow + 7).unwrap();
            for wanted in [width, width - 1, width - 2, width - 5] {
                for row in 0..height / 2 {
                    let (mut one, mut other) = (vec![0; wanted], vec![0; wanted]);
                    rows(&bands, (way, row), &mut lines, (&mut one, &mut other), |own| own);
                    for (line, got) in [(2 * row, one), (2 * row + 1, other)] {
                        let want = &picture[line * width..][..wanted];
                        let far = want.iter().zip(&got).map(|own| (own.0 - own.1).abs()).max();
                        assert!(far.unwrap() <= 1, "{way:?} {line} {want:?} {got:?}");
                    }
                }
            }
        }
    }
}
