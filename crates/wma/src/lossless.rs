//! Lossless: whole numbers, told as what filters that learn did not foresee.

use crate::bits::Bits;
use crate::frames::{BLOCKS, CHANNELS, End, Frames, Parts, Walk, cut, long};
use crate::transform::single;
use crate::{Error, Format, grow};

/// Filters of a channel at the most: a number of 3 bits, and one more.
const FILTERS: usize = 8;
/// Samples that a filter looks back at the most. (Streams could say four times as many; no encoder is known to, and no other decoder reads it.)
const ORDER: usize = 256;
/// Samples that the short filter looks back at the most: a number of 4 bits, and one more.
const SHORT: usize = 16;
/// Samples of each channel that the filter over all channels looks back at the most: twice as many.
const WIDE: usize = 32;
/// How fast filters learn: this in a block that begins anew, and half of it in others.
const FAST: i16 = 16;
/// From so many ones on, a number follows that says how many more there are.
const MANY: u32 = 32;

/// What frames of the stream have.
#[derive(Clone, Copy, Debug)]
struct Says {
    /// Each says how long it is.
    is_told: bool,
    /// Each has a byte that says how loud it is to be.
    has_gain: bool,
    /// The stream is of the encoder as it was released: blocks say whether they have a kind of filter that nobody has published, and another
    /// part of what filters remember changes with how fast they learn.
    is_released: bool,
}

/// A filter that learns: it foresees a sample by those before it, and is corrected by each a little.
#[derive(Clone, Debug)]
struct Filter {
    order: usize,
    scale: u32,
    by: Vec<i16>,
    /// The samples before, the last one first, from `at` on; and by how much each is to correct. Both are twice as long as the filter is, so
    /// that they are moved only once in a while.
    before: Vec<i32>,
    steps: Vec<i16>,
    at: usize,
}

impl Filter {
    fn new() -> Result<Self, Error> {
        let mut own = Self {
            order: 0,
            scale: 0,
            by: Vec::new(),
            before: Vec::new(),
            steps: Vec::new(),
            at: 0,
        };
        grow(&mut own.by, ORDER, 0)?;
        grow(&mut own.before, ORDER.saturating_mul(2), 0)?;
        grow(&mut own.steps, ORDER.saturating_mul(2), 0)?;
        Ok(own)
    }

    /// Begins anew: with nothing learned.
    fn begin(&mut self, order: usize) {
        self.order = order;
        self.at = order;
        self.by.fill(0);
        self.before.fill(0);
        self.steps.fill(0);
    }

    /// Learns twice as fast from here on, or half as fast, also from what was before.
    fn pace(&mut self, is_fast: bool, is_released: bool) {
        // (The first encoders took the wrong part of the list; and sound is only the same if that is done here too.)
        let from = if is_released { self.at } else { 0 };
        for own in self.steps.iter_mut().skip(from).take(self.order) {
            *own = if is_fast { own.wrapping_mul(2) } else { own.wrapping_div(2) };
        }
    }

    /// Makes samples of what was not foreseen.
    fn run(&mut self, lines: &mut [i32], range: i32, speed: i16) -> Option<()> {
        let half = 1i32.wrapping_shl(self.scale) >> 1;
        let by = self.by.get_mut(..self.order)?;
        for own in lines {
            let end = self.at.saturating_add(self.order);
            let before = self.before.get(self.at..end)?;
            let steps = self.steps.get(self.at..end)?;
            let sum = by.iter().zip(before).fold(half, |sum, (by, before)| {
                sum.wrapping_add(i32::from(*by).wrapping_mul(*before))
            });
            let sign = sign(*own);
            if sign != 0 {
                for (by, step) in by.iter_mut().zip(steps) {
                    *by = by.wrapping_add(step.wrapping_mul(sign));
                }
            }
            *own = own.wrapping_add(sum.wrapping_shr(self.scale));
            if self.at == 0 {
                double(&mut self.before, self.order);
                double(&mut self.steps, self.order);
                self.at = self.order;
            }
            self.at = self.at.saturating_sub(1);
            *self.before.get_mut(self.at)? = within(*own, range);
            *self.steps.get_mut(self.at)? = self::sign(*own).wrapping_mul(speed);
            // (What is a while ago corrects less.)
            for (ago, less) in [(self.order >> 4, 2), (self.order >> 3, 1)] {
                let step = self.steps.get_mut(self.at.saturating_add(ago))?;
                *step = step.wrapping_shr(less);
            }
        }
        Some(())
    }
}

