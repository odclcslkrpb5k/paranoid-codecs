//! How the bits of a frame of music are shared by its bands (RFC 6716, 4.3.3).

use crate::numbers::{EDGES, MOST, SHARES, WHICH, WIDTHS};
use crate::range::Range;
use crate::whole::either;

/// Bands of music.
pub(crate) const BANDS: usize = 21;
/// Bits are counted in 1/8.
pub(crate) const BIT: i32 = 8;
/// Bits of a loudness beyond the coarse ones, at the most.
pub(crate) const FINE: i32 = 8;

/// A number of each band.
pub(crate) type Each = [i32; BANDS];

/// How a frame is laid out.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Form {
    /// The first band, and the one after the last.
    pub(crate) from: usize,
    pub(crate) to: usize,
    /// How often its length is twice 2.5 ms: 0 to 3.
    pub(crate) length: u32,
    pub(crate) is_pair: bool,
}

impl Form {
    /// Lines of a band.
    pub(crate) fn lines(&self, band: usize) -> usize {
        width(band).wrapping_shl(self.length)
    }

    pub(crate) fn channels(&self) -> i32 {
        if self.is_pair { 2 } else { 1 }
    }

    /// The most that each band can use.
    pub(crate) fn most(&self) -> Each {
        let own = usize::try_from(self.length).ok().and_then(|at| MOST.get(at));
        let own = own.map_or(&[0; BANDS], |own| either(self.is_pair, own));
        let mut to = [0; BANDS];
        for ((to, own), band) in to.iter_mut().zip(own).zip(0..BANDS) {
            let lines = whole(self.lines(band)).wrapping_mul(self.channels());
            *to = i32::from(*own).wrapping_add(64).wrapping_mul(lines) >> 2;
        }
        to
    }
}

/// Lines of a band in a block of 2.5 ms.
pub(crate) fn width(band: usize) -> usize {
    edge(band.saturating_add(1)).saturating_sub(edge(band))
}

/// Where a band begins in it.
pub(crate) fn edge(band: usize) -> usize {
    EDGES.get(band).copied().unwrap_or(100)
}

pub(crate) fn whole(own: usize) -> i32 {
    i32::try_from(own).unwrap_or(0)
}

/// What each band gets.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Shares {
    /// For its pulses, in 1/8 of a bit.
    pub(crate) pulses: Each,
    /// For its loudness, in bits; and whether it is not among the first to get one that is left.
    pub(crate) fine: Each,
    pub(crate) is_later: [bool; BANDS],
    /// How many bands have pulses.
    pub(crate) coded: usize,
    /// From this band on both channels are one.
    pub(crate) joined: usize,
    /// Both channels are told by themselves.
    pub(crate) is_apart: bool,
    /// What is left for the first bands.
    pub(crate) left: i32,
}

/// What a band has at a quality, and by how much more at the next.
#[derive(Clone, Copy, Debug, Default)]
struct Step {
    own: i32,
    more: i32,
    /// Below this it has no pulses.
    least: i32,
    most: i32,
}

/// What the bands of a frame may have.
struct Offer<'a> {
    form: &'a Form,
    raised: &'a Each,
    /// By how much each band's share is more or less, if it has any.
    trims: Each,
    steps: [Step; BANDS],
    /// Less than this no band with pulses has.
    floor: i32,
}

/// Bits that were kept for what is told after the bands.
#[derive(Clone, Copy, Debug)]
struct Kept {
    /// Whether another band is left out.
    next: i32,
    /// From which band on both channels are one.
    joined: i32,
    /// Whether they are told by themselves.
    apart: i32,
}

impl Kept {
    /// Takes them of all bits.
    fn new(form: &Form, total: &mut i32) -> Self {
        let mut take = |own: i32| {
            let own = if own > *total { 0 } else { own };
            *total = total.wrapping_sub(own);
            own
        };
        let next = take(BIT);
        if !form.is_pair {
            return Self { next, joined: 0, apart: 0 };
        }
        let joined = take(which(form.to.saturating_sub(form.from)));
        let apart = if joined > 0 { take(BIT) } else { 0 };
        Self { next, joined, apart }
    }
}

