//! From pixels to light and colours, and to blocks of waves.

use crate::turn::{Table, waves};
use crate::{Colours, Error, reserve};

/// Light and dark, or one of the two colours, as blocks of 8 by 8.
pub(crate) struct Part {
    /// How many blocks of it a piece of the picture has across and down, where the parts are written together.
    pub(crate) across: usize,
    pub(crate) down: usize,
    /// How many blocks it has across in all, with those that only fill up the last piece.
    pub(crate) wide: usize,
    /// How many of them there is a picture in, across and down.
    pub(crate) seen: (usize, usize),
    pub(crate) blocks: Vec<[i16; 64]>,
}

/// Samples of a pixel at the most.
const MOST: usize = 3;
/// Lines of a piece of the picture at the most.
const LINES: usize = 16;

/// So many lines one after the other.
struct Lines {
    own: Vec<u8>,
    wide: usize,
}

impl Lines {
    fn new(wide: usize) -> Result<Self, Error> {
        let mut own = Vec::new();
        let size = wide.checked_mul(LINES).ok_or(Error::BadSize)?;
        reserve(&mut own, size)?;
        own.resize(size, 0);
        Ok(Self { own, wide })
    }

    fn line(&mut self, at: usize) -> &mut [u8] {
        self.own.chunks_exact_mut(self.wide.max(1)).nth(at).unwrap_or_default()
    }
}

/// Light, and how blue and how red a pixel is (JFIF; the numbers are those of BT.601 by 65,536).
#[inline]
fn colours([r, g, b]: [u8; 3]) -> [u8; 3] {
    /// What is added so that the whole is rounded.
    const HALF: i32 = 1 << 15;
    /// (A little less than a half more, so that none is 256.)
    const MIDDLE: i32 = (128 << 16) + HALF - 1;
    let sum = |by: [i32; 3], more: i32| {
        let own = i32::from(r).wrapping_mul(by[0]).wrapping_add(i32::from(g).wrapping_mul(by[1]));
        let own = own.wrapping_add(i32::from(b).wrapping_mul(by[2])).wrapping_add(more);
        // (All are from 0 to 255 now.)
        own.to_le_bytes()[2]
    };
    [
        sum([19_595, 38_470, 7471], HALF),
        sum([-11_059, -21_709, 32_768], MIDDLE),
        sum([32_768, -27_439, -5329], MIDDLE),
    ]
}

/// Repeats the last sample up to the end.
fn fill(line: &mut [u8], from: usize) {
    let last = from.checked_sub(1).and_then(|at| line.get(at)).copied().unwrap_or(0);
    line.iter_mut().skip(from).for_each(|to| *to = last);
}

/// Makes half as many of a line: two that are beside each other together.
fn half_across(line: &[u8], to: &mut [u8]) {
    for (at, (to, own)) in (0..usize::MAX).zip(to.iter_mut().zip(line.as_chunks::<2>().0)) {
        // (Rounded up and down in turn, so that the whole does not become brighter.)
        let more = u16::from(at & 1 == 1);
        let sum = u16::from(own[0]).wrapping_add(own[1].into()).wrapping_add(more);
        *to = sum.wrapping_shr(1).to_le_bytes()[0];
    }
}

/// Makes a quarter as many of two lines.
fn half(one: &[u8], two: &[u8], to: &mut [u8]) {
    let pairs = one.as_chunks::<2>().0.iter().zip(two.as_chunks::<2>().0);
    for (at, (to, (one, two))) in (0..usize::MAX).zip(to.iter_mut().zip(pairs)) {
        let more = if at & 1 == 1 { 2u16 } else { 1 };
        let sum = [one[0], one[1], two[0], two[1]];
        let sum = sum.iter().fold(more, |sum, own| sum.wrapping_add((*own).into()));
        *to = sum.wrapping_shr(2).to_le_bytes()[0];
    }
}

