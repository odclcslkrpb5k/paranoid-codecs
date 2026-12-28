//! Version 9 Professional: up to eight channels, each with blocks of its own lengths, and with factors that say how loud its bands are.

use crate::bits::{Bits, Kept};
use crate::book::{Book, END, ESCAPE};
use crate::pro_codes::{AGAIN, DENSE, FACTOR, FOUR, ONE, SPARSE, TWO};
use crate::transform::{Cosines, Pair, real, single};
use crate::{Error, Format, grow};
use std::f64::consts::PI;

/// Channels at the most.
const CHANNELS: usize = 8;
/// Bands of a block at the most: as many as there are edges.
const BANDS: usize = EDGES.len();
/// Blocks of a frame at the most, and the power of two that this is.
const BLOCKS: usize = 1 << HALVED;
const HALVED: u32 = 5;
/// Lines of a block at least.
const SHORT: usize = 64;
/// Lines of a frame at the most.
const LONG: usize = 8192;
/// Where bands end, in Hz: they are those of hearing, up to 15,500, which were published by Zwicker, and four beyond.
const EDGES: [u32; 28] = [
    100, 200, 300, 400, 510, 630, 770, 920, 1080, 1270, 1480, 1720, 2000, 2320, 2700, 3150, 3700,
    4400, 5300, 6400, 7700, 9500, 12_000, 15_500, 20_675, 28_575, 41_375, 63_875,
];
/// What the factors of a channel begin at, in dB.
const BEGIN: i32 = 45;
/// A code of a factor says how much more it is than the last, plus this.
const LEVEL: i32 = 60;
/// How loud lines are at first, in dB for 16 bits of a sample.
const STEP: i32 = 90;
/// Lines that are as large as this, or larger, have a code for that, and then by how much.
const LARGE: f32 = 100.0;
/// How loud two channels are that are not joined where others are: about the root of 2.
const APART: f32 = 181.0 / 128.0;
/// The parts of a whole number that the fixed ways to join channels are rounded to.
const FINE: f64 = 256.0;

static FACTOR_BOOK: Book<{ FACTOR.len() }> = Book::new(&FACTOR);
static AGAIN_BOOK: Book<{ AGAIN.len() }> = Book::new(&AGAIN);
static FOUR_BOOK: Book<{ FOUR.len() }> = Book::new(&FOUR);
static TWO_BOOK: Book<{ TWO.len() }> = Book::new(&TWO);
static ONE_BOOK: Book<{ ONE.len() }> = Book::new(&ONE);
static DENSE_BOOK: Book<{ DENSE.len() }> = Book::new(&DENSE);
static SPARSE_BOOK: Book<{ SPARSE.len() }> = Book::new(&SPARSE);

/// What is the same for all blocks of a size.
#[derive(Clone, Debug)]
struct Size {
    count: usize,
    /// Where bands begin, and where the last ends.
    edges: [usize; BANDS + 1],
    bands: usize,
    turn: Cosines,
    rise: Vec<f32>,
}

/// A channel.
#[derive(Clone, Debug)]
struct Channel {
    lines: Vec<f32>,
    /// The end of the block before, from its middle on, and which size it had; none if there is none.
    kept: Vec<f32>,
    before: Option<usize>,
    /// Sound of this frame, and what there is of the next.
    sound: Vec<f32>,
    /// How loud its bands are, in steps of so many dB; and what of it was told last, for blocks of which size.
    factors: [i32; BANDS],
    step: i32,
    told: [i32; BANDS],
    of: Option<usize>,
    is_coded: bool,
    /// How loud all of it is, in dB.
    gain: i32,
    /// How many of its lines are read by codes of several.
    dense: usize,
}

/// How a frame is divided: how long the blocks of each channel are, by how often the longest is halved.
#[derive(Clone, Debug)]
struct Parts {
    sizes: [[u8; BLOCKS]; CHANNELS],
    counts: [usize; CHANNELS],
}

/// Channels that are joined.
#[derive(Clone, Copy, Debug)]
struct Group {
    members: [usize; CHANNELS],
    count: usize,
    /// How much there is of each in each, if they are; and in which bands.
    by: Option<[[f32; CHANNELS]; CHANNELS]>,
    bands: [bool; BANDS],
}

/// A block: which channels have it, and which size it is of.
#[derive(Clone, Copy, Debug)]
struct Block {
    members: [bool; CHANNELS],
    size: usize,
    at: usize,
}

impl Block {
    fn members(self) -> impl Iterator<Item = usize> {
        (0..CHANNELS).zip(self.members).filter_map(|(own, is_in)| is_in.then_some(own))
    }

    fn count(self) -> usize {
        self.members().fold(0, |all, _| all.saturating_add(1))
    }
}

/// How a frame ended.
#[derive(Clone, Copy, Debug)]
struct End {
    is_good: bool,
    /// Another one begins in this packet; and it is known where.
    has_more: bool,
}