fn get(own: &Each, band: usize) -> i32 {
    own.get(band).copied().unwrap_or(0)
}

impl<'a> Offer<'a> {
    fn new(form: &'a Form, raised: &'a Each, most: &Each, trim: i32) -> Self {
        let floor = form.channels().wrapping_mul(BIT);
        let mut own =
            Self { form, raised, trims: [0; BANDS], steps: [Step::default(); BANDS], floor };
        let steps = own.steps.iter_mut().zip(&mut own.trims).zip(most);
        for (band, ((step, by), most)) in (0..form.to).zip(steps).skip(form.from) {
            let lines = whole(form.lines(band));
            step.most = *most;
            step.least = floor.max(lines.wrapping_mul(3 * BIT) >> 4);
            let after = whole(form.to.saturating_sub(band)).wrapping_sub(1);
            let tilt = trim.wrapping_sub(5).wrapping_sub(form.length.cast_signed());
            let all = lines.wrapping_mul(tilt).wrapping_mul(after).wrapping_mul(floor);
            *by = all >> 6;
            if lines == 1 {
                *by = by.wrapping_sub(floor);
            }
        }
        own
    }

    /// A band's share, if it has any, more or less so much.
    fn trimmed(&self, own: i32, band: usize) -> i32 {
        if own > 0 { own.wrapping_add(get(&self.trims, band)).max(0) } else { 0 }
    }

    /// What a band has at one of the qualities, without what it is raised by.
    fn at_quality(&self, quality: usize, band: usize) -> i32 {
        let own = SHARES.get(quality).and_then(|own| own.get(band)).copied().unwrap_or(0);
        let lines = whole(self.form.lines(band)).wrapping_mul(self.form.channels());
        self.trimmed(i32::from(own).wrapping_mul(lines) >> 2, band)
    }

    /// What all bands have together: from the last on none has pulses until one has enough for some.
    fn sum(&self, own: impl Fn(usize, &Step) -> i32) -> i32 {
        let mut is_on = false;
        let mut all = 0i32;
        let steps = (0..BANDS).zip(&self.steps).take(self.form.to).skip(self.form.from);
        for (band, step) in steps.rev() {
            all = all.wrapping_add(step.used(own(band, step), self.floor, &mut is_on));
        }
        all
    }

    /// Finds the highest quality for which there are bits, and sets the steps from there to the next. Returns the last band that is raised.
    fn choose(&mut self, total: i32) -> usize {
        let (mut low, mut high) = (1usize, SHARES.len().saturating_sub(1));
        while low <= high {
            let middle = low.saturating_add(high) >> 1;
            let own = |band: usize, _: &Step| {
                self.at_quality(middle, band).wrapping_add(get(self.raised, band))
            };
            if self.sum(own) > total {
                high = middle.saturating_sub(1);
            } else {
                low = middle.saturating_add(1);
            }
        }
        let (above, below) = (low, low.saturating_sub(1));
        let mut last = self.form.from;
        for band in self.form.from..self.form.to {
            let raised = get(self.raised, band);
            if raised > 0 {
                last = band;
            }
            let most = self.steps.get(band).map_or(0, |own| own.most);
            // (Beyond the last quality there is the most that it can use.)
            let upper = if above < SHARES.len() {
                self.at_quality(above, band)
            } else {
                self.trimmed(most, band)
            };
            let mut own = self.at_quality(below, band);
            if below > 0 {
                own = own.wrapping_add(raised);
            }
            if let Some(to) = self.steps.get_mut(band) {
                to.own = own;
                to.more = upper.wrapping_add(raised).wrapping_sub(own).max(0);
            }
        }
        last
    }
}

