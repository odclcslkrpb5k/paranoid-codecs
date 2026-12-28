//! The spectrum of layer III, MP3 (ISO/IEC 11172-3, 2.4.1.7, 2.4.2.7 and 2.4.3.4; ISO/IEC 13818-3, 2.4.1.7 and 2.4.3.2).

use crate::bits::Bits;
use crate::book::Book;
use crate::codes::{
    Codes, P1, P2, P3, P5, P6, P7, P8, P9, P10, P11, P12, P13, P15, P16, P24, QA, QB,
};
use crate::filter::BANDS;
use crate::header::{HEADER, Header, Kind};
use crate::layers::{Read, Samples, sum};
use crate::waves::{EACH, LINES, Shape, Waves};

/// Bytes of the frames before that a frame's waves can begin in: as many as 9 bits can tell.
const BEFORE: usize = 511;
/// Bytes of a frame's own waves, at the most: 320 kbit/s at 32 kHz.
const OWN: usize = 1441;
/// Bands of a spectrum: 13 of three short blocks each, at the most, and what is after them.
const MOST: usize = 40;
/// Lines of the first bands, which have the first of the three codes where a block is not a usual long one: so many bands.
const FIRST_LONG: usize = 8;
const FIRST_SHORT: usize = 9;
/// Powers that are kept; the others are few.
const POWERS: usize = 256;
/// What a pair's number is if more is added to it, which follows.
const MORE: u8 = 15;

/// The codes of pairs that each number stands for (Table 3-B.7), and how many bits follow the largest number. (4 and 14 are none.)
pub(crate) const PAIRS: [(Codes, u8); 32] = [
    (&[], 0),
    (P1, 0),
    (P2, 0),
    (P3, 0),
    (&[], 0),
    (P5, 0),
    (P6, 0),
    (P7, 0),
    (P8, 0),
    (P9, 0),
    (P10, 0),
    (P11, 0),
    (P12, 0),
    (P13, 0),
    (&[], 0),
    (P15, 0),
    (P16, 1),
    (P16, 2),
    (P16, 3),
    (P16, 4),
    (P16, 6),
    (P16, 8),
    (P16, 10),
    (P16, 13),
    (P24, 4),
    (P24, 5),
    (P24, 6),
    (P24, 7),
    (P24, 8),
    (P24, 9),
    (P24, 11),
    (P24, 13),
];

type Rate = (u32, [u8; 22], [u8; 13]);

/// Lines of each band of a long block and of each of three short ones, by the rate (Table 3-B.8; ISO/IEC 13818-3, Table B.2).
pub(crate) const RATES: [Rate; 9] = [
    (44_100, L441, [4, 4, 4, 4, 6, 8, 10, 12, 14, 18, 22, 30, 56]),
    (48_000, L480, [4, 4, 4, 4, 6, 6, 10, 12, 14, 16, 20, 26, 66]),
    (32_000, L320, [4, 4, 4, 4, 6, 8, 12, 16, 20, 26, 34, 42, 12]),
    (22_050, L220, [4, 4, 4, 6, 6, 8, 10, 14, 18, 26, 32, 42, 18]),
    (24_000, L240, [4, 4, 4, 6, 8, 10, 12, 14, 18, 24, 32, 44, 12]),
    (16_000, L220, [4, 4, 4, 6, 8, 10, 12, 14, 18, 24, 30, 40, 18]),
    (11_025, L220, [4, 4, 4, 6, 8, 10, 12, 14, 18, 24, 30, 40, 18]),
    (12_000, L220, [4, 4, 4, 6, 8, 10, 12, 14, 18, 24, 30, 40, 18]),
    (8_000, L080, [8, 8, 8, 12, 16, 20, 24, 28, 36, 2, 2, 2, 26]),
];
/// Of long blocks at 44.1 kHz.
const L441: [u8; 22] =
    [4, 4, 4, 4, 4, 4, 6, 6, 8, 8, 10, 12, 16, 20, 24, 28, 34, 42, 50, 54, 76, 158];
/// At 48 kHz.
const L480: [u8; 22] =
    [4, 4, 4, 4, 4, 4, 6, 6, 6, 8, 10, 12, 16, 18, 22, 28, 34, 40, 46, 54, 54, 192];