/// What frames of the stream have.
#[derive(Clone, Copy, Debug)]
struct Says {
    /// Each says how long it is.
    is_told: bool,
    /// How much louder it should be in a noisy place.
    has_gain: bool,
    /// Version 10's own kind of sound besides.
    is_extended: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Pro {
    /// Lines of a frame.
    long: usize,
    align: usize,
    /// Bits that say how long a frame is.
    width: u8,
    says: Says,
    /// Blocks can be halved so often.
    halved: u32,
    sizes: Vec<Size>,
    channels: Vec<Channel>,
    /// Room of the transform.
    work: Vec<Pair>,
    /// How loud lines are at first, and by what they are measured.
    step: i32,
    full: f64,
    kept: Option<Kept>,
    /// The number that the next packet has; none if any may come.
    number: Option<u32>,
    speakers: u32,
    /// The last frame said that its end is not to be heard: there is no more.
    is_over: bool,
    /// Since it was last asked there was some sound of a kind that nobody has published.
    is_partial: bool,
}

impl Size {
    fn new(long: usize, halved: u32, rate: u32) -> Result<Self, Error> {
        let count = long.wrapping_shr(halved);
        let mut edges = [0; BANDS + 1];
        let mut bands = 0usize;
        let mut last = 0;
        for edge in EDGES {
            let own = crate::wide(count).saturating_mul(2).saturating_mul(edge.into());
            let own = own.checked_div(rate.into()).unwrap_or(0).saturating_add(2) & !3;
            let own = usize::try_from(own).unwrap_or(count).min(count);
            if own > last {
                bands = bands.saturating_add(1);
                last = own;
            }
            if let Some(to) = edges.get_mut(bands) {
                *to = last;
            }
            if own >= count {
                break;
            }
        }
        // (The last band goes on to the end.)
        if let Some(to) = edges.get_mut(bands) {
            *to = count;
        }
        Ok(Self { count, edges, bands, turn: Cosines::new(count)?, rise: crate::rise(count)? })
    }

    fn bands(&self) -> impl Iterator<Item = std::ops::Range<usize>> {
        self.edges
            .iter()
            .zip(self.edges.iter().skip(1))
            .take(self.bands)
            .map(|(from, to)| *from..*to)
    }

    /// Which band of blocks of another size has what is in the middle of this one. (In lines of the longest blocks, both.)
    fn band_of(&self, band: usize, long: usize, other: &Self) -> usize {
        let times = |own: &Self| long.checked_div(own.count).unwrap_or(1);
        let edge = |own: usize| self.edges.get(own).copied().unwrap_or(0);
        let ends = edge(band).saturating_add(edge(band.saturating_add(1))).saturating_sub(1);
        let middle = ends.saturating_mul(times(self)) >> 1;
        let ends = other.edges.iter().skip(1).take(other.bands);
        let before = ends.take_while(|own| own.saturating_mul(times(other)) < middle);
        before.fold(0usize, |all, _| all.saturating_add(1)).min(other.bands.saturating_sub(1))
    }
}

impl Channel {
    fn new(long: usize) -> Result<Self, Error> {
        let (mut lines, mut kept, mut sound) = (Vec::new(), Vec::new(), Vec::new());
        grow(&mut lines, long, 0.0)?;
        grow(&mut kept, long >> 1, 0.0)?;
        grow(&mut sound, long.saturating_mul(2), 0.0)?;
        Ok(Self {
            lines,
            kept,
            before: None,
            sound,
            factors: [0; BANDS],
            step: 1,
            told: [0; BANDS],
            of: None,
            is_coded: false,
            gain: 0,
            dense: 0,
        })
    }

    /// Adds the sound of a block that begins here; or lets the last one end in silence.
    fn sound(&mut self, at: usize, size: usize, sizes: &[Size], work: &mut [Pair]) {
        let long = sizes.first().map_or(0, |own| own.count);
        let last = self.before.unwrap_or(0);
        let (Some(own), Some(before)) = (sizes.get(size), sizes.get(last)) else { return };
        let (half, half_before) = (own.count >> 1, before.count >> 1);
        let lines = self.lines.get_mut(..own.count).unwrap_or_default();
        if self.is_coded {
            own.turn.turn(lines, work);
        } else {
            lines.fill(0.0);
        }
        let (low, high) = lines.split_at_mut_checked(half).unwrap_or_default();
        let kept = self.kept.get_mut(..half_before).unwrap_or_default();
        if self.before.is_none() {
            kept.fill(0.0);
        }
        let from = (long >> 1).saturating_add(at).saturating_sub(half_before);
        let to = self.sound.get_mut(from..).unwrap_or_default();
        let to = to.get_mut(..half_before.saturating_add(half)).unwrap_or_default();
        // What two blocks have in common is as long as the shorter one.
        let rise = if own.count < before.count { &own.rise } else { &before.rise };
        crate::transform::join(kept, high, rise, to);
        for (to, own) in self.kept.iter_mut().zip(low) {
            *to = *own;
        }
        self.before = Some(size);
    }

