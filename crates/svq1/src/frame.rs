//! Pictures as they are kept, and the making of one out of its data.

use crate::bits::Bits;
use crate::codes::{CHANGES, Count, LIGHTS, MOTIONS, vectors};
use crate::head::{Kind, head};
use crate::moved::{View, block};
use crate::{Error, many};
use std::sync::atomic::{AtomicBool, Ordering};

/// What a sample is where nothing is known of it.
const GREY: u8 = 128;
/// The sizes of blocks, 0 being the smallest: each is half of the next.
const SIZES: [(usize, usize); 6] = [(4, 2), (4, 4), (8, 4), (8, 8), (16, 8), (16, 16)];
/// How many vectors there are to choose from each time, and how often there can be more.
const VECTORS: usize = 16;
const STAGES: usize = 6;
/// The samples of the largest block that has vectors, 8 by 8.
const LARGEST: usize = 64;
/// How many bytes the vectors of blocks of 4 by 2 are: 8 samples each. Those of every further size are twice as many.
const SMALLEST: usize = 8 * VECTORS * STAGES;
/// And those of all four sizes.
const HALF: usize = 15 * SMALLEST;
/// All vectors: first those for blocks that are made of nothing else, and then those for what is added; the smallest blocks first.
static BOOKS: &[u8; 2 * HALF] = include_bytes!("books.bin");

/// A plane as it is made and referred to: whole blocks of 16 by 16.
#[derive(Debug, Default)]
pub(crate) struct Plane {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) samples: Vec<u8>,
}

/// A picture.
#[derive(Debug, Default)]
pub(crate) struct Frame {
    pub(crate) planes: [Plane; 3],
}

/// How many samples a plane has across and down that are to be seen.
pub(crate) fn seen((width, height): (u32, u32), plane: usize) -> (usize, usize) {
    let of = |own: u32| {
        let own = usize::try_from(own).unwrap_or(0);
        if plane > 0 { own.div_ceil(4) } else { own }
    };
    (of(width), of(height))
}

/// And how many blocks of 16 by 16 it has.
pub(crate) fn blocks(size: (u32, u32), plane: usize) -> (usize, usize) {
    let (width, height) = seen(size, plane);
    (width.div_ceil(16), height.div_ceil(16))
}

impl Plane {
    /// One like that of an earlier picture, if there is such and it is as large; else grey.
    fn new((across, down): (usize, usize), past: Option<&Self>) -> Result<Self, Error> {
        let (width, height) = (across.saturating_mul(16), down.saturating_mul(16));
        let all = width.saturating_mul(height);
        let mut samples = Vec::new();
        samples.try_reserve_exact(all).map_err(|_e| Error::OutOfMemory)?;
        if let Some(past) = past.filter(|own| (own.width, own.height) == (width, height)) {
            samples.extend_from_slice(&past.samples);
        }
        samples.resize(all, GREY);
        Ok(Self { width, height, samples })
    }

    fn view(&self) -> View<'_> {
        View { data: &self.samples, width: self.width }
    }

    /// The rows from some place on.
    #[inline]
    fn rows(&mut self, (x, y): (usize, usize)) -> impl Iterator<Item = &mut [u8]> {
        let first = y.saturating_mul(self.width).saturating_add(x);
        self.samples.get_mut(first..).unwrap_or_default().chunks_mut(self.width.max(1))
    }
}

/// A motion, in halves of samples: to the right, and down.
type Motion = [i16; 2];

/// Motions of the blocks of 8 by 8 that those after them are expected to have too.
struct Before {
    /// Of the row above, and two more at its end that are never any.
    above: Vec<Motion>,
    /// Of the block on the left: the upper and the lower one.
    left: [Motion; 2],
}

impl Before {
    /// What a motion is expected to be: in the first row that on the left, and else the middle one of three.
    fn expect(row: usize, [left, above, right]: [Motion; 3]) -> Motion {
        if row == 0 {
            return left;
        }
        let middle = |a: i16, b: i16, c: i16| a.max(b).min(a.min(b).max(c));
        let all = |at: fn(Motion) -> i16| middle(at(left), at(above), at(right));
        [all(|[own, _]| own), all(|[_, own]| own)]
    }

    fn keep(&mut self, across: usize, [_, second, third, fourth]: [Motion; 4]) {
        for (to, own) in self.above.iter_mut().skip(across.saturating_mul(2)).zip([third, fourth]) {
            *to = own;
        }
        self.left = [second, fourth];
    }
}