/// At 32 kHz.
const L320: [u8; 22] =
    [4, 4, 4, 4, 4, 4, 6, 6, 8, 10, 12, 16, 20, 24, 30, 38, 46, 56, 68, 84, 102, 26];
/// At 22.05, 16, 12 and 11.025 kHz.
const L220: [u8; 22] =
    [6, 6, 6, 6, 6, 6, 8, 10, 12, 14, 16, 20, 24, 28, 32, 38, 46, 52, 60, 68, 58, 54];
/// At 24 kHz.
const L240: [u8; 22] =
    [6, 6, 6, 6, 6, 6, 8, 10, 12, 14, 16, 18, 22, 26, 32, 38, 46, 54, 62, 70, 76, 36];
/// At 8 kHz.
const L080: [u8; 22] =
    [12, 12, 12, 12, 12, 12, 16, 20, 24, 28, 32, 40, 48, 56, 64, 76, 90, 2, 2, 2, 2, 2];

/// Bits of the scales of the lower and of the higher bands (2.4.2.7, `scalefac_compress`).
const SIZES: [(u8, u8); 16] = [
    (0, 0),
    (0, 1),
    (0, 2),
    (0, 3),
    (3, 0),
    (1, 1),
    (1, 2),
    (1, 3),
    (2, 1),
    (2, 2),
    (2, 3),
    (3, 1),
    (3, 2),
    (3, 3),
    (4, 2),
    (4, 3),
];
/// How many scales each of the four groups has, in long blocks, in mixed ones and in short ones.
const GROUPS: [[u8; 4]; 3] = [[6, 5, 5, 5], [8, 9, 6, 12], [9, 9, 6, 12]];
type Way = (usize, [usize; 4], [[u8; 4]; 3]);

/// The same with the lower rates of MPEG-2 (13818-3, 2.4.3.2): how many codes each way of telling the sizes has, how many sizes each
/// group can have, and how many scales the groups have in blocks of each kind.
const WAYS: [Way; 3] = [
    (400, [5, 5, 4, 4], [[6, 5, 5, 5], [6, 9, 9, 9], [9, 9, 9, 9]]),
    (100, [5, 5, 4, 1], [[6, 5, 7, 3], [6, 9, 12, 6], [9, 9, 12, 6]]),
    (12, [4, 3, 1, 1], [[11, 10, 0, 0], [15, 18, 0, 0], [18, 18, 0, 0]]),
];
/// And of the second channel, if it tells where sounds are.
const PLACED: [Way; 3] = [
    (180, [5, 6, 6, 1], [[7, 7, 7, 0], [6, 15, 12, 0], [12, 12, 12, 0]]),
    (64, [4, 4, 4, 1], [[6, 6, 6, 3], [6, 12, 9, 6], [12, 9, 9, 6]]),
    (12, [4, 3, 1, 1], [[8, 8, 5, 0], [6, 18, 9, 0], [15, 12, 9, 0]]),
];
/// The first codes of the last way of [`WAYS`]: the higher bands are louder by [`LOUDER`] then.
const LAST_WAY: usize = 500;
/// What is added to the scales of the higher bands, from the 12th on (Table 3-B.6).
const LOUDER: [u8; 10] = [1, 1, 1, 1, 2, 2, 3, 3, 3, 2];
/// The place of a sound that is not between the sides but told as other sounds are.
const NOWHERE: u8 = u8::MAX;
/// Places between left and right in MPEG-1 (2.4.3.4): the last one is the right side; more are none.
const PLACES: u8 = 6;
/// The gain that stands for 1 (2.4.3.4, "Requantization").
const ONE: i32 = 210;

/// What a frame tells of one channel's half of it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Part {
    /// Bits of its scales and lines.
    pub(crate) size: usize,
    /// Lines that are stored in pairs.
    pub(crate) pairs: usize,
    pub(crate) gain: i32,
    pub(crate) sizes: usize,
    pub(crate) shape: Shape,
    /// The lowest bands are of a long block in any case.
    pub(crate) is_mixed: bool,
    pub(crate) codes: [usize; 3],
    /// How many bands have the first codes, and the second.
    pub(crate) regions: [usize; 2],
    /// By how much each short block is softer.
    pub(crate) softer: [u8; 3],
    pub(crate) is_louder: bool,
    /// By which power of 2 its scales count.
    pub(crate) step: u32,
    /// Which of both codes those have that are stored by fours.
    pub(crate) fours: usize,
    /// Which groups of scales are as before.
    pub(crate) again: [bool; 4],
}