    /// Lets the last block end in silence from here on.
    fn fade(&mut self, at: usize, sizes: &[Size], work: &mut [Pair]) {
        if let Some(before) = self.before {
            self.is_coded = false;
            self.sound(at, before, sizes, work);
        }
        self.before = None;
    }
}

impl Pro {
    pub(crate) fn new(format: &Format<'_>) -> Result<Self, Error> {
        let Format { rate, align, extra, .. } = *format;
        let two = |at: usize| extra.get(at..)?.first_chunk().map(|own| u16::from_le_bytes(*own));
        let four = |at: usize| extra.get(at..)?.first_chunk().map(|own| u32::from_le_bytes(*own));
        let (Some(deep), Some(speakers), Some(flags)) = (two(0), four(2), two(14)) else {
            return Err(Error::Unknown);
        };
        let channels = if speakers == 0 {
            format.channels
        } else {
            usize::try_from(speakers.count_ones()).unwrap_or(0)
        };
        if !(1..=CHANNELS).contains(&channels)
            || !(1..=32).contains(&deep)
            || !(1..=400_000).contains(&rate)
            || !(1..=usize::from(u16::MAX)).contains(&align)
        {
            return Err(Error::Unknown);
        }
        let power: u32 = match rate {
            ..=16_000 => 9,
            16_001..=22_050 => 10,
            22_051..=48_000 => 11,
            48_001..=96_000 => 12,
            _ => 13,
        };
        let power = match flags & 6 {
            2 => power.saturating_add(1),
            4 => power.saturating_sub(1),
            6 => power.saturating_sub(2),
            _ => power,
        };
        let long = 1usize.wrapping_shl(power);
        let halved = u32::from(flags.wrapping_shr(3) & 7);
        if long > LONG || halved > HALVED || long.wrapping_shr(halved) < SHORT {
            return Err(Error::Unknown);
        }
        let mut sizes = Vec::new();
        sizes.try_reserve_exact(BLOCKS).ok().ok_or(Error::OutOfMemory)?;
        for halved in 0..=halved {
            sizes.push(Size::new(long, halved, rate)?);
        }
        let mut all = Vec::new();
        all.try_reserve_exact(channels).ok().ok_or(Error::OutOfMemory)?;
        for _ in 0..channels {
            all.push(Channel::new(long)?);
        }
        let mut work = Vec::new();
        grow(&mut work, long, (0.0, 0.0))?;
        let width = align.checked_ilog2().unwrap_or(0).saturating_add(4);
        Ok(Self {
            long,
            align,
            width: u8::try_from(width).unwrap_or(0),
            says: Says {
                is_told: flags & 0x40 != 0,
                has_gain: flags & 0x80 != 0,
                is_extended: extra.get(16).is_some_and(|own| own & 1 != 0),
            },
            halved,
            sizes,
            channels: all,
            work,
            step: STEP.saturating_mul(deep.into()) >> 4,
            full: 2f64.powi(i32::from(deep).saturating_sub(1)),
            kept: None,
            number: None,
            speakers,
            is_over: false,
            is_partial: false,
        })
    }

    pub(crate) fn align(&self) -> usize {
        self.align
    }

    pub(crate) fn channels(&self) -> usize {
        self.channels.len()
    }

    pub(crate) fn speakers(&self) -> u32 {
        self.speakers
    }

    /// Some of the sound since the last time is of a kind that is not known.
    pub(crate) fn is_partial(&mut self) -> bool {
        std::mem::take(&mut self.is_partial)
    }

    pub(crate) fn reset(&mut self) {
        self.kept = None;
        self.number = None;
        self.is_over = false;
        self.is_partial = false;
        for own in &mut self.channels {
            own.before = None;
            own.sound.fill(0.0);
        }
    }

    /// The sound that is left when all is over: half a frame. False if something of it is damaged.
    pub(crate) fn finish(&mut self, to: &mut Vec<f32>) -> Result<bool, Error> {
        let mut is_good = true;
        if let Some(kept) = self.kept.take().filter(|_| !self.says.is_told) {
            is_good = self.frames(&mut kept.bits(), to)?;
        }
        for own in &mut self.channels {
            own.fade(0, &self.sizes, &mut self.work);
        }
        if self.is_over {
            return Ok(is_good);
        }
        self.hand((0, self.long >> 1), to)?;
        Ok(is_good)
    }

    /// Hands on the sound of a frame, but for so many samples of its beginning and its end.
    fn hand(&mut self, (before, after): (usize, usize), to: &mut Vec<f32>) -> Result<(), Error> {
        let every = self.channels.len().max(1);
        let from = to.len();
        let count = self.long.saturating_sub(before).saturating_sub(after);
        grow(to, from.saturating_add(count.saturating_mul(every)), 0.0)?;
        for (at, channel) in (0..every).zip(&mut self.channels) {
            let to = to.iter_mut().skip(from.saturating_add(at)).step_by(every);
            let (own, next) = channel.sound.split_at_mut_checked(self.long).unwrap_or_default();
            for (to, own) in to.zip(own.iter().skip(before)) {
                *to = crate::heard(*own);
            }
            for (own, next) in own.iter_mut().zip(next) {
                *own = *next;
                *next = 0.0;
            }
        }
        Ok(())
    }

