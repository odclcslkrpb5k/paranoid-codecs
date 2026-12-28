//! How Professional and Lossless pack frames into packets, and divide them into blocks.

use crate::bits::{Bits, Kept};
use crate::{Error, Part};

/// Channels at the most.
pub(crate) const CHANNELS: usize = 8;
/// Blocks of a frame at the most.
pub(crate) const BLOCKS: usize = 32;

/// How a frame ended.
#[derive(Clone, Copy, Debug)]
pub(crate) struct End {
    pub(crate) is_good: bool,
    /// Another one begins in this packet.
    pub(crate) has_more: bool,
}

/// Who makes sound of frames.
pub(crate) trait Frames {
    /// Reads a frame, of which these are all bits if frames say how many they have.
    fn frame(&mut self, bits: &mut Bits<'_>, to: &mut Vec<f32>) -> Result<End, Error>;
    /// Hands on a frame of which there is nothing.
    fn silent(&mut self, to: &mut Vec<f32>) -> Result<(), Error>;
    /// How much later a frame's sound is handed on than its time is, in samples of all channels: a frame, where they overlap. What the first one
    /// cuts off that was handed on since this was asked last is not in it.
    fn lag(&mut self) -> usize;
    /// A frame could not be read since this was asked last, as nothing it can begin with was there since a jump.
    fn is_early(&mut self) -> bool;
    /// What comes next does not follow what was there.
    fn lose(&mut self);
}

/// Packets, each of which can begin in the middle of a frame.
#[derive(Clone, Debug)]
pub(crate) struct Packets {
    align: usize,
    /// Bits that say how long a frame is.
    width: u8,
    /// Each frame says how long it is.
    is_told: bool,
    kept: Option<Kept>,
    /// The number that the next packet has; none if any may come.
    number: Option<u32>,
}

impl Packets {
    pub(crate) fn new(align: usize, is_told: bool) -> Self {
        let width = align.checked_ilog2().unwrap_or(0).saturating_add(4);
        Self { align, width: u8::try_from(width).unwrap_or(0), is_told, kept: None, number: None }
    }

    pub(crate) fn align(&self) -> usize {
        self.align
    }

    pub(crate) fn reset(&mut self) {
        self.kept = None;
        self.number = None;
    }

    /// The frames that are left when all is over: where they do not say how long they are, those of the last packet. False if one is damaged.
    pub(crate) fn finish(
        &mut self,
        to: &mut Vec<f32>,
        own: &mut impl Frames,
    ) -> Result<bool, Error> {
        match self.kept.take().filter(|_| !self.is_told) {
            Some(kept) => self.frames(&mut kept.bits(), to, own),
            None => Ok(true),
        }
    }

    /// Reads a packet. What is damaged of it is silent.
    pub(crate) fn packet(
        &mut self,
        data: &[u8],
        to: &mut Vec<f32>,
        own: &mut impl Frames,
    ) -> Result<Part, Error> {
        let begin = to.len();
        let mut bits = Bits::new(data, 0, data.len().saturating_mul(8));
        let number = bits.get(4);
        bits.skip(2);
        let before = bits.place(self.width);
        if bits.is_over() {
            self.reset();
            own.lose();
            own.silent(to)?;
            return Ok(Part { is_good: false, early: 0 });
        }
        let mut is_good = true;
        if self.number.is_some_and(|own| own != number) {
            // Packets are missing, and what is kept does not go on here.
            self.kept = None;
            own.lose();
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
                    return Ok(Part { is_good, early: 0 });
                } else if before > 0 || !self.is_told {
                    let from = to.len();
                    is_good &= self.frames(&mut kept.bits(), to, own)?;
                    if own.is_early() && !self.is_told {
                        // (Who does not know how many frames were there cannot say when those that could be read are to be heard.)
                        to.truncate(from);
                        own.silent(to)?;
                    }
                    if to.len() == from {
                        // It is not as long as it says.
                        is_good = false;
                        own.lose();
                        own.silent(to)?;
                    }
                }
            }
            None if before > 0 && before <= bits.left() => own.silent(to)?,
            None => {}
        }
        let early = to.len().saturating_sub(begin);
        // (Of a frame that began before, what it cuts off does not count: it is before all that is handed on.)
        own.lag();
        let whole = own.lag();
        if before > bits.left() {
            return Ok(Part { is_good, early });
        }
        let mut bits = Bits::new(data, end, data.len().saturating_mul(8));
        if self.is_told {
            is_good &= self.frames(&mut bits, to, own)?;
        }
        let mut kept = Kept::new(&bits);
        if kept.add(&mut bits, most)? {
            self.kept = Some(kept);
        }
        let lag = if early == 0 { own.lag() } else { whole };
        let early = early.saturating_add(lag);
        Ok(Part { is_good, early })
    }

    /// A frame says that it has no more bits than there are. (The last packet of a file can say that more are to come.)
    fn is_whole(&self, kept: &Kept) -> bool {
        let mut bits = kept.bits();
        let left = bits.left();
        self.is_told && (1..=left).contains(&bits.place(self.width))
    }

    /// Reads all frames that are whole. What is left of the bits belongs to one that is not.
    fn frames(
        &self,
        bits: &mut Bits<'_>,
        to: &mut Vec<f32>,
        sound: &mut impl Frames,
    ) -> Result<bool, Error> {
        let mut is_good = true;
        loop {
            let from = bits.at();
            let mut own = bits.clone();
            if self.is_told {
                let count = own.place(self.width);
                if count == 0 || count > bits.left() {
                    return Ok(is_good);
                }
                own = Bits::new(bits.data(), own.at(), from.saturating_add(count));
                bits.skip(count);
            } else if bits.left() == 0 {
                return Ok(is_good);
            }
            let end = sound.frame(&mut own, to)?;
            is_good &= end.is_good;
            if !self.is_told {
                *bits = own;
            }
            if !end.has_more {
                return Ok(is_good);
            }
        }
    }
}

