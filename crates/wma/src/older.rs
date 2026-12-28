//! Versions 1 and 2: blocks of lines, each with a curve of how loud they are, and what is not stored filled with noise.

use crate::bits::Bits;
use crate::book::{Book, ESCAPE};
use crate::old_codes::{LOUD, LOUD_SIDE, MIDDLE, MIDDLE_SIDE, QUIET, QUIET_SIDE};
use crate::old_numbers::{BANDS, CURVE, EDGES, GAIN, SHAPES};
use crate::transform::{Cosines, real, single};
use crate::{Error, Format, grow};

/// Lines of a block at least, and the power of two that this is.
const SHORT: u32 = 7;
/// Sizes that blocks can have: from the longest to a sixteenth of that.
const SIZES: usize = 5;
/// Bands of a block at the most.
const MOST_BANDS: usize = 25;
/// Bytes that are kept of a frame that goes on in the next packet, at the most.
const MOST_KEPT: usize = 1 << 15;
/// Numbers of the noise, after which it begins anew.
const NOISE: usize = 8192;
/// Bits of a sample at the most of 1/16 steps of the curve's codes: a code says how much louder a band is than the last, less this.
const LEVEL: i32 = 60;
/// What the curve of version 2 begins at.
const BEGIN: i32 = 36;
/// The steps of loudness that there are: 16 make ten times as much.
const LEVELS: std::ops::RangeInclusive<i32> = -60..=95;

static QUIET_BOOK: Book<{ QUIET.len() }> = Book::new(&QUIET);
static QUIET_SIDE_BOOK: Book<{ QUIET_SIDE.len() }> = Book::new(&QUIET_SIDE);
static MIDDLE_BOOK: Book<{ MIDDLE.len() }> = Book::new(&MIDDLE);
static MIDDLE_SIDE_BOOK: Book<{ MIDDLE_SIDE.len() }> = Book::new(&MIDDLE_SIDE);
static LOUD_BOOK: Book<{ LOUD.len() }> = Book::new(&LOUD);
static LOUD_SIDE_BOOK: Book<{ LOUD_SIDE.len() }> = Book::new(&LOUD_SIDE);
static CURVE_BOOK: Book<{ CURVE.len() }> = Book::new(&CURVE);
static GAIN_BOOK: Book<{ GAIN.len() }> = Book::new(&GAIN);

/// Which codes lines have.
#[derive(Clone, Copy, Debug)]
enum Books {
    Quiet,
    Middle,
    Loud,
}

/// What is the same for all blocks of a size.
#[derive(Clone, Debug, Default)]
struct Size {
    /// Lines of each band, and how many bands.
    bands: Vec<usize>,
    /// Where bands begin that can be noise, and how many lines each of those has.
    noisy_from: usize,
    noisy: Vec<usize>,
    /// Lines that are stored end here.
    end: usize,
}

/// A channel.
#[derive(Clone, Debug)]
struct Channel {
    /// The lines that are stored, one after the other.
    lines: Vec<f32>,
    /// All lines, as loud as they are.
    all: Vec<f32>,
    /// How loud each line is, by blocks of which size, and the loudest. Shorter blocks take it over.
    curve: Vec<f32>,
    of: Option<usize>,
    most: f32,
    is_coded: bool,
    /// Which of its bands are noise, and how loud each is.
    noisy: [Option<i32>; MOST_BANDS],
    /// The end of the block before, from its middle on.
    kept: Vec<f32>,
    /// Sound of this frame, and what there is of the next.
    sound: Vec<f32>,
}

/// A frame of which not all is there.
#[derive(Clone, Debug, Default)]
struct Kept {
    data: Vec<u8>,
    /// Where in its first byte it begins, for version 1 goes on where bytes begin; and where it ends.
    from: usize,
    end: usize,
}