/// Reads how far a motion is from the one expected, and gives it: from -32 to 31, in which it goes round.
fn motion(bits: &mut Bits<'_>, expected: Motion) -> Option<Motion> {
    let mut to = expected;
    for to in &mut to {
        if bits.next() >= 1 << 31 {
            // (As it was expected to be.)
            bits.skip(1);
        } else {
            let own = MOTIONS.read(bits)?;
            let own = if bits.flag() { own.wrapping_neg() } else { own };
            let sum = to.wrapping_add(own).wrapping_add(32) & 63;
            *to = sum.wrapping_sub(32);
        }
    }
    Some(to)
}

/// One block of 16 by 16, which may be cut in halves again and again: all of a size come before the next smaller ones. `is_added`: to what is there.
fn read(
    bits: &mut Bits<'_>,
    plane: &mut Plane,
    (x, y): (usize, usize),
    is_added: bool,
) -> Option<()> {
    let mut now = [(0u8, 0u8); 32];
    let mut count = 1usize;
    for size in (0..SIZES.len()).rev() {
        let (wide, high) = *SIZES.get(size)?;
        let mut next = [(0u8, 0u8); 32];
        let mut more = 0usize;
        for (right, below) in now.iter().take(count) {
            if size > 0 && bits.flag() {
                // (The sizes are, one after the other, cut across and down.)
                let (wide, high) = *SIZES.get(size.checked_sub(1)?)?;
                let (by_x, by_y) = if size & 1 == 1 { (0, high) } else { (wide, 0) };
                let second = (
                    right.wrapping_add(u8::try_from(by_x).ok()?),
                    below.wrapping_add(u8::try_from(by_y).ok()?),
                );
                for (to, own) in next.iter_mut().skip(more).zip([(*right, *below), second]) {
                    *to = own;
                }
                more = more.wrapping_add(2);
                continue;
            }
            let at = (x.wrapping_add((*right).into()), y.wrapping_add((*below).into()));
            one(bits, plane, at, (size, wide, high), is_added)?;
        }
        if bits.is_over() {
            return None;
        }
        (now, count) = (next, more);
    }
    Some(())
}

/// One that is not cut.
#[inline]
fn one(
    bits: &mut Bits<'_>,
    plane: &mut Plane,
    at: (usize, usize),
    (size, wide, high): (usize, usize, usize),
    is_added: bool,
) -> Option<()> {
    let count = vectors(bits, size, is_added)?;
    let light = match count {
        Count::Nothing if is_added => return Some(()),
        Count::Nothing => 0,
        Count::Of(_) if is_added => CHANGES.read(bits)?,
        Count::Of(_) => LIGHTS.read(bits)?,
    };
    let count = if let Count::Of(own) = count { own } else { 0 };
    if count == 0 {
        for row in plane.rows(at).take(high) {
            let row = row.get_mut(..wide)?;
            if is_added {
                for to in row {
                    *to = clipped(light.wrapping_add((*to).into()));
                }
            } else {
                row.fill(clipped(light));
            }
        }
        return Some(());
    }
    let mut sums = [light; LARGEST];
    let all = wide.wrapping_mul(high);
    // (Where those of this size begin: after 1, 3 or 7 times those of the smallest.)
    let sizes = all.wrapping_shr(3).wrapping_sub(1).wrapping_mul(SMALLEST);
    let first = sizes.wrapping_add(if is_added { HALF } else { 0 });
    for stage in 0..count {
        let own = usize::try_from(bits.read(4)).unwrap_or(0);
        let own = stage.wrapping_mul(VECTORS).wrapping_add(own).wrapping_mul(all);
        let own = BOOKS.get(first.wrapping_add(own)..)?.get(..all)?;
        for (to, own) in sums.iter_mut().zip(own) {
            *to = to.wrapping_add(own.cast_signed().into());
        }
    }
    let rows = plane.rows(at).take(high);
    if wide == 4 {
        put::<4>(rows, sums.as_chunks().0, is_added);
    } else {
        put::<8>(rows, sums.as_chunks().0, is_added);
    }
    Some(())
}

#[inline]
fn clipped(own: i16) -> u8 {
    u8::try_from(own.clamp(0, 255)).unwrap_or(0)
}

/// Puts rows of sums where they belong, or adds them to what is there.
#[inline]
fn put<'a, const N: usize>(
    rows: impl Iterator<Item = &'a mut [u8]>,
    sums: &[[i16; N]],
    is_added: bool,
) {
    for (row, sums) in rows.zip(sums) {
        let Some(row) = row.first_chunk_mut::<N>() else { continue };
        for (to, own) in row.iter_mut().zip(sums) {
            let before = if is_added { i16::from(*to) } else { 0 };
            *to = clipped(before.wrapping_add(*own));
        }
    }
}

