//! Which bands high sounds are told in, and which low ones they are made of (ISO/IEC 14496-3, 4.6.18.3 and 4.6.18.6.3).

use crate::banks::{BANDS, LOW_BANDS};
use crate::bits::Bits;
use crate::transform::real;

/// Bands of high sound at the most.
pub(crate) const HIGH_BANDS: usize = 56;
/// Bands of its noise.
pub(crate) const NOISE_BANDS: usize = 5;
/// Times that low bands are used.
pub(crate) const PATCHES: usize = 6;
/// Borders between sounds that are stretched twice, three times and so on.
pub(crate) const CROSSES: usize = 6;
/// Parts in which it is seen to it that none is much too loud: all borders of coarse bands, and those of the patches.
pub(crate) const LIMITS: usize = HIGH_BANDS / 2 + PATCHES;

/// What a stream says from time to time of all its high sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Header {
    /// Steps of levels are of 3 dB, not half that.
    pub(crate) is_coarse: bool,
    pub(crate) scale: Scale,
    /// How many parts an octave has, by a number, and how much too loud one may be, by another.
    limiter_bands: u8,
    pub(crate) limiter_gains: usize,
    /// Each band has its own loudness taken, not those that are told together one.
    pub(crate) is_single: bool,
    /// Levels change at once.
    pub(crate) is_sudden: bool,
    pub(crate) copies: Copies,
    /// Frames tell only in which way high sounds follow from low ones: of two kinds, 1 or 2; 0 if they tell their levels.
    pub(crate) ways: u8,
}

/// How low bands are copied: USAC can have them made as loud as each other first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Copies {
    AsTheyAre,
    Even,
}

/// What its bands are made of: all begins anew if any changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Scale {
    start: usize,
    stop: usize,
    over: usize,
    octave: u8,
    is_wide: bool,
    noise: u8,
}

impl Header {
    pub(crate) fn read(bits: &mut Bits<'_>) -> Self {
        let is_coarse = bits.flag();
        let (start, stop, over) = (bits.count(4), bits.count(4), bits.count(3));
        bits.skip(2);
        Self { is_coarse, ..Self::rest(bits, start, stop).over(over) }
    }

    /// The same of USAC, as far as it is said for the whole stream (`SbrDfltHeader`).
    pub(crate) fn usual(bits: &mut Bits<'_>) -> Self {
        let (start, stop) = (bits.count(4), bits.count(4));
        Self::rest(bits, start, stop)
    }

    /// What a frame of USAC changes of the last header (`SbrInfo` and `SbrHeader`), one that stands alone saying all of it anew.
    pub(crate) fn next(
        bits: &mut Bits<'_>,
        usual: &Self,
        last: Option<&Self>,
        (is_alone, has_ways): (bool, bool),
    ) -> Option<Self> {
        let mut own = *last.unwrap_or(usual);
        if is_alone || bits.flag() {
            let is_other = is_alone || bits.flag();
            let (is_coarse, over) = (bits.flag(), bits.count(4));
            let copies = if bits.flag() { Copies::Even } else { Copies::AsTheyAre };
            let ways = if has_ways { bits.small(2) } else { 0 };
            if is_other {
                own = if bits.flag() { *usual } else { Self::usual(bits) };
            }
            own = Self { is_coarse, copies, ways, ..own.over(over) };
        } else if last.is_none() {
            return None;
        }
        Some(own)
    }

    /// The same, but for so many bands at its beginning.
    fn over(self, over: usize) -> Self {
        Self { scale: Scale { over, ..self.scale }, ..self }
    }

    fn rest(bits: &mut Bits<'_>, start: usize, stop: usize) -> Self {
        let (has_scale, has_limits) = (bits.flag(), bits.flag());
        let mut own = Self {
            is_coarse: false,
            scale: Scale { start, stop, over: 0, octave: 2, is_wide: true, noise: 2 },
            limiter_bands: 2,
            limiter_gains: 2,
            is_single: true,
            is_sudden: true,
            copies: Copies::AsTheyAre,
            ways: 0,
        };
        if has_scale {
            own.scale.octave = bits.small(2);
            own.scale.is_wide = bits.flag();
            own.scale.noise = bits.small(2);
        }
        if has_limits {
            own.limiter_bands = bits.small(2);
            own.limiter_gains = bits.count(2);
            own.is_single = bits.flag();
            own.is_sudden = bits.flag();
        }
        own
    }
}