/// A filter over all channels: it foresees each by those before it in time, and by the channels before it.
#[derive(Clone, Debug)]
struct Join {
    is_on: bool,
    /// Samples it looks back at, of all channels.
    order: usize,
    scale: u32,
    /// For each channel so many as it looks back at.
    by: Vec<i16>,
    /// And for each channel those before it.
    now: [[i16; CHANNELS]; CHANNELS],
    before: Vec<i32>,
    signs: Vec<i16>,
    at: usize,
}

impl Join {
    fn new(channels: usize) -> Result<Self, Error> {
        let most = channels.saturating_mul(WIDE);
        let mut own = Self {
            is_on: false,
            order: 0,
            scale: 0,
            by: Vec::new(),
            now: [[0; CHANNELS]; CHANNELS],
            before: Vec::new(),
            signs: Vec::new(),
            at: 0,
        };
        grow(&mut own.by, most.saturating_mul(channels), 0)?;
        grow(&mut own.before, most.saturating_mul(2), 0)?;
        grow(&mut own.signs, most.saturating_mul(2), 0)?;
        Ok(own)
    }

    fn begin(&mut self) {
        self.is_on = false;
        self.by.fill(0);
        self.now = [[0; CHANNELS]; CHANNELS];
        self.before.fill(0);
        self.signs.fill(0);
    }

    fn read(&mut self, bits: &mut Bits<'_>, channels: usize) -> Option<()> {
        self.is_on = true;
        self.order = bits.place(4).saturating_add(1).saturating_mul(2).saturating_mul(channels);
        self.at = self.order;
        self.scale = bits.get(4);
        if bits.flag() {
            let width = width(bits, self.scale)?;
            let count = self.order.saturating_mul(channels);
            for to in self.by.get_mut(..count)? {
                *to = low(bits.get(width).cast_signed());
            }
            for (channel, to) in (0..channels).zip(&mut self.now) {
                for to in to.iter_mut().take(channel) {
                    *to = low(bits.get(width).cast_signed());
                }
            }
        }
        (!bits.is_over()).then_some(())
    }

    /// Makes the samples of one time.
    fn run(
        &mut self,
        all: &mut [i32; CHANNELS],
        coded: [bool; CHANNELS],
        channels: usize,
        range: i32,
    ) -> Option<()> {
        let end = self.at.saturating_add(self.order);
        let before = self.before.get(self.at..end)?;
        let signs = self.signs.get(self.at..end)?;
        let half = 1i32.wrapping_shl(self.scale) >> 1;
        let every = self.by.chunks_exact_mut(self.order.max(1)).zip(&mut self.now);
        let mut done = [0i32; CHANNELS];
        for ((channel, is_coded), (by, now)) in (0..channels).zip(coded).zip(every) {
            let own = *all.get(channel)?;
            let mut sound = own;
            if is_coded {
                let foreseen = by.iter().zip(before).chain(now.iter().zip(&done).take(channel));
                let sum = foreseen.fold(half, |sum, (by, before)| {
                    sum.wrapping_add(i32::from(*by).wrapping_mul(*before))
                });
                sound = own.wrapping_add(sum.wrapping_shr(self.scale));
            }
            *done.get_mut(channel)? = sound;
            let more = sign(own);
            if more != 0 {
                for (by, step) in by.iter_mut().zip(signs) {
                    *by = by.wrapping_add(step.wrapping_mul(more));
                }
                for (by, other) in now.iter_mut().zip(done).take(channel) {
                    *by = by.wrapping_add(sign(other).wrapping_mul(more));
                }
            }
        }
        *all = done;
        self.at = self.at.saturating_sub(channels);
        let places = self.before.get_mut(self.at..)?.iter_mut().zip(self.signs.get_mut(self.at..)?);
        for ((before, to), own) in places.zip(done).take(channels) {
            *before = within(own, range);
            *to = sign(own);
        }
        if self.at == 0 {
            double(&mut self.before, self.order);
            double(&mut self.signs, self.order);
            self.at = self.order;
        }
        Some(())
    }
}

/// A short filter that stays as it is.
#[derive(Clone, Copy, Debug, Default)]
struct Fixed {
    is_on: bool,
    order: usize,
    scale: u32,
    by: [i32; SHORT],
}