impl Part {
    /// How many bands have the first codes.
    pub(crate) fn first(&self, layout: &Layout) -> usize {
        // (Where a mixed block has long bands, those.)
        let is_mixed = self.is_mixed && self.shape == Shape::Short;
        if is_mixed { layout.long } else { self.regions[0] }
    }

    /// `None` if it has a shape that is none.
    fn read(bits: &mut Bits<'_>, is_one: bool, is_placed: bool) -> Option<Self> {
        let mut own = Self {
            size: bits.count(12),
            pairs: bits.count(9).saturating_mul(2),
            gain: bits.read(8).into(),
            sizes: bits.count(if is_one { 4 } else { 9 }),
            ..Self::default()
        };
        if bits.flag() {
            own.shape = match bits.read(2) {
                1 => Shape::Start,
                2 => Shape::Short,
                3 => Shape::Stop,
                _ => return None,
            };
            own.is_mixed = bits.flag();
            own.codes = [bits.count(5), bits.count(5), 0];
            own.softer = std::array::from_fn(|_| bits.read(3).to_be_bytes()[1]);
            let first = if own.shape == Shape::Short { FIRST_SHORT } else { FIRST_LONG };
            own.regions = [first, MOST];
        } else {
            own.codes = std::array::from_fn(|_| bits.count(5));
            own.regions = [bits.count(4), bits.count(3)].map(|own| own.saturating_add(1));
        }
        own.is_louder = if is_one { bits.flag() } else { !is_placed && own.sizes >= LAST_WAY };
        own.step = if bits.flag() { 2 } else { 1 };
        own.fours = bits.count(1);
        Some(own)
    }
}

/// The bands of a spectrum: first those of a long block, then those of three short ones, each of which has its lines together.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    lines: [u8; MOST],
    pub(crate) long: usize,
    pub(crate) count: usize,
}

impl Layout {
    pub(crate) fn new(rate: u32, part: &Part) -> Self {
        let own = RATES.iter().find(|own| own.0 == rate);
        let (long, short) = own.map_or((&L441, &[0; 13]), |own| (&own.1, &own.2));
        let mut all = Self { lines: [0; MOST], long: 0, count: 0 };
        let mut to = all.lines.iter_mut();
        if part.shape != Shape::Short {
            to.zip(long).for_each(|(to, own)| *to = *own);
            (all.long, all.count) = (long.len(), long.len());
            return all;
        }
        let mut skip = 0;
        if part.is_mixed {
            // (As far as the first three bands of short blocks go.)
            skip = 3;
            let mut left: u8 = short
                .iter()
                .take(skip)
                .fold(0, |all, own| all.saturating_add(own.saturating_mul(3)));
            for (own, to) in long.iter().zip(to.by_ref()) {
                *to = *own;
                all.long = all.long.saturating_add(1);
                left = left.saturating_sub(*own);
                if left == 0 {
                    break;
                }
            }
        }
        let short = short.iter().skip(skip).flat_map(|own| [*own; 3]);
        all.count = all.long;
        for (to, own) in to.zip(short) {
            *to = own;
            all.count = all.count.saturating_add(1);
        }
        all
    }

    /// Lines of the first so many bands.
    pub(crate) fn lines(&self, bands: usize) -> usize {
        self.lines.iter().take(bands).fold(0, |all, own| all.saturating_add((*own).into()))
    }

    /// Bands of the filter whose lines are of long blocks.
    fn whole(&self) -> usize {
        self.lines(self.long).wrapping_div(EACH)
    }
}

/// A channel: what it has of the frames before, and its lines.
#[derive(Clone, Debug)]
struct Channel {
    scales: [u8; MOST],
    lines: [f32; LINES],
    rest: [[f32; EACH]; BANDS],
}

impl Channel {
    const NEW: Self = Self { scales: [0; MOST], lines: [0.0; LINES], rest: [[0.0; EACH]; BANDS] };
}

