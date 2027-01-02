//! What is done to pieces of the unpacked data, which was changed before packing so that it packs better. Copies are of the
//! data before this, so it is done at last.

use crate::{Error, Meter};

/// What is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum How {
    /// The bytes are in so many lots, each byte as its difference from the one before.
    Steps(usize),
    /// Calls of programs for x86, and perhaps jumps too, have the place that they lead to instead of how far it is. Their own
    /// place may begin at 0 again after 16 MB.
    Calls { jumps: bool, wraps: bool },
    /// The same for the calls of ARM.
    Arm,
    /// Three bytes for a point of a picture, each as its difference from what the ones around it are like. The first and the
    /// third are less than the second, which is at `first` and one.
    Picture { width: usize, first: usize },
    /// Samples of sound in so many lots, each as its difference from what the ones before it are like.
    Sound(usize),
}

/// A piece, and what is done to it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Filter {
    /// Where it begins in all that is unpacked.
    pub(crate) from: usize,
    pub(crate) len: usize,
    /// Where its file begins.
    pub(crate) base: usize,
    pub(crate) how: How,
}

/// Units for a byte, and for a filter.
const BYTE_WORK: u64 = 3;
const FILTER_WORK: u64 = 100;
/// Places in programs are taken as if all had this size.
const PROGRAM: u32 = 1 << 24;

/// Does all that is done to what is there, `data`. `before` is used again for each.
pub(crate) fn apply(data: &mut [u8], filters: &[Filter], meter: &mut Meter) -> Result<(), Error> {
    let mut before = Vec::new();
    for filter in filters {
        let end = filter.from.saturating_add(filter.len);
        // (Of what was not unpacked there is nothing to change.)
        let Some(own) = data.get_mut(filter.from..end) else { continue };
        meter.spend(1, FILTER_WORK)?;
        meter.spend(own.len(), BYTE_WORK)?;
        // Places are counted from the beginning of the file, of which only the lowest 32 bits matter.
        let [a, b, c, d, ..] =
            u64::try_from(filter.from.saturating_sub(filter.base)).unwrap_or(0).to_le_bytes();
        let at = u32::from_le_bytes([a, b, c, d]);
        match filter.how {
            How::Steps(lots) => steps(own, lots, &mut before)?,
            How::Calls { jumps, wraps } => calls(own, at, jumps, wraps),
            How::Arm => arm(own, at),
            How::Picture { width, first } => picture(own, width, first, &mut before)?,
            How::Sound(lots) => sound(own, lots, &mut before)?,
        }
    }
    Ok(())
}

fn keep(own: &[u8], before: &mut Vec<u8>) -> Result<(), Error> {
    before.clear();
    before.try_reserve(own.len()).map_err(|_e| Error::OutOfMemory)?;
    before.extend_from_slice(own);
    Ok(())
}

fn steps(own: &mut [u8], lots: usize, before: &mut Vec<u8>) -> Result<(), Error> {
    keep(own, before)?;
    let mut from = before.iter();
    // (More lots than bytes are as many.)
    for lot in 0..lots.min(own.len()) {
        let mut last = 0u8;
        for to in own.iter_mut().skip(lot).step_by(lots.max(1)) {
            last = last.wrapping_sub(from.next().copied().unwrap_or(0));
            *to = last;
        }
    }
    Ok(())
}

fn calls(own: &mut [u8], at: u32, jumps: bool, wraps: bool) {
    let mut rest = own;
    let mut at = at;
    while let Some(([op, place @ ..], _)) = rest.split_first_chunk_mut::<5>() {
        at = at.wrapping_add(1);
        let mut step = 1;
        if *op == 0xE8 || jumps && *op == 0xE9 {
            let own = u32::from_le_bytes(*place);
            let here = if wraps { at % PROGRAM } else { at };
            if own < PROGRAM {
                *place = own.wrapping_sub(here).to_le_bytes();
            } else if own > i32::MAX.unsigned_abs()
                && own.wrapping_add(here) <= i32::MAX.unsigned_abs()
            {
                *place = own.wrapping_add(PROGRAM).to_le_bytes();
            }
            at = at.wrapping_add(4);
            step = 5;
        }
        rest = rest.get_mut(step..).unwrap_or_default();
    }
}