/// The sizes of blocks: of the last, of this and of the next, by how often the longest is halved.
#[derive(Clone, Copy, Debug, Default)]
struct Turn {
    before: usize,
    own: usize,
    next: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Older {
    is_first: bool,
    has_kept: bool,
    /// Bits that say how long a block is; none where all are of one size.
    ways: Option<u8>,
    /// Lines of a frame.
    long: usize,
    align: usize,
    /// Bits that say where the first frame begins.
    offset: u8,
    books: Books,
    /// The first line that is stored.
    start: usize,
    sizes: Vec<Size>,
    turns: Vec<Cosines>,
    rises: Vec<Vec<f32>>,
    /// How loud noise is, if there is any.
    noise: Option<f32>,
    numbers: Vec<f32>,
    next_number: usize,
    channels: Vec<Channel>,
    kept: Option<Kept>,
    turn: Turn,
    /// How often the longest is halved for the block whose end is kept, if one is.
    before: Option<usize>,
    /// The next block says all three sizes.
    is_anew: bool,
    /// Where a curve is told by angles, the waves that it is made of; nothing where it is told by codes.
    waves: Vec<f32>,
}

/// How much louder this many steps are, of which 16 make ten times.
fn loud(steps: i32) -> f32 {
    single(10f64.powf(f64::from(steps) / 16.0))
}

/// How much louder this many decibels are.
fn decibels(own: i32) -> f64 {
    10f64.powf(f64::from(own) / 20.0)
}

/// Bits of a line's size that follows its code, by how loud all is.
fn width(gain: i32) -> u8 {
    match gain {
        ..15 => 13,
        15..32 => 12,
        32..40 => 11,
        40..45 => 10,
        45.. => 9,
    }
}

/// The rate that is taken for the rate, in what is chosen by it in version 2.
fn known_rate(rate: u32) -> u32 {
    [44_100, 22_050, 16_000, 11_025, 8000].into_iter().find(|own| rate >= *own).unwrap_or(rate)
}

/// From which share of all pitches on there can be noise; `None` if nothing is noise. By the rate, bits a sample, and those as they would be of one
/// channel.
fn noise_from(rate: u32, bits: f64, alone: f64) -> Option<f64> {
    match rate {
        44_100 if alone >= 0.61 => None,
        44_100 => Some(0.4),
        22_050 if alone >= 1.16 => None,
        22_050 if alone >= 0.72 => Some(0.7),
        22_050 => Some(0.6),
        16_000 if bits > 0.5 => Some(0.5),
        16_000 => Some(0.3),
        11_025 => Some(0.7),
        8000 if bits <= 0.625 => Some(0.5),
        8000 if bits > 0.75 => None,
        8000 => Some(0.65),
        _ if bits >= 0.8 => Some(0.75),
        _ if bits >= 0.6 => Some(0.6),
        _ => Some(0.5),
    }
}

/// Lines of the bands of blocks with `count` lines, `halved` times shorter than a frame.
fn bands(count: usize, rate: u32, is_first: bool) -> Result<Vec<usize>, Error> {
    let mut all = Vec::new();
    all.try_reserve_exact(MOST_BANDS).ok().ok_or(Error::OutOfMemory)?;
    let known = BANDS.iter().find(|own| rate >= own.0 && own.1 == count && !is_first);
    if let Some((_, _, known)) = known {
        all.extend(known.iter().map(|own| usize::from(*own)));
        return Ok(all);
    }
    let (rate, twice) = (u64::from(rate).max(1), crate::wide(count).saturating_mul(2));
    let mut last = 0;
    for edge in EDGES {
        let own = twice.saturating_mul(edge.into());
        // (In version 2 they are whole fours.)
        let at = if is_first {
            own.saturating_add(rate >> 1).checked_div(rate)
        } else {
            own.saturating_add(rate << 1).checked_div(rate << 2).map(|own| own.saturating_mul(4))
        };
        let at = at.and_then(|own| usize::try_from(own).ok()).unwrap_or(count).min(count);
        // (Version 1 has a code for bands without lines too.)
        if at > last || is_first {
            all.push(at.saturating_sub(last));
        }
        last = at;
        if at >= count {
            break;
        }
    }
    Ok(all)
}

impl Size {
    fn new(
        (long, halved): (usize, u32),
        rate: u32,
        high: f64,
        is_first: bool,
    ) -> Result<Self, Error> {
        let count = long.wrapping_shr(halved);
        let bands = bands(count, rate, is_first)?;
        let end =
            long.saturating_sub(long.saturating_mul(9).wrapping_div(100)).wrapping_shr(halved);
        let noisy_from = whole(real(count) * 2.0 * high / f64::from(rate.max(1)) + 0.5);
        let mut noisy = Vec::new();
        noisy.try_reserve_exact(bands.len()).ok().ok_or(Error::OutOfMemory)?;
        let mut at = 0usize;
        for own in &bands {
            let from = at.max(noisy_from);
            at = at.saturating_add(*own);
            if at.min(end) > from {
                noisy.push(at.min(end).saturating_sub(from));
            }
        }
        Ok(Self { bands, noisy_from, noisy, end })
    }
}

/// The whole number that a small one without a sign has.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::as_conversions,
    reason = "cut off, as is meant"
)]
fn whole(own: f64) -> usize {
    own as usize
}