/// What layer III needs besides the filters.
#[derive(Clone, Debug)]
pub(crate) struct Third {
    waves: Waves,
    pairs: [Book; 32],
    fours: [Book; 2],
    powers: [f32; POWERS],
    /// The last bytes of the frames before, and those of this one.
    bytes: [u8; BEFORE + OWN],
    /// How many there are.
    count: usize,
    channels: [Channel; 2],
}

#[expect(clippy::cast_possible_truncation, clippy::as_conversions, reason = "24 bits are kept")]
fn single(own: f64) -> f32 {
    own as f32
}

/// The power of a number that lines are stored as: the root of the third of its fourth.
fn power(own: u16) -> f32 {
    single(f64::from(own) * f64::from(own).cbrt())
}

/// 2 to so many fourths.
fn fourths(own: i32) -> f32 {
    single((f64::from(own) / 4.0).exp2())
}

impl Third {
    pub(crate) fn new() -> Self {
        let mut powers = [0.0; POWERS];
        powers.iter_mut().zip(0u16..).for_each(|(to, own)| *to = power(own));
        Self {
            waves: Waves::new(),
            pairs: PAIRS.map(|own| Book::new(own.0)),
            fours: [QA, QB].map(Book::new),
            powers,
            bytes: [0; BEFORE + OWN],
            count: 0,
            channels: [Channel::NEW; 2],
        }
    }

    pub(crate) fn reset(&mut self) {
        self.count = 0;
        self.hush();
    }

    /// Forgets the sound that goes on into the next frame.
    pub(crate) fn hush(&mut self) {
        self.channels = [Channel::NEW; 2];
    }

    /// Keeps a frame's bytes after those before it, and returns where its waves begin, if they are there.
    fn keep(&mut self, own: &[u8], back: usize) -> Option<usize> {
        let old = self.count.min(BEFORE);
        let from = self.count.saturating_sub(old).min(self.bytes.len());
        self.bytes.copy_within(from.., 0);
        self.count = old;
        for (to, own) in self.bytes.iter_mut().skip(old).zip(own) {
            *to = *own;
            self.count = self.count.saturating_add(1);
        }
        old.checked_sub(back)
    }

    /// Reads a frame, which has all bytes that its header says, and makes the samples of its bands.
    pub(crate) fn read(&mut self, header: &Header, frame: &[u8], samples: &mut Samples) -> Read {
        let Kind { is_one, channels, .. } = header.kind;
        let mut bits = Bits::new(frame);
        bits.at = HEADER.saturating_mul(8);
        let stored = header.has_sum.then(|| bits.read(16));
        let from = bits.at;
        let halves = if is_one { 2usize } else { 1 };
        let back = bits.count(if is_one { 9 } else { 8 });
        let spare = match (is_one, channels) {
            (true, 1) => 5,
            (true, _) => 3,
            (false, own) => u8::try_from(own).unwrap_or(0),
        };
        bits.read(spare);
        let mut again = [[false; 4]; 2];
        for own in again.iter_mut().take(if is_one { channels } else { 0 }) {
            *own = std::array::from_fn(|_| bits.flag());
        }
        let mut parts = [[Part::default(); 2]; 2];
        let mut is_known = true;
        for (half, own) in (0..halves).zip(&mut parts) {
            for (channel, (own, again)) in (0..channels).zip(own.iter_mut().zip(again)) {
                let read = Part::read(&mut bits, is_one, header.is_placed && channel == 1);
                is_known &= read.is_some();
                *own = read.unwrap_or_default();
                if half == 1 && own.shape != Shape::Short {
                    own.again = again;
                }
            }
        }
        let sum = stored.map(|stored| stored == sum(frame, from, bits.at));
        let is_there = is_known && !bits.is_over();
        let start = self.keep(frame.get(bits.at.div_ceil(8)..).unwrap_or_default(), back);
        let times = halves.saturating_mul(EACH);
        let all = parts.iter().take(halves).flatten();
        let size: usize = all.map(|own| own.size).fold(0, usize::saturating_add);
        let is_right = is_there
            && start.is_some_and(|own| {
                own.saturating_mul(8).saturating_add(size) <= self.count.saturating_mul(8)
            })
            && parts.iter().flatten().all(|own| own.pairs <= LINES);
        if !is_right {
            return Read { times, is_right, sum };
        }
        let mut at = start.unwrap_or(0).saturating_mul(8);
        for (half, own) in (0..halves).zip(&parts) {
            let mut layouts = [Layout { lines: [0; MOST], long: 0, count: 0 }; 2];
            let mut places = [NOWHERE; MOST];
            for (channel, (part, layout)) in (0..channels).zip(own.iter().zip(&mut layouts)) {
                *layout = Layout::new(header.kind.rate, part);
                let end = at.saturating_add(part.size);
                self.lines(header, (part, layout), (channel, at, end), &mut places);
                at = end;
            }
            if header.is_apart || header.is_placed {
                self.join(header, own, &layouts, &mut places);
            }
            let all = self.channels.iter_mut().zip(own).zip(&layouts).zip(samples.iter_mut());
            for (((channel, part), layout), samples) in all.take(channels) {
                let from = half.saturating_mul(EACH);
                play(
                    &self.waves,
                    channel,
                    (part, layout),
                    samples.get_mut(from..).unwrap_or_default(),
                );
            }
        }
        Read { times, is_right, sum }
    }