impl Fixed {
    fn read(bits: &mut Bits<'_>) -> Option<Self> {
        let mut own = Self {
            is_on: true,
            order: bits.place(4).saturating_add(1),
            scale: bits.get(4),
            by: [0; SHORT],
        };
        let width = u8::try_from(own.scale).ok()?;
        for to in own.by.iter_mut().take(own.order) {
            *to = i32::from(low(bits.get(width).cast_signed().wrapping_add(1)));
        }
        Some(own)
    }

    /// `last` are the samples before, the last one first.
    fn run(&self, lines: &mut [i32], last: &mut [i32; SHORT]) {
        for own in lines {
            // (Those beyond its order are 0.)
            let sum = self
                .by
                .iter()
                .zip(&*last)
                .fold(0i32, |sum, (by, last)| sum.wrapping_add(by.wrapping_mul(*last)));
            *own = own.wrapping_add(sum.wrapping_shr(self.scale));
            let mut next = *own;
            for to in &mut *last {
                std::mem::swap(to, &mut next);
            }
        }
    }
}

#[derive(Clone, Debug)]
struct Channel {
    is_coded: bool,
    /// How many of the filters there are.
    count: usize,
    filters: Vec<Filter>,
    is_fast: bool,
    /// How large numbers are at present, times a power of two.
    average: u32,
    last: [i32; SHORT],
    lines: Vec<i32>,
}

impl Channel {
    fn new(long: usize) -> Result<Self, Error> {
        let mut filters = Vec::new();
        filters.try_reserve_exact(FILTERS).ok().ok_or(Error::OutOfMemory)?;
        for _ in 0..FILTERS {
            filters.push(Filter::new()?);
        }
        let mut lines = Vec::new();
        grow(&mut lines, long, 0)?;
        Ok(Self {
            is_coded: false,
            count: 0,
            filters,
            is_fast: false,
            average: 0,
            last: [0; SHORT],
            lines,
        })
    }

    /// Reads how long the filters are, and what they are to know already.
    fn filters(&mut self, bits: &mut Bits<'_>, has_more: bool) -> Option<()> {
        self.count = bits.place(3).saturating_add(1);
        self.last = [0; SHORT];
        self.average = 0;
        let filters = self.filters.get_mut(..self.count)?;
        for own in &mut *filters {
            let order = bits.place(7).saturating_add(1).saturating_mul(8);
            own.begin(Some(order).filter(|own| *own <= ORDER)?);
        }
        for own in &mut *filters {
            own.scale = bits.get(4);
        }
        if has_more {
            for own in filters {
                let count = bits.place(above(u32::try_from(own.order).ok()?)).saturating_add(1);
                let width = width(bits, own.scale)?;
                // (They have two bits more than what comes after the point.)
                let up = 32u32.saturating_sub(width.into());
                let down = 30u32.saturating_sub(own.scale);
                for to in own.by.get_mut(..own.order)?.get_mut(..count)? {
                    *to = low(bits.get(width).wrapping_shl(up).wrapping_shr(down).cast_signed());
                }
            }
        }
        (!bits.is_over()).then_some(())
    }

    /// Reads what was not foreseen. `first` is how many bits the first sample has, where a block begins anew: then it is told as it is.
    fn read(
        &mut self,
        bits: &mut Bits<'_>,
        count: usize,
        (scale, deep): (u32, u8),
        first: Option<u8>,
    ) -> Option<()> {
        // (Where the sound changes at once. Nothing here depends on it.)
        if bits.flag() {
            bits.skip(usize::try_from(count.checked_ilog2()?).ok()?);
        }
        let mut lines = self.lines.get_mut(..count)?.iter_mut();
        let scale_up = scale.saturating_add(1);
        if let Some(width) = first {
            self.average = bits.get(deep).wrapping_shl(scale_up);
            *lines.next()? = signed(bits, width);
        }
        for to in lines {
            let mut ones = 0u32;
            loop {
                let own = bits.peek().leading_ones();
                ones = ones.saturating_add(own);
                if own < 32 {
                    bits.skip(usize::try_from(own).ok()?.saturating_add(1));
                    break;
                }
                bits.skip(32);
            }
            if ones >= MANY {
                let width = u8::try_from(bits.get(5)).ok()?.saturating_add(1);
                ones = ones.wrapping_add(bits.get(width));
            }
            let mean = self.average.wrapping_add(1u32.wrapping_shl(scale)).wrapping_shr(scale_up);
            let own = if mean <= 1 {
                ones
            } else {
                let width = above(mean);
                ones.wrapping_shl(width.into()).wrapping_add(bits.get(width))
            };
            self.average =
                own.wrapping_add(self.average).wrapping_sub(self.average.wrapping_shr(scale));
            // (The sign is the last bit.)
            *to = (own.wrapping_shr(1) ^ 0u32.wrapping_sub(own & 1)).cast_signed();
            if bits.is_over() {
                return None;
            }
        }
        Some(())
    }
}