impl Older {
    pub(crate) fn new(format: &Format<'_>) -> Result<Self, Error> {
        let Format { rate, channels, bytes, align, extra, .. } = *format;
        let is_first = format.tag == crate::FIRST;
        if !matches!(channels, 1 | 2) || !(1..=50_000).contains(&rate) || align == 0 || bytes == 0 {
            return Err(Error::Unknown);
        }
        let at = if is_first { 2 } else { 4 };
        let flags =
            extra.get(at..).and_then(<[u8]>::first_chunk).map_or(0, |own| u16::from_le_bytes(*own));
        let power: u32 = match rate {
            ..=16_000 => 9,
            16_001..=22_050 => 10,
            22_051..=32_000 if is_first => 10,
            _ => 11,
        };
        let long = 1usize.wrapping_shl(power);
        let count = real(channels);
        let bits = f64::from(bytes) * 8.0 / (count * f64::from(rate));
        // (Films of one old encoder say that blocks have many sizes, and have one.)
        let is_varied = flags & 4 != 0 && (is_first || flags != 0xD || extra.len() < 8);
        let mut halved = 0;
        if is_varied {
            let more = if f64::from(bytes) * 8.0 / count >= 32_000.0 { 3 } else { 1 };
            halved = u32::from(flags.wrapping_shr(3) & 3).saturating_add(more);
            halved = halved.min(power.saturating_sub(SHORT));
        }
        // (As many bits as the number of the shortest has; none if there is one size.)
        let ways = halved.checked_ilog2().and_then(|own| u8::try_from(own.saturating_add(1)).ok());
        // (Two channels have less in them each than twice as much of one.)
        let alone = if channels == 2 { bits * 1.6 } else { bits };
        let chosen = if is_first { rate } else { known_rate(rate) };
        let share = noise_from(chosen, bits, alone);
        let high = f64::from(rate) * 0.5 * share.unwrap_or(1.0);
        let bytes = whole(bits * real(long) / 8.0 + 0.5);
        let offset = bytes.checked_ilog2().unwrap_or(0).saturating_add(5);
        let books = match alone {
            _ if rate < 32_000 => Books::Loud,
            own if own < 0.72 => Books::Quiet,
            own if own < 1.16 => Books::Middle,
            _ => Books::Loud,
        };
        let (mut sizes, mut turns, mut rises) = (Vec::new(), Vec::new(), Vec::new());
        sizes.try_reserve_exact(SIZES).ok().ok_or(Error::OutOfMemory)?;
        turns.try_reserve_exact(SIZES).ok().ok_or(Error::OutOfMemory)?;
        rises.try_reserve_exact(SIZES).ok().ok_or(Error::OutOfMemory)?;
        for halved in 0..=halved {
            let count = long.wrapping_shr(halved);
            sizes.push(Size::new((long, halved), rate, high, is_first)?);
            turns.push(Cosines::new(count)?);
            rises.push(crate::rise(count)?);
        }
        let has_codes = flags & 1 != 0;
        let noise = share.map(|_| if has_codes { 0.02 } else { 0.04 });
        let (mut numbers, mut waves) = (Vec::new(), Vec::new());
        if let Some(noise) = noise {
            grow(&mut numbers, NOISE, 0.0)?;
            fill_noise(&mut numbers, noise);
        }
        if !has_codes {
            grow(&mut waves, long, 0.0)?;
            for (to, at) in waves.iter_mut().zip(0..usize::MAX) {
                *to = single(2.0 * (std::f64::consts::PI * real(at) / real(long)).cos());
            }
        }
        let mut all = Vec::new();
        all.try_reserve_exact(channels).ok().ok_or(Error::OutOfMemory)?;
        for _ in 0..channels {
            all.push(Channel::new(long)?);
        }
        Ok(Self {
            is_first,
            has_kept: flags & 2 != 0,
            ways,
            long,
            align,
            offset: u8::try_from(offset).unwrap_or(32).min(32),
            books,
            start: if is_first { 3 } else { 0 },
            sizes,
            turns,
            rises,
            noise,
            numbers,
            next_number: 0,
            channels: all,
            kept: None,
            turn: Turn::default(),
            before: None,
            is_anew: true,
            waves,
        })
    }
}