    /// Reads one channel's scales and lines, which are in the bits from here to there.
    fn lines(
        &mut self,
        header: &Header,
        (part, layout): (&Part, &Layout),
        (channel, at, end): (usize, usize, usize),
        places: &mut [u8; MOST],
    ) {
        let mut bits = Bits::new(&self.bytes);
        bits.at = at;
        let is_placed = header.is_placed && channel == 1;
        let Some(own) = self.channels.get_mut(channel) else { return };
        scales(&mut bits, header.kind.is_one, is_placed, (part, layout), &mut own.scales, places);
        own.lines = [0.0; LINES];
        // The pairs, of three regions with codes of their own.
        let mut to = own.lines.iter_mut();
        let (first, second) = (part.first(layout), part.regions[1]);
        let bounds = [first, first.saturating_add(second), MOST].map(|own| layout.lines(own));
        let mut done = 0usize;
        for (bound, code) in bounds.into_iter().zip(part.codes) {
            let (Some(book), Some((codes, more))) = (self.pairs.get(code), PAIRS.get(code)) else {
                return;
            };
            let count = part.pairs.min(bound).saturating_sub(done);
            done = done.saturating_add(count);
            if codes.is_empty() {
                to.by_ref().take(count).for_each(drop);
                continue;
            }
            for _ in 0..count.wrapping_shr(1) {
                if bits.at >= end {
                    break;
                }
                let pair = book.read(&mut bits);
                for own in [pair.wrapping_shr(4), pair & 15] {
                    let mut number = u16::from(own);
                    if own == MORE && *more > 0 {
                        number = number.saturating_add(bits.read(*more));
                    }
                    let Some(to) = to.next() else { break };
                    if number > 0 {
                        let high = self.powers.get(usize::from(number)).copied();
                        let high = high.unwrap_or_else(|| power(number));
                        *to = if bits.flag() { -high } else { high };
                    }
                }
            }
        }
        // The rest by fours of 1 or 0, as far as the bits go.
        let Some(book) = self.fours.get(part.fours) else { return };
        while bits.at < end {
            let four = book.read(&mut bits);
            let own: [f32; 4] = std::array::from_fn(|at| {
                let bit = 8u8.wrapping_shr(u32::try_from(at).unwrap_or(0));
                if four & bit == 0 {
                    0.0
                } else if bits.flag() {
                    -1.0
                } else {
                    1.0
                }
            });
            // (Some encoders let the last one be cut.)
            if bits.at > end || to.len() < 4 {
                break;
            }
            for (own, to) in own.into_iter().zip(to.by_ref()) {
                *to = own;
            }
        }
        loud(header, (part, layout), own);
    }