/// A block of 16 by 16 of a picture that is made of another.
fn changed(
    bits: &mut Bits<'_>,
    (plane, past): (&mut Plane, View<'_>),
    (across, down): (usize, usize),
    before: &mut Before,
) -> Option<()> {
    let at = (across.wrapping_mul(16), down.wrapping_mul(16));
    if bits.flag() {
        // (Nothing changed: it is there already.)
        before.keep(across, [[0; 2]; 4]);
        return Some(());
    }
    if bits.flag() {
        let [above, _, right] = above(before, across)?;
        let own = motion(bits, Before::expect(down, [before.left[0], above, right]))?;
        before.keep(across, [own; 4]);
        move_to::<16>(plane, past, at, own)?;
        return read(bits, plane, at, true);
    }
    if bits.flag() {
        let [above, second, right] = above(before, across)?;
        let a = motion(bits, Before::expect(down, [before.left[0], above, right]))?;
        let b = motion(bits, Before::expect(down, [a, second, right]))?;
        let c = motion(bits, Before::expect(1, [before.left[1], a, b]))?;
        let d = motion(bits, Before::expect(1, [c, b, a]))?;
        before.keep(across, [a, b, c, d]);
        for ((right, below), own) in [(0, 0), (8, 0), (0, 8), (8, 8)].into_iter().zip([a, b, c, d])
        {
            let at = (at.0.wrapping_add(right), at.1.wrapping_add(below));
            move_to::<8>(plane, past, at, own)?;
        }
        return read(bits, plane, at, true);
    }
    before.keep(across, [[0; 2]; 4]);
    read(bits, plane, at, false)
}

/// The motions above a block: of its halves, and of what is right of them.
fn above(before: &Before, across: usize) -> Option<[Motion; 3]> {
    before.above.get(across.wrapping_mul(2)..)?.first_chunk().copied()
}

fn move_to<const N: usize>(
    plane: &mut Plane,
    past: View<'_>,
    at: (usize, usize),
    own: Motion,
) -> Option<()> {
    // A block that would come from outside of the picture, by whole blocks of 16, comes from its edge.
    let within = |own: i16, at: usize, all: usize| {
        let most = all.saturating_sub(N).saturating_sub(at).saturating_mul(2);
        let least = i16::try_from(at.saturating_mul(2)).unwrap_or(i16::MAX).wrapping_neg();
        own.max(least).min(i16::try_from(most).unwrap_or(i16::MAX))
    };
    let own = [within(own[0], at.0, plane.width), within(own[1], at.1, plane.height)];
    // (Nothing moved: it is there already.)
    if own != [0; 2] {
        let own = block::<N>(past, at, own)?;
        for (to, own) in plane.rows(at).zip(&own) {
            *to.first_chunk_mut::<N>()? = *own;
        }
    }
    Some(())
}

/// A picture out of its sample, of a size that is known. `past` is what it is made of. And whether all of it was there; where it ended early, or is none, it is
/// as the one before it, or grey.
pub(crate) fn make(
    size: (u32, u32),
    sample: &[u8],
    past: Option<&Frame>,
    stop: &AtomicBool,
) -> Result<(Frame, bool), Error> {
    let mut bits = Bits::new(sample);
    let kind = head(&mut bits)?.kind;
    let past = past.filter(|_| kind != Kind::Alone);
    let mut frame = Frame::default();
    let mut is_whole = kind == Kind::Alone || past.is_some();
    for (number, to) in (0usize..).zip(&mut frame.planes) {
        let (across, down) = blocks(size, number);
        let past = past.and_then(|own| own.planes.get(number));
        *to = Plane::new((across, down), past)?;
        let mut before = Before {
            above: many(across.saturating_mul(2).saturating_add(2), [0; 2])?,
            left: [[0; 2]; 2],
        };
        for y in 0..down {
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            before.left = [[0; 2]; 2];
            for x in 0..across {
                is_whole = is_whole
                    && if let Some(past) = past {
                        changed(&mut bits, (to, past.view()), (x, y), &mut before)
                    } else {
                        let at = (x.saturating_mul(16), y.saturating_mul(16));
                        read(&mut bits, to, at, false)
                    }
                    .is_some();
                if !is_whole {
                    break;
                }
            }
        }
    }
    Ok((frame, is_whole))
}