/// Borders of bands, in bands of the bank.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Borders<const N: usize> {
    all: [u8; N],
    /// How many bands are between them.
    pub(crate) count: usize,
}

impl<const N: usize> Default for Borders<N> {
    fn default() -> Self {
        Self { all: [0; N], count: 0 }
    }
}

impl<const N: usize> Borders<N> {
    fn new(from: impl Iterator<Item = usize>) -> Option<Self> {
        let mut own = Self::default();
        let mut count = 0usize;
        for from in from {
            *own.all.get_mut(count)? = u8::try_from(from).ok()?;
            count = count.saturating_add(1);
        }
        own.count = count.checked_sub(1)?;
        Some(own)
    }

    pub(crate) fn at(&self, border: usize) -> usize {
        self.all.get(border).copied().map_or(0, usize::from)
    }

    pub(crate) fn first(&self) -> usize {
        self.at(0)
    }

    pub(crate) fn last(&self) -> usize {
        self.at(self.count)
    }

    fn borders(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.all.iter().take(self.count.saturating_add(1)).copied().map(usize::from)
    }

    /// The bands, each with its number.
    pub(crate) fn bands(&self) -> impl Iterator<Item = (usize, std::ops::Range<usize>)> + '_ {
        (0..self.count).map(|band| (band, self.at(band)..self.at(band.saturating_add(1))))
    }

    /// The band that a band of the bank is in.
    pub(crate) fn find(&self, band: usize) -> usize {
        self.borders().skip(1).take_while(|own| *own <= band).map(|_| 1usize).sum()
    }
}

/// Low bands that high ones are made of.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Patch {
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) count: usize,
}

/// Which high bands are low ones stretched twice, three times and so on, if they are not copies.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Crosses {
    /// Where each begins, from those of twice on; 0 where there is none.
    pub(crate) all: [u8; CROSSES],
    /// How often they are stretched at the most.
    pub(crate) most: usize,
}

impl Crosses {
    /// Those of some bands: each is at a border of them, if there is one near where low bands so many times as high end.
    fn new(
        coarse: &Borders<{ HIGH_BANDS + 1 }>,
        fine: &Borders<{ HIGH_BANDS + 1 }>,
        is_deep: bool,
    ) -> Self {
        let mut own = Self { all: [0; CROSSES], most: 4 };
        let below = |all: &Borders<{ HIGH_BANDS + 1 }>, high: usize| {
            all.borders().take_while(|own| *own <= high).last().unwrap_or(0)
        };
        let count = if is_deep { CROSSES } else { 4 };
        for (to, times) in own.all.iter_mut().zip(1usize..).take(count) {
            let high = coarse.first().saturating_mul(times);
            let border = below(coarse, high);
            let border = if high >= coarse.last() {
                own.most = times.min(4);
                coarse.last()
            } else if high.saturating_sub(border) <= 3 {
                border
            } else {
                below(fine, high)
            };
            *to = u8::try_from(border).unwrap_or(0);
            if high >= coarse.last() {
                break;
            }
        }
        own
    }

    /// The same as [`Patch`]es: of the last one it is not told where it begins, but where all end.
    fn patches(&self, is_deep: bool) -> [Patch; PATCHES] {
        let count = if is_deep { CROSSES } else { 4 };
        let mut own = [Patch::default(); PATCHES];
        let ends = self.all.iter().skip(1).take(count.saturating_sub(1));
        for (to, (from, _)) in
            own.iter_mut().zip(self.all.iter().zip(ends).filter(|own| *own.1 != 0))
        {
            *to = Patch { from: 0, to: usize::from(*from), count: 1 };
        }
        own
    }
}

