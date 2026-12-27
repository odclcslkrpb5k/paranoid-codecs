//! From the 8, 12 or 16 kHz of speech to 48 kHz, as the reference does it: twice as many samples by two chains of all-pass filters, and those
//! between them by one of twelve filters of 8 samples.

use crate::lots::BETWEEN;
use crate::voice::CopyFrom;
use crate::whole::{clip, round, times_half};

/// Thousands of samples a second that it makes.
const TO: usize = 48;
/// Samples that a filter needs of before.
const BEFORE: usize = 8;
/// Milliseconds that are done at once: with each such block the places between samples begin anew.
const BLOCK: usize = 10;
/// Thousands of samples a second at the most, of speech.
const FAST: usize = 16;

/// One channel's.
#[derive(Clone, Debug)]
pub(crate) struct Rise {
    rate: usize,
    /// Samples by which the sound is late: with these all rates are as late as each other.
    late: usize,
    kept: [i32; FAST],
    chains: [[i32; 3]; 2],
    before: [i32; BEFORE],
    /// How far apart the new samples are, in 1/65536 of the doubled ones.
    step: usize,
}

impl Rise {
    pub(crate) fn new(rate: usize) -> Self {
        let step = rate.wrapping_mul(2 << 16).div_ceil(TO);
        let late = match rate {
            8 => 0,
            12 => 4,
            _ => 7,
        };
        Self { rate, late, kept: [0; FAST], chains: [[0; 3]; 2], before: [0; BEFORE], step }
    }

    /// Makes samples of 48 kHz.
    pub(crate) fn make(&mut self, from: &[i32], to: &mut [i32]) {
        // (The first millisecond is by itself, with what was kept.)
        let own = self.rate.saturating_sub(self.late);
        let (first, rest) = from.split_at_checked(own).unwrap_or_default();
        self.kept.get_mut(self.late..).unwrap_or_default().copy_from(first);
        let (start, to) = to.split_at_mut_checked(TO).unwrap_or_default();
        let kept = self.kept;
        self.block(kept.get(..self.rate).unwrap_or_default(), start);
        let (rest, end) =
            rest.split_at_checked(rest.len().saturating_sub(self.late)).unwrap_or_default();
        let each = self.rate.saturating_mul(BLOCK).max(1);
        for (from, to) in rest.chunks(each).zip(to.chunks_mut(TO * BLOCK)) {
            self.block(from, to);
        }
        self.kept.copy_from(end);
    }

    fn block(&mut self, from: &[i32], to: &mut [i32]) {
        let mut twice = [0i32; BEFORE + 2 * FAST * BLOCK];
        twice.copy_from(&self.before);
        let pairs = twice.get_mut(BEFORE..).unwrap_or_default().as_chunks_mut::<2>().0;
        for (to, own) in pairs.iter_mut().zip(from) {
            *to = self.double(*own);
        }
        let mut at = 0usize;
        for to in to {
            let part = (at & 0xffff).wrapping_mul(12) >> 16;
            let own = twice.get(at >> 16..).unwrap_or_default().first_chunk::<BEFORE>();
            let (Some(own), Some(low), Some(high)) =
                (own, BETWEEN.get(part), BETWEEN.get(11usize.wrapping_sub(part)))
            else {
                return;
            };
            let sum = own
                .iter()
                .zip(low.iter().chain(high.iter().rev()))
                .fold(0i32, |all, (own, by)| all.wrapping_add(own.wrapping_mul(*by)));
            *to = clip(round(sum, 15));
            at = at.wrapping_add(self.step);
        }
        self.before.copy_from(twice.get(from.len().saturating_mul(2)..).unwrap_or_default());
    }

    /// Two samples for each.
    fn double(&mut self, own: i32) -> [i32; 2] {
        /// How far each all-pass filter turns, in 1/65536: of the third, less a whole one.
        const TURNS: [[i32; 3]; 2] = [[1746, 14_986, -26_453], [6854, 25_769, -9994]];
        let own = own.wrapping_shl(10);
        let [first, second] = &mut self.chains;
        [(first, &TURNS[0]), (second, &TURNS[1])].map(|(kept, turns)| {
            let mut now = own;
            for ((kept, turn), is_last) in kept.iter_mut().zip(turns).zip([false, false, true]) {
                let far = now.wrapping_sub(*kept);
                let mut part = times_half(far, *turn);
                if is_last {
                    part = part.wrapping_add(far);
                }
                let next = kept.wrapping_add(part);
                *kept = now.wrapping_add(part);
                now = next;
            }
            clip(round(now, 10))
        })
    }
}