    /// A frame of which nothing can be read.
    fn silent(&mut self, to: &mut Vec<f32>) -> Result<(), Error> {
        for own in &mut self.channels {
            own.fade(0, &self.sizes, &mut self.work);
        }
        self.hand((0, 0), to)
    }

    /// Reads a packet. False if it is damaged: what is lost of it is silent.
    pub(crate) fn packet(&mut self, data: &[u8], to: &mut Vec<f32>) -> Result<bool, Error> {
        let mut bits = Bits::new(data, 0, data.len().saturating_mul(8));
        let number = bits.get(4);
        bits.skip(2);
        let before = bits.place(self.width);
        if bits.is_over() {
            self.kept = None;
            self.number = None;
            self.silent(to)?;
            return Ok(false);
        }
        let mut is_good = true;
        if self.number.is_some_and(|own| own != number) {
            // Packets are missing, and what is kept does not go on here.
            self.kept = None;
            for own in &mut self.channels {
                own.fade(0, &self.sizes, &mut self.work);
            }
            is_good = false;
        }
        self.number = Some(number.wrapping_add(1) & 15);
        let end = bits.at().saturating_add(before);
        let mut rest = Bits::new(data, bits.at(), end);
        let most = self.align.saturating_mul(16);
        match self.kept.take() {
            Some(mut kept) => {
                if !kept.add(&mut rest, most)? {
                    is_good = false;
                } else if before > bits.left() && !self.is_whole(&kept) {
                    // All of it belongs to a frame that is longer still.
                    self.kept = Some(kept);
                    return Ok(is_good);
                } else if before > 0 || !self.says.is_told {
                    let from = to.len();
                    is_good &= self.frames(&mut kept.bits(), to)?;
                    if to.len() == from {
                        // It is not as long as it says.
                        is_good = false;
                        self.silent(to)?;
                    }
                }
            }
            None if before > 0 && before <= bits.left() => self.silent(to)?,
            None => {}
        }
        if before > bits.left() {
            return Ok(is_good);
        }
        let mut bits = Bits::new(data, end, data.len().saturating_mul(8));
        if self.says.is_told {
            is_good &= self.frames(&mut bits, to)?;
        }
        let mut kept = Kept::new(&bits);
        if kept.add(&mut bits, most)? {
            self.kept = Some(kept);
        }
        Ok(is_good)
    }

    /// A frame says that it has no more bits than there are. (The last packet of a file can say that more are to come.)
    fn is_whole(&self, kept: &Kept) -> bool {
        let mut bits = kept.bits();
        let left = bits.left();
        self.says.is_told && (1..=left).contains(&bits.place(self.width))
    }

    /// Reads all frames that are whole. What is left of the bits belongs to one that is not.
    fn frames(&mut self, bits: &mut Bits<'_>, to: &mut Vec<f32>) -> Result<bool, Error> {
        let mut is_good = true;
        loop {
            let from = bits.at();
            let mut own = bits.clone();
            if self.says.is_told {
                let count = own.place(self.width);
                if count == 0 || count > bits.left() {
                    return Ok(is_good);
                }
                own = Bits::new(bits.data(), own.at(), from.saturating_add(count));
                bits.skip(count);
            } else if bits.left() == 0 {
                return Ok(is_good);
            }
            let end = self.frame(&mut own, to)?;
            is_good &= end.is_good;
            if !self.says.is_told {
                *bits = own;
            }
            if !end.has_more {
                return Ok(is_good);
            }
        }
    }

    /// Reads a frame, of which these are all bits if it says how many it has.
    fn frame(&mut self, bits: &mut Bits<'_>, to: &mut Vec<f32>) -> Result<End, Error> {
        let mut done = [0; CHANNELS];
        let mut cut = (0, 0);
        let own = self.head(bits).and_then(|(parts, own)| {
            cut = own;
            self.blocks(bits, &parts, &mut done)
        });
        // (At the end there is a bit that nobody knows the meaning of, or as many zeros as are wanted and a one; and then whether there are more.)
        let mut has_more = false;
        let mut is_good = own.is_some() && !bits.is_over();
        if self.says.is_told {
            is_good &= bits.left() == 2;
            bits.skip(bits.left().saturating_sub(1));
            has_more = bits.flag();
        } else if is_good {
            while bits.left() > 0 && !bits.flag() {}
            has_more = bits.left() > 0 && bits.flag();
        }
        if !is_good {
            for (own, done) in self.channels.iter_mut().zip(done) {
                if done < self.long {
                    own.fade(done, &self.sizes, &mut self.work);
                }
            }
            cut = (0, 0);
        }
        self.is_over = cut.1 > 0;
        self.hand(cut, to)?;
        Ok(End { is_good, has_more })
    }