/// All bands of a stream's high sound.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tables {
    /// Those that levels are told in: coarse and fine.
    pub(crate) coarse: Borders<{ HIGH_BANDS + 1 }>,
    pub(crate) fine: Borders<{ HIGH_BANDS + 1 }>,
    pub(crate) noise: Borders<{ NOISE_BANDS + 1 }>,
    pub(crate) limits: Borders<{ LIMITS + 1 }>,
    /// The same where high sounds are not copied but stretched.
    pub(crate) other_limits: Borders<{ LIMITS + 1 }>,
    pub(crate) crosses: Crosses,
    /// How many low bands there are to copy.
    pub(crate) low: usize,
    pub(crate) patches: [Patch; PATCHES],
}

/// Rounds a number that is not below 0.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::as_conversions,
    reason = "none is below 0 or above 200"
)]
fn round(own: f64) -> usize {
    (own + 0.5) as usize
}

/// The widths of so many bands that are each as many times as high as the one before, from the narrowest on.
fn widths(from: usize, to: usize, count: usize) -> Option<[usize; HIGH_BANDS]> {
    let mut own = [0; HIGH_BANDS];
    let all = own.get_mut(..count)?;
    let step = (real(to) / real(from.max(1))).ln() / real(count.max(1));
    let mut last = from;
    for (at, width) in (1usize..).zip(all.iter_mut()) {
        let next = round(real(from) * (step * real(at)).exp());
        *width = next.saturating_sub(last);
        last = next;
    }
    all.sort_unstable();
    Some(own)
}

/// How many bands there are to be between two, `octave` in each octave: an even number.
fn many(from: usize, to: usize, octave: f64) -> usize {
    let own = octave * (real(to) / real(from.max(1))).log2() / 2.0;
    round(own).saturating_mul(2)
}

/// Borders from one on, by the widths of the bands.
fn sums(from: usize, widths: &[usize]) -> impl Iterator<Item = usize> + '_ {
    let mut last = from;
    std::iter::once(from).chain(widths.iter().map(move |own| {
        last = last.saturating_add(*own);
        last
    }))
}

/// What the bands of a stream's high sound depend on.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Pitch {
    /// Samples a second in the end.
    pub(crate) rate: u32,
    /// It is a stream of USAC, whose rates count as the nearest of some that are usual.
    pub(crate) is_unified: bool,
    /// There are four times as many samples in the end, of 16 low bands.
    pub(crate) is_deep: bool,
}

/// The usual rates, each with the first that is too high for it (ISO/IEC 23003-3, 7.5.1).
const USUAL: [(u32, u32); 10] = [
    (18_783, 16_000),
    (23_004, 22_050),
    (27_713, 24_000),
    (35_777, 32_000),
    (42_000, 40_000),
    (46_009, 44_100),
    (55_426, 48_000),
    (75_132, 64_000),
    (92_017, 88_200),
    (u32::MAX, 96_000),
];

/// The starts of 40,000 samples a second, which only USAC has of its own.
const STARTS_OF_40: [i8; 16] = [-1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 13, 15, 17, 19];

/// How far each start that can be told is from the first, for each group of rates (4.6.18.3.2.1).
const STARTS: [(u32, [i8; 16]); 6] = [
    (16_000, [-8, -7, -6, -5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7]),
    (22_050, [-5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13]),
    (24_000, [-5, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16]),
    (32_000, [-6, -4, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16]),
    (64_000, [-4, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16, 20]),
    (u32::MAX, [-2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16, 20, 24]),
];

