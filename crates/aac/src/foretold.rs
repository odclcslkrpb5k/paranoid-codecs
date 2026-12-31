//! High sounds of which a frame of USAC only tells in which way they follow from the low ones (ISO/IEC 23003-3, 7.5.6, "PVC"): from how loud
//! three groups of bands below them were lately.

use crate::banks::Slot;
use crate::bits::Bits;
use crate::foretold_numbers::{
    LEVELS_OF_EIGHT, LEVELS_OF_SIX, LONG_OF_EIGHT, LONG_OF_SIX, PARTS_OF_EIGHT, PARTS_OF_SIX,
    SHORT_OF_EIGHT, SHORT_OF_SIX,
};
use crate::transform::{real, single};

/// Times of a frame, each of which has levels of its own.
pub(crate) const TIMES: usize = 16;
/// Groups of low bands.
const LOWS: usize = 3;
/// Groups of high bands, at the most.
const HIGHS: usize = 8;
/// Times before a frame that count for its first one, at the most.
const PAST: usize = TIMES - 1;
/// What is not louder than this counts as [`QUIETEST`].
const QUIET: f32 = 0.1;
/// The least loudness, in dB.
const QUIETEST: f32 = -10.0;

/// The ways of a frame's times.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ways {
    /// There are six groups of high bands, not eight.
    is_six: bool,
    /// Only the last few times count.
    is_short: bool,
    numbers: [u8; TIMES],
}

impl Ways {
    /// Reads those of a kind, 1 or 2; `last` is the way of the time before.
    pub(crate) fn read(bits: &mut Bits<'_>, kind: u8, last: u8, is_alone: bool) -> Option<Self> {
        if !(1..=2).contains(&kind) {
            return None;
        }
        let how = bits.count(3);
        let mut own = Self { is_six: kind == 2, is_short: bits.flag(), numbers: [last; TIMES] };
        if how <= 3 {
            // (So many changes, each some times after the one before.)
            let is_same = !is_alone && bits.flag();
            if !is_same {
                own.numbers = [bits.small(7); TIMES];
            }
            let mut at = 0usize;
            for _ in 0..how {
                let size = match at {
                    0..7 => 4,
                    7..11 => 3,
                    11..13 => 2,
                    _ => 1,
                };
                at = at.saturating_add(bits.count(size)).saturating_add(1);
                let number = bits.small(7);
                if at > TIMES {
                    return None;
                }
                own.numbers.iter_mut().skip(at).for_each(|own| *own = number);
            }
            return Some(own);
        }
        // (Or it is said of each 8 times, or 4, or 2, or of every one, whether there is another way.)
        let step = TIMES.wrapping_shr(u32::try_from(how).ok()?.wrapping_sub(3));
        let mut number = last;
        let mut is_told = is_alone;
        for own in own.numbers.chunks_exact_mut(step.max(1)) {
            if is_told || bits.flag() {
                number = bits.small(7);
            }
            is_told = false;
            own.fill(number);
        }
        Some(own)
    }

    /// The way of the last time.
    pub(crate) fn last(&self) -> u8 {
        self.numbers[TIMES - 1]
    }

    /// How many bands are in a group of high ones, where a time has so many values.
    fn width(&self, step: usize) -> usize {
        let all = if self.is_six { 12usize } else { 8 };
        all.checked_div(step).unwrap_or(1).max(1)
    }
}

/// How loud groups of high bands are to be at a time, and how many bands are in each.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Levels {
    all: [f32; HIGHS],
    count: usize,
    width: usize,
}

impl Levels {
    /// Silence.
    const NEW: Self = Self { all: [0.0; HIGHS], count: 1, width: 1 };

    /// That of a band, counted from the first high one on: the last group has all that are left.
    pub(crate) fn of(&self, band: usize) -> f32 {
        let own = band.checked_div(self.width).unwrap_or(0).min(self.count.saturating_sub(1));
        self.all.get(own).copied().unwrap_or(0.0)
    }
}

/// How loud low bands were lately, in dB.
#[derive(Clone, Debug)]
pub(crate) struct Past {
    louds: [[f32; LOWS]; PAST],
    /// Where high sounds began, or 0 if the last frame was not told so.
    place: usize,
    /// The levels of the last time.
    pub(crate) last: Levels,
}

impl Past {
    pub(crate) const NEW: Self = Self { louds: [[0.0; LOWS]; PAST], place: 0, last: Levels::NEW };

