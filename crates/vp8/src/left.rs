//! What is left of a square after its guess: numbers (13), and the samples that they are (14).

use crate::at;
use crate::bools::Bools;
use crate::header::Header;
use crate::tables::{Chances, MEAN_STEPS, STEPS};

/// How large the steps are that numbers are told in, each for the first of a block and for the others: of light, of the means of light, and of
/// colours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Steps {
    light: [i16; 2],
    means: [i16; 2],
    colour: [i16; 2],
}

/// The coarsest step (9.6).
const COARSEST: i16 = 127;
/// The largest step of the first number of colours, and the smallest of the means' others (14.1).
const COLOUR_MOST: i16 = 132;
const MEANS_LEAST: i16 = 8;

/// Those of the four parts of a frame (9.6, 14.1).
pub(crate) fn steps(head: &Header) -> [Steps; 4] {
    let mut part = 0usize;
    [(); 4].map(|()| {
        let all = i16::from(head.step);
        let own = head.segments.map_or(all, |segments| {
            let own = at(&segments.steps, part);
            if segments.absolute { own } else { own.wrapping_add(all) }
        });
        // (It is held to what there is before what is added for each kind, and after that again, as libvpx has it: in RFC 6386's own decoder and
        // in FFmpeg it is held only then. No writer is known to go so far.)
        let own = own.clamp(0, COARSEST);
        part = part.wrapping_add(1);
        let which =
            |off: i16| usize::try_from(own.wrapping_add(off).clamp(0, COARSEST)).unwrap_or(0);
        let first = |off: i16| i16::from(at(&MEAN_STEPS, which(off)));
        let other = |off: i16| i32::from(at(&STEPS, which(off)));
        let short = |own: i32| i16::try_from(own).unwrap_or(i16::MAX);
        let [light, means, means_other, colour, colour_other] = head.off;
        // (155 of 100 of it.)
        let more = other(means_other).wrapping_mul(155) / 100;
        Steps {
            light: [first(light), short(other(0))],
            means: [first(means).wrapping_mul(2), short(more).max(MEANS_LEAST)],
            colour: [first(colour).min(COLOUR_MOST), short(other(colour_other))],
        }
    })
}

/// Which blocks of a square have numbers, as those beside it need to know: four of light, two of each colour, and the means.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Edge {
    light: [bool; 4],
    colours: [bool; 4],
    means: bool,
}

/// How far the numbers of a block go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Reach {
    #[default]
    None,
    /// Only the first is not 0.
    First,
    All,
}

/// The numbers of a square: of sixteen blocks of light, and four of each colour.
#[derive(Default)]
pub(crate) struct Left {
    pub(crate) blocks: [[i16; 16]; 24],
    pub(crate) reach: [Reach; 24],
}

/// Which place each number has, in the order they come (13).
const PLACES: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
/// By which chances each is read; and one more, that is asked for and not used.
const BANDS: [u8; 17] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7, 0];

/// Reads one block's numbers from `first` on, each times its step: how far they go.
fn block(
    bits: &mut Bools<'_>,
    chances: &[[[u8; 11]; 3]; 8],
    before: usize,
    steps: [i16; 2],
    first: usize,
    out: &mut [i16; 16],
) -> usize {
    let of = |n: usize, before: usize| {
        let band = usize::from(at(&BANDS, n));
        chances.get(band).and_then(|all| all.get(before)).unwrap_or(&[128; 11])
    };
    let mut chance = of(first, before);
    let mut n = first;
    while n < 16 {
        if !bits.read(chance[0]) {
            return n;
        }
        while !bits.read(chance[1]) {
            n = n.wrapping_add(1);
            if n >= 16 {
                return 16;
            }
            chance = of(n, 0);
        }
        let (own, seen) = if bits.read(chance[2]) { (large(bits, chance), 2) } else { (1, 1) };
        let own = if bits.flag() { own.wrapping_neg() } else { own };
        // (The lowest 16 bits of what may have more, as in libvpx.)
        let own = own.wrapping_mul(if n > 0 { steps[1] } else { steps[0] });
        if let Some(slot) = out.get_mut(usize::from(at(&PLACES, n))) {
            *slot = own;
        }
        n = n.wrapping_add(1);
        chance = of(n, seen);
    }
    16
}

