//! The core of a packet, which every decoder can play, and what more there is for it: other channels (XCH and XXCH), more bits (XBR) and
//! twice as many samples a second (X96).

use crate::bits::Bits;
use crate::book::Books;
use crate::factors::{MIXED, UNMIXED};
use crate::filter::{BANDS, Filter, LOW_PAST, LOW_STEP, SLOW_STEP, WIDE, low, low_wide, times};
use crate::finer;
use crate::head::{Head, Inner, MARK};
use crate::higher::{self, High};
use crate::lossless::FIRST;
use crate::set::{self, Channel, LOWS, PARTS, Which};
use crate::substream::is_whole;
use crate::{OutOfMemory, grow};

/// Channels at the most, the low one left out: those of the core, and two more.
pub(crate) const CHANNELS: usize = 7;
/// Speakers by their numbers (table 7-9).
pub(crate) const LEFT: u32 = 1;
pub(crate) const RIGHT: u32 = 2;
const SIDE_LEFT: u32 = 3;
const SIDE_RIGHT: u32 = 4;
pub(crate) const LOW: u32 = 5;
const BACK: u32 = 6;
/// The two at the sides where there are others farther back.
const FAR_SIDE_LEFT: u32 = 9;
const FAR_SIDE_RIGHT: u32 = 10;

/// What begins one more channel (6.1.1), and more channels (6.1.2).
const CENTER_MARK: u32 = 0x5A5A_5A5A;
const CHANNELS_MARK: u32 = 0x4700_4A03;
/// Bytes at the least of one more channel or of higher bands, and of the head of more channels.
const LEAST: usize = 96;
const LEAST_HEAD: usize = 11;
/// What says of which kind the channels are, where the only one that is known is one behind (`AMODE`).
const ONE_BEHIND: u32 = 8;
/// Bits from the mark of one more channel to what it has, and of higher bands.
const CENTER_HEAD: usize = 49;
const HIGHER_HEAD: usize = 44;
/// How much of the channel behind is in each of those at the sides: 1 / √2, times 2^23.
const SHARE: i32 = 5_931_520;

/// Two channels at the most have shares for speakers, by the numbers of these.
type Shares = [[i32; 32]; 2];

/// What a packet has more for the core, each in bytes of its own.
#[derive(Clone, Copy, Debug)]
pub(crate) struct More<'a> {
    pub(crate) channels: Option<&'a [u8]>,
    pub(crate) finer: Option<&'a [u8]>,
    pub(crate) higher: Option<&'a [u8]>,
}