/// Whether what filters have learned is there: it is from a block on that begins anew.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// There was no such block since the stream began, or since a jump. That is no damage.
    Waiting,
    /// There was damage since.
    Lost,
    Ready,
}

#[derive(Clone, Debug)]
pub(crate) struct Lossless {
    long: usize,
    /// How long a block is at least.
    least: usize,
    says: Says,
    /// Bits of a sample.
    deep: u8,
    speakers: u32,
    channels: Vec<Channel>,
    /// Of two channels, the first is without half of the second.
    is_halved: bool,
    join: Join,
    fixed: Fixed,
    /// How slowly the average changes, as a power of two.
    scale: u32,
    /// All samples are so many times as large.
    step: i32,
    state: State,
    /// A frame could not be read as there was no such block yet, since somebody asked.
    is_early: bool,
    is_partial: bool,
    /// The sound of a frame, all channels in turn.
    sound: Vec<f32>,
}

impl Frames for Lossless {
    fn silent(&mut self, to: &mut Vec<f32>) -> Result<(), Error> {
        self.sound.fill(0.0);
        self.hand((0, 0), to)
    }

    fn frame(&mut self, bits: &mut Bits<'_>, to: &mut Vec<f32>) -> Result<End, Error> {
        self.sound.fill(0.0);
        let mut cut = (0, 0);
        let own = self.head(bits).and_then(|(parts, own)| {
            cut = own;
            let mut walk = Walk::default();
            while let Some(block) = walk.next(&parts) {
                // (Each block is read as if all channels had it. That they do not was never seen.)
                if block.width() != self.channels.len() {
                    return None;
                }
                self.block(bits, block.at, block.count)?;
                walk.pass(&block);
            }
            Some(())
        });
        let is_good = own.is_some() && !bits.is_over() && (!self.says.is_told || bits.left() == 2);
        if self.says.is_told {
            bits.skip(bits.left().saturating_sub(1));
        }
        if !is_good {
            self.lose();
            cut = (0, 0);
        }
        self.hand(cut, to)?;
        let has_more = (is_good || self.says.is_told) && bits.left() > 0 && bits.flag();
        Ok(End { is_good: is_good || self.state == State::Waiting, has_more })
    }

    fn lag(&mut self) -> usize {
        0
    }

    fn is_early(&mut self) -> bool {
        std::mem::take(&mut self.is_early)
    }

    fn lose(&mut self) {
        if self.state == State::Ready {
            self.state = State::Lost;
        }
    }
}

impl Lossless {
    pub(crate) fn new(format: &Format<'_>) -> Result<Self, Error> {
        let Format { rate, align, extra, .. } = *format;
        let two = |at: usize| extra.get(at..)?.first_chunk().map(|own| u16::from_le_bytes(*own));
        let four = |at: usize| extra.get(at..)?.first_chunk().map(|own| u32::from_le_bytes(*own));
        let (Some(deep @ (16 | 24)), Some(speakers), Some(flags)) = (two(0), four(2), two(14))
        else {
            return Err(Error::Unknown);
        };
        let channels = if speakers == 0 {
            format.channels
        } else {
            usize::try_from(speakers.count_ones()).unwrap_or(0)
        };
        let long = long(rate, flags);
        let parts = 1usize.wrapping_shl(u32::from(flags.wrapping_shr(3) & 7));
        if !(1..=CHANNELS).contains(&channels)
            || !(1..=400_000).contains(&rate)
            || !(1..=usize::from(u16::MAX)).contains(&align)
            || parts > BLOCKS
        {
            return Err(Error::Unknown);
        }
        let mut all = Vec::new();
        all.try_reserve_exact(channels).ok().ok_or(Error::OutOfMemory)?;
        for _ in 0..channels {
            all.push(Channel::new(long)?);
        }
        let mut sound = Vec::new();
        grow(&mut sound, long.saturating_mul(channels), 0.0)?;
        Ok(Self {
            long,
            least: long.checked_div(parts).unwrap_or(long),
            says: Says {
                is_told: flags & 0x40 != 0,
                has_gain: flags & 0x80 != 0,
                is_released: flags & 0x100 != 0,
            },
            deep: if deep == 16 { 16 } else { 24 },
            speakers,
            channels: all,
            is_halved: false,
            join: Join::new(channels)?,
            fixed: Fixed::default(),
            scale: 0,
            step: 1,
            state: State::Waiting,
            is_early: false,
            is_partial: false,
            sound,
        })
    }