impl Shares {
    /// Shares `total`, in 1/8 of a bit, of a frame that raises some bands and is trimmed so.
    pub(crate) fn read(
        range: &mut Range<'_>,
        form: &Form,
        raised: &Each,
        most: &Each,
        trim: i32,
        total: i32,
    ) -> Self {
        let mut total = total.max(0);
        let mut kept = Kept::new(form, &mut total);
        let mut offer = Offer::new(form, raised, most, trim);
        let last = offer.choose(total);
        // (And of 64 steps from there to the next one the highest.)
        let (mut low, mut high) = (0i32, 64i32);
        for _ in 0..6 {
            let middle = low.wrapping_add(high) >> 1;
            if offer.sum(|_, step| step.at(middle)) > total { high = middle } else { low = middle }
        }
        let mut own = Self::default();
        let mut used = 0i32;
        let mut is_on = false;
        for (step, to) in
            offer.steps.iter().zip(&mut own.pulses).take(form.to).skip(form.from).rev()
        {
            *to = step.used(step.at(low), offer.floor, &mut is_on);
            used = used.wrapping_add(*to);
        }
        let left = own.leave_out(range, &offer, &mut kept, last, total.wrapping_sub(used));
        own.split(form, left, most);
        own
    }

    /// Reads how many bands at the end have no pulses, and how both channels are told. Returns what is left of the bits.
    fn leave_out(
        &mut self,
        range: &mut Range<'_>,
        offer: &Offer<'_>,
        kept: &mut Kept,
        first: usize,
        left: i32,
    ) -> i32 {
        let (form, floor) = (offer.form, offer.floor);
        let mut left = left;
        let start = whole(edge(form.from));
        self.coded = form.to;
        loop {
            let last = self.coded.saturating_sub(1);
            if last <= first {
                left = left.wrapping_add(kept.next);
                break;
            }
            let lines = whole(edge(self.coded)).wrapping_sub(start);
            let each = left.checked_div(lines).unwrap_or(0);
            let rest = left.wrapping_sub(lines.wrapping_mul(each));
            let rest = rest.wrapping_sub(whole(edge(last)).wrapping_sub(start)).max(0);
            let bits = get(&self.pulses, last);
            let mut has =
                bits.wrapping_add(each.wrapping_mul(whole(width(last)))).wrapping_add(rest);
            let needed = offer.steps.get(last).map_or(0, |own| own.least);
            if has >= needed.max(floor.wrapping_add(BIT)) {
                if range.chance(1) {
                    break;
                }
                left = left.wrapping_sub(BIT);
                has = has.wrapping_sub(BIT);
            }
            left = left.wrapping_add(bits).wrapping_add(kept.joined);
            if kept.joined > 0 {
                kept.joined = which(last.saturating_sub(form.from));
            }
            let to = if has >= floor { floor } else { 0 };
            left = left.wrapping_sub(kept.joined).wrapping_sub(to);
            if let Some(own) = self.pulses.get_mut(last) {
                *own = to;
            }
            self.coded = last;
        }
        if kept.joined > 0 {
            let count = u32::try_from(self.coded.saturating_sub(form.from)).unwrap_or(0);
            let at = range.even(count.saturating_add(1));
            self.joined = form.from.saturating_add(usize::try_from(at).unwrap_or(0));
        }
        if self.joined <= form.from {
            left = left.wrapping_add(kept.apart);
        } else if kept.apart > 0 {
            self.is_apart = range.chance(1);
        }
        left
    }

