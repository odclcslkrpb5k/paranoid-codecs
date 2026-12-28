//! Slices of a picture: up to eight macroblocks in a row (§7).

use crate::header::Header;
use paranoid_dct::fine;

/// Numbers of the largest slice's brightness: eight macroblocks of four blocks.
const NUMBERS: usize = 8 * 4 * 64;

/// Codes as they are made for small numbers and for large ones (§7.1.1.1): for how many zeros at the most they are of the first
/// kind, and how many bits follow the 1 then; and how many at least in the second.
type Book = (u32, u32, u32);

/// For the difference of a first number to the last one, by the size of the last difference (table 9).
const FIRSTS: [Book; 4] = [(0, 0, 1), (0, 1, 2), (1, 2, 3), (0, 3, 4)];
/// For the very first number.
const START: Book = (0, 5, 6);
/// For how many noughts come before a number, by how many came before the last (table 10).
const RUNS: [Book; 16] = [
    (2, 0, 1),
    (2, 0, 1),
    (1, 0, 1),
    (1, 0, 1),
    (0, 0, 1),
    (1, 1, 2),
    (1, 1, 2),
    (1, 1, 2),
    (1, 1, 2),
    (0, 1, 2),
    (0, 1, 2),
    (0, 1, 2),
    (0, 1, 2),
    (0, 1, 2),
    (0, 1, 2),
    (0, 2, 3),
];
/// For the size of a number, less one, by that of the last (table 11).
const LEVELS: [Book; 9] = [
    (2, 0, 2),
    (1, 0, 1),
    (2, 0, 1),
    (0, 0, 1),
    (0, 1, 2),
    (0, 1, 2),
    (0, 1, 2),
    (0, 1, 2),
    (0, 2, 3),
];

/// Data that says what cannot be.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Broken;

/// Reads bits, the highest of a byte first. After the end come noughts.
#[derive(Clone, Copy, Debug)]
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    /// The next 32.
    #[inline]
    fn next(&self) -> u32 {
        let rest = self.data.get(self.at.wrapping_shr(3)..).unwrap_or_default();
        let own = match rest.first_chunk::<8>() {
            Some(own) => u64::from_be_bytes(*own),
            None => last(rest),
        };
        let own = own.wrapping_shl(u32::try_from(self.at & 7).unwrap_or(0)).wrapping_shr(32);
        u32::try_from(own).unwrap_or(0)
    }

    #[inline]
    fn skip(&mut self, bits: u32) {
        self.at = self.at.saturating_add(usize::try_from(bits).unwrap_or(0));
    }

    fn read(&mut self, bits: u32) -> u32 {
        let own = self.next().wrapping_shr(32u32.wrapping_sub(bits));
        self.skip(bits);
        own
    }

    fn left(&self) -> usize {
        self.data.len().saturating_mul(8).saturating_sub(self.at)
    }

    fn is_over(&self) -> bool {
        self.at > self.data.len().saturating_mul(8)
    }

    /// Whether there is nothing but some noughts (§4.3, `endOfData`).
    #[inline]
    fn ends(&self) -> bool {
        self.left() < 32 && self.next() == 0
    }

    #[inline]
    fn code(&mut self, (last, small, large): Book) -> Result<i32, Broken> {
        let next = self.next();
        let zeros = next.leading_zeros();
        let more = zeros.wrapping_sub(last).wrapping_sub(1);
        let (long, off) = if zeros <= last {
            // (So many times 2 to `small`, and the rest.)
            let off = 1u32.wrapping_shl(small).wrapping_sub(zeros.wrapping_shl(small));
            (zeros.wrapping_add(1).wrapping_add(small), off)
        } else {
            let off =
                1u32.wrapping_shl(large).wrapping_sub(last.wrapping_add(1).wrapping_shl(small));
            (zeros.wrapping_add(more).wrapping_add(1).wrapping_add(large), off)
        };
        if long > 32 {
            return Err(Broken);
        }
        self.skip(long);
        let own = next.wrapping_shr(32u32.wrapping_sub(long)).wrapping_sub(off);
        i32::try_from(own).map_err(|_large| Broken)
    }
}

/// The last bytes, fewer than 8, and then noughts.
#[cold]
fn last(rest: &[u8]) -> u64 {
    let mut eight = [0; 8];
    for (to, from) in eight.iter_mut().zip(rest) {
        *to = *from;
    }
    u64::from_be_bytes(eight)
}

