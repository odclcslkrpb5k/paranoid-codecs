//! Sound without loss (XLL, 8): what the core lacks, or all of it.

use crate::bits::Bits;
use crate::factors::{MIXED, PAST, UNMIXED};
use crate::filter::times;
use crate::substream::{Lossless as Place, is_whole};
use crate::{OutOfMemory, grow};

/// What a frame begins with.
const MARK: u32 = 0x41A2_9547;
/// Sets of channels, and channels of a set, at the most: more than any stream is known to have.
pub(crate) const SETS: usize = 3;
pub(crate) const CHANNELS: usize = 8;
/// Pieces of a frame at the most, those of all sets and of both halves of the pitches: what decoders take.
const PIECES: usize = 1024;
/// Samples of a piece of a frame, and of a frame, at the most, for each half of the pitches.
const PIECE: usize = 512;
const LONG: usize = 65_536;
/// Samples from which one is foretold at the most.
const ORDER: usize = 15;
/// Samples of the lower half before a frame that its upper half needs.
pub(crate) const BEFORE: usize = 8;
/// The number in [`MIXED`] that the first of [`UNMIXED`] belongs to.
pub(crate) const FIRST: usize = 41;
/// Bytes of a frame, and of frames that are kept for later, at the most (`FrmSize`).
pub(crate) const KEPT: usize = 240 << 10;

/// How a half of the pitches of a set is stored.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Half {
    /// The channel that each is, once two and two were told apart; and by how much the first of two is in the second, times 8.
    pub(crate) order: [usize; CHANNELS],
    is_paired: bool,
    pub(crate) pairs: [i32; CHANNELS / 2],
    /// Out of how many samples one is foretold, and how; or how many times each is what it is more than the last.
    pub(crate) orders: [usize; CHANNELS],
    pub(crate) past: [[i32; ORDER]; CHANNELS],
    pub(crate) fixed: [usize; CHANNELS],
    /// Its channels have those of this set in them.
    pub(crate) is_mixed: bool,
    /// Bytes at the end of each piece for the lowest bits, how many bits of a sample those are, and how many of them were left out.
    lows: usize,
    pub(crate) low_bits: [u32; CHANNELS],
    pub(crate) lost: [u32; CHANNELS],
}

/// One that nothing was read for yet: all is 0, as nothing in it is used before it is read.
const HALF: Half = Half {
    order: [0; CHANNELS],
    is_paired: false,
    pairs: [0; CHANNELS / 2],
    orders: [0; CHANNELS],
    past: [[0; ORDER]; CHANNELS],
    fixed: [0; CHANNELS],
    is_mixed: false,
    lows: 0,
    low_bits: [0; CHANNELS],
    lost: [0; CHANNELS],
};

/// Channels that belong together.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Set {
    pub(crate) channels: usize,
    /// Bits of channels that are whole, without the core.
    pub(crate) whole: usize,
    /// Bits of a sample, and of the room that it has.
    pub(crate) depth: u32,
    pub(crate) room: u32,
    /// Samples a second of each half.
    pub(crate) rate: u32,
    pub(crate) is_first: bool,
    /// It is mixed into the sets before it, which are played with it.
    pub(crate) is_mixed: bool,
    pub(crate) is_member: bool,
    /// Its channels are for these speakers, by their numbers (table 7-9).
    pub(crate) speakers: [u32; CHANNELS],
    /// Channels of the sets before it.
    pub(crate) before: usize,
    /// How loud each of its channels is in each one before; and by how much those were made quieter, and are to be made louder.
    pub(crate) mixed: [[i32; CHANNELS]; SETS * CHANNELS],
    quieter: [i32; SETS * CHANNELS],
    pub(crate) louder: [i32; SETS * CHANNELS],
    pub(crate) halves: usize,
    pub(crate) half: [Half; 2],
    /// How many bits say how long codes are.
    long: u32,
    ways: Ways,
}