/// How more channels are in those of the core.
#[expect(clippy::large_enum_variant, reason = "there is one of it, and it is not moved about")]
#[derive(Clone, Copy, Debug)]
enum Mixing {
    No,
    /// One behind is in both at the sides.
    Behind,
    /// By how much the core's are to be made louder, and how much of the others is in which.
    Told {
        louder: i32,
        shares: Shares,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct Core {
    books: Vec<Books>,
    channels: Vec<Channel>,
    /// The higher bands, once a stream has them.
    highs: Vec<High>,
    /// The last of the numbers by chance that they are filled with.
    chance: u32,
    filters: Vec<Filter>,
    lows: [i32; LOWS],
    last_low: i32,
    /// Of the last frame.
    head: Option<Head>,
    parts: [usize; PARTS],
    long: usize,
    /// Where after its sound something more can begin, in bits.
    after: usize,
    /// Channels of the core alone, and all of them.
    own: usize,
    count: usize,
    speakers: [u32; CHANNELS],
    mixing: Mixing,
    has_highs: bool,
    is_wide: bool,
    /// Samples of all channels, one channel after the other, and those of the low one last.
    sound: Vec<i32>,
    stride: usize,
}

/// The speakers of a kind of frame, in the order of the stream (table 5-4).
pub(crate) fn speakers(mode: usize) -> &'static [u32] {
    match mode {
        0 => &[0],
        1..=4 => &[LEFT, RIGHT],
        5 => &[0, LEFT, RIGHT],
        6 => &[LEFT, RIGHT, BACK],
        7 => &[0, LEFT, RIGHT, BACK],
        8 => &[LEFT, RIGHT, SIDE_LEFT, SIDE_RIGHT],
        _ => &[0, LEFT, RIGHT, SIDE_LEFT, SIDE_RIGHT],
    }
}

/// Looks for a mark from the end of a frame on: what begins with it goes to the end, so that something like it in the sound is not taken for
/// it. Marks are at every fourth byte.
fn find(
    frame: &[u8],
    after: usize,
    mark: u32,
    is_it: impl Fn(u32, usize) -> bool,
) -> Option<usize> {
    let mut next = 0;
    let words = frame.as_chunks::<4>().0;
    for (at, own) in words.iter().enumerate().rev() {
        let at = at.checked_mul(4)?;
        if at < after.wrapping_shr(5).wrapping_mul(4) {
            break;
        }
        let own = u32::from_be_bytes(*own);
        if own == mark && is_it(next, frame.len().checked_sub(at)?) {
            return Some(at);
        }
        next = own;
    }
    None
}

/// The highest bits of a word, as a number.
fn first(word: u32, bits: u32) -> usize {
    usize::try_from(word.checked_shr(32u32.wrapping_sub(bits)).unwrap_or(0)).unwrap_or(0)
}

impl Core {
    pub(crate) fn new() -> Result<Self, OutOfMemory> {
        let mut own = Self {
            books: Vec::new(),
            channels: Vec::new(),
            highs: Vec::new(),
            chance: higher::FIRST_CHANCE,
            filters: Vec::new(),
            lows: [0; LOWS],
            last_low: 0,
            head: None,
            parts: [0; PARTS],
            long: 0,
            after: 0,
            own: 0,
            count: 0,
            speakers: [0; CHANNELS],
            mixing: Mixing::No,
            has_highs: false,
            is_wide: false,
            sound: Vec::new(),
            stride: 0,
        };
        own.books.try_reserve_exact(1).map_err(|_unavailable| OutOfMemory)?;
        own.books.push(Books::new());
        grow(&mut own.channels, CHANNELS, Channel::NEW)?;
        grow(&mut own.filters, CHANNELS, Filter::new())?;
        Ok(own)
    }

    /// Forgets the sound before.
    pub(crate) fn reset(&mut self) {
        self.head = None;
        self.channels.iter_mut().for_each(Channel::forget);
        self.highs.iter_mut().for_each(High::forget);
        self.lows = [0; LOWS];
        self.quiet();
    }

    /// Forgets what is still to be heard of the frames before. (The low channel is stored in the same way for all rates.)
    fn quiet(&mut self) {
        self.last_low = 0;
        for own in &mut self.filters {
            *own = Filter::new();
        }
    }

    /// Samples a second that the head tells.
    pub(crate) fn rate_told(&self) -> u32 {
        self.head.map_or(0, |own| own.rate)
    }

    /// Samples a second.
    pub(crate) fn rate(&self) -> u32 {
        let rate = self.rate_told();
        if self.is_wide { rate.wrapping_mul(2) } else { rate }
    }

    /// Samples of each channel.
    pub(crate) fn samples(&self) -> usize {
        self.stride
    }

    /// The speakers that it has sound for.
    pub(crate) fn all(&self) -> impl Iterator<Item = u32> {
        let low = self.head.filter(|own| own.low > 0).map(|_| LOW);
        self.speakers.iter().take(self.count).copied().chain(low)
    }

    /// The sound of a speaker.
    pub(crate) fn of(&self, speaker: u32) -> Option<&[i32]> {
        self.sound.get(self.place(speaker)?)
    }