/// Noise that is always the same: each number is made of the one before.
fn fill_noise(to: &mut [f32], loud: f32) {
    /// What makes the next number of one, before 1 is added.
    const BY: u32 = 314_159;
    /// So that it is as loud as a wave whose highest point is 1 would be.
    const SPREAD: f64 = 1.732_050_807_568_877_2;
    let by = SPREAD * f64::from(loud) / 2_147_483_648.0;
    let mut own = 1u32;
    for to in to {
        own = own.wrapping_mul(BY).wrapping_add(1);
        *to = single(f64::from(own.cast_signed()) * by);
    }
}

impl Channel {
    fn new(long: usize) -> Result<Self, Error> {
        let (mut lines, mut all, mut curve) = (Vec::new(), Vec::new(), Vec::new());
        let (mut kept, mut sound) = (Vec::new(), Vec::new());
        grow(&mut lines, long, 0.0)?;
        grow(&mut all, long, 0.0)?;
        grow(&mut curve, long, 0.0)?;
        grow(&mut kept, long >> 1, 0.0)?;
        grow(&mut sound, long.saturating_mul(2), 0.0)?;
        let noisy = [None; MOST_BANDS];
        Ok(Self { lines, all, curve, of: None, most: 1.0, is_coded: false, noisy, kept, sound })
    }
}

/// What a block has to be read with.
#[derive(Debug)]
struct Told {
    /// Lines of the block, and how often the longest is halved for that.
    count: usize,
    size: usize,
    /// The channels are the sum of two and how they differ.
    is_joint: bool,
    gain: i32,
}

impl Older {
    /// Samples of each channel that come before the sound: two frames.
    pub(crate) fn lead(&self) -> usize {
        self.long.saturating_mul(2)
    }

    pub(crate) fn align(&self) -> usize {
        self.align
    }

    pub(crate) fn reset(&mut self) {
        self.kept = None;
        self.is_anew = true;
        self.turn = Turn::default();
        self.before = None;
        for own in &mut self.channels {
            own.kept.fill(0.0);
            own.sound.fill(0.0);
            own.of = None;
        }
    }

    /// The sound that is left when all is over.
    pub(crate) fn finish(&mut self, to: &mut Vec<f32>) -> Result<(), Error> {
        self.fade(0, self.turn.next);
        self.hand(to)
    }

    /// Lets the last block end in silence of a block of this size.
    fn fade(&mut self, at: usize, size: usize) {
        for own in &mut self.channels {
            own.is_coded = false;
        }
        if self.before.is_some() {
            self.sound(
                at,
                (self.long.checked_shr(u32::try_from(size).unwrap_or(0)).unwrap_or(0), size, false),
                0,
            );
        }
        self.before = None;
    }

    /// Reads a packet. False if it is damaged: what is lost of it is silent.
    pub(crate) fn packet(&mut self, data: &[u8], to: &mut Vec<f32>) -> Result<bool, Error> {
        if !self.has_kept {
            let mut bits = Bits::new(data, 0, data.len().saturating_mul(8));
            return self.frame(&mut bits, to);
        }
        let mut bits = Bits::new(data, 4, data.len().saturating_mul(8));
        let count = bits.get(4);
        if count == 0 {
            // All of it belongs to a frame that is longer still.
            let Some(kept) = &mut self.kept else { return Ok(true) };
            let is_good = kept.add(&mut bits)?;
            if !is_good {
                self.kept = None;
            }
            return Ok(is_good);
        }
        let offset = usize::try_from(bits.get(self.offset)).unwrap_or(usize::MAX);
        let first = bits.at().saturating_add(offset);
        let mut is_good = offset <= bits.left();
        // The one that began before; who begins here has not got it.
        if let Some(mut kept) = self.kept.take() {
            let mut rest = Bits::new(data, bits.at(), first);
            is_good = kept.add(&mut rest)? && is_good;
            let mut own = Bits::new(&kept.data, kept.from, kept.end);
            is_good = self.frame(&mut own, to)? && is_good;
        }
        let mut bits = Bits::new(data, first, data.len().saturating_mul(8));
        self.is_anew = true;
        for _ in 1..count {
            if is_good {
                is_good = self.frame(&mut bits, to)?;
            } else {
                self.silent(0, to)?;
            }
        }
        if is_good {
            let from = bits.at() & 7;
            let mut kept = Kept { data: Vec::new(), from, end: from };
            if kept.add(&mut bits)? {
                self.kept = Some(kept);
            }
        }
        Ok(is_good)
    }