/// A number of 2 or more.
fn large(bits: &mut Bools<'_>, chance: &[u8; 11]) -> i16 {
    // The bits of the four largest kinds, each with its chance.
    const BITS: [&[u8]; 4] = [
        &[173, 148, 140],
        &[176, 155, 140, 135],
        &[180, 157, 141, 134, 130],
        &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129],
    ];
    if !bits.read(chance[3]) {
        return if bits.read(chance[4]) {
            3i16.wrapping_add(i16::from(bits.read(chance[5])))
        } else {
            2
        };
    }
    if !bits.read(chance[6]) {
        if !bits.read(chance[7]) {
            return 5i16.wrapping_add(i16::from(bits.read(159)));
        }
        let own = 7i16.wrapping_add(i16::from(bits.read(165)).wrapping_mul(2));
        return own.wrapping_add(i16::from(bits.read(145)));
    }
    let high = bits.read(chance[8]);
    let low = bits.read(if high { chance[10] } else { chance[9] });
    let kind = usize::from(high).wrapping_mul(2).wrapping_add(usize::from(low));
    let each = BITS.get(kind).copied().unwrap_or_default();
    let own =
        each.iter().fold(0i16, |own, &chance| own.wrapping_mul(2) | i16::from(bits.read(chance)));
    let from = 8i16.wrapping_shl(u32::try_from(kind).unwrap_or(0));
    own.wrapping_add(from).wrapping_add(3)
}

fn reach(end: usize) -> Reach {
    match end {
        0 => Reach::None,
        1 => Reach::First,
        _ => Reach::All,
    }
}

impl Left {
    /// Nothing is left of a square: what those beside it are to know. (Whether its means had any stays as it was, if it has none.)
    pub(crate) fn none(has_means: bool, edges: [&mut Edge; 2]) {
        for edge in edges {
            let means = edge.means && !has_means;
            *edge = Edge { means, ..Edge::default() };
        }
    }

    /// Reads a square's numbers; whether there are any.
    pub(crate) fn read(
        &mut self,
        bits: &mut Bools<'_>,
        chances: &Chances,
        steps: &Steps,
        has_means: bool,
        [above, left]: [&mut Edge; 2],
    ) -> bool {
        *self = Self::default();
        let mut any = false;
        let (mut kind, mut first) = (&chances[3], 0usize);
        let mut means = [0i16; 16];
        if has_means {
            let before = usize::from(above.means).wrapping_add(usize::from(left.means));
            let end = block(bits, &chances[1], before, steps.means, 0, &mut means);
            (above.means, left.means) = (end > 0, end > 0);
            any = end > 0;
            if any {
                means = spread(&means);
            }
            (kind, first) = (&chances[0], 1);
        }
        let mut blocks = self.blocks.iter_mut().zip(&mut self.reach);
        let mut means = means.into_iter();
        for left in &mut left.light {
            for above in &mut above.light {
                let Some((own, to)) = blocks.next() else { return any };
                let before = usize::from(*above).wrapping_add(usize::from(*left));
                let end = block(bits, kind, before, steps.light, first, own);
                let has = end > first;
                (*above, *left) = (has, has);
                any |= has;
                *to = if has { reach(end) } else { Reach::None };
                let mean = means.next().unwrap_or(0);
                if has_means && mean != 0 {
                    own[0] = mean;
                    *to = if has { Reach::All } else { Reach::First };
                }
            }
        }
        let sides = above.colours.as_chunks_mut::<2>().0.iter_mut();
        for (above, left) in sides.zip(left.colours.as_chunks_mut::<2>().0) {
            for left in left {
                for above in &mut *above {
                    let Some((own, to)) = blocks.next() else { return any };
                    let before = usize::from(*above).wrapping_add(usize::from(*left));
                    let end = block(bits, &chances[2], before, steps.colour, 0, own);
                    let has = end > 0;
                    (*above, *left) = (has, has);
                    any |= has;
                    *to = reach(end);
                }
            }
        }
        any
    }
}