    pub(crate) fn channels(&self) -> usize {
        self.channels.len()
    }

    /// Each frame says how long it is.
    pub(crate) fn is_told(&self) -> bool {
        self.says.is_told
    }

    pub(crate) fn speakers(&self) -> u32 {
        self.speakers
    }

    /// Some of the sound since the last time is of a kind that is not known.
    pub(crate) fn is_partial(&mut self) -> bool {
        std::mem::take(&mut self.is_partial)
    }

    pub(crate) fn reset(&mut self) {
        self.state = State::Waiting;
        self.is_early = false;
        self.is_partial = false;
    }

    /// Hands on the sound of a frame, but for so many samples of its beginning and its end.
    fn hand(&mut self, (before, after): (usize, usize), to: &mut Vec<f32>) -> Result<(), Error> {
        let every = self.channels.len();
        let end = self.long.saturating_sub(after).saturating_mul(every);
        let own = self.sound.get(before.saturating_mul(every)..end).unwrap_or_default();
        to.try_reserve(own.len()).ok().ok_or(Error::OutOfMemory)?;
        to.extend_from_slice(own);
        Ok(())
    }

    /// Reads what comes before the blocks: how long they are, and how much of the sound is not to be heard.
    fn head(&self, bits: &mut Bits<'_>) -> Option<(Parts, (usize, usize))> {
        let parts = self.long.checked_div(self.least)?;
        let is_same = bits.flag() || parts == 1;
        let width = above(u32::try_from(parts).ok()?);
        let size = |bits: &mut Bits<'_>| {
            Some(self.least.saturating_mul(bits.place(width).saturating_add(1)))
        };
        let parts = Parts::read(bits, (self.long, self.least), self.channels.len(), is_same, size)?;
        if self.says.has_gain {
            bits.skip(8);
        }
        Some((parts, cut(bits, self.long)?))
    }

    /// Reads what filters there are, where a block begins anew.
    fn begin(&mut self, bits: &mut Bits<'_>) -> Option<()> {
        self.state = State::Lost;
        self.join.begin();
        if bits.flag() {
            // (Numbers told in another way, which nobody has published.)
            self.is_partial = true;
            return None;
        }
        let has_fixed = bits.flag();
        self.is_halved = bits.flag();
        let has_join = bits.flag();
        self.fixed = if has_fixed { Fixed::read(bits)? } else { Fixed::default() };
        if has_join {
            self.join.read(bits, self.channels.len())?;
        }
        let has_more = bits.flag();
        for own in &mut self.channels {
            own.filters(bits, has_more)?;
        }
        self.scale = bits.get(3);
        self.step = bits.get(8).cast_signed().saturating_add(1);
        if bits.is_over() {
            return None;
        }
        self.state = State::Ready;
        Some(())
    }

    /// Reads a block, and makes its sound.
    fn block(&mut self, bits: &mut Bits<'_>, at: usize, count: usize) -> Option<()> {
        let is_new = bits.flag();
        if is_new {
            self.begin(bits)?;
        }
        let is_plain = bits.flag();
        if !is_plain {
            if self.state != State::Ready {
                self.is_early |= self.state == State::Waiting;
                return None;
            }
            for own in &mut self.channels {
                own.is_coded = bits.flag();
            }
            if self.says.is_released && bits.flag() {
                // (A further filter, which nobody has published.)
                self.is_partial = true;
                return None;
            }
        }
        // (So many bits at the end of each sample are 0.)
        let zeros = if bits.flag() { u8::try_from(bits.get(5)).ok()? } else { 0 };
        let left = self.deep.checked_sub(zeros)?;
        if is_plain {
            for own in &mut self.channels {
                for to in own.lines.get_mut(..count)? {
                    *to = signed(bits, Some(left).filter(|own| *own > 0)?);
                }
                if bits.is_over() {
                    return None;
                }
            }
        } else {
            self.coded(bits, count, is_new)?;
        }
        let every = self.channels.len().max(1);
        let from = at.saturating_mul(every);
        // (As large as 32 bits are: that is exact, for a sample has 24 at the most.)
        let up = 32u32.saturating_sub(self.deep.into()).saturating_add(zeros.into());
        let full = 1.0 / 2f64.powi(31);
        for (channel, own) in (0..every).zip(&self.channels) {
            let to = self.sound.iter_mut().skip(from.saturating_add(channel)).step_by(every);
            for (to, own) in to.zip(own.lines.get(..count)?) {
                *to = single(f64::from(own.checked_shl(up).unwrap_or(0)) * full);
            }
        }
        Some(())
    }

    /// Reads a block that is told by what was not foreseen.
    fn coded(&mut self, bits: &mut Bits<'_>, count: usize, is_new: bool) -> Option<()> {
        let range = 1i32.wrapping_shl(u32::from(self.deep).saturating_sub(1));
        let first = is_new.then_some(self.deep.saturating_add(u8::from(self.is_halved)));
        for own in &mut self.channels {
            if !own.is_coded {
                own.lines.get_mut(..count)?.fill(0);
                continue;
            }
            own.read(bits, count, (self.scale, self.deep), first)?;
            let filters = own.filters.get_mut(..own.count)?;
            if own.is_fast != is_new {
                own.is_fast = is_new;
                for filter in &mut *filters {
                    filter.pace(is_new, self.says.is_released);
                }
            }
            let speed = if is_new { FAST } else { FAST >> 1 };
            for filter in filters.iter_mut().rev() {
                filter.run(own.lines.get_mut(..count)?, range, speed)?;
            }
        }
        if self.join.is_on {
            let mut coded = [false; CHANNELS];
            for (to, own) in coded.iter_mut().zip(&self.channels) {
                *to = own.is_coded;
            }
            for at in 0..count {
                let mut all = [0; CHANNELS];
                for (to, own) in all.iter_mut().zip(&self.channels) {
                    *to = *own.lines.get(at)?;
                }
                self.join.run(&mut all, coded, self.channels.len(), range)?;
                for (own, to) in all.iter().zip(&mut self.channels) {
                    *to.lines.get_mut(at)? = *own;
                }
            }
        }
        if let (true, [one, other]) = (self.is_halved, self.channels.as_mut_slice()) {
            for (one, other) in one.lines.iter_mut().zip(&mut other.lines).take(count) {
                *one = one.wrapping_sub(*other >> 1);
                *other = other.wrapping_add(*one);
            }
        }
        for own in &mut self.channels {
            let lines = own.lines.get_mut(..count)?;
            if self.fixed.is_on {
                self.fixed.run(lines, &mut own.last);
            }
            if self.step != 1 {
                for own in lines {
                    *own = own.wrapping_mul(self.step);
                }
            }
        }
        Some(())
    }
}