/// 0, -1, 1, -2, 2 and so on (table 8).
#[inline]
fn signed(own: i32) -> i32 {
    own.wrapping_shr(1) ^ (own & 1).wrapping_neg()
}

/// Where a slice's samples go in a plane, and how: the first line, and how far it is to the next.
#[derive(Debug)]
pub(crate) struct Goal<'a> {
    pub(crate) samples: &'a mut [u16],
    pub(crate) step: usize,
    /// How many samples and lines there are from here on: fewer than the slice has at the right and at the bottom.
    pub(crate) wide: usize,
    pub(crate) high: usize,
}

/// Where the blocks of a macroblock are, in blocks to the right and down.
type Places = &'static [(usize, usize)];
const LIGHT: Places = &[(0, 0), (1, 0), (0, 1), (1, 1)];
/// Colour of half the width: one under the other.
const HALF: Places = &[(0, 0), (0, 1)];
/// And of all of it (figure 8): these go down first.
const FULL: Places = &[(0, 0), (0, 1), (1, 0), (1, 1)];

/// The numbers of blocks of a slice, of one plane.
#[derive(Debug)]
struct Numbers {
    own: [i32; NUMBERS],
    /// Whether each block has any but its first.
    has_more: [bool; NUMBERS / 64],
}

impl Numbers {
    /// Reads those of so many blocks, a power of two, and multiplies them: in eighths of what the transform wants.
    fn read(
        &mut self,
        data: &[u8],
        blocks: usize,
        (scan, weights): (&[u8; 64], &[i32; 64]),
    ) -> Result<(), Broken> {
        let mut bits = Bits { data, at: 0 };
        let shift = blocks.max(1).ilog2();
        let mut put = |at: usize, own: i32| {
            let place = usize::from(*scan.get(at.wrapping_shr(shift))?);
            let block = at & blocks.wrapping_sub(1);
            if place > 0 {
                *self.has_more.get_mut(block)? = true;
            }
            // (What is larger cannot be: the transform wants 12 bits.)
            let own = own.clamp(-0x7FFF, 0x7FFF).wrapping_mul(*weights.get(place)?);
            let to = block.wrapping_shl(6).wrapping_add(place);
            *self.own.get_mut(to)? = own.clamp(-0x7FFF, 0x7FFF);
            Some(())
        };
        let mut own = signed(bits.code(START)?);
        put(0, own).ok_or(Broken)?;
        let mut last = 3i32;
        for at in 1..blocks {
            let size = usize::try_from(last.wrapping_abs()).unwrap_or(0).min(3);
            let book = FIRSTS.get(size).copied().unwrap_or(START);
            let new = signed(bits.code(book)?);
            last = if last < 0 { new.wrapping_neg() } else { new };
            own = own.wrapping_add(last);
            put(at, own).ok_or(Broken)?;
        }
        let mut at = blocks;
        let (mut run, mut level) = (4usize, 1usize);
        while !bits.ends() {
            run = usize::try_from(bits.code(*RUNS.get(run.min(15)).ok_or(Broken)?)?).unwrap_or(0);
            let own = bits.code(*LEVELS.get(level.min(8)).ok_or(Broken)?)?;
            level = usize::try_from(own).unwrap_or(0);
            let own = own.wrapping_add(1);
            let is_less = bits.read(1) == 1;
            if bits.is_over() {
                return Err(Broken);
            }
            at = at.saturating_add(run);
            put(at, if is_less { own.wrapping_neg() } else { own }).ok_or(Broken)?;
            at = at.saturating_add(1);
        }
        if bits.is_over() { Err(Broken) } else { Ok(()) }
    }

    /// Makes samples of them.
    fn show(&self, places: Places, blocks: usize, bits: u32, to: &mut Goal<'_>) {
        let across = if places.len() > 2 { 2 } else { 1 };
        let all = self.own.as_chunks::<64>().0.iter().zip(self.has_more).take(blocks);
        for ((own, has_more), block) in all.zip(0..usize::MAX) {
            let within = block.checked_rem(places.len()).and_then(|own| places.get(own));
            let (x, y) = within.copied().unwrap_or_default();
            let group = block.checked_div(places.len()).unwrap_or(0);
            let x = group.wrapping_mul(across).wrapping_add(x).wrapping_mul(8);
            let y = y.wrapping_mul(8);
            let (Some(wide), Some(high)) = (to.wide.checked_sub(x), to.high.checked_sub(y)) else {
                continue;
            };
            let samples = if has_more { fine::samples(own, bits) } else { fine::flat(own, bits) };
            let start = y.saturating_mul(to.step).saturating_add(x);
            let lines = to.samples.get_mut(start..).unwrap_or_default().chunks_mut(to.step.max(1));
            for (line, own) in lines.zip(&samples).take(high) {
                if let (Some(line), true) = (line.first_chunk_mut::<8>(), wide >= 8) {
                    *line = *own;
                    continue;
                }
                for (to, own) in line.iter_mut().zip(own).take(wide) {
                    *to = *own;
                }
            }
        }
    }
}