impl Scale {
    /// The first band and the one after the last, before some are left out at the beginning.
    fn ends(&self, pitch: Pitch) -> Option<(usize, usize)> {
        let rate = if pitch.is_deep { pitch.rate.wrapping_shr(1) } else { pitch.rate };
        let near = if pitch.is_unified { USUAL.iter().find(|own| rate < own.0)?.1 } else { rate };
        let (_, starts) = STARTS.iter().find(|own| near <= own.0)?;
        let starts = if pitch.is_unified && near == 40_000 { &STARTS_OF_40 } else { starts };
        // (Half of this is where high sounds begin at the least.)
        let lowest = |rate: u32| match rate {
            0..32_000 => 6000.0,
            32_000..64_000 => 8000.0,
            _ => 10_000.0,
        };
        let bands = if pitch.is_deep { 64.0 } else { 128.0 };
        let band = |own: f64, rate: u32| round(own * bands / f64::from(rate.max(1)));
        let first =
            band(lowest(near) / 2.0, near).checked_add_signed((*starts.get(self.start)?).into())?;
        let last = match self.stop {
            14 => first.saturating_mul(2),
            15 => first.saturating_mul(3),
            count => {
                let from = band(lowest(rate), rate);
                let own = widths(from, BANDS, STOPS)?;
                sums(from, own.get(..count)?).last()?
            }
        };
        let last = last.min(BANDS);
        let most = match rate {
            _ if pitch.is_deep => 56,
            0..=32_000 => 48,
            32_001..48_000 => 35,
            _ => 32,
        };
        (1..=most).contains(&last.checked_sub(first)?).then_some((first, last))
    }

    /// The finest borders of all (4.6.18.3.2.1).
    fn master(&self, pitch: Pitch) -> Option<Borders<{ HIGH_BANDS + 1 }>> {
        let own = self.borders(pitch)?;
        // (None but the last may be too wide to be copied from low bands, where those are few.)
        let most = own.first().saturating_sub(2);
        let is_wide = |(at, band): (usize, std::ops::Range<usize>)| {
            band.len() > most && at.saturating_add(1) < own.count
        };
        (!pitch.is_deep || !own.bands().any(is_wide)).then_some(own)
    }

    fn borders(&self, pitch: Pitch) -> Option<Borders<{ HIGH_BANDS + 1 }>> {
        let (first, last) = self.ends(pitch)?;
        if self.octave == 0 {
            let step = if self.is_wide { 2 } else { 1 };
            let count = last.saturating_sub(first);
            let count = if self.is_wide { round(real(count) / 4.0) } else { count.wrapping_shr(1) };
            let count = count.saturating_mul(2);
            let mut own = [step; HIGH_BANDS];
            let all = own.get_mut(..count).filter(|own| !own.is_empty())?;
            // (What is too much or too little is taken from the first ones, or given to the last.)
            let end = first.saturating_add(count.saturating_mul(step));
            for own in all.iter_mut().take(end.saturating_sub(last)) {
                *own = own.saturating_sub(1);
            }
            for own in all.iter_mut().rev().take(last.saturating_sub(end)) {
                *own = own.saturating_add(1);
            }
            return Borders::new(sums(first, all));
        }
        let octave = match self.octave {
            1 => 12u8,
            2 => 10,
            _ => 8,
        };
        // (No more in the lowest octave than it has bands.)
        let few = u8::try_from(first & !1).unwrap_or(octave);
        let octave = f64::from(if pitch.is_deep { octave.min(few) } else { octave });
        // (More than 2.2449 times as high: then the part that is more than an octave above has wider bands.)
        let is_far = last.saturating_mul(10_000) > first.saturating_mul(22_449);
        let middle = if is_far { first.saturating_mul(2) } else { last };
        let count = many(first, middle, octave);
        let low = widths(first, middle, count)?;
        let low = low.get(..count)?;
        if *low.first()? == 0 {
            return None;
        }
        if !is_far {
            return Borders::new(sums(first, low));
        }
        let count = many(middle, last, if self.is_wide { octave / 1.3 } else { octave });
        let mut high = widths(middle, last, count)?;
        let high = high.get_mut(..count)?;
        let widest = *low.last()?;
        let (narrow, wide) = (*high.first()?, *high.last()?);
        if let Some(more) = widest.checked_sub(narrow).filter(|own| *own > 0) {
            let more = more.min(wide.saturating_sub(narrow).wrapping_shr(1));
            *high.first_mut()? = narrow.saturating_add(more);
            *high.last_mut()? = wide.saturating_sub(more);
            high.sort_unstable();
        }
        if *high.first()? == 0 {
            return None;
        }
        Borders::new(sums(first, low).chain(sums(middle, high).skip(1)))
    }
}