/// How many bits a coefficient has: told in as few bits as can say up to two more than come after the point.
fn width(bits: &mut Bits<'_>, scale: u32) -> Option<u8> {
    let own = bits.get(above(scale.saturating_add(1)));
    u8::try_from(own.saturating_add(2)).ok()
}

/// Bits that are wanted for as many numbers as this.
fn above(count: u32) -> u8 {
    let own = count.saturating_sub(1).checked_ilog2().map_or(0, |own| own.saturating_add(1));
    u8::try_from(own).unwrap_or(0)
}

/// So many bits, 32 at the most, as a number with a sign.
fn signed(bits: &mut Bits<'_>, count: u8) -> i32 {
    let up = 32u32.saturating_sub(count.into());
    bits.get(count).checked_shl(up).unwrap_or(0).cast_signed().wrapping_shr(up)
}

/// The lower 16 bits, as a number with a sign.
fn low(own: i32) -> i16 {
    let [one, other, ..] = own.to_le_bytes();
    i16::from_le_bytes([one, other])
}

fn sign(own: i32) -> i16 {
    i16::from(own > 0).wrapping_sub(i16::from(own < 0))
}

/// No more than samples can be.
fn within(own: i32, range: i32) -> i32 {
    own.min(range.saturating_sub(1)).max(range.saturating_neg())
}

/// The first half of a list also as its second.
fn double<T: Copy>(list: &mut [T], half: usize) {
    let (one, other) = list.split_at_mut_checked(half).unwrap_or_default();
    for (to, own) in other.iter_mut().zip(one) {
        *to = *own;
    }
}