/// How the codes of a piece are made: it is kept for the next ones.
#[derive(Clone, Copy, Debug, Default)]
struct Ways {
    is_one: bool,
    /// They are codes of Rice, with this many bits as they are; if not, numbers of this many bits.
    is_rice: [bool; CHANNELS],
    /// Of the first samples, which nothing foretells, and of the others.
    first: [u32; CHANNELS],
    others: [u32; CHANNELS],
    /// How many first samples there are.
    count: [usize; CHANNELS],
    /// Bits of samples that are much larger than the others, if there are such.
    large: [u32; CHANNELS],
}

/// One that nothing was read for yet, as [`HALF`].
const SET: Set = Set {
    channels: 0,
    whole: 0,
    depth: 0,
    room: 0,
    rate: 0,
    is_first: true,
    is_mixed: false,
    is_member: false,
    speakers: [0; CHANNELS],
    before: 0,
    mixed: [[0; CHANNELS]; SETS * CHANNELS],
    quieter: [0; SETS * CHANNELS],
    louder: [0; SETS * CHANNELS],
    halves: 1,
    half: [HALF; 2],
    long: 0,
    ways: Ways {
        is_one: false,
        is_rice: [false; CHANNELS],
        first: [0; CHANNELS],
        others: [0; CHANNELS],
        count: [0; CHANNELS],
        large: [0; CHANNELS],
    },
};

/// What a frame says of all of it (8.3.1).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Head {
    /// Bytes of the frame.
    size: usize,
    pub(crate) sets: usize,
    pieces: usize,
    /// Samples of a piece, by how many times two; and of the frame.
    piece: u32,
    pub(crate) samples: usize,
    /// Bits of a piece's size, and of what says which speakers there are.
    long: u32,
    mask: u32,
    /// Which parts of a piece have a sum.
    sums: u32,
    pub(crate) has_lows: bool,
    pub(crate) fixed_lows: u32,
}

/// How a frame ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// It is there, and this many bytes were read.
    Read(usize),
    /// No frame begins here.
    NoFrame,
    /// It is not what it was, or of a kind that no stream is known to be.
    Damaged,
}

/// The sound of the last frame, and room for more.
#[derive(Clone, Debug)]
pub(crate) struct Lossless {
    pub(crate) head: Head,
    pub(crate) sets: [Set; SETS],
    sizes: Vec<u32>,
    /// Samples of each channel, those of a half after [`BEFORE`] of what comes before them.
    pub(crate) high: Vec<i32>,
    pub(crate) lows: Vec<i32>,
    /// Bytes that belong to later packets, and how many of these have to come before they are played.
    kept: Vec<u8>,
    later: u32,
    stream: u32,
}

/// A number whose lowest bit says that it is less than 0.
fn apart(own: u32) -> i32 {
    own.wrapping_shr(1).cast_signed() ^ (own & 1).cast_signed().wrapping_neg()
}

/// A code of Rice: as many bits of 0 as the number has times 2^`long`, a 1, and the rest of it.
fn rice(bits: &mut Bits<'_>, long: u32) -> i32 {
    let mut count = 0u32;
    loop {
        let next = bits.next();
        let zeros = next.leading_zeros();
        count = count.wrapping_add(zeros);
        if next != 0 || bits.is_over() {
            bits.skip(usize::try_from(zeros).unwrap_or(0).saturating_add(1));
            break;
        }
        bits.skip(32);
    }
    apart(count.wrapping_shl(long) | bits.read(long))
}

/// How loud a channel is, of 9 bits: the highest says that it is not turned round. Returns that, and where it is in [`MIXED`].
fn loudness(bits: &mut Bits<'_>) -> (bool, usize) {
    (bits.flag(), bits.count(8))
}

fn signed(is_plain: bool, own: i32) -> i32 {
    if is_plain { own } else { own.wrapping_neg() }
}

impl Lossless {
    pub(crate) const fn new() -> Self {
        Self {
            head: Head {
                size: 0,
                sets: 0,
                pieces: 0,
                piece: 0,
                samples: 0,
                long: 0,
                mask: 0,
                sums: 0,
                has_lows: false,
                fixed_lows: 0,
            },
            sets: [SET; SETS],
            sizes: Vec::new(),
            high: Vec::new(),
            lows: Vec::new(),
            kept: Vec::new(),
            later: 0,
            stream: 0,
        }
    }

