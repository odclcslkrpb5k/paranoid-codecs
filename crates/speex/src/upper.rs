//! The upper half of a wider sound: 4 to 8 kHz, or 8 to 16. Made of a filter, and of what the lower half has new or of shapes.

use crate::bits::Bits;
use crate::filter::{Chance, Join, TINY, between, fade, filter, loud, real, scaled, send, single};
use crate::tables;

/// Bits of a frame after the first four, by its kind.
pub(crate) const SIZES: [Option<usize>; 8] =
    [Some(0), Some(32), Some(108), Some(188), Some(348), None, None, None];
/// Lines of a frame.
const LINES: usize = 8;
/// How near lines are to each other at the most.
const NEAR: f32 = 0.05;
/// A 256th, as libspeex has it.
pub(crate) const BY_256: f64 = 0.003_906_2;
/// A 512th.
pub(crate) const BY_512: f64 = 0.001_953_1;
/// How loud the shapes of a quarter are, of how loud the lower half is, by four bits.
const LOUDS: [f32; 16] = [
    0.97979, 1.28384, 1.68223, 2.20426, 2.88829, 3.78458, 4.95900, 6.49787, 8.51428, 11.15642,
    14.61846, 19.15484, 25.09895, 32.88761, 43.09325, 56.46588,
];

/// Adds a row of numbers to lines, that is told by six bits.
pub(crate) fn add<const N: usize>(
    to: &mut [f32],
    rows: &[[i8; N]; 64],
    bits: &mut Bits<'_>,
    by: f64,
) {
    let row = rows.get(bits.get(6)).copied().unwrap_or([0; N]);
    for (to, own) in to.iter_mut().zip(row) {
        *to = single(f64::from(*to) + by * f64::from(own));
    }
}

/// The new sound of a quarter of 40 samples, by shapes.
fn shapes(bits: &mut Bits<'_>, kind: usize) -> [f32; 40] {
    if kind == 2 {
        return crate::narrow::shape(bits, &tables::UPPER_OF_32, 5);
    }
    let mut to = [0.0; 40];
    for to in to.as_chunks_mut::<8>().0 {
        let sign = if bits.flag() { -0.03125 } else { 0.03125 };
        let row = tables::UPPER_OF_128.get(bits.get(7)).copied().unwrap_or([0; 8]);
        *to = row.map(|own| sign * f32::from(own));
    }
    to
}

/// What the lower half has that the upper needs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lower<'a, const PART: usize> {
    pub(crate) sound: &'a [[f32; PART]; 4],
    /// What is new in it.
    pub(crate) new: &'a [[f32; PART]; 4],
    /// What the filter of each quarter leaves of the highest sounds.
    pub(crate) tops: [f32; 4],
    /// How loud each quarter is before its filter.
    pub(crate) louds: [f32; 4],
    /// Nobody speaks.
    pub(crate) is_still: bool,
}

/// An upper half, with so many samples in a quarter of a frame, and `BOTH` in one of the whole.
#[derive(Clone, Debug)]
pub(crate) struct Upper<const PART: usize, const BOTH: usize> {
    chance: Chance,
    lines: [f32; LINES],
    is_first: bool,
    filter: [f32; LINES],
    memory: [f32; LINES],
    /// What the filter is given next: it is a quarter late.
    own: [f32; PART],
    /// How loud the last frame was, for one that is missing.
    loud: f32,
    pub(crate) tops: [f32; 4],
    pub(crate) louds: [f32; 4],
    join: Join,
}

impl<const PART: usize, const BOTH: usize> Upper<PART, BOTH> {
    /// Before the first frame.
    pub(crate) const NEW: Self = Self {
        chance: Chance::NEW,
        lines: [0.0; LINES],
        is_first: true,
        filter: [0.0; LINES],
        memory: [0.0; LINES],
        own: [0.0; PART],
        loud: 0.0,
        tops: [0.0; 4],
        louds: [0.0; 4],
        join: Join::NEW,
    };

    /// It is the uppermost, of which there is less.
    const IS_LAST: bool = PART == 80;
    /// How much of what is new in the lower half is taken over, turned around.
    const FOLDED: f32 = if Self::IS_LAST { 0.7 } else { 0.9 };