    /// Reads what comes before the blocks: how long they are, and how much of the sound is not to be heard.
    fn head(&self, bits: &mut Bits<'_>) -> Option<(Parts, (usize, usize))> {
        let parts = self.parts(bits)?;
        let count = self.channels.len();
        if count > 1 && bits.flag() && bits.flag() {
            // (What could be made of the channels after all.)
            bits.skip(count.saturating_mul(count).saturating_mul(4));
        }
        if self.says.has_gain {
            // (How much louder it should be where there is noise around.)
            bits.skip(8);
        }
        let mut cut = (0, 0);
        if bits.flag() {
            let width = u8::try_from(self.long.checked_ilog2()?.saturating_add(1)).ok()?;
            for own in [&mut cut.0, &mut cut.1] {
                if bits.flag() {
                    *own = bits.place(width);
                }
            }
        }
        Some((parts, cut))
    }

    /// Reads how a frame is divided: always the next block of those channels that have the least so far.
    fn parts(&self, bits: &mut Bits<'_>) -> Option<Parts> {
        let mut parts = Parts { sizes: [[0; BLOCKS]; CHANNELS], counts: [0; CHANNELS] };
        let count = self.channels.len();
        let least = self.long.wrapping_shr(self.halved);
        let is_same = self.halved == 0 || bits.flag();
        let mut filled = [0usize; CHANNELS];
        // Channels that the next block could be of.
        let mut some = count;
        let mut at = 0usize;
        while at < self.long {
            if bits.is_over() {
                return None;
            }
            let is_last = at == self.long.saturating_sub(least);
            let mut has = [false; CHANNELS];
            for (to, filled) in has.iter_mut().zip(filled).take(count) {
                *to = filled == at && (is_same || some == 1 || is_last || bits.flag());
            }
            let size = if is_last { self.halved } else { self.size(bits)? };
            let own = self.long.wrapping_shr(size);
            at = at.saturating_add(own);
            let places = parts.sizes.iter_mut().zip(&mut parts.counts);
            for ((has, filled), (sizes, count)) in
                has.iter().zip(&mut filled).zip(places).take(count)
            {
                if *has {
                    *sizes.get_mut(*count)? = u8::try_from(size).ok()?;
                    *count = count.saturating_add(1);
                    *filled = filled.saturating_add(own);
                    if *filled > self.long {
                        return None;
                    }
                } else if *filled <= at {
                    if *filled < at {
                        some = 0;
                        at = *filled;
                    }
                    some = some.saturating_add(1);
                }
            }
        }
        Some(parts)
    }

    /// Reads how often the longest block is halved.
    fn size(&self, bits: &mut Bits<'_>) -> Option<u32> {
        let width = u8::try_from(self.halved.checked_ilog2()?.saturating_add(1)).ok()?;
        let own = if matches!(self.halved, 2 | 4) {
            // (With as many sizes as these, a bit says that it is not.)
            if bits.flag() { bits.get(width.saturating_sub(1)).saturating_add(1) } else { 0 }
        } else {
            bits.get(width)
        };
        Some(own).filter(|own| *own <= self.halved)
    }

    /// Reads all blocks of a frame, and makes their sound. `done` is how much there is of each channel.
    fn blocks(
        &mut self,
        bits: &mut Bits<'_>,
        parts: &Parts,
        done: &mut [usize; CHANNELS],
    ) -> Option<()> {
        let count = self.channels.len();
        let mut numbers = [0usize; CHANNELS];
        for own in &mut self.channels {
            own.of = None;
        }
        loop {
            let at = done.iter().take(count).copied().min().filter(|own| *own < self.long);
            let Some(at) = at else { return Some(()) };
            let next = |channel: usize| {
                let number = *numbers.get(channel)?;
                parts.sizes.get(channel)?.get(number).copied().map(usize::from)
            };
            let first = (0..count).find(|own| done.get(*own) == Some(&at)).and_then(next)?;
            let mut block = Block { members: [false; CHANNELS], size: first, at };
            for (channel, to) in (0..count).zip(&mut block.members) {
                *to = done.get(channel) == Some(&at) && next(channel) == Some(first);
            }
            self.block(bits, block, &numbers)?;
            let own = self.long.checked_shr(u32::try_from(first).ok()?)?;
            for channel in block.members() {
                let (done, number) = (done.get_mut(channel)?, numbers.get_mut(channel)?);
                *done = done.saturating_add(own);
                *number = number.saturating_add(1);
            }
        }
    }