fn arm(own: &mut [u8], at: u32) {
    for (word, place) in own.as_chunks_mut::<4>().0.iter_mut().zip(0..u32::MAX) {
        let [a, b, c, op] = *word;
        if op == 0xEB {
            let own = u32::from_le_bytes([a, b, c, 0]);
            let here = at.wrapping_add(place.wrapping_mul(4)) / 4;
            let [a, b, c, _] = own.wrapping_sub(here).to_le_bytes();
            *word = [a, b, c, op];
        }
    }
}

fn picture(own: &mut [u8], width: usize, first: usize, before: &mut Vec<u8>) -> Result<(), Error> {
    keep(own, before)?;
    let mut from = before.iter();
    for lot in 0..3 {
        let mut last = 0u8;
        for at in (lot..own.len()).step_by(3) {
            // (Above it, and left of that.)
            let corner = at.checked_sub(width);
            let old = |more: usize| {
                corner.and_then(|corner| own.get(corner.saturating_add(more))).copied()
            };
            if let (Some(corner), Some(above)) = (old(0), old(3)) {
                let left = i16::from(above).wrapping_sub(corner.into());
                let up = i16::from(last).wrapping_sub(corner.into());
                let both = left.wrapping_add(up).unsigned_abs();
                let (left, up) = (left.unsigned_abs(), up.unsigned_abs());
                if left > up || left > both {
                    last = if up <= both { above } else { corner };
                }
            }
            last = last.wrapping_sub(from.next().copied().unwrap_or(0));
            if let Some(to) = own.get_mut(at) {
                *to = last;
            }
        }
    }
    for point in own.get_mut(first..).unwrap_or_default().as_chunks_mut::<3>().0 {
        let [a, b, c] = point;
        *a = a.wrapping_add(*b);
        *c = c.wrapping_add(*b);
    }
    Ok(())
}

/// How the next sample is foreseen: from the last one, and from three differences with a weight for each.
#[derive(Debug, Default)]
struct Foreseen {
    weights: [i32; 3],
    steps: [i32; 3],
    /// How far off it was without a change, and with each weight one less and one more.
    off: [u32; 7],
    last: u8,
    step: i32,
    count: u8,
}

/// Weights are between about these, and are looked at again after so many samples.
const MOST_WEIGHT: i32 = 16;
const PERIOD: u8 = 32;

impl Foreseen {
    fn next(&mut self, own: u8) -> u8 {
        let [a, b, _] = self.steps;
        self.steps = [self.step, self.step.wrapping_sub(a), b];
        let mut sum = i32::from(self.last).wrapping_mul(8);
        for (weight, step) in self.weights.iter().zip(self.steps) {
            sum = sum.wrapping_add(weight.wrapping_mul(step));
        }
        let [sum, ..] = sum.wrapping_shr(3).to_le_bytes();
        let out = sum.wrapping_sub(own);
        let error = i32::from(own.cast_signed()).wrapping_mul(8);
        let [a, b, c] = self.steps;
        for (off, more) in self.off.iter_mut().zip([
            0,
            a.wrapping_neg(),
            a,
            b.wrapping_neg(),
            b,
            c.wrapping_neg(),
            c,
        ]) {
            *off = off.wrapping_add(error.wrapping_add(more).unsigned_abs());
        }
        self.step = out.wrapping_sub(self.last).cast_signed().into();
        self.last = out;
        if self.count == 0 {
            self.learn();
            self.count = PERIOD;
        }
        self.count = self.count.wrapping_sub(1);
        out
    }

