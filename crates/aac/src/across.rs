//! Two channels of USAC of which one is mostly foretold from the other (ISO/IEC 23003-3, 7.7.2).

use crate::bits::Bits;
use crate::books::Books;
use crate::channel::{Info, Sequence, has};
use crate::coder_numbers::{LAST_BLOCK, OWN_BLOCK};
use crate::numbers::{Bands, SHORTS};
use crate::shape::{Shared, places};
use crate::transform::LONG;
use crate::voice::Voice;

/// Bands of a block at the most.
const BANDS: usize = 52;
/// What the numbers of [`OWN_BLOCK`] are parts of.
const WHOLE: f32 = 32_768.0;
/// One step of how much is foretold.
const STEP: f32 = 0.1;

/// How much of each band is foretold, in steps: from the other channel's waves, and from the other half of them.
type Steps = [[i16; BANDS]; 2];

/// What is kept of a pair from one frame to the next.
#[derive(Clone, Debug)]
pub(crate) struct Across {
    last: Steps,
    /// The last block of the frame before, of both channels, and how many waves it has.
    waves: [[f32; LONG]; 2],
    count: usize,
    was_steep: bool,
    was_short: bool,
}

/// How the second channel of a frame is foretold.
#[derive(Clone, Debug)]
pub(crate) struct Told {
    bands: Shared,
    steps: [Steps; SHORTS],
    /// The first is foretold of the second, so to speak: right is what left lacks.
    pub(crate) is_turned: bool,
    pub(crate) has_half: bool,
    pub(crate) has_last: bool,
}

impl Across {
    /// Before the first frame, and after one that is lost: nothing is known.
    pub(crate) const NEW: Self = Self {
        last: [[0; BANDS]; 2],
        waves: [[0.0; LONG]; 2],
        count: 0,
        was_steep: false,
        was_short: false,
    };

    /// Nothing is known of the frame before.
    pub(crate) fn forget(&mut self) {
        self.last = [[0; BANDS]; 2];
        self.count = 0;
    }

    /// Reads how a frame is foretold, whose blocks have so many bands. It stands alone if `is_alone`.
    pub(crate) fn read(
        &mut self,
        bits: &mut Bits<'_>,
        books: &Books,
        info: &Info,
        bands: usize,
        is_alone: bool,
    ) -> Option<Told> {
        // (Where blocks are of another length, the bands are others.)
        if is_alone || info.is_short() != self.was_short {
            self.last = [[0; BANDS]; 2];
        }
        let mut own = Told {
            bands: Shared::default(),
            steps: [[[0; BANDS]; 2]; SHORTS],
            is_turned: false,
            has_half: false,
            has_last: false,
        };
        let is_all = bits.flag();
        for ((_, _, _), own) in info.groups().zip(&mut own.bands) {
            *own = (0..bands.div_ceil(2)).fold(0, |all, at| {
                let two = if is_all || bits.flag() { 3u64 } else { 0 };
                all | two.wrapping_shl(u32::try_from(at.wrapping_mul(2)).unwrap_or(0))
            });
        }
        own.is_turned = bits.flag();
        own.has_half = bits.flag();
        own.has_last = own.has_half && !is_alone && bits.flag();
        let is_after_last = !is_alone && bits.flag();
        for (((_, _, _), told), steps) in info.groups().zip(own.bands).zip(&mut own.steps) {
            let mut before = [0i16; 2];
            for band in (0..bands).step_by(2) {
                if is_after_last {
                    before = self.last.map(|own| own.get(band).copied().unwrap_or(0));
                }
                if has(told, band) {
                    for own in before.iter_mut().take(if own.has_half { 2 } else { 1 }) {
                        let more = i16::try_from(books.steps.step(bits, 60)).ok()?;
                        *own = own.checked_sub(more)?;
                    }
                    if !own.has_half {
                        before[1] = 0;
                    }
                } else {
                    before = [0; 2];
                }
                for (steps, own) in steps.iter_mut().zip(before) {
                    for to in steps.iter_mut().skip(band).take(2) {
                        *to = own;
                    }
                }
            }
            self.last = *steps;
        }
        (!bits.is_over()).then_some(own)
    }