    /// Whether the last frame was told so.
    pub(crate) fn is_on(&self) -> bool {
        self.place > 0
    }

    /// A frame is not told so.
    pub(crate) fn end(&mut self) {
        self.place = 0;
    }

    /// The levels of a frame's times, from the values of its bands on, each time having `step` of them; high sounds are from the band
    /// `first` on, and are made from the time `from` on.
    pub(crate) fn levels(
        &mut self,
        ways: &Ways,
        rows: &[Slot],
        step: usize,
        (first, from): (usize, usize),
    ) -> [Levels; TIMES] {
        let mut louds = [[QUIETEST; LOWS]; PAST + TIMES];
        for (to, own) in louds.iter_mut().zip(&self.louds) {
            *to = *own;
        }
        let width = HIGHS.checked_div(step).unwrap_or(1);
        let values = f32::from(u16::try_from(width.saturating_mul(step)).unwrap_or(1).max(1));
        for (to, rows) in louds.iter_mut().skip(PAST).zip(rows.chunks_exact(step.max(1))) {
            // (Groups that would begin below the first band are silent.)
            for (group, to) in (0..LOWS).zip(to) {
                let below = LOWS.saturating_sub(group).saturating_mul(width);
                let Some(start) = first.checked_sub(below) else { continue };
                let mut all = 0.0f32;
                for row in rows {
                    for own in row.iter().skip(start).take(width) {
                        all += own.0 * own.0 + own.1 * own.1;
                    }
                }
                let all = all / values;
                *to = if all > QUIET { 10.0 * all.log10() } else { QUIETEST };
            }
        }
        // (Where nothing is known of the times before, or other bands were meant, they were as the first is.)
        let place = first.saturating_mul(step);
        if place != self.place {
            let before = PAST.saturating_add(from);
            let own = louds.get(before).copied().unwrap_or([QUIETEST; LOWS]);
            louds.iter_mut().take(before).for_each(|to| *to = own);
        }
        self.place = place;
        for (to, own) in self.louds.iter_mut().zip(louds.iter().skip(TIMES)) {
            *to = *own;
        }
        let (windows, quarter): (&[f32], f32) = match (ways.is_six, ways.is_short) {
            (false, false) => (&LONG_OF_EIGHT, 1.0),
            (false, true) => (&SHORT_OF_EIGHT, 1.0),
            (true, false) => (&LONG_OF_SIX, 2.0),
            (true, true) => (&SHORT_OF_SIX, 2.0),
        };
        let width = ways.width(step);
        let mut all = [Levels { width, ..self.last }; TIMES];
        for ((to, number), end) in all.iter_mut().zip(ways.numbers).zip(TIMES..) {
            let mut smooth = [0.0f32; LOWS];
            for (own, by) in louds.iter().take(end).rev().zip(windows) {
                for (to, own) in smooth.iter_mut().zip(own) {
                    *to += own * by;
                }
            }
            *to = Self::of(ways.is_six, number, smooth, quarter);
            to.width = width;
        }
        self.last = all[TIMES - 1];
        all
    }

    /// The levels of a time by its way.
    fn of(is_six: bool, number: u8, lows: [f32; LOWS], by: f32) -> Levels {
        let (parts, levels, ends, count) = if is_six {
            (&PARTS_OF_SIX, &LEVELS_OF_SIX, [16, 52], 6)
        } else {
            (&PARTS_OF_EIGHT, &LEVELS_OF_EIGHT, [17, 68], 8)
        };
        let kind = usize::from(number >= ends[0]).wrapping_add(usize::from(number >= ends[1]));
        let mut own = Levels { all: [0.0; HIGHS], count, width: 1 };
        let levels = levels.get(usize::from(number)).copied().unwrap_or_default();
        let parts = parts.get(kind).copied().unwrap_or_default();
        for (to, level) in own.all.iter_mut().zip(levels) {
            *to = f32::from(level) * by / 2.0;
        }
        for ((part, low), scale) in parts.iter().zip(lows).zip([256.0, 256.0, 128.0]) {
            for (to, part) in own.all.iter_mut().zip(part) {
                *to += f32::from(*part) * by / scale * low;
            }
        }
        for own in &mut own.all {
            *own = single((f64::from(*own) / 10.0 * real(10).log2()).exp2());
        }
        own
    }
}