    /// Makes the sound of a frame, and tells what is new in it. `None`: it cannot be read.
    pub(crate) fn frame(
        &mut self,
        bits: &mut Bits<'_>,
        lower: &Lower<'_, PART>,
        to: &mut [[f32; BOTH]; 4],
        new: &mut [[f32; BOTH]; 4],
    ) -> Option<()> {
        *new = [[0.0; BOTH]; 4];
        // (A frame need not have an upper half.)
        let kind = if bits.is_next() { bits.get(4) & 7 } else { 0 };
        if kind > if Self::IS_LAST { 1 } else { 4 } {
            return None;
        }
        if kind == 0 {
            if lower.is_still {
                self.missing(lower, to);
            } else {
                let mut own = [[TINY; PART]; 4];
                self.is_first = true;
                send(own.as_flattened_mut(), &self.filter, &mut self.memory);
                self.join(lower, &own, to);
            }
            return Some(());
        }
        let mut lines = [0.0; LINES];
        for (to, at) in lines.iter_mut().zip(0..LINES) {
            *to = 0.3125 * real(at) + 0.75;
        }
        add(&mut lines, &tables::UPPER, bits, BY_256);
        add(&mut lines, &tables::UPPER_FINER, bits, BY_512);
        if self.is_first {
            self.lines = lines;
        }
        let mut sum = 0.0;
        let mut high = [[0.0; PART]; 4];
        let of_lower = lower.new.iter().zip(lower.tops.into_iter().zip(lower.louds));
        let of_own = self.tops.iter_mut().zip(&mut self.louds);
        for ((quarter, (to, new)), ((folded, (below, loud_low)), (top, loud_own))) in
            (0..4).zip(high.iter_mut().zip(new)).zip(of_lower.zip(of_own))
        {
            let next = filter(&between(&self.lines, &lines, quarter, NEAR));
            // (Where both halves meet, one is to be as loud as the other.)
            let pairs = next.as_chunks::<2>().0;
            let here = pairs.iter().fold(1.0, |sum, [one, two]| sum + (two - one));
            *top = pairs.iter().fold(1.0, |sum, [one, two]| sum + (one + two));
            let ratio = single((f64::from(below) + 0.01) / (f64::from(here) + 0.01)).max(TINY);
            let mut own = [0.0; PART];
            if kind == 1 {
                let loud = single((0.125 * (f64::from(real(bits.get(5))) - 10.0)).exp()) / ratio;
                for ([one, two], [a, b]) in
                    own.as_chunks_mut::<2>().0.iter_mut().zip(folded.as_chunks::<2>().0)
                {
                    (*one, *two) = (Self::FOLDED * a * loud, -(Self::FOLDED * b * loud));
                }
            } else {
                let loud = scaled(0.8736, LOUDS.get(bits.get(4)).copied().unwrap_or(0.0));
                let loud = loud * loud_low / ratio;
                for (to, own) in own.iter_mut().zip(shapes(bits, kind)) {
                    *to = own * loud;
                }
                if kind == 4 {
                    let softer = 0.4 * loud;
                    for (to, own) in own.iter_mut().zip(shapes(bits, kind)) {
                        *to += own * softer;
                    }
                }
            }
            for ([to, _], own) in new.as_chunks_mut::<2>().0.iter_mut().zip(own) {
                *to = own;
            }
            *to = self.own;
            send(to, &self.filter, &mut self.memory);
            self.filter = next;
            self.own = own;
            *loud_own = loud(&own);
            sum += *loud_own * *loud_own / 4.0;
        }
        self.loud = single(f64::from(sum).sqrt());
        self.join(lower, &high, to);
        self.lines = lines;
        self.is_first = false;
        Some(())
    }

    /// Makes the sound of a frame that is missing: noise, softer and softer; or as loud as it was where nobody speaks.
    pub(crate) fn missing(&mut self, lower: &Lower<'_, PART>, to: &mut [[f32; BOTH]; 4]) {
        if !lower.is_still {
            fade(&mut self.filter, 0.99);
            self.loud *= 0.9;
        }
        self.is_first = true;
        let mut own = [[0.0; PART]; 4];
        own.as_flattened_mut().iter_mut().for_each(|own| *own = self.chance.next(self.loud));
        send(own.as_flattened_mut(), &self.filter, &mut self.memory);
        self.join(lower, &own, to);
    }

    fn join(
        &mut self,
        lower: &Lower<'_, PART>,
        high: &[[f32; PART]; 4],
        to: &mut [[f32; BOTH]; 4],
    ) {
        self.join.join(lower.sound.as_flattened(), high.as_flattened(), to.as_flattened_mut());
    }
}
