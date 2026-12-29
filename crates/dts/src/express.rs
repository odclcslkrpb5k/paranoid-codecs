//! DTS Express, sound of few bytes (9): what a packet of it says, and what is kept from one to the next.

use crate::OutOfMemory;
use crate::express_bands::{ALL, BANDS, Chance, Channel, Pair, Parts, Reader, Ways};
use crate::express_bits::{Books, Low};
use crate::express_sound::{MOST, Table, fill, shape, single, sound};
use crate::express_tones::{CHANNELS, STEPS, Tones};
use crate::grow;

/// What the sound begins with.
const MARK: [u8; 4] = [0x0A, 0x80, 0x19, 0x21];
/// Bytes of the head that says how all is to be read.
const HEAD: usize = 11;
/// The first half of the number of the way that streams are made: another one cannot be read.
const VERSION: u8 = 8;
/// Two channels at most are told together.
const PAIRS: usize = CHANNELS / 2;
/// Low samples of a frame.
const LOWS: usize = 64;
/// Speakers by their bits of a mask: the middle one, two in front, two at the sides, and the low one.
const MIDDLE: u32 = 1;
const FRONT: u32 = 2;
const SIDES: u32 = 4;
const LOW: u32 = 8;

/// What a head says.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Setup {
    /// Samples a second, and how many a frame has.
    rate: u32,
    samples: usize,
    /// Bits of the number of a band more than three, as many as there would be if all bands were there.
    range: u32,
    mask: u32,
    has_low: bool,
    /// Channels that tones are told of, and those that are played: the others are only there to be mixed.
    channels: usize,
    played: usize,
    ways: Ways,
}

/// A decoder of it.
#[derive(Clone, Debug)]
pub(crate) struct Express {
    books: Books,
    setup: Option<Setup>,
    table: Table,
    tones: Tones,
    chance: Chance,
    channels: Vec<Channel>,
    /// Of each channel what is left of the frame before.
    rests: Vec<[f32; MOST]>,
    pairs: [Pair; PAIRS],
    lows: [f32; LOWS],
    /// What the filter of low sound keeps.
    passed: [[f64; 2]; 5],
    /// Those of all channels that are played, one after another, and the low one last.
    pub(crate) sound: Vec<f32>,
}