    /// Where the sound of a speaker is. The two at the sides are asked for by two names.
    fn place(&self, speaker: u32) -> Option<std::ops::Range<usize>> {
        // (Seven and the low one at the most.)
        let slot =
            |own| (0..CHANNELS.saturating_add(1)).zip(self.all()).find(|other| other.1 == own);
        let slot = |own| slot(own).map(|own| own.0);
        let slot = slot(speaker).or_else(|| match speaker {
            FAR_SIDE_LEFT => slot(SIDE_LEFT),
            FAR_SIDE_RIGHT => slot(SIDE_RIGHT),
            _ => None,
        })?;
        let from = slot.checked_mul(self.stride)?;
        Some(from..from.checked_add(self.stride)?)
    }

    /// Reads the frame that a packet begins with, and says how many bytes it has: `None` if there is none that is whole.
    pub(crate) fn read(&mut self, packet: &[u8]) -> Option<usize> {
        self.head = None;
        let mut bits = Bits::new(packet);
        let head = Head::read(&mut bits)?;
        let size = head.size.min(packet.len());
        bits.data = packet.get(..size)?;
        if !head.goes_on {
            self.channels.iter_mut().for_each(Channel::forget);
        }
        self.parts = [0; PARTS];
        self.long = bits.count(4).checked_add(1)?;
        let speakers = speakers(head.mode);
        self.own = speakers.len();
        self.count = self.own;
        for (to, own) in self.speakers.iter_mut().zip(speakers) {
            *to = *own;
        }
        self.mixing = Mixing::No;
        self.has_highs = false;
        if bits.count(3).checked_add(1)? != self.own {
            return None;
        }
        self.set(&mut bits, &head, None)?;
        if head.has_time {
            bits.skip(32);
        }
        self.after = bits.at;
        self.head = Some(head);
        Some(size)
    }

    /// Reads a set of channels: those of the core, or those after them.
    fn set(&mut self, bits: &mut Bits<'_>, head: &Head, more: Option<Which>) -> Option<()> {
        let which = more.unwrap_or(Which { before: 0, is_apart: false, end: None });
        let all = self.channels.get_mut(..self.count)?;
        let parts = self.parts.get_mut(..self.long)?;
        let lows = self.lows.get_mut(LOW_PAST..)?;
        set::read(bits, self.books.first()?, head, (all, which), parts, lows)?;
        set::keep(self.channels.get_mut(which.before..self.count)?, head.times);
        Some(())
    }

    /// Reads what more there is: in the frame itself, or in what comes after it. Of that, whatever is not what it was is left out.
    pub(crate) fn more(
        &mut self,
        frame: &[u8],
        more: More<'_>,
        is_lossless: bool,
    ) -> Result<(), OutOfMemory> {
        let Some(head) = self.head else { return Ok(()) };
        let is_read = match (more.channels, head.more) {
            (Some(own), _) => self.channels(own, &head),
            (None, Some(Inner::Channels)) => self.inner_channels(frame, &head),
            (None, Some(Inner::Center)) => self.behind(frame, &head),
            _ => Some(()),
        };
        if is_read.is_none() {
            // (It is played without them.)
            for own in self.channels.iter_mut().skip(self.own) {
                own.forget();
            }
            (self.count, self.mixing) = (self.own, Mixing::No);
        }
        if let Some(own) = more.finer {
            let parts = self.parts.get(..self.long).unwrap_or_default();
            let all = self.channels.get_mut(..self.count).unwrap_or_default();
            // (What was read of it is more right than nothing.)
            let _read = finer::read(own, &head, all, parts);
        }
        if is_lossless {
            // (Sound without loss is what a core without them lacks.)
            return Ok(());
        }
        let own = more.higher.map(|own| (own, None)).or_else(|| {
            let from = find(frame, self.after, higher::MARK, |next, rest| {
                let size = first(next, 12).wrapping_add(1);
                size >= LEAST && size == rest
            });
            let from = from.filter(|_| head.more == Some(Inner::Higher))?;
            Some((frame, Some(from.checked_mul(8)?.checked_add(HIGHER_HEAD)?)))
        });
        if let Some((own, from)) = own {
            grow(&mut self.highs, CHANNELS, High::NEW)?;
            let parts = self.parts.get(..self.long).unwrap_or_default();
            let all = self.channels.get_mut(..self.count).unwrap_or_default();
            let highs = self.highs.get_mut(..self.count).unwrap_or_default();
            if let Some(books) = self.books.first() {
                let to = higher::To { head: &head, books, parts, chance: &mut self.chance };
                self.has_highs = to.read(own, from, all, highs).is_some();
            }
            if !self.has_highs {
                self.highs.iter_mut().for_each(High::forget);
            }
        }
        Ok(())
    }