/// Bands that the last one can be told by.
const STOPS: usize = 13;

impl Tables {
    /// Those that a header asks for.
    pub(crate) fn new(header: &Header, pitch: Pitch) -> Option<Self> {
        let master = header.scale.master(pitch)?;
        let most = if pitch.is_deep { LOW_BANDS / 2 } else { LOW_BANDS };
        let fine = Borders::new(master.borders().skip(header.scale.over))?;
        if fine.count == 0 || fine.first() > most {
            return None;
        }
        // (Every other border from the last on, and the first.)
        let odd = fine.count & 1;
        let coarse = fine.borders().enumerate().filter(|own| own.0 == 0 || own.0 & 1 == odd);
        let coarse = Borders::new(coarse.map(|own| own.1))?;
        let (first, last) = (fine.first(), fine.last());
        let octaves = (real(last) / real(first.max(1))).log2();
        let count = round(octaves * f64::from(header.scale.noise)).max(1);
        if count > NOISE_BANDS {
            return None;
        }
        let mut at = 0usize;
        let noise = (0..=count).map(|own| {
            if let Some(parts) =
                count.checked_sub(own).and_then(|own| own.checked_add(1)).filter(|_| own > 0)
            {
                at = at.saturating_add(
                    coarse.count.saturating_sub(at).checked_div(parts).unwrap_or(0),
                );
            }
            coarse.at(at)
        });
        let noise = Borders::new(noise)?;
        let patches = Self::patches(&master, first, last, pitch.rate)?;
        let limits = Self::limits(header.limiter_bands, &coarse, &patches)?;
        let crosses = Crosses::new(&coarse, &fine, pitch.is_deep);
        let borders = crosses.patches(pitch.is_deep);
        let other_limits = Self::limits(header.limiter_bands, &coarse, &borders)?;
        let low = master.first();
        Some(Self { coarse, fine, noise, limits, other_limits, crosses, low, patches })
    }

    pub(crate) fn steps(&self, is_fine: bool) -> &Borders<{ HIGH_BANDS + 1 }> {
        if is_fine { &self.fine } else { &self.coarse }
    }

    /// Which low bands high ones are made of (4.6.18.6.3): as high as there are any, as often as it takes.
    fn patches(
        master: &Borders<{ HIGH_BANDS + 1 }>,
        first: usize,
        last: usize,
        rate: u32,
    ) -> Option<[Patch; PATCHES]> {
        let low = master.first();
        // (16 kHz, or where the sound ends: what is above sounds alike wherever it is from.)
        let goal = round(2_048_000.0 / f64::from(rate.max(1)));
        let mut border =
            master.borders().take_while(|own| *own < goal).map(|_| 1usize).sum::<usize>();
        border = border.min(master.count);
        let mut own = [Patch::default(); PATCHES];
        let mut count = 0usize;
        let (mut most, mut to) = (low, first);
        // (Each goes on from the one before, or comes back to the last border; so there are few.)
        for _ in 0..=PATCHES.saturating_mul(2) {
            let mut at = border;
            let (mut end, mut odd);
            loop {
                end = master.at(at);
                odd = end.wrapping_add(low) & 1;
                if at == 0 || end <= low.saturating_add(most).saturating_sub(1).saturating_sub(odd)
                {
                    break;
                }
                at = at.saturating_sub(1);
            }
            let bands = end.saturating_sub(to);
            if bands > 0 {
                let from = low.checked_sub(odd)?.checked_sub(bands)?;
                *own.get_mut(count)? = Patch { from, to, count: bands };
                count = count.saturating_add(1);
                (to, most) = (end, end);
            } else {
                most = first;
            }
            if master.at(border).saturating_sub(end) < 3 {
                border = master.count;
            }
            if end == last {
                // (One of less than three bands is not worth it.)
                if let Some(own) =
                    own.get_mut(count.wrapping_sub(1)).filter(|own| count > 1 && own.count < 3)
                {
                    own.count = 0;
                }
                return Some(own);
            }
        }
        None
    }