    /// Reads a block, and makes its sound.
    fn block(
        &mut self,
        bits: &mut Bits<'_>,
        block: Block,
        numbers: &[usize; CHANNELS],
    ) -> Option<()> {
        if bits.flag() {
            // (Nothing, to make a packet full; or what version 10 has more, which nobody has published.)
            let mut count = bits.place(2);
            if count == 0 {
                let width = u8::try_from(bits.get(4)).ok()?;
                count = bits.place(width).saturating_add(1);
            }
            // (What only fills a packet has less than a byte in such streams.)
            self.is_partial |= self.says.is_extended && count > 7;
            bits.skip(count);
        }
        if bits.flag() {
            return None;
        }
        let groups = self.groups(bits, block)?;
        for channel in block.members() {
            self.channels.get_mut(channel)?.is_coded = bits.flag();
        }
        if bits.is_over() {
            return None;
        }
        let is_coded =
            |own: &Self, channel: usize| own.channels.get(channel).is_some_and(|own| own.is_coded);
        if block.members().any(|channel| is_coded(self, channel)) {
            let is_split = self.loudness(bits, block)?;
            for channel in block.members() {
                let is_first = numbers.get(channel) == Some(&0);
                self.factors(bits, (channel, block.size), is_first)?;
            }
            let own = self.sizes.get(block.size)?;
            for channel in block.members() {
                let channel = self.channels.get_mut(channel)?;
                let lines = channel.lines.get_mut(..own.count)?;
                lines.fill(0.0);
                if channel.is_coded {
                    values(bits, channel.dense, is_split, lines)?;
                }
                // (Others can be in it.)
                channel.is_coded = true;
            }
            for group in groups.iter().flatten() {
                self.join(group, block.size);
            }
            for channel in block.members() {
                self.scale(channel, block.size);
            }
        }
        for channel in block.members() {
            self.channels.get_mut(channel)?.sound(
                block.at,
                block.size,
                &self.sizes,
                &mut self.work,
            );
        }
        Some(())
    }

    /// Reads which channels are joined, and how.
    fn groups(&self, bits: &mut Bits<'_>, block: Block) -> Option<[Option<Group>; CHANNELS]> {
        let mut all = [None; CHANNELS];
        if self.channels.len() == 1 {
            return Some(all);
        }
        if bits.flag() {
            return None;
        }
        let bands = self.sizes.get(block.size)?.bands;
        let mut free = block.members;
        let mut left = block.count();
        // (Some can be of none; and then there are channels left that are in none.)
        for to in all.iter_mut().take(left) {
            if left == 0 {
                break;
            }
            let mut group =
                Group { members: [0; CHANNELS], count: 0, by: None, bands: [false; BANDS] };
            for (channel, free) in (0..CHANNELS).zip(&mut free) {
                if *free && (left <= 2 || bits.flag()) {
                    *free = false;
                    *group.members.get_mut(group.count)? = channel;
                    group.count = group.count.saturating_add(1);
                }
            }
            left = left.saturating_sub(group.count);
            group.by = match group.count {
                2 if !bits.flag() => Some(pair(self.channels.len() == 2)),
                // (A second way for two that was never seen.)
                2 if bits.flag() => return None,
                3.. if bits.flag() => {
                    Some(if bits.flag() { turned(bits, group.count) } else { fixed(group.count) })
                }
                _ => None,
            };
            if group.by.is_some() {
                let is_all = bits.flag();
                for own in group.bands.iter_mut().take(bands) {
                    *own = is_all || bits.flag();
                }
            }
            *to = Some(group);
        }
        (!bits.is_over()).then_some(all)
    }

    /// Reads how loud all is, and how many lines are read by codes of several. True if that is told.
    fn loudness(&mut self, bits: &mut Bits<'_>, block: Block) -> Option<bool> {
        let lines = self.sizes.get(block.size)?.count;
        let is_split = bits.flag();
        let width = u8::try_from((lines >> 2).checked_ilog2()?.saturating_add(1)).ok()?;
        for channel in block.members() {
            let own = if is_split { bits.place(width).saturating_mul(4) } else { lines };
            self.channels.get_mut(channel)?.dense = Some(own).filter(|own| *own <= lines)?;
        }
        // (Of six bits, with a sign; the least and the most go on.)
        let own = i32::try_from(bits.get(6)).ok()?;
        let mut step = if own >= 32 { own.saturating_sub(64) } else { own };
        if matches!(step, -32 | 31) {
            let mut more = 0i32;
            while !bits.is_over() {
                let own = i32::try_from(bits.get(5)).ok()?;
                more = more.saturating_add(own);
                if own != 31 {
                    break;
                }
            }
            step = if step < 0 { step.saturating_sub(more) } else { step.saturating_add(more) };
        }
        let step = step.saturating_add(self.step);
        let width = if block.count() > 1 { u8::try_from(bits.get(3)).ok()? } else { 0 };
        for channel in block.members() {
            let mut own = step;
            if block.count() > 1 && bits.flag() {
                own = own.saturating_add(i32::try_from(bits.get(width)).ok()?).saturating_add(1);
            }
            self.channels.get_mut(channel)?.gain = own;
        }
        (!bits.is_over()).then_some(is_split)
    }