    /// Forgets what is kept for later.
    pub(crate) fn reset(&mut self) {
        self.kept.clear();
        self.later = 0;
    }

    /// Reads what a packet has. Frames of many bytes are stored before they are needed, a part of them in each packet: what is not
    /// needed yet is kept.
    pub(crate) fn packet(
        &mut self,
        data: &[u8],
        from: &Place,
        has_speakers: bool,
    ) -> Result<End, OutOfMemory> {
        if from.stream != self.stream {
            self.reset();
            self.stream = from.stream;
        }
        if self.kept.is_empty() {
            let mut own = data;
            let mut end = self.read(own, has_speakers)?;
            if end == End::NoFrame
                && let Some((begins, later)) = from.begins
                && let Some(rest) = data.get(begins..)
            {
                own = rest;
                if later > 0 {
                    self.later = later;
                    self.keep(own)?;
                    return Ok(End::NoFrame);
                }
                end = self.read(own, has_speakers)?;
            }
            if let End::Read(size) = end {
                self.keep(own.get(size..).unwrap_or_default())?;
            }
            return Ok(end);
        }
        if self.kept.len().saturating_add(data.len()) > KEPT {
            self.reset();
            return Ok(End::Damaged);
        }
        self.keep(data)?;
        if self.later > 1 {
            self.later = self.later.wrapping_sub(1);
            return Ok(End::NoFrame);
        }
        self.later = 0;
        let kept = std::mem::take(&mut self.kept);
        let end = self.read(&kept, has_speakers);
        self.kept = kept;
        let end = end?;
        if let End::Read(size) = end {
            self.kept.drain(..size.min(self.kept.len()));
        } else {
            self.reset();
        }
        Ok(end)
    }

    fn keep(&mut self, data: &[u8]) -> Result<(), OutOfMemory> {
        self.kept.try_reserve(data.len()).map_err(|_unavailable| OutOfMemory)?;
        self.kept.extend_from_slice(data);
        Ok(())
    }

    /// Reads a frame, of which there may be only the beginning. It is not sound yet.
    fn read(&mut self, data: &[u8], has_speakers: bool) -> Result<End, OutOfMemory> {
        let mut bits = Bits::new(data);
        if bits.next() != MARK {
            return Ok(End::NoFrame);
        }
        let head = Head::read(&mut bits).filter(|own| own.size <= data.len());
        let Some(head) = head else { return Ok(End::Damaged) };
        self.head = head;
        // (Nothing of the next frame is this one's.)
        bits.data = data.get(..head.size).unwrap_or_default();
        if self.sets(&mut bits, has_speakers).is_none() {
            return Ok(End::Damaged);
        }
        let stride = head.samples.saturating_add(BEFORE);
        let count = self.used().iter().map(|own| own.channels.saturating_mul(own.halves));
        let count = count.fold(0usize, usize::saturating_add);
        let room = stride.saturating_mul(count);
        self.high.clear();
        grow(&mut self.high, room, 0)?;
        let has_lows = self.used().iter().any(|own| own.half.iter().any(|own| own.lows > 0));
        self.lows.clear();
        grow(&mut self.lows, if has_lows { room } else { 0 }, 0)?;
        grow(&mut self.sizes, PIECES, 0)?;
        let is_read = self.sizes(&mut bits).and_then(|()| self.pieces(&mut bits));
        Ok(is_read.map_or(End::Damaged, |()| End::Read(head.size)))
    }

    pub(crate) fn used(&self) -> &[Set] {
        self.sets.get(..self.head.sets).unwrap_or_default()
    }