/// Reads how much of a frame's sound is not to be heard: at its beginning, and at its end.
pub(crate) fn cut(bits: &mut Bits<'_>, long: usize) -> Option<(usize, usize)> {
    let mut cut = (0, 0);
    if bits.flag() {
        let width = u8::try_from(long.checked_ilog2()?.saturating_add(1)).ok()?;
        for own in [&mut cut.0, &mut cut.1] {
            if bits.flag() {
                *own = bits.place(width);
            }
        }
    }
    Some(cut)
}

/// Samples of each channel that a frame has.
pub(crate) fn long(rate: u32, flags: u16) -> usize {
    let power: u32 = match rate {
        ..=16_000 => 9,
        16_001..=22_050 => 10,
        22_051..=48_000 => 11,
        48_001..=96_000 => 12,
        _ => 13,
    };
    1usize.wrapping_shl(match flags & 6 {
        2 => power.saturating_add(1),
        4 => power.saturating_sub(1),
        6 => power.saturating_sub(2),
        _ => power,
    })
}

/// How a frame is divided: how long the blocks of each channel are.
#[derive(Clone, Debug)]
pub(crate) struct Parts {
    sizes: [[usize; BLOCKS]; CHANNELS],
    counts: [usize; CHANNELS],
    channels: usize,
    long: usize,
}

impl Parts {
    /// Reads how a frame is divided: always the next block of those channels that have the least so far. `size` reads how long one is, which is `least`
    /// or more.
    pub(crate) fn read(
        bits: &mut Bits<'_>,
        (long, least): (usize, usize),
        channels: usize,
        is_same: bool,
        size: impl Fn(&mut Bits<'_>) -> Option<usize>,
    ) -> Option<Self> {
        let mut parts =
            Self { sizes: [[0; BLOCKS]; CHANNELS], counts: [0; CHANNELS], channels, long };
        let mut filled = [0usize; CHANNELS];
        // Channels that the next block could be of.
        let mut some = channels;
        let mut at = 0usize;
        while at < long {
            let is_last = at == long.saturating_sub(least);
            let mut has = [false; CHANNELS];
            for (to, filled) in has.iter_mut().zip(filled).take(channels) {
                *to = filled == at && (is_same || some == 1 || is_last || bits.flag());
            }
            let own = if is_last { least } else { size(bits)? };
            // (A block that no channel has is none.)
            if own == 0 || bits.is_over() || !has.contains(&true) {
                return None;
            }
            at = at.saturating_add(own);
            let places = parts.sizes.iter_mut().zip(&mut parts.counts);
            for ((has, filled), (sizes, count)) in
                has.iter().zip(&mut filled).zip(places).take(channels)
            {
                if *has {
                    *sizes.get_mut(*count)? = own;
                    *count = count.saturating_add(1);
                    *filled = filled.saturating_add(own);
                    if *filled > long {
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
}

/// A block: which channels have it, how long it is, and where in the frame it begins.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Block {
    pub(crate) members: [bool; CHANNELS],
    pub(crate) count: usize,
    pub(crate) at: usize,
}

impl Block {
    pub(crate) fn members(self) -> impl Iterator<Item = usize> {
        (0..CHANNELS).zip(self.members).filter_map(|(own, is_in)| is_in.then_some(own))
    }

    pub(crate) fn width(self) -> usize {
        self.members().fold(0, |all, _| all.saturating_add(1))
    }
}

/// How far each channel of a frame is: how much of it is there, in how many blocks.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Walk {
    pub(crate) done: [usize; CHANNELS],
    pub(crate) numbers: [usize; CHANNELS],
}

impl Walk {
    /// The next block; none if that is all.
    pub(crate) fn next(&self, parts: &Parts) -> Option<Block> {
        let count = parts.channels;
        let at = self.done.iter().take(count).copied().min().filter(|own| *own < parts.long)?;
        let next =
            |channel: usize| parts.sizes.get(channel)?.get(*self.numbers.get(channel)?).copied();
        let own = (0..count).find(|own| self.done.get(*own) == Some(&at)).and_then(next)?;
        let mut block = Block { members: [false; CHANNELS], count: own, at };
        for (channel, to) in (0..count).zip(&mut block.members) {
            *to = self.done.get(channel) == Some(&at) && next(channel) == Some(own);
        }
        Some(block)
    }

    /// That one is there.
    pub(crate) fn pass(&mut self, block: &Block) {
        for ((done, number), is_in) in
            self.done.iter_mut().zip(&mut self.numbers).zip(block.members)
        {
            if is_in {
                *done = done.saturating_add(block.count);
                *number = number.saturating_add(1);
            }
        }
    }
}
