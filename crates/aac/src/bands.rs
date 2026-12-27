//! Which bands high sounds are told in, and which low ones they are made of (ISO/IEC 14496-3, 4.6.18.3 and 4.6.18.6.3).

use crate::banks::{BANDS, LOW_BANDS};
use crate::bits::Bits;
use crate::transform::real;

/// Bands of high sound at the most.
pub(crate) const HIGH_BANDS: usize = 48;
/// Bands of its noise.
pub(crate) const NOISE_BANDS: usize = 5;
/// Times that low bands are used.
pub(crate) const PATCHES: usize = 5;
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
        let (has_scale, has_limits) = (bits.flag(), bits.flag());
        let mut own = Self {
            is_coarse,
            scale: Scale { start, stop, over, octave: 2, is_wide: true, noise: 2 },
            limiter_bands: 2,
            limiter_gains: 2,
            is_single: true,
            is_sudden: true,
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

/// All bands of a stream's high sound.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tables {
    /// Those that levels are told in: coarse and fine.
    pub(crate) coarse: Borders<{ HIGH_BANDS + 1 }>,
    pub(crate) fine: Borders<{ HIGH_BANDS + 1 }>,
    pub(crate) noise: Borders<{ NOISE_BANDS + 1 }>,
    pub(crate) limits: Borders<{ LIMITS + 1 }>,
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
    fn ends(&self, rate: u32) -> Option<(usize, usize)> {
        let (_, starts) = STARTS.iter().find(|own| rate <= own.0)?;
        let (start, stop) = match rate {
            0..32_000 => (3000.0, 6000.0),
            32_000..64_000 => (4000.0, 8000.0),
            _ => (5000.0, 10_000.0),
        };
        let band = |own: f64| round(own * 128.0 / f64::from(rate));
        let first = band(start).checked_add_signed((*starts.get(self.start)?).into())?;
        let last = match self.stop {
            14 => first.saturating_mul(2),
            15 => first.saturating_mul(3),
            count => {
                let from = band(stop);
                let own = widths(from, BANDS, STOPS)?;
                sums(from, own.get(..count)?).last()?
            }
        };
        let last = last.min(BANDS);
        let most = match rate {
            0..=32_000 => 48,
            32_001..48_000 => 35,
            _ => 32,
        };
        (1..=most).contains(&last.checked_sub(first)?).then_some((first, last))
    }

    /// The finest borders of all (4.6.18.3.2.1).
    fn master(&self, rate: u32) -> Option<Borders<{ HIGH_BANDS + 1 }>> {
        let (first, last) = self.ends(rate)?;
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
            1 => 12.0,
            2 => 10.0,
            _ => 8.0,
        };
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
    /// Those that a header asks for, of sound of a rate.
    pub(crate) fn new(header: &Header, rate: u32) -> Option<Self> {
        let master = header.scale.master(rate)?;
        let fine = Borders::new(master.borders().skip(header.scale.over))?;
        if fine.count == 0 || fine.first() > LOW_BANDS {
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
        let patches = Self::patches(&master, first, last, rate)?;
        let limits = Self::limits(header.limiter_bands, &coarse, &patches)?;
        Some(Self { coarse, fine, noise, limits, patches })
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
        for rate in rates {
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
                    };
                    let Some(own) = Tables::new(&header, rate) else { continue };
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