    /// Reads what is said of each set (8.3.2).
    fn sets(&mut self, bits: &mut Bits<'_>, has_speakers: bool) -> Option<()> {
        let mut before = 0;
        for at in 0..self.head.sets {
            let mut own = Set { before, ..SET };
            own.read(bits, &self.head, has_speakers, at == 0)?;
            let first = self.sets.first()?;
            let is_alike = (own.halves, own.rate, own.depth, own.room)
                == (first.halves, first.rate, first.depth, first.room);
            if at > 0 && !is_alike {
                return None;
            }
            if own.is_member {
                before = before.checked_add(own.channels)?;
            }
            *self.sets.get_mut(at)? = own;
        }
        // How loud a set is in those before it is told as if the ones after it were not there: they made it quieter, too.
        for at in (1..self.head.sets).rev() {
            let Some(next) =
                self.next_mixed(at).filter(|_| self.sets.get(at).is_some_and(Set::is_in_others))
            else {
                continue;
            };
            let after = *self.sets.get(next)?;
            let own = self.sets.get_mut(at)?;
            for row in 0..own.before {
                let (quieter, louder) = (*after.quieter.get(row)?, *after.louder.get(row)?);
                let to = own.quieter.get_mut(row)?;
                *to = times(*to, quieter, 15);
                let to = own.louder.get_mut(row)?;
                *to = times(*to, louder, 16);
                let mixed = own.mixed.get_mut(row)?.iter_mut().take(own.channels);
                for (to, by) in mixed.zip(after.quieter.iter().skip(own.before)) {
                    *to = times(times(*to, louder, 16), *by, 15);
                }
            }
        }
        Some(())
    }

    /// The next set after one that is mixed into it.
    pub(crate) fn next_mixed(&self, at: usize) -> Option<usize> {
        self.sets.get(at).filter(|own| own.is_member)?;
        let next = at.checked_add(1)?;
        let is_one = |own: &usize| self.used().get(*own).is_some_and(Set::is_in_others);
        (next..self.used().len()).find(is_one)
    }

    /// Reads how long each piece is (8.3.3).
    fn sizes(&mut self, bits: &mut Bits<'_>) -> Option<()> {
        let from = bits.at;
        let halves = self.used().iter().map(|own| own.halves).max()?;
        let count = halves.checked_mul(self.head.pieces)?.checked_mul(self.head.sets)?;
        for to in self.sizes.get_mut(..count)? {
            *to = bits.read(self.head.long).checked_add(1)?;
        }
        bits.at = bits.at.checked_next_multiple_of(8)?;
        bits.skip(16);
        is_whole(bits, from, bits.at).then_some(())
    }

    /// Reads all pieces.
    fn pieces(&mut self, bits: &mut Bits<'_>) -> Option<()> {
        let mut end = bits.at;
        let mut sizes = self.sizes.iter();
        let halves = self.sets.first()?.halves;
        let stride = self.head.samples.checked_add(BEFORE)?;
        let long = 1usize.checked_shl(self.head.piece)?;
        for half in 0..halves {
            for piece in 0..self.head.pieces {
                let mut skip = 0usize;
                for set in self.sets.iter_mut().take(self.head.sets) {
                    let size = usize::try_from(*sizes.next()?).ok()?;
                    end = end.checked_add(size.checked_mul(8)?)?;
                    if end > bits.data.len().checked_mul(8)? {
                        return None;
                    }
                    let first = half.checked_mul(set.channels)?.checked_add(skip)?;
                    let room = Room {
                        first: first.checked_mul(stride)?,
                        stride,
                        from: piece.checked_mul(long)?.checked_add(BEFORE)?,
                        long,
                        bits: self.head.piece,
                    };
                    set.piece(
                        bits,
                        &room,
                        (half, piece == 0, end),
                        &mut self.high,
                        &mut self.lows,
                    )?;
                    bits.at = end;
                    skip = skip.checked_add(set.channels.checked_mul(set.halves)?)?;
                }
            }
        }
        Some(())
    }
}

/// Where the samples of a piece are to be.
#[derive(Clone, Copy, Debug)]
struct Room {
    /// The place of the first channel, and how far the next one is from it.
    first: usize,
    stride: usize,
    /// The first sample of the piece in each, how many there are, and how many times two that is.
    from: usize,
    long: usize,
    bits: u32,
}

impl Room {
    fn of<'a>(&self, all: &'a mut [i32], channel: usize) -> Option<&'a mut [i32]> {
        let from = channel.checked_mul(self.stride)?.checked_add(self.first)?;
        all.get_mut(from.checked_add(self.from)?..)?.get_mut(..self.long)
    }
}