    /// Reads how loud the bands of a channel are.
    fn factors(
        &mut self,
        bits: &mut Bits<'_>,
        (channel, size): (usize, usize),
        is_first: bool,
    ) -> Option<()> {
        let own = self.sizes.get(size)?;
        let channel = self.channels.get_mut(channel)?;
        if let Some(of) = channel.of {
            let other = self.sizes.get(of)?;
            for (band, to) in (0..own.bands).zip(&mut channel.factors) {
                *to = channel.told.get(own.band_of(band, self.long, other)).copied()?;
            }
        }
        if !is_first && !bits.flag() {
            return Some(());
        }
        if channel.of.is_none() {
            channel.step = i32::try_from(bits.get(2)).ok()?.saturating_add(1);
            let mut last = BEGIN.checked_div(channel.step)?;
            for to in channel.factors.iter_mut().take(own.bands) {
                let [more, _] = FACTOR_BOOK.read(bits);
                last = last.saturating_add(i32::from(more)).saturating_sub(LEVEL);
                *to = last;
            }
        } else {
            let mut at = 0usize;
            while at < own.bands {
                let code = AGAIN_BOOK.read(bits);
                let (skip, more, is_plus) = match code {
                    END => break,
                    ESCAPE => {
                        let more = i32::try_from(bits.get(8)).ok()?;
                        (bits.place(5), more, bits.flag())
                    }
                    [skip, more] => (skip.into(), more.into(), bits.flag()),
                };
                at = at.saturating_add(skip);
                let to = channel.factors.get_mut(..own.bands)?.get_mut(at)?;
                *to = if is_plus { to.saturating_add(more) } else { to.saturating_sub(more) };
                at = at.saturating_add(1);
            }
        }
        channel.told = channel.factors;
        channel.of = Some(size);
        (!bits.is_over()).then_some(())
    }

    /// Makes channels of what was joined.
    fn join(&mut self, group: &Group, size: usize) {
        let (Some(by), Some(own)) = (group.by, self.sizes.get(size)) else { return };
        for (range, is_joined) in own.bands().zip(group.bands) {
            if let ([one, other], [first, second, ..]) = (self.channels.as_mut_slice(), by) {
                let one = one.lines.get_mut(range.clone()).unwrap_or_default();
                let other = other.lines.get_mut(range).unwrap_or_default();
                for (one, other) in one.iter_mut().zip(other) {
                    (*one, *other) = if is_joined {
                        (*one * first[0] + *other * first[1], *one * second[0] + *other * second[1])
                    } else {
                        (*one * APART, *other * APART)
                    };
                }
                continue;
            }
            if !is_joined {
                continue;
            }
            for line in range {
                let mut all = [0f32; CHANNELS];
                for (to, member) in all.iter_mut().zip(group.members).take(group.count) {
                    *to = self
                        .channels
                        .get(member)
                        .and_then(|own| own.lines.get(line))
                        .copied()
                        .unwrap_or(0.0);
                }
                for (by, member) in by.iter().zip(group.members).take(group.count) {
                    let to = self.channels.get_mut(member).and_then(|own| own.lines.get_mut(line));
                    if let Some(to) = to {
                        *to = by.iter().zip(all).fold(0.0, |sum, (by, own)| sum + by * own);
                    }
                }
            }
        }
    }