    /// A frame of which nothing can be read from here on.
    fn silent(&mut self, at: usize, to: &mut Vec<f32>) -> Result<(), Error> {
        self.fade(at, self.before.unwrap_or(0));
        for own in &mut self.channels {
            own.of = None;
        }
        self.is_anew = true;
        self.hand(to)
    }

    /// Hands on the sound of a frame.
    fn hand(&mut self, to: &mut Vec<f32>) -> Result<(), Error> {
        let every = self.channels.len().max(1);
        let from = to.len();
        grow(to, from.saturating_add(self.long.saturating_mul(every)), 0.0)?;
        for (at, channel) in (0..every).zip(&mut self.channels) {
            let to = to.iter_mut().skip(from.saturating_add(at)).step_by(every);
            let (own, next) = channel.sound.split_at_mut_checked(self.long).unwrap_or_default();
            for ((to, own), next) in to.zip(own).zip(next) {
                *to = crate::heard(*own);
                *own = *next;
                *next = 0.0;
            }
        }
        Ok(())
    }

    /// Reads a frame, which is so many blocks as there is room for.
    fn frame(&mut self, bits: &mut Bits<'_>, to: &mut Vec<f32>) -> Result<bool, Error> {
        let mut at = 0;
        while at < self.long {
            let Some(count) = self.block(bits, at).filter(|_| !bits.is_over()) else {
                self.silent(at, to)?;
                return Ok(false);
            };
            at = at.saturating_add(count);
        }
        self.hand(to)?;
        Ok(true)
    }

    /// How long the next block is, and those beside it.
    fn way(&mut self, bits: &mut Bits<'_>) -> Option<usize> {
        if let Some(ways) = self.ways {
            let most = self.sizes.len();
            let mut read = || Some(bits.place(ways)).filter(|own| *own < most);
            let Turn { own, next, .. } = self.turn;
            let (before, own) = if self.is_anew { (read()?, read()?) } else { (own, next) };
            self.turn = Turn { before, own, next: read()? };
            self.is_anew = false;
        }
        Some(self.turn.own)
    }

    /// Reads a block that begins here in its frame, and adds its sound. How many lines it has.
    fn block(&mut self, bits: &mut Bits<'_>, at: usize) -> Option<usize> {
        let size = self.way(bits)?;
        let count = self.long.checked_shr(u32::try_from(size).ok()?)?;
        if at.saturating_add(count) > self.long {
            return None;
        }
        let is_joint = self.channels.len() == 2 && bits.flag();
        for own in &mut self.channels {
            own.is_coded = bits.flag();
        }
        let mut gain = 0;
        if self.channels.iter().any(|own| own.is_coded) {
            gain = self.read(bits, (count, size, is_joint))?;
        }
        // (What ends early is not to be heard.)
        if bits.is_over() {
            return None;
        }
        self.sound(at, (count, size, is_joint), gain);
        Some(count)
    }

    /// Reads the lines of a block. How loud all is.
    fn read(
        &mut self,
        bits: &mut Bits<'_>,
        (count, size, is_joint): (usize, usize, bool),
    ) -> Option<i32> {
        let mut gain = 1i32;
        loop {
            // (Who has no bits left has said nothing.)
            let own = i32::try_from(bits.get(7)).ok().filter(|_| !bits.is_over())?;
            gain = gain.saturating_add(own);
            if own != 127 {
                break;
            }
        }
        let own = self.sizes.get(size)?;
        for channel in self.channels.iter_mut().filter(|own| own.is_coded) {
            channel.noisy = [None; MOST_BANDS];
            if self.noise.is_some() {
                for (to, _) in channel.noisy.iter_mut().zip(&own.noisy) {
                    *to = bits.flag().then_some(0);
                }
            }
        }
        for channel in self.channels.iter_mut().filter(|own| own.is_coded) {
            let mut last = None;
            for own in channel.noisy.iter_mut().flatten() {
                *own = match last {
                    None => i32::try_from(bits.get(7)).ok()?.saturating_sub(19),
                    Some(last) => {
                        let [more, _] = GAIN_BOOK.read(bits);
                        i32::from(more).saturating_sub(18).saturating_add(last)
                    }
                };
                last = Some(*own);
            }
        }
        // (Shorter blocks can have the curve of the one before.)
        if size == 0 || bits.flag() {
            for channel in self.channels.iter_mut().filter(|own| own.is_coded) {
                channel.of = Some(size);
                let curve = channel.curve.get_mut(..count)?;
                channel.most = if self.waves.is_empty() {
                    steps(bits, &own.bands, curve, self.is_first)?
                } else {
                    angles(bits, &self.waves, curve)
                };
            }
        }
        let told = Told { count, size, is_joint, gain };
        for number in 0..self.channels.len() {
            self.lines(bits, number, &told)?;
        }
        Some(gain)
    }