    /// Gives the bands what is left, and shares what each has by its loudness and its pulses.
    fn split(&mut self, form: &Form, left: i32, most: &Each) {
        /// How much less than a line's width a bit of loudness is worth, in 1/8.
        const OFFSET: i32 = 21;
        let lines = whole(edge(self.coded)).wrapping_sub(whole(edge(form.from)));
        let each = left.checked_div(lines).unwrap_or(0);
        let mut left = left.wrapping_sub(lines.wrapping_mul(each));
        for (band, to) in (0..self.coded).zip(&mut self.pulses).skip(form.from) {
            let width = whole(width(band));
            let more = left.min(width);
            *to = to.wrapping_add(each.wrapping_mul(width)).wrapping_add(more);
            left = left.wrapping_sub(more);
        }
        let channels = form.channels();
        let stereo = u32::from(form.is_pair);
        let mut over = 0i32;
        let own = self.pulses.iter_mut().zip(self.fine.iter_mut().zip(&mut self.is_later));
        for (band, ((pulses, (fine, is_later)), most)) in
            (0..form.to).zip(own.zip(most)).skip(form.from)
        {
            if band >= self.coded {
                *fine = pulses.wrapping_shr(stereo) >> 3;
                *pulses = 0;
                *is_later = *fine < 1;
                continue;
            }
            let lines = whole(form.lines(band));
            let has = pulses.wrapping_add(over);
            let mut more;
            if lines > 1 {
                more = has.wrapping_sub(*most).max(0);
                *pulses = has.wrapping_sub(more);
                let is_joint = form.is_pair && lines > 2 && !self.is_apart && band < self.joined;
                let parts = channels.wrapping_mul(lines).wrapping_add(i32::from(is_joint));
                let width = WIDTHS.get(band).copied().unwrap_or(0);
                let width = width.wrapping_add(form.length.cast_signed().wrapping_mul(BIT));
                let all = parts.wrapping_mul(width);
                let mut offset = (all >> 1).wrapping_sub(parts.wrapping_mul(OFFSET));
                if lines == 2 {
                    offset = offset.wrapping_add(parts.wrapping_mul(BIT) >> 2);
                }
                let has = pulses.wrapping_add(offset);
                if has < parts.wrapping_mul(2 * BIT) {
                    offset = offset.wrapping_add(all >> 2);
                } else if has < parts.wrapping_mul(3 * BIT) {
                    offset = offset.wrapping_add(all >> 3);
                }
                let has = pulses.wrapping_add(offset);
                let bits = has.wrapping_add(parts.wrapping_mul(BIT / 2)).max(0);
                *fine = bits.checked_div(parts).unwrap_or(0) >> 3;
                if channels.wrapping_mul(*fine) > *pulses >> 3 {
                    *fine = pulses.wrapping_shr(stereo) >> 3;
                }
                *fine = (*fine).min(FINE);
                *is_later = fine.wrapping_mul(parts.wrapping_mul(BIT)) >= has;
                *pulses = pulses.wrapping_sub(channels.wrapping_mul(*fine).wrapping_mul(BIT));
            } else {
                more = has.wrapping_sub(channels.wrapping_mul(BIT)).max(0);
                *pulses = has.wrapping_sub(more);
                *fine = 0;
                *is_later = true;
            }
            if more > 0 {
                let extra = (more.wrapping_shr(stereo) >> 3).min(FINE.wrapping_sub(*fine));
                *fine = fine.wrapping_add(extra);
                let extra = extra.wrapping_mul(channels).wrapping_mul(BIT);
                *is_later = extra >= more.wrapping_sub(over);
                more = more.wrapping_sub(extra);
            }
            over = more;
        }
        self.left = over;
    }
}

impl Step {
    /// What is used of so many bits: nothing but the least, before there is a band that has enough for more.
    fn used(&self, bits: i32, floor: i32, is_on: &mut bool) -> i32 {
        *is_on |= bits >= self.least;
        if *is_on {
            bits.min(self.most)
        } else if bits >= floor {
            floor
        } else {
            0
        }
    }

    fn at(&self, part: i32) -> i32 {
        self.own.wrapping_add(part.wrapping_mul(self.more) >> 6)
    }
}

/// Bits to say which of so many.
fn which(count: usize) -> i32 {
    WHICH.get(count).copied().unwrap_or(0)
}