/// The means of sixteen blocks from theirs (14.3).
fn spread(means: &[i16; 16]) -> [i16; 16] {
    let both = |a: [i32; 4], b: [i32; 4], c: [i32; 4], d: [i32; 4]| {
        let mut out = [[0i32; 4]; 4];
        for i in 0..4usize {
            let (a, b, c, d) = (at(&a, i), at(&b, i), at(&c, i), at(&d, i));
            let (sum, middle) = (a.wrapping_add(d), b.wrapping_add(c));
            let (less, within) = (a.wrapping_sub(d), b.wrapping_sub(c));
            let all = [
                sum.wrapping_add(middle),
                within.wrapping_add(less),
                sum.wrapping_sub(middle),
                less.wrapping_sub(within),
            ];
            for (row, own) in out.iter_mut().zip(all) {
                if let Some(slot) = row.get_mut(i) {
                    *slot = own;
                }
            }
        }
        out
    };
    let row = |from: usize| [0usize, 1, 2, 3].map(|i| i32::from(at(means, from.wrapping_add(i))));
    let [a, b, c, d] = turned(both(row(0), row(4), row(8), row(12)));
    let own = turned(both(a, b, c, d));
    let mut out = [0i16; 16];
    for (to, own) in out.iter_mut().zip(own.as_flattened()) {
        *to = short(own.wrapping_add(3).wrapping_shr(3));
    }
    out
}

/// The lowest 16 bits.
fn short(own: i32) -> i16 {
    let [low, high, ..] = own.to_le_bytes();
    i16::from_le_bytes([low, high])
}

/// Rows as columns.
#[inline]
fn turned<T: Copy + Default>(own: [[T; 4]; 4]) -> [[T; 4]; 4] {
    [0usize, 1, 2, 3].map(|i| own.map(|row| at(&row, i)))
}

/// The high half of a product.
#[inline]
fn part(own: i16, by: i32) -> i16 {
    short(i32::from(own).wrapping_mul(by).wrapping_shr(16))
}

/// One pass over four columns at once (14.4), with numbers of 16 bits as in libvpx.
#[inline]
#[expect(clippy::many_single_char_names, reason = "as RFC 6386 names them")]
fn pass(rows: &[[i16; 4]; 4]) -> [[i16; 4]; 4] {
    let mut out = [[0i16; 4]; 4];
    for i in 0..4usize {
        let [p, q, r, s] = rows.map(|row| at(&row, i));
        // (These are 20091 of 65536 more than one, and 35468 of them: more than half, so that it is a number less than nothing and one more.)
        let one = |own: i16| own.wrapping_add(part(own, 20091));
        let other = |own: i16| own.wrapping_add(part(own, 35468 - 65536));
        let (a, b) = (p.wrapping_add(r), p.wrapping_sub(r));
        let (c, d) = (other(q).wrapping_sub(one(s)), one(q).wrapping_add(other(s)));
        let all = [a.wrapping_add(d), b.wrapping_add(c), b.wrapping_sub(c), a.wrapping_sub(d)];
        for (row, own) in out.iter_mut().zip(all) {
            if let Some(slot) = row.get_mut(i) {
                *slot = own;
            }
        }
    }
    out
}

/// What the numbers of a block add to its samples, row by row.
#[inline]
pub(crate) fn samples(own: &[i16; 16], reach: Reach) -> [[i16; 4]; 4] {
    if reach == Reach::First {
        return [[own[0].wrapping_add(4).wrapping_shr(3); 4]; 4];
    }
    let mut rows = [[0i16; 4]; 4];
    for (to, own) in rows.iter_mut().zip(own.as_chunks::<4>().0) {
        *to = *own;
    }
    let mut columns = turned(pass(&rows));
    for slot in &mut columns[0] {
        *slot = slot.wrapping_add(4);
    }
    let mut own = turned(pass(&columns));
    for slot in own.as_flattened_mut() {
        *slot = slot.wrapping_shr(3);
    }
    own
}