    /// Reads the lines of a channel, and makes them as loud as they were.
    fn lines(&mut self, bits: &mut Bits<'_>, number: usize, told: &Told) -> Option<()> {
        let &Told { count, size, is_joint, gain } = told;
        let is_pair = self.channels.len() == 2;
        let channel = self.channels.get_mut(number)?;
        let own = self.sizes.get(size)?;
        if channel.is_coded {
            // (Who has no curve yet cannot go on with it.)
            channel.of?;
            let noisy = own.noisy.iter().zip(&channel.noisy).filter(|own| own.1.is_some());
            let noisy = noisy.fold(0usize, |all, own| all.saturating_add(*own.0));
            let stored = own.end.saturating_sub(self.start).saturating_sub(noisy);
            let lines = channel.lines.get_mut(..count)?;
            lines.fill(0.0);
            let is_side = is_joint && number == 1;
            let how = (width(gain), u8::try_from(self.long.checked_ilog2()?).ok()?);
            let to = lines.get_mut(..stored)?;
            match (self.books, is_side) {
                (Books::Quiet, false) => values(bits, &QUIET_BOOK, how, to)?,
                (Books::Quiet, true) => values(bits, &QUIET_SIDE_BOOK, how, to)?,
                (Books::Middle, false) => values(bits, &MIDDLE_BOOK, how, to)?,
                (Books::Middle, true) => values(bits, &MIDDLE_SIDE_BOOK, how, to)?,
                (Books::Loud, false) => values(bits, &LOUD_BOOK, how, to)?,
                (Books::Loud, true) => values(bits, &LOUD_SIDE_BOOK, how, to)?,
            }
        }
        if self.is_first && is_pair {
            bits.align();
        }
        Some(())
    }
}

impl Older {
    /// Makes the sound of a block whose lines are read, and adds it.
    fn sound(&mut self, at: usize, (count, size, is_joint): (usize, usize, bool), gain: i32) {
        let half = count >> 1;
        // (Blocks of version 1 are as loud as their lines; those of version 2 as loud as they are long.)
        let scale = if self.is_first { real(half).sqrt() } else { real(half) };
        // (Less than 0: the transform has the other sign than these streams mean.)
        let scale = -1.0 / (scale.max(1.0) * FULL);
        let Some(own) = self.sizes.get(size) else { return };
        for channel in &mut self.channels {
            if channel.is_coded {
                let noise = Noise { all: &self.numbers, next: &mut self.next_number };
                draw(channel, own, (count, size, self.start), (scale, gain), (self.noise, noise));
            } else {
                channel.all.fill(0.0);
            }
        }
        if let ([sum, off], true) = (self.channels.as_mut_slice(), is_joint) {
            for (sum, off) in sum.all.iter_mut().zip(&mut off.all) {
                (*sum, *off) = (*sum + *off, *sum - *off);
            }
            sum.is_coded |= off.is_coded;
            off.is_coded = sum.is_coded;
        }
        // What two blocks have in common is as long as the shorter one.
        let before = self.before.unwrap_or(self.turn.before);
        let of_before = self.long.checked_shr(u32::try_from(before).unwrap_or(0)).unwrap_or(0) >> 1;
        let from = (self.long >> 1).saturating_add(at).saturating_sub(of_before);
        let rise = self.rises.get(size.max(before)).map(Vec::as_slice).unwrap_or_default();
        let Some(turn) = self.turns.get(size) else { return };
        for channel in &mut self.channels {
            let lines = channel.all.get_mut(..count).unwrap_or_default();
            if channel.is_coded {
                turn.turn(lines);
            }
            let (low, high) = lines.split_at_mut_checked(half).unwrap_or_default();
            let kept = channel.kept.get_mut(..of_before).unwrap_or_default();
            if self.before.is_none() {
                kept.fill(0.0);
            }
            let to = channel.sound.get_mut(from..).unwrap_or_default();
            let to = to.get_mut(..of_before.saturating_add(half)).unwrap_or_default();
            crate::transform::join(kept, high, rise, to);
            for (to, own) in channel.kept.iter_mut().zip(low) {
                *to = *own;
            }
        }
        self.before = Some(size);
    }
}