    /// Makes left and right of what was stored, for so many bands of each block.
    pub(crate) fn part(
        &self,
        told: &Told,
        left: &mut Voice,
        right: &mut Voice,
        bands: &Bands,
        count: usize,
    ) {
        let info = left.channel.info;
        let mut whole = [0.0f32; LONG];
        let sign = if told.is_turned { -1.0 } else { 1.0 };
        let each = |own: Each<'_>| {
            for ((group, block, blocks), told) in info.groups().zip(told.bands) {
                for block in block..block.saturating_add(blocks) {
                    for band in 0..count {
                        own(group, places(bands, band, block), band, has(told, band));
                    }
                }
            }
        };
        let (l, r) = (&mut left.channel.waves, &mut right.channel.waves);
        each(&mut |_, all, _, is_told| {
            let three = (whole.get_mut(all.clone()), l.get(all.clone()), r.get(all));
            let (Some(to), Some(l), Some(r)) = three else { return };
            for ((to, l), r) in to.iter_mut().zip(l).zip(r) {
                *to = if is_told { *l } else { (l + sign * r) * 0.5 };
            }
        });
        let mut half = [0.0f32; LONG];
        if told.has_half {
            self.halve(told, &info, &whole, sign, &mut half, bands.waves);
        }
        each(&mut |group, all, band, is_told| {
            if !is_told {
                return;
            }
            let by = told.steps.get(group).map_or([0; 2], |own| {
                own.each_ref().map(|own| own.get(band).copied().unwrap_or(0))
            });
            let [by, by_half] = by.map(|own| f32::from(own) * STEP);
            let three = (l.get_mut(all.clone()), r.get_mut(all.clone()), half.get(all));
            let (Some(l), Some(r), Some(half)) = three else { return };
            for ((l, r), half) in l.iter_mut().zip(r).zip(half) {
                let side = *r - by * *l - by_half * half;
                (*l, *r) = (*l + side, sign * (*l - side));
            }
        });
    }

    /// The other half of the waves that both channels have: that of sines, as near as it can be told of these and the block before.
    fn halve(
        &self,
        told: &Told,
        info: &Info,
        whole: &[f32; LONG],
        sign: f32,
        to: &mut [f32; LONG],
        count: usize,
    ) {
        let kind = match info.sequence {
            Sequence::Long | Sequence::Short => 0usize,
            Sequence::Start => 1,
            Sequence::Stop => 2,
            Sequence::Both => 3,
        };
        let shape = usize::from(self.was_steep).wrapping_mul(2) | usize::from(info.is_steep);
        let own = OWN_BLOCK.get(kind).and_then(|own| own.get(shape)).copied().unwrap_or_default();
        let last = LAST_BLOCK.get(usize::from(kind > 1));
        let last = last.and_then(|own| own.get(usize::from(self.was_steep))).copied();
        let last = last.unwrap_or_default().map(|own| f32::from(own) / WHOLE);
        let [a, b, c] = own.map(|own| f32::from(own) / WHOLE);
        let own = [a, b, c, 0.0, -c, -b, -a];
        let last = [last[0], last[1], last[2], last[3], last[2], last[1], last[0]];
        let mut before = [0.0f32; LONG];
        if told.has_last && self.count == count {
            let [left, right] = &self.waves;
            for ((to, l), r) in before.iter_mut().zip(left).zip(right) {
                *to = (l + sign * r) * 0.5;
            }
        }
        let mut before = before.get(..count).unwrap_or_default();
        let blocks = if info.is_short() { SHORTS } else { 1 };
        let all = whole.chunks_exact(count.max(1)).zip(to.chunks_exact_mut(count.max(1)));
        for (waves, to) in all.take(blocks) {
            around(waves, &own, 1.0, to);
            around(before, &last, -1.0, to);
            before = waves;
        }
    }

    /// Keeps what the next frame may need of this one.
    pub(crate) fn keep(&mut self, left: &Voice, right: &Voice, count: usize) {
        let info = left.channel.info;
        let first = if info.is_short() { count.saturating_mul(SHORTS - 1) } else { 0 };
        for (to, own) in self.waves.iter_mut().zip([left, right]) {
            for (to, own) in to.iter_mut().zip(own.channel.waves.iter().skip(first)).take(count) {
                *to = *own;
            }
        }
        self.count = count;
        self.was_steep = info.is_steep;
        self.was_short = info.is_short();
    }
}

/// What is done with each band of each block: its group, its waves' places, its number, and whether it is foretold.
type Each<'a> = &'a mut dyn FnMut(usize, std::ops::Range<usize>, usize, bool);

/// Adds to each number the sum of the seven around it, each by its own; those with even places times `even`. Beyond the ends is what lies
/// before them.
fn around(from: &[f32], by: &[f32; 7], even: f32, to: &mut [f32]) {
    /// How far the first of the seven is from the middle one.
    const SIDE: usize = 3;
    let mut wide = [0.0f32; LONG + 2 * SIDE];
    let ends = from.iter().take(SIDE).rev();
    let all = ends.chain(from).chain(from.iter().rev().take(SIDE));
    for (to, own) in wide.iter_mut().zip(all) {
        *to = *own;
    }
    let signs = [even, 1.0].into_iter().cycle();
    for ((at, to), sign) in (0..from.len()).zip(to).zip(signs) {
        let Some(own) = wide.get(at..).and_then(|own| own.first_chunk::<7>()) else { return };
        let sum: f32 = own.iter().zip(by).map(|(own, by)| own * by).sum();
        *to += sum * sign;
    }
}