impl Head {
    fn read(bits: &mut Bits<'_>) -> Option<Self> {
        bits.skip(32);
        if bits.read(4) != 0 {
            return None;
        }
        let end = bits.count(8).checked_add(1)?.checked_mul(8)?;
        if !is_whole(bits, 32, end) {
            return None;
        }
        let mut own = Self::default();
        let long = bits.read(5).wrapping_add(1);
        own.size = bits.count(long).checked_add(1).filter(|own| *own <= KEPT)?;
        own.sets = bits.count(4).checked_add(1).filter(|own| *own <= SETS)?;
        own.pieces = 1usize.checked_shl(bits.read(4)).filter(|own| *own <= PIECES)?;
        own.piece = bits.read(4);
        let piece = 1usize.checked_shl(own.piece).filter(|own| (2..=PIECE).contains(own))?;
        own.samples = piece.checked_mul(own.pieces).filter(|own| *own <= LONG)?;
        own.long = bits.read(5).wrapping_add(1);
        own.sums = bits.read(2);
        own.has_lows = bits.flag();
        own.mask = bits.read(5).wrapping_add(1);
        if own.has_lows {
            own.fixed_lows = bits.read(4);
        }
        (bits.at <= end).then(|| bits.at = end)?;
        Some(own)
    }
}

impl Set {
    /// It is mixed into sets before it, and to be taken out of them.
    pub(crate) fn is_in_others(&self) -> bool {
        !self.is_first && self.is_mixed && self.is_member
    }

    fn read(
        &mut self,
        bits: &mut Bits<'_>,
        head: &Head,
        has_speakers: bool,
        is_first: bool,
    ) -> Option<()> {
        let from = bits.at;
        let end = bits.count(10).checked_add(1)?.checked_mul(8)?.checked_add(from)?;
        if !is_whole(bits, from, end) {
            return None;
        }
        self.channels = bits.count(4).checked_add(1).filter(|own| *own <= CHANNELS)?;
        self.whole = bits.count(u32::try_from(self.channels).ok()?);
        self.depth = bits.read(5).wrapping_add(1);
        self.room = bits.read(5).wrapping_add(1);
        if !matches!(self.room, 16 | 20 | 24) || self.depth > self.room {
            return None;
        }
        let rate = rate(bits.read(4)).filter(|own| *own <= 192_000)?;
        // (More samples than the core has by a number, and sets to choose from: no stream is known that has them.)
        if bits.read(4) != 0 {
            return None;
        }
        if has_speakers {
            self.speakers(bits, head, is_first)?;
        } else {
            // (Two channels that are not what two speakers play, but what more are made of.)
            if self.channels != 2 || head.sets != 1 || bits.flag() {
                return None;
            }
            (self.speakers, self.is_first) = ([1, 2, 0, 0, 0, 0, 0, 0], true);
        }
        self.halves = 1;
        self.rate = rate;
        if rate > 96_000 {
            if bits.flag() {
                return None;
            }
            (self.halves, self.rate) = (2, rate.wrapping_shr(1));
        }
        self.long = if self.room > 16 { 5 } else { 4 };
        if head.sets > 1 || self.halves > 1 {
            self.long = 5;
        }
        for at in 0..self.halves {
            let mut half = HALF;
            half.read(bits, head, self, at == 0)?;
            *self.half.get_mut(at)? = half;
        }
        (bits.at <= end).then(|| bits.at = end)
    }