/// The parts of a frame, each a chunk of its own (table 9-8).
#[derive(Clone, Copy, Debug, Default)]
struct Chunks<'a> {
    low: &'a [u8],
    louder: &'a [u8],
    /// Tones of all lengths, and whether what is added to them comes first; and those of one length each, the shortest last.
    all: (&'a [u8], bool),
    each: [&'a [u8]; 5],
    pairs: [Parts<'a>; PAIRS],
}

/// A chunk: its kind, and its bytes, as far as they go.
fn chunk<'a>(rest: &mut &'a [u8]) -> Option<(u8, &'a [u8])> {
    let (kind, after) = rest.split_first()?;
    let (long, after) = if kind & 0x80 == 0 {
        let (long, after) = after.split_first()?;
        (usize::from(*long), after)
    } else {
        let (long, after) = after.split_first_chunk::<2>()?;
        (usize::from(u16::from_be_bytes(*long)), after)
    };
    let (own, after) = after.split_at_checked(long).unwrap_or((after, &[]));
    *rest = after;
    Some((kind & 0x7F, own))
}

impl<'a> Chunks<'a> {
    /// `None` if it is no frame, or its sum is another one.
    fn read(data: &'a [u8]) -> Option<Self> {
        let mut rest = data;
        let long = data.len();
        let (kind, own) = chunk(&mut rest)?;
        let head = long.checked_sub(rest.len())?.checked_sub(own.len())?;
        let mut rest = match kind {
            6 => own,
            4 => {
                let (sum, own) = own.split_first_chunk::<2>()?;
                let all = data.get(..head)?.iter().chain(own);
                let all = all.fold(0u16, |all, own| all.wrapping_add(u16::from(*own)));
                if all != u16::from_be_bytes(*sum) {
                    return None;
                }
                own
            }
            _ => return None,
        };
        let mut to = Self::default();
        while let Some((kind, own)) = chunk(&mut rest) {
            let which = usize::from(kind & 0x0F);
            let pair = to.pairs.get_mut(which);
            match (kind.wrapping_shr(4), kind & 0x0F) {
                (0, 14) => to.louder = own,
                (0, 10) => to.low = own,
                (1, 0) => to.all = (own, false),
                (1, 6) => to.all = (own, true),
                // (With or without what is added to them, which is not told here.)
                (1, 1..=5) => to.each.iter_mut().rev().zip(1..).for_each(|(to, at)| {
                    if at == which {
                        *to = own;
                    }
                }),
                (1, 7..=11) => to.each.iter_mut().rev().zip(7..).for_each(|(to, at)| {
                    if at == which {
                        *to = own;
                    }
                }),
                (3, _) => pair.into_iter().for_each(|to| to.first = own),
                (4, _) => pair.into_iter().for_each(|to| to.finer = own),
                (5, _) => pair.into_iter().for_each(|to| to.low = own),
                (6, _) => pair.into_iter().for_each(|to| to.high = own),
                _ => {}
            }
        }
        Some(to)
    }
}

impl Setup {
    /// What the head says (table 9-1). `None` if it is of a kind that cannot be read.
    fn read(head: &[u8; HEAD]) -> Option<Self> {
        let [code, mask, more, _, version, flags, high, all @ ..] = *head;
        let (rate, range) = match code {
            0 => (8_000, 0),
            10 => (12_000, 0),
            1 => (16_000, 1),
            5 => (22_050, 1),
            11 => (24_000, 1),
            2 => (32_000, 2),
            6 => (44_100, 2),
            12 => (48_000, 2),
            _ => return None,
        };
        // Only a part of the frequencies may be there: a half, or a quarter. (A third or an eighth no stream is known to have.)
        let less = match flags.wrapping_shr(2) & 7 {
            0 | 5 => 0,
            2 => 1,
            4 => 2,
            _ => return None,
        };
        let is_mixed = flags & 0x20 != 0;
        // (Mixed for more than two channels: no stream is known.)
        if version != VERSION || flags & 0x40 != 0 || more != 0 {
            return None;
        }
        let mask = u32::from(mask);
        let full = mask & (MIDDLE | FRONT | SIDES);
        if full == 0 || full != mask & !LOW {
            return None;
        }
        let channels = [(MIDDLE, 1), (FRONT, 2), (SIDES, 2)].into_iter();
        let channels = channels
            .filter(|own| full & own.0 != 0)
            .fold(0usize, |all, own| all.wrapping_add(own.1));
        if is_mixed && channels < 3 {
            return None;
        }
        // Bits a second, as it was made.
        let [low, next, ..] = all;
        let bits = u32::from_le_bytes([low, next, high & 15, 0]);
        let ways = ways(rate, u32::checked_sub(range, less)?, less, (bits, channels))?;
        Some(Self {
            rate,
            samples: 1024usize.wrapping_shl(range),
            range,
            mask: if is_mixed { FRONT } else { full },
            // (The filter is made for 48,000 a second, and is as good for a little less.)
            has_low: flags & 2 != 0 && !is_mixed && range == 2,
            channels: if is_mixed { channels.wrapping_add(2) } else { channels },
            played: if is_mixed { 2 } else { channels },
            ways,
        })
    }

    /// The numbers of the speakers of the channels, in their order.
    fn speakers(self) -> impl Iterator<Item = u32> {
        let all = [(FRONT, 1), (FRONT, 2), (SIDES, 3), (SIDES, 4), (MIDDLE, 0)];
        let mask = self.mask;
        let low = self.has_low.then_some(5);
        all.into_iter().filter(move |own| mask & own.0 != 0).map(|own| own.1).chain(low)
    }
}

/// How bands are to be read (table 9-20), with so many more bits of their number than three, and as much less of all frequencies.
fn ways(rate: u32, long: u32, less: u32, (bits, channels): (u32, usize)) -> Option<Ways> {
    /// Up to which frequency the third list goes, and from how many bits a second on, by what one channel has and two more for all.
    const THIRDS: [(u32, u32); 3] = [(44_000, 24_000), (25_000, 18_000), (0, 16_000)];
    /// From which frequency to which two channels may share a band.
    const ONE: (usize, usize) = (2_000, 14_000);
    let bands = 8usize.wrapping_shl(long);
    let rate = usize::try_from(rate.wrapping_shr(less)).ok()?;
    let count = u32::try_from(channels).ok()?;
    let least = |each: u32| each.wrapping_mul(count.wrapping_add(2));
    let third = THIRDS.into_iter().find(|own| bits >= least(own.0))?.1;
    let band = |high: usize| Some(bands.wrapping_mul(high).checked_div(rate / 2)?.min(bands));
    Some(Ways {
        bands,
        long: long.wrapping_add(3),
        rate,
        third: band(usize::try_from(third).ok()?)?,
        one: (band(ONE.0)?, band(ONE.1)?),
        noise: [0.0; BANDS],
    })
}

/// How loud noise is, by bands, for so many bits a second of each channel. (The text does not say it.)
fn noise(bits: u32) -> [f32; BANDS] {
    /// What it is at the most.
    const LOUD: f64 = 0.785;
    /// Bits from which on it grows, and to which.
    const GROWS: (u32, u32) = (14_000, 32_000);
    let all = match bits {
        _ if bits < GROWS.0 => 0.85,
        _ if bits < GROWS.1 => f64::from(bits.wrapping_sub(GROWS.0)) / 120_000.0 + 0.85,
        _ => 1.0,
    };
    let all = all * LOUD / f64::from(i32::MAX);
    let mut at = 0u32..;
    std::array::from_fn(|_| match at.next().unwrap_or(0) {
        0 | 1 => 0.0,
        own @ 2..5 => single(all * 0.25 * (f64::from(own) - 1.0)),
        _ => single(all),
    })
}

impl Express {
    pub(crate) fn new() -> Self {
        Self {
            books: Books::new(),
            setup: None,
            table: Table::new(MOST, 2),
            tones: Tones::new(),
            chance: Chance(1),
            channels: Vec::new(),
            rests: Vec::new(),
            pairs: [Pair::default(); PAIRS],
            lows: [0.0; LOWS],
            passed: [[0.0; 2]; 5],
            sound: Vec::new(),
        }
    }

    pub(crate) fn reset(&mut self) {
        self.tones.reset();
        self.chance = Chance(1);
        self.passed = [[0.0; 2]; 5];
        self.rests.iter_mut().for_each(|own| *own = [0.0; MOST]);
        for own in &mut self.channels {
            let samples = std::mem::take(&mut own.samples);
            *own = Channel::new();
            own.samples = samples;
            own.samples.fill(0.0);
        }
    }

    pub(crate) fn rate(&self) -> u32 {
        self.setup.map_or(0, |own| own.rate)
    }

    /// Samples of a channel in a frame.
    pub(crate) fn samples(&self) -> usize {
        self.setup.map_or(0, |own| own.samples)
    }

    /// The speakers of the channels, in their order in [`Self::sound`].
    pub(crate) fn speakers(&self) -> impl Iterator<Item = u32> {
        self.setup.into_iter().flat_map(Setup::speakers)
    }

    /// Reads a packet, and makes its sound. `Ok(None)` if it cannot be read: nothing of it is there then.
    ///
    /// # Errors
    /// If there is no memory for it.
    pub(crate) fn packet(&mut self, data: &[u8]) -> Result<Option<()>, OutOfMemory> {
        let Some(rest) = data.strip_prefix(&MARK) else { return Ok(None) };
        let rest = match rest.split_first() {
            Some((1, rest)) => rest,
            Some((2, rest)) => {
                let Some((head, rest)) = rest.split_first_chunk::<HEAD>() else { return Ok(None) };
                let Some(own) = Setup::read(head) else { return Ok(None) };
                let [.., high, _, _, low, next] = *head;
                self.begin(own, u32::from_le_bytes([low, next, high.wrapping_shr(4), 0]))?;
                rest
            }
            _ => return Ok(None),
        };
        let Some(setup) = self.setup else { return Ok(None) };
        let Some(chunks) = Chunks::read(rest) else { return Ok(None) };
        if self.read(&setup, &chunks).is_none() {
            return Ok(None);
        }
        self.make(&setup);
        Ok(Some(()))
    }

    /// Makes room for what a head says, if it is another one than before.
    fn begin(&mut self, mut own: Setup, bits: u32) -> Result<(), OutOfMemory> {
        // (The two of a mix are not counted, though they need bits as well: so FFmpeg does.)
        let mixed =
            own.channels.wrapping_sub(if own.channels > own.played { own.played } else { 0 });
        let channels = u32::try_from(mixed).unwrap_or(u32::MAX);
        own.ways.noise = noise(bits.checked_div(channels).unwrap_or(0));
        if self.setup == Some(own) {
            return Ok(());
        }
        // (What is not whole is not there.)
        self.setup = None;
        let count = own.played;
        self.channels.clear();
        self.channels.try_reserve_exact(count).map_err(|_unavailable| OutOfMemory)?;
        for _ in 0..count {
            let mut channel = Channel::new();
            grow(&mut channel.samples, own.ways.bands.wrapping_mul(ALL), 0.0)?;
            self.channels.push(channel);
        }
        self.rests.clear();
        grow(&mut self.rests, count, [0.0; MOST])?;
        self.sound.clear();
        let all = count.wrapping_add(usize::from(own.has_low));
        grow(&mut self.sound, own.samples.wrapping_mul(all), 0.0)?;
        self.table = Table::new(own.samples / STEPS, own.ways.long.wrapping_sub(3));
        self.reset();
        self.setup = Some(own);
        Ok(())
    }

    fn read(&mut self, setup: &Setup, chunks: &Chunks<'_>) -> Option<()> {
        self.lows = [0.0; LOWS];
        if setup.has_low && !chunks.low.is_empty() {
            let all = single(f64::from(16u32.wrapping_shl(setup.range)) * LOUD_LOW);
            low(chunks.low, all, &mut self.lows)?;
        }
        self.tones.begin();
        let ways = (setup.channels, setup.ways.long.wrapping_sub(3));
        if !chunks.louder.is_empty() {
            self.tones.louder(&mut Low::new(chunks.louder));
        }
        let (all, is_louder) = chunks.all;
        if !all.is_empty() {
            let mut bits = Low::new(all);
            if is_louder {
                self.tones.louder(&mut bits);
            }
            self.tones.read_all(&mut bits, &self.books, ways)?;
        }
        for (length, own) in (0..5).zip(chunks.each) {
            if !own.is_empty() {
                self.tones.read(&mut Low::new(own), &self.books, length, ways)?;
            }
        }
        self.channels.iter_mut().for_each(Channel::begin);
        let two = self.channels.chunks_mut(2).zip(&mut self.pairs);
        for ((channels, pair), parts) in two.zip(&chunks.pairs) {
            let (ways, books, chance) = (&setup.ways, &self.books, &mut self.chance);
            Reader { ways, books, pair, channels, chance }.read(parts)?;
        }
        Some(())
    }

    fn make(&mut self, setup: &Setup) {
        let samples = setup.samples.max(1);
        let ways = &setup.ways;
        for (channels, pair) in self.channels.chunks_mut(2).zip(&self.pairs) {
            for own in channels.iter_mut() {
                fill(own, ways, &mut self.chance);
            }
            shape(channels, pair, ways, &self.table);
        }
        let mut to = self.sound.chunks_exact_mut(samples);
        let channels = self.channels.iter_mut().zip(&mut self.rests);
        for (((channel, rest), which), to) in channels.zip(0..).zip(to.by_ref()) {
            sound((channel, which), &mut self.tones, &self.table, rest, to);
        }
        if setup.has_low
            && let Some(to) = to.next()
        {
            pass(&self.lows, &mut self.passed, to);
        }
    }
}

/// How loud low sound is, by how many samples are made of each: found by `FFmpeg`.
const LOUD_LOW: f64 = 7.826_589_4e-6;

/// Low samples, each told by how it differs from the one before in steps that grow and shrink (table 9-36).
fn low(data: &[u8], all: f32, to: &mut [f32; LOWS]) -> Option<()> {
    use crate::express_numbers::{STEPS_16, STEPS_24};
    /// Where samples can go at the most. (The text has 1.3, `FFmpeg`'s decoder this.)
    const FAR: f32 = 3.0;
    /// Bytes from which on each sample has 6 bits, and of those with 4.
    const LONG: (usize, usize) = (52, 35);
    let is_fine = data.len() >= LONG.0;
    if data.len() < LONG.1 {
        return None;
    }
    let mut bits = Low::new(data);
    let (long, code, steps) =
        if is_fine { (24u32, 6u32, STEPS_24.as_slice()) } else { (16, 4, STEPS_16.as_slice()) };
    // The first one is told whole: its size, and then whether it is below nothing. (The text does not say so, but real sound jumps if it is read
    // as numbers mostly are.)
    let size = long.wrapping_sub(1);
    let most = f64::from(1u32.wrapping_shl(size).wrapping_sub(1));
    let first = single(f64::from(bits.read(size)) / most);
    let mut own = if bits.flag() { -first } else { first };
    let mut at = usize::try_from(bits.read(8)).ok()?;
    // The parts of a step that the code's bits stand for, the highest a whole one; and half of the last.
    let parts = code.wrapping_sub(1);
    let last = steps.len().checked_sub(1)?;
    let part = 1.0 / single(f64::from(1u32.wrapping_shl(parts)));
    for to in to {
        let step = *steps.get(at)?;
        let told = bits.byte(parts);
        let far = step * (f32::from(told) * 2.0 + 1.0) * part;
        own = if bits.flag() { (own - far).max(-FAR) } else { (own + far).min(FAR) };
        *to = own * all;
        // (Tables 9-52 and 9-53.)
        let half = usize::from(told.wrapping_shr(1));
        at = match (is_fine, told) {
            (true, ..16) => at.saturating_sub(8usize.wrapping_sub(half)),
            (true, _) => at.wrapping_add(half.wrapping_sub(7)),
            (false, ..4) => at.saturating_sub(4usize.wrapping_sub(told.into())),
            (false, _) => at.wrapping_add(usize::from(told).wrapping_sub(3).wrapping_mul(2)),
        }
        .min(last);
    }
    Some(())
}

/// Makes many samples of each low one: it is followed by nothing, and what is too high is filtered out.
fn pass(lows: &[f32; LOWS], kept: &mut [[f64; 2]; 5], to: &mut [f32]) {
    /// Five filters, one after another: what each keeps of the last two, and what it gives of them. Found by `FFmpeg`: the text has none.
    /// (Reckoned in 64 bits: what they keep is so near to what they had that a sum in 32 would be wrong by a hundredth.)
    const FILTERS: [[f64; 4]; 5] = [
        [-0.986_184_66, 1.986_125_9, 1.0, -1.984_051],
        [-0.988_831_5, 1.988_719_3, 1.0, -1.997_984_8],
        [-0.992_520_87, 1.992_338_1, 1.0, -1.999_089_7],
        [-0.995_916_9, 1.995_678_1, 1.0, -1.999_374_5],
        [-0.998_722_85, 1.998_455, 1.0, -1.999_463_9],
    ];
    let each = (to.len() / LOWS).max(1);
    for (to, low) in to.chunks_mut(each).zip(lows) {
        let mut own = f64::from(*low);
        for to in to {
            for (kept, [a, b, c, d]) in kept.iter_mut().zip(FILTERS) {
                let now = kept[0] * a + kept[1] * b + own;
                own = kept[0] * c + kept[1] * d + now;
                *kept = [kept[1], now];
            }
            *to = single(own);
            own = 0.0;
        }
    }
}

#[cfg(test)]
mod tests;