    /// Makes the lines of a channel as loud as they were.
    fn scale(&mut self, channel: usize, size: usize) {
        let (Some(own), Some(channel)) = (self.sizes.get(size), self.channels.get_mut(channel))
        else {
            return;
        };
        let most = channel.factors.iter().take(own.bands).copied().max().unwrap_or(0);
        // (Less than 0: the transform has the other sign than these streams mean.)
        let full = -1.0 / (real(own.count >> 1).max(1.0) * self.full);
        for (range, factor) in own.bands().zip(channel.factors) {
            let less = most.saturating_sub(factor).saturating_mul(channel.step);
            let loud = 10f64.powf(f64::from(channel.gain.saturating_sub(less)) / 20.0);
            let by = single(loud * full);
            for own in channel.lines.get_mut(range).unwrap_or_default() {
                *own *= by;
            }
        }
    }
}

/// How two channels are joined: as their half sum and difference; where there are more, both are as loud together as alone.
fn pair(is_all: bool) -> [[f32; CHANNELS]; CHANNELS] {
    let own = if is_all { 1.0 } else { APART / 2.0 };
    let mut by = [[0.0; CHANNELS]; CHANNELS];
    by[0][0] = own;
    by[0][1] = -own;
    by[1][0] = own;
    by[1][1] = own;
    by
}

/// How three or more are joined that say no more: by a cosine transform.
fn fixed(count: usize) -> [[f32; CHANNELS]; CHANNELS] {
    let mut by = [[0.0; CHANNELS]; CHANNELS];
    // (Of three, the last is between the others.)
    let rows = if count == 3 { [0, 2, 1, 3, 4, 5, 6, 7] } else { [0, 1, 2, 3, 4, 5, 6, 7] };
    for (row, to) in rows.into_iter().zip(&mut by).take(count) {
        for (wave, to) in (0..count).zip(to) {
            let loud = (if wave == 0 { 1.0 } else { 2.0 } / real(count)).sqrt();
            let own = loud * (PI * (real(row) + 0.5) * real(wave) / real(count)).cos();
            *to = single((own * FINE).round() / FINE);
        }
    }
    by
}

/// How channels are joined by angles: each pair of them is turned, by so many 64ths of a half turn.
fn turned(bits: &mut Bits<'_>, count: usize) -> [[f32; CHANNELS]; CHANNELS] {
    /// Pairs of as many channels as there can be.
    const PAIRS: usize = CHANNELS * (CHANNELS - 1) / 2;
    let mut angles = [0u32; PAIRS];
    let pairs = count.saturating_mul(count.saturating_sub(1)) >> 1;
    for to in angles.iter_mut().take(pairs) {
        *to = bits.get(6);
    }
    let mut by = [[0.0; CHANNELS]; CHANNELS];
    for (at, row) in (0..count).zip(&mut by) {
        if let Some(to) = row.get_mut(at) {
            *to = if bits.flag() { 1.0 } else { -1.0 };
        }
    }
    let mut angles = angles.into_iter();
    for second in 1..count {
        for (first, angle) in (0..second).zip(angles.by_ref()) {
            let (sine, cosine) = (PI * f64::from(angle) / 64.0).sin_cos();
            let (sine, cosine) = (single(sine), single(cosine));
            let (one, other) = by.split_at_mut_checked(second).unwrap_or_default();
            let (Some(one), Some(other)) = (one.get_mut(first), other.first_mut()) else {
                continue;
            };
            for (one, other) in one.iter_mut().zip(other).take(second.saturating_add(1)) {
                (*one, *other) = (*one * sine - *other * cosine, *one * cosine + *other * sine);
            }
        }
    }
    by
}

/// A number of any size, after how many bits it has.
fn large(bits: &mut Bits<'_>) -> f32 {
    let mut count = 8u8;
    for more in [8, 8, 7] {
        if !bits.flag() {
            break;
        }
        count = count.saturating_add(more);
    }
    single(f64::from(bits.get(count)))
}

/// Four lines, without their signs.
fn four(bits: &mut Bits<'_>) -> [f32; 4] {
    let [own, is_known] = FOUR_BOOK.read(bits);
    let part = |own: u16, by: u32| f32::from(own.wrapping_shr(by) & 15);
    if is_known != 0 {
        return [12, 8, 4, 0].map(|by| part(own, by));
    }
    let mut two = || {
        let [own, is_known] = TWO_BOOK.read(bits);
        if is_known != 0 {
            return [part(own, 4), part(own, 0)];
        }
        [(); 2].map(|()| {
            let [own, is_known] = ONE_BOOK.read(bits);
            if is_known != 0 { f32::from(own) } else { LARGE + large(bits) }
        })
    };
    let ([one, two], [three, four]) = (two(), two());
    [one, two, three, four]
}

/// Reads the lines of a block: four at a time as far as they are dense, and then how many are 0, and one; and so on.
fn values(bits: &mut Bits<'_>, dense: usize, is_split: bool, lines: &mut [f32]) -> Option<()> {
    let is_other = bits.flag();
    let count = lines.len();
    let mut at = 0usize;
    // (Where it is not told how many, they end where there were so many zeros.)
    let (mut zeros, most) = (0usize, count.wrapping_shr(8));
    let mut is_dense = true;
    for own in lines.get_mut(..dense)?.as_chunks_mut::<4>().0 {
        if !is_split && !is_dense {
            break;
        }
        *own = four(bits);
        for own in own {
            if *own > 0.0 {
                if !bits.flag() {
                    *own = -*own;
                }
                zeros = 0;
            } else {
                zeros = zeros.saturating_add(1);
                is_dense &= zeros <= most;
            }
        }
        at = at.saturating_add(4);
        if bits.is_over() {
            return None;
        }
    }
    let rest = lines.get_mut(at..)?;
    let width = u8::try_from(count.checked_ilog2()?).ok()?;
    if is_other {
        sparse(bits, &SPARSE_BOOK, width, rest)
    } else {
        sparse(bits, &DENSE_BOOK, width, rest)
    }
}

/// Lines most of which are 0.
fn sparse<const N: usize>(
    bits: &mut Bits<'_>,
    book: &Book<N>,
    width: u8,
    to: &mut [f32],
) -> Option<()> {
    let mut at = 0usize;
    while at < to.len() {
        let code = book.read(bits);
        let (zeros, own) = match code {
            END => return Some(()),
            ESCAPE => {
                let own = large(bits);
                let zeros = match () {
                    () if !bits.flag() => 0,
                    () if !bits.flag() => bits.place(2).saturating_add(1),
                    () if !bits.flag() => bits.place(width).saturating_add(4),
                    () => return None,
                };
                (zeros, own)
            }
            [zeros, own] => (zeros.into(), f32::from(own)),
        };
        let own = if bits.flag() { own } else { -own };
        at = at.saturating_add(zeros);
        *to.get_mut(at).filter(|_| !bits.is_over())? = own;
        at = at.saturating_add(1);
    }
    Some(())
}