    /// Reads which speakers it is for, and how it is mixed into the sets before.
    fn speakers(&mut self, bits: &mut Bits<'_>, head: &Head, is_first: bool) -> Option<()> {
        self.is_first = bits.flag();
        let is_told = bits.flag();
        self.is_mixed = is_told && bits.flag();
        let mut rows = self.before;
        if is_told && self.is_first {
            // How fewer speakers can play all of it: of one, two, three or four.
            rows = match bits.read(3) {
                0 => 1,
                1 | 2 => 2,
                3 | 4 => 3,
                5 | 6 => 4,
                _ => return None,
            };
        }
        self.is_member = bits.flag();
        if self.is_first != is_first || !self.is_member && head.sets != 1 {
            return None;
        }
        for row in 0..if is_told { rows } else { 0 } {
            let mut louder = 0;
            if !self.is_first {
                let (is_plain, at) = loudness(bits);
                louder = *UNMIXED.get(at.checked_sub(FIRST)?)?;
                *self.quieter.get_mut(row)? = signed(is_plain, *MIXED.get(at)?);
                *self.louder.get_mut(row)? = signed(is_plain, louder);
            }
            for to in self.mixed.get_mut(row)?.iter_mut().take(self.channels) {
                let (is_plain, at) = loudness(bits);
                let own = *MIXED.get(at)?;
                *to = signed(is_plain, if self.is_first { own } else { times(louder, own, 16) });
            }
        }
        if !bits.flag() {
            return None;
        }
        let mask = bits.read(head.mask);
        if usize::try_from(mask.count_ones()).ok()? != self.channels {
            return None;
        }
        let all = (0..32u32).filter(|own| mask.wrapping_shr(*own) & 1 == 1);
        for (to, own) in self.speakers.iter_mut().zip(all) {
            *to = own;
        }
        Some(())
    }

    /// Reads a piece of a half.
    fn piece(
        &mut self,
        bits: &mut Bits<'_>,
        room: &Room,
        (half, is_first, end): (usize, bool, usize),
        high: &mut [i32],
        lows: &mut [i32],
    ) -> Option<()> {
        let own = self.half.get(half)?;
        if is_first || !bits.flag() {
            self.ways = Ways::read(bits, own, self.channels, self.long, is_first)?;
        }
        let ways = &self.ways;
        for channel in 0..self.channels {
            let to = room.of(high, channel)?;
            let way = if ways.is_one { 0 } else { channel };
            let (first, others) = to.split_at_mut_checked(*ways.count.get(way)?)?;
            let is_rice = *ways.is_rice.get(way)?;
            numbers(bits, first, is_rice, *ways.first.get(way)?)?;
            let long = *ways.others.get(way)?;
            let large = *ways.large.get(way)?;
            if large == 0 {
                numbers(bits, others, is_rice, long)?;
                continue;
            }
            // Which are much larger than the others.
            for _ in 0..bits.read(room.bits) {
                *others.get_mut(bits.count(room.bits))? = 1;
            }
            for to in others {
                *to = if *to == 0 { rice(bits, long) } else { apart(bits.read(large)) };
            }
        }
        if is_first && half == 1 {
            let long = bits.read(5).wrapping_add(1);
            for channel in 0..self.channels {
                // (They are before the lower half, which is as many channels before.)
                let skip = channel.checked_mul(room.stride)?.checked_add(room.first)?;
                let from = skip.checked_sub(self.channels.checked_mul(room.stride)?)?;
                for to in high.get_mut(from..)?.first_chunk_mut::<BEFORE>()?.iter_mut().skip(1) {
                    *to = bits.signed(long);
                }
            }
        }
        let own = self.half.get(half)?;
        if own.lows > 0 {
            let from = end.checked_sub(own.lows.checked_mul(8)?).filter(|own| *own >= bits.at)?;
            bits.at = from;
            for (channel, long) in (0..CHANNELS).zip(&own.low_bits) {
                if *long == 0 {
                    continue;
                }
                for to in room.of(lows, channel)? {
                    *to = bits.read(*long).cast_signed();
                }
            }
        }
        (bits.at <= end).then_some(())
    }
}

/// Reads numbers of a piece.
fn numbers(bits: &mut Bits<'_>, to: &mut [i32], is_rice: bool, long: u32) -> Option<()> {
    if is_rice {
        for to in to {
            *to = rice(bits, long);
            // (Many bits that are 0 can be one number: it is to be known when there are no more.)
            if bits.is_over() {
                return None;
            }
        }
    } else if long > 0 {
        for to in to {
            *to = apart(bits.read(long));
        }
    }
    (!bits.is_over()).then_some(())
}