    /// One more channel, behind (6.1.1).
    fn behind(&mut self, frame: &[u8], head: &Head) -> Option<()> {
        let from = find(frame, self.after, CENTER_MARK, |next, rest| {
            // (Old streams tell one more or less.)
            let size = first(next, 10).wrapping_add(1);
            let is_known = next.wrapping_shr(15) & 0x7F == ONE_BEHIND;
            size >= LEAST && (size == rest || size.wrapping_sub(1) == rest) && is_known
        })?;
        if self.speakers.iter().take(self.own).any(|own| *own == BACK) {
            return None;
        }
        let mut bits = Bits::new(frame);
        bits.at = from.checked_mul(8)?.checked_add(CENTER_HEAD)?;
        *self.speakers.get_mut(self.own)? = BACK;
        self.count = self.own.checked_add(1)?;
        self.set(&mut bits, head, Some(Which { before: self.own, is_apart: false, end: None }))?;
        if head.is_mixed && head.mode >= 8 {
            self.mixing = Mixing::Behind;
        }
        (!bits.is_over()).then_some(())
    }

    fn inner_channels(&mut self, frame: &[u8], head: &Head) -> Option<()> {
        let from = find(frame, self.after, CHANNELS_MARK, |next, rest| {
            let size = first(next, 6).wrapping_add(1);
            size >= LEAST_HEAD && size <= rest
        })?;
        self.channels(frame.get(from..)?, head)
    }

    /// One or two more channels (6.1.2).
    fn channels(&mut self, data: &[u8], head: &Head) -> Option<()> {
        let mut bits = Bits::new(data);
        if bits.read(32) != CHANNELS_MARK {
            return None;
        }
        let end = bits.count(6).checked_add(1)?.checked_mul(8)?;
        if !is_whole(&bits, 32, end) {
            return None;
        }
        let has_sum = bits.flag();
        let long = bits.read(5).wrapping_add(1);
        // (More sets than one: no stream is known that has them.)
        if long <= BACK || bits.read(2) != 0 {
            return None;
        }
        let size = bits.count(14).checked_add(1)?;
        let mask = bits.read(long);
        let has = |own: u32| mask.wrapping_shr(own) & 1 == 1;
        for own in self.speakers.iter_mut().take(self.own) {
            *own = match *own {
                SIDE_LEFT if has(FAR_SIDE_LEFT) => FAR_SIDE_LEFT,
                SIDE_RIGHT if has(FAR_SIDE_RIGHT) => FAR_SIDE_RIGHT,
                own => own,
            };
        }
        let known = self.all().fold(0, |all, own| all | 1u32.wrapping_shl(own));
        if known != mask {
            return None;
        }
        bits.at = Some(end).filter(|own| *own >= bits.at)?;
        let last = size.checked_mul(8)?.checked_add(end)?;

        let head_end = bits.count(7).checked_add(1)?.checked_mul(8)?.checked_add(end)?;
        if has_sum && !is_whole(&bits, end, head_end) {
            return None;
        }
        let count = bits.count(3).checked_add(1).filter(|own| *own <= 2)?;
        let more = bits.read(long.checked_sub(BACK)?).wrapping_shl(BACK);
        if usize::try_from(more.count_ones()).ok()? != count || more & mask != 0 {
            return None;
        }
        self.count = self.own.checked_add(count)?;
        let all = (0..32u32).filter(|own| more.wrapping_shr(*own) & 1 == 1);
        for (to, own) in self.speakers.iter_mut().skip(self.own).zip(all) {
            *to = own;
        }
        let mixing = if bits.flag() { shares(&mut bits, (long, mask), count)? } else { Mixing::No };
        let which = Which { before: self.own, is_apart: true, end: Some(head_end) };
        self.set(&mut bits, head, Some(which))?;
        self.mixing = mixing;
        (bits.at <= last && !bits.is_over()).then_some(())
    }