    /// Makes left and right of what both channels were stored as.
    fn join(
        &mut self,
        header: &Header,
        parts: &[Part; 2],
        [_, layout]: &[Layout; 2],
        places: &mut [u8; MOST],
    ) {
        let [left, right] = &mut self.channels;
        // Up to where the right one has lines there is no other place, in each short block by itself.
        let mut lasts = [0usize; 3];
        if header.is_placed {
            let mut lines = right.lines.iter();
            for (band, count) in (0..layout.count).zip(&layout.lines) {
                let is_there = lines
                    .by_ref()
                    .take(usize::from(*count))
                    .filter(|own| **own != 0.0)
                    .last()
                    .is_some();
                let block =
                    if band < layout.long { 0 } else { band.saturating_sub(layout.long) % 3 };
                if let Some(last) = lasts.get_mut(block).filter(|_| is_there) {
                    *last = band.saturating_add(1);
                }
            }
            // The last band's place is not told: it is that of the one before, if that has one.
            let blocks = if layout.long < layout.count { 3 } else { 1 };
            for (block, last) in (0..blocks).zip(&lasts) {
                let top = layout.count.saturating_sub(blocks).saturating_add(block);
                let before = top.saturating_sub(blocks);
                let own = if *last > before {
                    // (As the model decoder has it; with the lower rates that has nothing, and streams for tests have the middle.)
                    if header.kind.is_one { NOWHERE } else { 0 }
                } else {
                    places.get(before).copied().unwrap_or(NOWHERE)
                };
                if let Some(to) = places.get_mut(top) {
                    *to = own;
                }
            }
        } else {
            lasts = [MOST; 3];
        }
        let steps = if parts[1].sizes & 1 == 1 { 2 } else { 1 };
        let mut lines = left.lines.iter_mut().zip(&mut right.lines);
        for (band, (count, place)) in (0..layout.count).zip(layout.lines.iter().zip(places.iter()))
        {
            let block = if band < layout.long { 0 } else { band.saturating_sub(layout.long) % 3 };
            let is_told = if band < layout.long {
                lasts.iter().any(|own| band < *own)
            } else {
                lasts.get(block).is_some_and(|own| band < *own)
            };
            let lines = lines.by_ref().take(usize::from(*count));
            let is_place = if header.kind.is_one { *place <= PLACES } else { *place != NOWHERE };
            if !is_told && is_place {
                let (one, other) = sides(header.kind.is_one, *place, steps);
                let more = if header.is_apart { std::f32::consts::SQRT_2 } else { 1.0 };
                for (left, right) in lines {
                    (*left, *right) = (*left * one * more, *left * other * more);
                }
            } else if header.is_apart {
                for (left, right) in lines {
                    (*left, *right) = (*left + *right, *left - *right);
                }
            } else {
                lines.for_each(drop);
            }
        }
    }
}

/// How loud a sound is at the left and at the right, if it is at a place between them.
fn sides(is_one: bool, place: u8, steps: i32) -> (f32, f32) {
    if is_one {
        let own = (f64::from(place) * std::f64::consts::PI / 12.0).tan();
        if place == PLACES {
            return (1.0, 0.0);
        }
        return (single(own / (1.0 + own)), single(1.0 / (1.0 + own)));
    }
    let soft = i32::from(place).saturating_add(1).wrapping_shr(1).saturating_mul(steps);
    let soft = fourths(0i32.saturating_sub(soft));
    if place & 1 == 1 { (soft, 1.0) } else { (1.0, soft) }
}

/// Bits of the scales of four groups, and how many scales each has.
pub(crate) fn sizes(
    is_one: bool,
    is_placed: bool,
    (part, layout): (&Part, &Layout),
) -> ([u8; 4], [u8; 4]) {
    let kind = match (layout.long, layout.long < layout.count) {
        (_, false) => 0usize,
        (1.., _) => 1,
        _ => 2,
    };
    if is_one {
        let (low, high) = SIZES.get(part.sizes).copied().unwrap_or_default();
        return ([low, low, high, high], GROUPS.get(kind).copied().unwrap_or_default());
    }
    let (ways, mut left) =
        if is_placed { (&PLACED, part.sizes.wrapping_shr(1)) } else { (&WAYS, part.sizes) };
    for (codes, counts, kinds) in ways {
        if left >= *codes {
            left = left.saturating_sub(*codes);
            continue;
        }
        let mut sizes = [0u8; 4];
        for (size, count) in sizes.iter_mut().zip(counts).rev() {
            *size = u8::try_from(left.checked_rem(*count).unwrap_or(0)).unwrap_or(0);
            left = left.checked_div(*count).unwrap_or(0);
        }
        return (sizes, kinds.get(kind).copied().unwrap_or_default());
    }
    ([0; 4], [0; 4])
}