impl Ways {
    fn read(
        bits: &mut Bits<'_>,
        half: &Half,
        channels: usize,
        long: u32,
        is_first: bool,
    ) -> Option<Self> {
        let mut own = Self { is_one: bits.flag(), ..Self::default() };
        let count = if own.is_one { 1 } else { channels };
        for (rice, large) in own.is_rice.iter_mut().zip(&mut own.large).take(count) {
            *rice = bits.flag();
            if !own.is_one && *rice && bits.flag() {
                *large = bits.read(long).wrapping_add(1);
            }
        }
        // (Numbers of one bit would say nothing.)
        let size = |bits: &mut Bits<'_>, is_rice: bool| {
            let own = bits.read(long);
            if is_rice || own == 0 { own } else { own.wrapping_add(1) }
        };
        let most = half.orders.iter().max().copied().unwrap_or(0);
        for way in 0..count {
            let is_rice = *own.is_rice.get(way)?;
            if is_first {
                *own.first.get_mut(way)? = size(bits, is_rice);
                *own.count.get_mut(way)? = if own.is_one { most } else { *half.orders.get(way)? };
            }
            *own.others.get_mut(way)? = size(bits, is_rice);
        }
        Some(own)
    }
}

impl Half {
    fn read(&mut self, bits: &mut Bits<'_>, head: &Head, set: &Set, is_lower: bool) -> Option<()> {
        let count = set.channels;
        for (at, to) in self.order.iter_mut().enumerate() {
            *to = at;
        }
        self.is_paired = bits.flag() && count > 1;
        if self.is_paired {
            let long = usize::BITS.wrapping_sub(count.wrapping_sub(1).leading_zeros());
            for to in self.order.iter_mut().take(count) {
                *to = Some(bits.count(long)).filter(|own| *own < count)?;
            }
            for to in self.pairs.iter_mut().take(count.wrapping_shr(1)) {
                *to = if bits.flag() { apart(bits.read(7)) } else { 0 };
            }
        }
        for to in self.orders.iter_mut().take(count) {
            *to = bits.count(4);
        }
        let piece = 1usize.checked_shl(head.piece)?;
        if self.orders.iter().any(|own| *own > piece) {
            return None;
        }
        for (to, _) in self.fixed.iter_mut().zip(self.orders).take(count).filter(|own| own.1 == 0) {
            *to = bits.count(2);
        }
        for (to, order) in self.past.iter_mut().zip(self.orders).take(count) {
            for to in to.iter_mut().take(order) {
                let own = apart(bits.read(8));
                let size = *PAST.get(usize::try_from(own.unsigned_abs()).ok()?)?;
                *to = signed(own >= 0, size);
            }
        }
        self.is_mixed = set.is_mixed && (is_lower || bits.flag());
        if if is_lower { head.has_lows } else { bits.flag() } {
            self.lows = bits.count(head.long).checked_add(0).filter(|own| *own <= head.size)?;
            if self.lows > 0 && (head.sums > 2 || is_lower && head.sums > 1) {
                self.lows = self.lows.checked_add(2)?;
            }
            for to in self.low_bits.iter_mut().take(count) {
                *to = Some(bits.read(4)).filter(|own| *own == 0 || self.lows > 0)?;
            }
        }
        if if is_lower { head.has_lows } else { bits.flag() } {
            for to in self.lost.iter_mut().take(count) {
                *to = bits.read(4);
            }
        }
        Some(())
    }

    /// By how many bits the samples of a channel are to be moved for its lowest ones.
    pub(crate) fn moved(&self, head: &Head, channel: usize) -> u32 {
        let own = self.low_bits.get(channel).copied().unwrap_or(0);
        let lost = self.lost.get(channel).copied().unwrap_or(0);
        match (head.fixed_lows, own, lost) {
            (0, 0, _) | (0, _, 0) => own.wrapping_add(lost),
            (0, _, _) => own.wrapping_add(lost).wrapping_sub(1),
            (fixed, _, _) => fixed,
        }
    }
}

/// Samples a second (table 7-9).
fn rate(code: u32) -> Option<u32> {
    let own = match code {
        0..=4 => 8000u32.wrapping_shl(code),
        5..=9 => 22_050u32.wrapping_shl(code.wrapping_sub(5)),
        10..=15 => 12_000u32.wrapping_shl(code.wrapping_sub(10)),
        _ => return None,
    };
    Some(own)
}