/// How loud the loudest of 16 bits is: what the lines are measured by.
const FULL: f64 = 32_768.0;

/// Numbers that sound like noise, one after the other.
struct Noise<'a> {
    all: &'a [f32],
    next: &'a mut usize,
}

impl Noise<'_> {
    /// The next one; 0 where nothing is noise.
    #[inline]
    fn take(&mut self) -> f32 {
        let own = self.all.get(*self.next).copied().unwrap_or(0.0);
        *self.next = self.next.wrapping_add(1) & (NOISE - 1);
        own
    }
}

/// Where a curve is read, which may be one of longer or shorter blocks.
struct Curve<'a> {
    all: &'a [f32],
    /// How often the longest is halved for the block, and for that which the curve was told for.
    up: u32,
    down: u32,
    at: usize,
}

impl<'a> Curve<'a> {
    fn place(&self, line: usize) -> usize {
        line.wrapping_shl(self.up).wrapping_shr(self.down)
    }

    /// How loud each of the next lines is. (Where they begin is cut off to a whole one for each part of a block alone.)
    fn take(&mut self, count: usize) -> impl Iterator<Item = f32> + use<'a> {
        let (own, up, down) = (self.all.get(self.at..).unwrap_or_default(), self.up, self.down);
        self.at = self.at.saturating_add(self.place(count));
        (0..count).map(move |line| {
            own.get(line.wrapping_shl(up).wrapping_shr(down)).copied().unwrap_or(0.0)
        })
    }

    /// How loud the last line was.
    fn last(&self) -> f32 {
        let back = 1usize.wrapping_shl(self.up).div_ceil(1usize.wrapping_shl(self.down).max(1));
        self.at.checked_sub(back).and_then(|own| self.all.get(own)).copied().unwrap_or(0.0)
    }
}