/// A slice of so many macroblocks: whether it is whole.
pub(crate) fn slice(
    header: &Header,
    data: &[u8],
    macroblocks: usize,
    planes: &mut [Goal<'_>; 3],
    alpha: Option<&mut Goal<'_>>,
) -> bool {
    all(header, data, macroblocks, planes, alpha).is_some_and(|own| own)
}

fn all(
    header: &Header,
    data: &[u8],
    macroblocks: usize,
    planes: &mut [Goal<'_>; 3],
    alpha: Option<&mut Goal<'_>>,
) -> Option<bool> {
    let &[own, index, y0, y1, cb0, cb1, ref rest @ ..] = data else { return None };
    let size = |high: u8, low: u8| usize::from(u16::from_be_bytes([high, low]));
    let mut parts = data.get(usize::from(own.wrapping_shr(3))..)?;
    let light = parts.split_off(..size(y0, y1))?;
    let blue = parts.split_off(..size(cb0, cb1))?;
    // (The size of the last is only told if there is something after it.)
    let red = match (rest, header.alpha > 0) {
        (&[cr0, cr1, ..], true) => parts.split_off(..size(cr0, cr1))?,
        _ => std::mem::take(&mut parts),
    };
    let step = i32::from(index).clamp(1, 224);
    let step = if step > 128 { step.wrapping_sub(96).wrapping_mul(4) } else { step };
    let mut is_whole = true;
    let (order, count) = if header.is_full { (FULL, 4) } else { (HALF, 2) };
    let all = [(light, LIGHT, 4), (blue, order, count), (red, order, count)];
    let [weights, others] = header.weights;
    let weights = [weights, others].map(|own| own.map(|own| i32::from(own).wrapping_mul(step)));
    let [light_weights, colour_weights] = &weights;
    let both = [light_weights, colour_weights, colour_weights];
    for (((data, order, count), weights), to) in all.into_iter().zip(both).zip(planes) {
        let mut numbers = Numbers { own: [0; NUMBERS], has_more: [false; NUMBERS / 64] };
        let blocks = macroblocks.saturating_mul(count);
        is_whole &= numbers.read(data, blocks, (header.scan(), weights)).is_ok();
        numbers.show(order, blocks, header.depth(), to);
    }
    if let Some(to) = alpha {
        is_whole &= read_alpha(parts, header.alpha > 1, macroblocks.saturating_mul(16), to).is_ok();
    }
    Some(is_whole)
}

/// How opaque each sample is: runs of the same, and differences between them (§7.1.2).
fn read_alpha(data: &[u8], is_16: bool, across: usize, to: &mut Goal<'_>) -> Result<(), Broken> {
    let mut bits = Bits { data, at: 0 };
    let (mask, small, large) = if is_16 { (0xFFFFu32, 7, 16) } else { (0xFF, 4, 8) };
    // (One less than nothing.)
    let mut own = mask;
    let mut left = 0u32;
    let (step, wide) = (to.step.max(1), to.wide);
    for line in to.samples.chunks_mut(step).take(to.high) {
        for x in 0..across {
            if left == 0 {
                let change = if bits.read(1) == 1 {
                    bits.read(large)
                } else {
                    let change = bits.read(small);
                    let size = change.wrapping_shr(1).wrapping_add(1);
                    if change & 1 == 1 { size.wrapping_neg() } else { size }
                };
                own = own.wrapping_add(change) & mask;
                left = 1;
                if bits.read(1) == 0 {
                    left = bits.read(4);
                    if left == 0 {
                        left = bits.read(11);
                    }
                    left = left.wrapping_add(1);
                }
                if bits.is_over() {
                    return Err(Broken);
                }
            }
            left = left.wrapping_sub(1);
            if let Some(to) = line.get_mut(x).filter(|_| x < wide) {
                *to = u16::try_from(own).unwrap_or(0);
            }
        }
    }
    Ok(())
}