    /// The parts of a limiter (4.6.18.3.2.3), as bands from the first high one on.
    fn limits(
        bands: u8,
        coarse: &Borders<{ HIGH_BANDS + 1 }>,
        patches: &[Patch; PATCHES],
    ) -> Option<Borders<{ LIMITS + 1 }>> {
        let (first, last) = (coarse.first(), coarse.last());
        let octave = match bands {
            0 => return Borders::new([0, last.saturating_sub(first)].into_iter()),
            1 => 1.2,
            2 => 2.0,
            _ => 3.0,
        };
        // (The end of all counts as that of the last patch, though a small one may have been left out.)
        let is_patch = |own: usize| {
            own == last || patches.iter().any(|patch| patch.count > 0 && own == patch.to)
        };
        let mut all = [usize::MAX; LIMITS];
        let starts = patches.iter().skip(1).filter(|own| own.count > 0).map(|own| own.to);
        for (to, own) in all.iter_mut().zip(coarse.borders().chain(starts)) {
            *to = own;
        }
        all.sort_unstable();
        // (Two that are too close to each other become one: that of a patch stays.)
        let mut kept = [0usize; LIMITS];
        let mut count = 0usize;
        for own in all.into_iter().filter(|own| *own != usize::MAX) {
            let before = count.checked_sub(1).and_then(|at| kept.get(at)).copied();
            let is_near = before
                .is_some_and(|before| (real(own) / real(before.max(1))).log2() * octave < 0.49);
            if is_near {
                if before == Some(own) || !is_patch(own) {
                    continue;
                }
                if !before.is_some_and(is_patch) {
                    count = count.saturating_sub(1);
                }
            }
            *kept.get_mut(count)? = own;
            count = count.saturating_add(1);
        }
        Borders::new(kept.into_iter().take(count).map(|own| own.saturating_sub(first)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever a header says, there are bands that go from the first to the last without a gap, or there are none.
    #[test]
    fn all_that_a_header_can_say_makes_sense() {
        let mut count = 0u32;
        let rates = [
            14_700, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 64_000, 88_200, 96_000, 192_000,
        ];
        for (rate, is_deep) in rates.iter().flat_map(|own| [(*own, false), (*own, true)]) {
            for all in 0u32..1 << 16 {
                let four = |shift: u32| usize::try_from(all >> shift & 15).unwrap_or(0);
                let small = |shift: u32| u8::try_from(all >> shift & 3).unwrap_or(0);
                let scale = Scale {
                    start: four(0),
                    stop: four(4),
                    over: four(8) & 7,
                    octave: small(11),
                    is_wide: all >> 13 & 1 == 1,
                    noise: small(14),
                };
                for limiter_bands in 0..4 {
                    let header = Header {
                        is_coarse: false,
                        scale,
                        limiter_bands,
                        limiter_gains: 0,
                        is_single: true,
                        is_sudden: true,
                        copies: Copies::AsTheyAre,
                        ways: 0,
                    };
                    let pitch = Pitch { rate, is_unified: is_deep, is_deep };
                    let Some(own) = Tables::new(&header, pitch) else { continue };
                    count += 1;
                    let (first, last) = (own.fine.first(), own.fine.last());
                    assert!(first < last && last <= BANDS && first <= LOW_BANDS, "{header:?}");
                    assert_eq!((own.coarse.first(), own.coarse.last()), (first, last));
                    assert_eq!((own.noise.first(), own.noise.last()), (first, last));
                    assert_eq!(
                        (own.limits.first(), own.limits.last()),
                        (0, last - first),
                        "{own:?}"
                    );
                    let mut to = first;
                    for patch in own.patches.iter().filter(|own| own.count > 0) {
                        assert_eq!(patch.to, to);
                        assert!(patch.from + patch.count <= first, "{own:?}");
                        to += patch.count;
                    }
                    assert!(to <= last && to + 3 > last, "{own:?}");
                }
            }
        }
        assert!(count > 100_000, "{count}");
    }
}