/// Makes the lines of a block as loud as they were, and fills what is not stored with noise.
fn draw(
    channel: &mut Channel,
    own: &Size,
    (count, size, start): (usize, usize, usize),
    (scale, gain): (f64, i32),
    (level, mut noise): (Option<f32>, Noise<'_>),
) {
    let Channel { lines, all, curve, of, most, noisy, .. } = channel;
    let shift = |own: usize| u32::try_from(own).unwrap_or(0);
    let (up, down) = (shift(size), shift(of.unwrap_or(0)));
    let mut curve = Curve { all: curve, up, down, at: 0 };
    let scale = scale / f64::from(most.max(f32::MIN_POSITIVE));
    let by = single(decibels(gain) * scale);
    let mut to = all.iter_mut().take(count);
    let mut stored = lines.iter().copied();
    let first = own.noisy_from.min(own.end);
    let Some(level) = level else {
        // (Here version 1 has each line as loud as the curve is three lines lower: so real files have it.)
        for to in to.by_ref().take(start) {
            *to = 0.0;
        }
        let loud = curve.take(own.end.saturating_sub(start));
        for ((own, loud), to) in stored.zip(loud).zip(to.by_ref()) {
            *to = own * loud * by;
        }
        for to in to {
            *to = 0.0;
        }
        return;
    };
    for (loud, to) in curve.take(start).zip(to.by_ref()) {
        *to = noise.take() * loud * by;
    }
    // How loud the curve is in each band that is noise; the last of them is what the others are measured by.
    let mut powers = [0f32; MOST_BANDS];
    let mut last = 1f32;
    let mut ahead = Curve { at: curve.place(own.noisy_from), ..curve };
    for ((to, band), noisy) in powers.iter_mut().zip(&own.noisy).zip(&*noisy) {
        let power = ahead.take(*band).fold(0f32, |all, own| all + own * own);
        if noisy.is_some() {
            *to = power / single(real(*band).max(1.0));
            last = to.max(f32::MIN_POSITIVE);
        }
    }
    let low = first.saturating_sub(start);
    let bands =
        own.noisy.iter().zip(powers).zip(&*noisy).map(|((band, power), own)| (*band, power, *own));
    for (band, power, noisy) in std::iter::once((low, 0.0, None)).chain(bands) {
        let to = curve.take(band).zip(to.by_ref());
        if let Some(own) = noisy {
            let by = f64::from(power / last).sqrt() * decibels(own) * scale / f64::from(level);
            let by = single(by);
            for (loud, to) in to {
                *to = noise.take() * loud * by;
            }
        } else {
            for (loud, to) in to {
                *to = (stored.next().unwrap_or(0.0) + noise.take()) * loud * by;
            }
        }
    }
    let by = by * curve.last();
    for to in to {
        *to = noise.take() * by;
    }
}

/// Reads lines: how many are 0, and then one; and so on.
#[inline]
fn values<const N: usize>(
    bits: &mut Bits<'_>,
    book: &Book<N>,
    (width, long): (u8, u8),
    to: &mut [f32],
) -> Option<()> {
    let mut at = 0usize;
    while at < to.len() {
        let [zeros, size] = book.read(bits);
        let (zeros, size) = match (size, [zeros, size] == ESCAPE) {
            (0, false) => return Some(()),
            (0, true) => {
                let size = bits.get(width);
                (bits.place(long), u16::try_from(size).ok()?)
            }
            _ => (zeros.into(), size),
        };
        // (Past the end there are zeros: they are not to be read for ever.)
        let own = if bits.flag() { f32::from(size) } else { -f32::from(size) };
        at = at.saturating_add(zeros);
        *to.get_mut(at).filter(|_| !bits.is_over())? = own;
        at = at.saturating_add(1);
    }
    Some(())
}

/// A curve in steps: how much louder each band is than the last. The loudest of it.
fn steps(bits: &mut Bits<'_>, bands: &[usize], to: &mut [f32], is_first: bool) -> Option<f32> {
    let mut own = BEGIN;
    let mut most = 0f32;
    let mut rest = to;
    for (band, number) in bands.iter().zip(0usize..) {
        if number == 0 && is_first {
            own = i32::try_from(bits.get(5)).ok()?.saturating_add(10);
        } else {
            let [more, _] = CURVE_BOOK.read(bits);
            own = own.saturating_add(i32::from(more)).saturating_sub(LEVEL);
        }
        if !LEVELS.contains(&own) {
            return None;
        }
        let loud = loud(own);
        most = most.max(loud);
        let (now, after) = rest.split_at_mut_checked(*band)?;
        now.fill(loud);
        rest = after;
    }
    Some(most)
}

/// A curve by ten angles, as Vorbis' first one has it. The loudest of it.
fn angles(bits: &mut Bits<'_>, waves: &[f32], to: &mut [f32]) -> f32 {
    let mut all = [0f32; 10];
    for ((to, known), number) in all.iter_mut().zip(&SHAPES).zip(0usize..) {
        // (Of the first and the last two there are only eight.)
        let own = bits.place(if matches!(number, 1..=7) { 4 } else { 3 });
        *to = known.get(own).copied().unwrap_or(0.0);
    }
    let mut most = 0f32;
    // (A short block has the lowest part of the waves, not all of them more coarsely. That looks wrong, but is what real files mean.)
    for (to, wave) in to.iter_mut().zip(waves) {
        let (mut even, mut odd) = (0.5f32, 0.5f32);
        for [one, other] in all.as_chunks::<2>().0 {
            odd *= wave - one;
            even *= wave - other;
        }
        let own = even * even * (2.0 - wave) + odd * odd * (2.0 + wave);
        // (Where that is nothing, there would be no end to it.)
        let own = own.max(f32::MIN_POSITIVE).sqrt().sqrt().recip();
        *to = own;
        most = most.max(own);
    }
    most
}

impl Kept {
    /// Adds the rest of these bits. False if it is longer than any frame.
    fn add(&mut self, bits: &mut Bits<'_>) -> Result<bool, Error> {
        let count = bits.left();
        if self.end.saturating_add(count) > MOST_KEPT.saturating_mul(8) {
            return Ok(false);
        }
        self.data
            .try_reserve(count.div_ceil(8).saturating_add(1))
            .ok()
            .ok_or(Error::OutOfMemory)?;
        while bits.left() > 0 {
            // (Up to where a byte of what is kept begins, and then whole ones.)
            let free = 8usize.saturating_sub(self.end & 7);
            let count = free.min(bits.left());
            let own = bits.get(u8::try_from(count).unwrap_or(0));
            let own = own.wrapping_shl(u32::try_from(free.saturating_sub(count)).unwrap_or(0));
            let own = own.to_le_bytes()[0];
            match self.data.last_mut() {
                Some(last) if free < 8 => *last |= own,
                _ => self.data.push(own),
            }
            self.end = self.end.saturating_add(count);
        }
        Ok(true)
    }
}