    /// Changes the weight by which it would have been the least off.
    fn learn(&mut self) {
        let [mut least, rest @ ..] = std::mem::take(&mut self.off);
        let mut best = None;
        for ((weight, pair), _) in (0..usize::MAX).zip(rest.as_chunks::<2>().0).zip(self.weights) {
            for (&off, is_more) in pair.iter().zip([false, true]) {
                if off < least {
                    least = off;
                    best = Some((weight, is_more));
                }
            }
        }
        let Some((at, is_more)) = best else { return };
        let Some(weight) = self.weights.get_mut(at) else { return };
        if is_more && *weight < MOST_WEIGHT {
            *weight = weight.wrapping_add(1);
        } else if !is_more && *weight >= -MOST_WEIGHT {
            *weight = weight.wrapping_sub(1);
        }
    }
}

fn sound(own: &mut [u8], lots: usize, before: &mut Vec<u8>) -> Result<(), Error> {
    keep(own, before)?;
    let mut from = before.iter();
    for lot in 0..lots.min(own.len()) {
        let mut foreseen = Foreseen::default();
        for to in own.iter_mut().skip(lot).step_by(lots.max(1)) {
            *to = foreseen.next(from.next().copied().unwrap_or(0));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Filter, How, apply};
    use crate::Meter;
    use paranoid_inflate::crc32;

    fn meter() -> Meter {
        Meter { allowed: u64::MAX, spent: 0 }
    }

    /// Pieces of noise and of small numbers by turns, as what libarchive's `execute_filter_rgb` and `execute_filter_audio`
    /// were given, and the checksums of what they made of it.
    #[test]
    fn pictures_and_sound_are_as_libarchive_has_them() {
        let mut state = 1u32;
        let from: Vec<u8> = (0..3000u32)
            .map(|at| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let own = (state >> 16).to_le_bytes()[0];
                if at / 500 % 2 == 1 { own } else { (own % 7).wrapping_sub(3) }
            })
            .collect();
        for (how, wanted) in
            [(How::Picture { width: 90, first: 0 }, 0x291F_2284), (How::Sound(2), 0x9457_3757)]
        {
            let mut own = from.clone();
            let filter = Filter { from: 0, len: own.len(), base: 0, how };
            apply(&mut own, &[filter], &mut meter()).unwrap();
            assert_eq!(crc32(&[&own]), wanted, "{how:?}");
        }
    }

    /// Calls and jumps, forwards and backwards, with and without an end after 16 MB, which changes what is there.
    #[test]
    fn places_become_steps() {
        let call = |op: u8, own: i32| [&[op][..], &own.to_le_bytes(), &[0]].concat();
        let data = [call(0xE8, 100), call(0xE9, 100), call(0xE8, -5), call(0xE8, 1 << 24)].concat();
        for (jumps, wraps, base, wanted) in [
            (false, true, 0, [99, 100, (1 << 24) - 5, 1 << 24]),
            (true, false, 0, [99, 93, (1 << 24) - 5, 1 << 24]),
        ] {
            let mut own = data.clone();
            let how = How::Calls { jumps, wraps };
            apply(&mut own, &[Filter { from: 0, len: 24, base, how }], &mut meter()).unwrap();
            let all: Vec<i32> = own
                .as_chunks::<6>()
                .0
                .iter()
                .map(|[_, a, b, c, d, _]| i32::from_le_bytes([*a, *b, *c, *d]))
                .collect();
            assert_eq!(all, wanted);
        }
    }

    /// What is not there is left out, and more lots than bytes do not take longer.
    #[test]
    fn filters_of_nothing_and_of_too_many_lots() {
        let mut own = [1, 2, 3, 4];
        let filter = |from, lots| Filter { from, len: 4, base: 0, how: How::Steps(lots) };
        apply(&mut own, &[filter(1, 1), filter(usize::MAX, 1)], &mut meter()).unwrap();
        assert_eq!(own, [1, 2, 3, 4]);
        apply(&mut own, &[filter(0, usize::MAX), filter(0, 0)], &mut meter()).unwrap();
        assert_eq!(own, [255, 254, 253, 252]);
    }
}