    /// Makes the sound of all channels as they are stored: `is_wide` if there are to be twice as many samples a second, with nothing in the
    /// higher bands unless there is something for them.
    pub(crate) fn sound(&mut self, is_wide: bool) -> Result<(), OutOfMemory> {
        let Some(head) = self.head else { return Ok(()) };
        let is_wide = is_wide || self.has_highs;
        if self.is_wide != is_wide {
            self.quiet();
            self.is_wide = is_wide;
        }
        self.stride = head.times.saturating_mul(if is_wide { WIDE } else { BANDS });
        self.sound.clear();
        let long = self.all().count().saturating_mul(self.stride);
        grow(&mut self.sound, long, 0)?;
        let stride = self.stride.max(1);
        let mut rooms = self.sound.chunks_exact_mut(stride);
        let highs = self.highs.iter().map(Some).filter(|_| self.has_highs);
        let highs = highs.chain(std::iter::repeat(None));
        let all = self.channels.iter().take(self.count).zip(highs).zip(&mut self.filters);
        for (((channel, high), filter), to) in all.zip(&mut rooms) {
            let waves = channel.waves.iter();
            if is_wide {
                for (time, to) in to.as_chunks_mut::<WIDE>().0.iter_mut().enumerate() {
                    let at = time.saturating_add(set::PAST);
                    let mut now = [0; WIDE];
                    for (to, own) in now.iter_mut().zip(waves.clone()) {
                        *to = own.get(at).copied().unwrap_or(0);
                    }
                    for (to, own) in now.iter_mut().zip(high.iter().flat_map(|own| &own.waves)) {
                        *to = to.wrapping_add(own.get(at).copied().unwrap_or(0));
                    }
                    *to = filter.wide(&now);
                }
                continue;
            }
            for (time, to) in to.as_chunks_mut::<BANDS>().0.iter_mut().enumerate() {
                let at = time.saturating_add(set::PAST);
                let mut now = [0; BANDS];
                for (to, own) in now.iter_mut().zip(waves.clone()) {
                    *to = own.get(at).copied().unwrap_or(0);
                }
                *to = filter.sound(&now, head.is_exact);
            }
        }
        // Channels that are not there begin anew if they come again.
        for own in self.filters.iter_mut().skip(self.count) {
            *own = Filter::new();
        }
        let count = head.times.wrapping_mul(head.low).wrapping_shr(2);
        if let Some(to) = self.sound.chunks_exact_mut(stride).nth(self.count) {
            let after = self.lows.get(1..).unwrap_or_default();
            let last = &mut self.last_low;
            if head.low == 1 {
                lows::<SLOW_STEP>(after, count, to, last, is_wide);
            } else {
                lows::<LOW_STEP>(after, count, to, last, is_wide);
            }
        }
        for at in 0..LOW_PAST {
            let own = self.lows.get(at.wrapping_add(count)).copied().unwrap_or(0);
            *self.lows.get_mut(at).unwrap_or(&mut 0) = own;
        }
        Ok(())
    }