/// Reads the scales, those of the second channel's bands being places if `is_placed`.
fn scales(
    bits: &mut Bits<'_>,
    is_one: bool,
    is_placed: bool,
    (part, layout): (&Part, &Layout),
    to: &mut [u8; MOST],
    places: &mut [u8; MOST],
) {
    let (sizes, groups) = sizes(is_one, is_placed, (part, layout));
    let mut all = to.iter_mut().zip(places.iter_mut());
    for ((size, count), again) in sizes.into_iter().zip(groups).zip(part.again) {
        // (With the lower rates the largest number is no place.)
        let none = if is_one {
            NOWHERE
        } else {
            u8::MAX.checked_shr(8u32.wrapping_sub(size.into())).unwrap_or(NOWHERE)
        };
        for (to, place) in all.by_ref().take(count.into()) {
            if !again {
                *to = bits.read(size).to_be_bytes()[1];
            }
            *place = if *to == none && size > 0 { NOWHERE } else { *to };
        }
    }
    for (to, place) in all {
        (*to, *place) = (0, 0);
    }
}

/// Makes lines as loud as their bands are.
fn loud(header: &Header, (part, layout): (&Part, &Layout), own: &mut Channel) {
    let gain = part.gain.saturating_sub(ONE).saturating_sub(if header.is_apart { 2 } else { 0 });
    let mut lines = own.lines.iter_mut();
    for (band, (count, scale)) in (0..layout.count).zip(layout.lines.iter().zip(&own.scales)) {
        let mut soft = i32::from(*scale);
        if let Some(short) = band.checked_sub(layout.long) {
            let softer = part.softer.get(short.wrapping_rem(3)).copied().unwrap_or(0);
            // (By 2 for each, however coarse the scales are.)
            soft = soft.wrapping_shl(part.step).saturating_add(i32::from(softer).wrapping_shl(3));
        } else {
            if part.is_louder && layout.long == layout.count {
                let more = band.checked_sub(11).and_then(|own| LOUDER.get(own));
                soft = soft.saturating_add(more.copied().unwrap_or(0).into());
            }
            soft = soft.wrapping_shl(part.step);
        }
        let by = fourths(gain.saturating_sub(soft));
        for own in lines.by_ref().take(usize::from(*count)) {
            *own *= by;
        }
    }
}

/// Makes the samples of a channel's bands from its lines.
fn play(
    waves: &Waves,
    channel: &mut Channel,
    (part, layout): (&Part, &Layout),
    samples: &mut [[f32; BANDS]],
) {
    let is_short = part.shape == Shape::Short;
    if is_short {
        mix(&mut channel.lines, layout);
    }
    let borders = if is_short { layout.whole().saturating_sub(1) } else { BANDS };
    waves.unmix(&mut channel.lines, borders);
    let bands = channel.lines.as_chunks::<EACH>().0.iter().zip(&mut channel.rest);
    for (band, (lines, rest)) in (0..BANDS).zip(bands) {
        let is_whole = part.is_mixed && band < if is_short { layout.whole() } else { 2 };
        let shape = if is_whole { Shape::Long } else { part.shape };
        let sound = waves.sound(lines, shape, rest);
        for (time, (to, own)) in (0..EACH).zip(samples.iter_mut().zip(sound)) {
            // (Every other band is stored upside down.)
            let own = if time & band & 1 == 1 { -own } else { own };
            if let Some(to) = to.get_mut(band) {
                *to = own;
            }
        }
    }
}

/// Puts the lines of three short blocks beside each other.
fn mix(lines: &mut [f32; LINES], layout: &Layout) {
    let from = *lines;
    let mut at = layout.lines(layout.long);
    for band in (layout.long..layout.count).step_by(3) {
        let count = layout.lines.get(band).copied().map_or(0, usize::from);
        for block in 0..3usize {
            let own = from.iter().skip(at.saturating_add(block.saturating_mul(count))).take(count);
            let to = lines.iter_mut().skip(at.saturating_add(block)).step_by(3);
            for (to, own) in to.zip(own) {
                *to = *own;
            }
        }
        at = at.saturating_add(count.saturating_mul(3));
    }
}