/// Makes the parts of a picture, each in blocks of waves.
pub(crate) fn parts(
    samples: &[u8],
    (wide, high): (usize, usize),
    count: usize,
    ways: Colours,
    tables: &[Table; 2],
) -> Result<Vec<Part>, Error> {
    let (across, down) = match ways {
        _ if count == 1 => (1usize, 1usize),
        Colours::Full => (1, 1),
        Colours::HalfAcross => (2, 1),
        Colours::Half => (2, 2),
    };
    let (step, lines) = (across.saturating_mul(8), down.saturating_mul(8));
    let pieces = (wide.div_ceil(step.max(1)), high.div_ceil(lines.max(1)));
    let whole = pieces.0.checked_mul(step).ok_or(Error::BadSize)?;
    let mut parts = Vec::new();
    reserve(&mut parts, count)?;
    for at in 0..count {
        let (a, d) = if at == 0 { (across, down) } else { (1, 1) };
        // How large it is in samples, rounded up (A.1.1), and then in blocks.
        let seen = |all: usize, own: usize, most: usize| {
            all.saturating_mul(own).div_ceil(most.max(1)).div_ceil(8)
        };
        let blocks_wide = pieces.0.saturating_mul(a);
        let all = blocks_wide.saturating_mul(pieces.1).saturating_mul(d);
        let mut blocks = Vec::new();
        reserve(&mut blocks, all)?;
        let seen = (seen(wide, a, across), seen(high, d, down));
        parts.push(Part { across: a, down: d, wide: blocks_wide, seen, blocks });
    }
    let mut full = [Lines::new(whole)?, Lines::new(whole)?, Lines::new(whole)?];
    let mut small = Lines::new(whole)?;
    let size = wide.saturating_mul(count).max(1);
    for piece in 0..pieces.1 {
        for at in 0..lines {
            // (Below the picture its last line goes on.)
            let y = piece.saturating_mul(lines).saturating_add(at).min(high.saturating_sub(1));
            let from = y.saturating_mul(size);
            let own = samples.get(from..from.saturating_add(size)).unwrap_or_default();
            let [light, blue, red] = full.each_mut().map(|own| own.line(at));
            if count == MOST {
                let to = light.iter_mut().zip(blue.iter_mut()).zip(red.iter_mut());
                for (((y, b), r), own) in to.zip(own.as_chunks::<3>().0) {
                    [*y, *b, *r] = colours(*own);
                }
                fill(blue, wide);
                fill(red, wide);
            } else {
                light.iter_mut().zip(own).for_each(|(to, own)| *to = *own);
            }
            fill(light, wide);
        }
        for (at, part) in (0..usize::MAX).zip(parts.iter_mut()) {
            let Some(own) = full.get(at) else { break };
            let table = if at == 0 { &tables[0] } else { &tables[1] };
            if at == 0 || ways == Colours::Full {
                blocks(own, part, table);
                continue;
            }
            for y in 0..8usize {
                let mut lines = own.own.chunks_exact(whole.max(1)).skip(y.saturating_mul(down));
                let one = lines.next().unwrap_or_default();
                let to = small.line(y);
                match ways {
                    Colours::Half => half(one, lines.next().unwrap_or_default(), to),
                    Colours::HalfAcross | Colours::Full => half_across(one, to),
                }
            }
            blocks(&small, part, table);
        }
    }
    Ok(parts)
}

/// Makes blocks of the lines of a piece. (There is room for them.)
fn blocks(lines: &Lines, part: &mut Part, table: &Table) {
    for eight in lines.own.chunks_exact(lines.wide.saturating_mul(8).max(1)).take(part.down) {
        for at in 0..part.wide {
            let mut own = [[0u8; 8]; 8];
            for (to, line) in own.iter_mut().zip(eight.chunks_exact(lines.wide.max(1))) {
                *to = line.as_chunks::<8>().0.get(at).copied().unwrap_or_default();
            }
            if part.blocks.len() < part.blocks.capacity() {
                part.blocks.push(waves(&own, table));
            }
        }
    }
}