    /// Takes the channels apart that were stored in one another. (Sound without loss is what is lacking before that.)
    pub(crate) fn part(&mut self) {
        let Some(head) = self.head else { return };
        match self.mixing {
            Mixing::Behind => {
                for own in [SIDE_LEFT, SIDE_RIGHT] {
                    self.take(own, BACK, |to, own| to.wrapping_sub(times(own, SHARE, 23)));
                }
            }
            Mixing::Told { louder, shares } => {
                for own in 0..32 {
                    let is_old = self.speakers.iter().take(self.own).any(|other| *other == own);
                    if (is_old || own == LOW)
                        && let Some(all) = self.place(own).and_then(|own| self.sound.get_mut(own))
                    {
                        for own in all {
                            *own = times(*own, louder, 16);
                        }
                    }
                }
                let more = self.speakers;
                for (from, shares) in more.iter().skip(self.own).zip(shares) {
                    for (to, share) in (0..32u32).zip(shares) {
                        if share == 0 {
                            continue;
                        }
                        let share = times(share, louder, 16);
                        self.take(to, *from, |to, own| to.wrapping_sub(times(own, share, 15)));
                    }
                }
            }
            Mixing::No if self.count > self.own => {}
            Mixing::No => {
                if head.mode == 3 || head.is_front_sum && head.mode > 0 {
                    self.apart(LEFT, RIGHT);
                }
                if head.is_side_sum && head.mode >= 8 {
                    self.apart(SIDE_LEFT, SIDE_RIGHT);
                }
            }
        }
    }

    /// Changes the sound of a speaker by that of another.
    fn take(&mut self, to: u32, from: u32, how: impl Fn(i32, i32) -> i32) {
        self.both(to, from, |to, own| *to = how(*to, *own));
    }

    /// Makes two channels out of their sum and of how much more the first is.
    fn apart(&mut self, one: u32, two: u32) {
        self.both(one, two, |one, two| {
            let (sum, more) = (*one, *two);
            *one = sum.wrapping_add(more);
            *two = sum.wrapping_sub(more);
        });
    }

    fn both(&mut self, one: u32, two: u32, how: impl Fn(&mut i32, &mut i32)) {
        let Some(places) = self.place(one).zip(self.place(two)) else { return };
        if let Ok([one, two]) = self.sound.get_disjoint_mut([places.0, places.1]) {
            for (one, two) in one.iter_mut().zip(two) {
                how(one, two);
            }
        }
    }
}

/// Makes the sound of the low channel: `N` samples out of each stored one, or twice as many. `from` has those that the first needs before it.
fn lows<const N: usize>(from: &[i32], count: usize, to: &mut [i32], last: &mut i32, is_wide: bool) {
    let sounds = from.windows(LOW_PAST).take(count).filter_map(|own| own.first_chunk());
    if is_wide {
        for (from, to) in sounds.zip(to.chunks_exact_mut(N.wrapping_mul(2).max(1))) {
            for (own, to) in low::<N>(from).into_iter().zip(to.as_chunks_mut::<2>().0) {
                *to = low_wide(own, last);
            }
        }
    } else {
        for (from, to) in sounds.zip(to.as_chunks_mut::<N>().0) {
            *to = low(from);
        }
    }
}

/// How much of `count` channels is in which of the core's.
fn shares(bits: &mut Bits<'_>, (long, mask): (u32, u32), count: usize) -> Option<Mixing> {
    let is_done = bits.flag();
    // (Every fourth number of the tables: they are told in steps of 1 dB here.)
    let louder = bits.count(6).checked_mul(4)?.checked_sub(3)?.checked_sub(FIRST)?;
    let louder = *UNMIXED.get(louder)?;
    let mut masks = [0; 2];
    for to in masks.iter_mut().take(count) {
        *to = Some(bits.read(long)).filter(|own| own & !mask == 0)?;
    }
    let mut shares = [[0; 32]; 2];
    for (shares, mask) in shares.iter_mut().zip(masks) {
        for (speaker, to) in (0..32u32).zip(shares) {
            if mask.wrapping_shr(speaker) & 1 == 0 {
                continue;
            }
            let is_plain = bits.flag();
            let own = bits.count(6);
            if own > 0 {
                let own = *MIXED.get(own.checked_mul(4)?.checked_sub(3)?)?;
                *to = if is_plain { own } else { own.wrapping_neg() };
            }
        }
    }
    Some(if is_done { Mixing::Told { louder, shares } } else { Mixing::No })
}

/// Whether a frame of the core begins here.
pub(crate) fn begins(packet: &[u8]) -> bool {
    packet.first_chunk::<4>().is_some_and(|own| u32::from_be_bytes(*own) == MARK)
}
