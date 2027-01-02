#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
//! Intel Music Coder and Indeo Audio, the sound of many AVI films of the 1990s. Held to the Paranoid standard (docs/plan.md): no `unsafe` and no panics.
//!
//! A block is 64 bytes for 256 samples of one channel: how loud 32 bands are, which lines of a spectrum are left out, and the others, whose bits are given
//! out by how loud the bands are.

mod share;
mod tables;

use share::{Heard, Masks, USED, give, lines_of, masks, share, width};
use std::f64::consts::PI;
use std::fmt;
use tables::{Book, Step, book, line};

/// Bytes of a block, which is for one channel.
pub const BLOCK: usize = 64;
/// Samples of a block.
pub const SAMPLES: usize = 256;
/// Lines of a spectrum: as many as samples.
const LINES: usize = SAMPLES;
/// Bands of a spectrum.
const BANDS: usize = 32;
/// Where each band begins, and the end of the last.
const EDGES: [u16; BANDS + 1] = [
    0, 3, 6, 9, 12, 16, 20, 24, 29, 34, 40, 46, 53, 60, 68, 76, 84, 93, 102, 111, 121, 131, 141,
    151, 162, 173, 184, 195, 207, 219, 231, 243, 256,
];
/// Bits of a block.
const BITS: usize = BLOCK * 8;
/// Most channels: these formats have no more.
const CHANNELS: usize = 2;
/// The loudest level: 20,000, where a sample of 16 bits has up to 32,768.
const LOUDEST: f64 = 20_000.0;
/// A step of a level of 7 bits, as a power of ten: 1.14 dB.
const FINE: f64 = 0.057_031_251;
/// A step of a level of 4 bits, where all levels are told at once: 8.75 dB.
const COARSE: f64 = 0.4375;
/// Steps of 5 dB to a power of ten, which levels are counted in.
const STEPS: f64 = 4.0;
/// Levels are held within so many steps of 5 dB of 0, so that all samples stay numbers, whatever a file says: no sound comes near.
const FARTHEST: f64 = 60.0;

/// Why there is no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There are one or two channels.
    Channels,
    /// There is no memory for it.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Channels => "the sound has neither one channel nor two",
            Self::OutOfMemory => "no memory for the sound",
        })
    }
}

impl std::error::Error for Error {}

/// Which of the two formats it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Intel Music Coder: WAVE's number 0x0401.
    Music,
    /// Indeo Audio: 0x0402.
    Indeo,
}

/// Reads packets of whole blocks.
#[derive(Clone, Debug)]
pub struct Decoder {
    kind: Kind,
    masks: Masks,
    /// What line 0 to 255 adds to each sample.
    waves: Vec<[f32; SAMPLES]>,
    /// How much of each sample is taken where two blocks lie over each other.
    slope: [f32; SAMPLES],
    channels: Vec<Channel>,
    own: Vec<f32>,
}

#[derive(Clone, Debug)]
struct Channel {
    /// How loud each band was, in steps of 5 dB: not known before a block that tells it by itself.
    levels: Option<[f64; BANDS]>,
    /// The second half of the last spectrum's sound.
    last: [f32; SAMPLES],
    /// The sound of the block at hand.
    now: [f32; SAMPLES],
}

impl Channel {
    const NEW: Self = Self { levels: None, last: [0.0; SAMPLES], now: [0.0; SAMPLES] };
}

/// The sound of a packet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// From -1 to 1, or a little more: one of each channel, and then the next ones.
    pub samples: &'a [f32],
    /// Something could not be read, and is silent: a block that is not whole or not of this format, or one that says only how the levels differ from
    /// those of a block that was not read.
    pub is_damaged: bool,
}

/// To the nearest number of 32 bits.
fn single(own: f64) -> f32 {
    #[expect(clippy::as_conversions, clippy::cast_possible_truncation, reason = "to the nearest")]
    let own = own as f32;
    own
}

/// Bits of a block: those of each two bytes from the highest of the second byte on.
struct Bits<'a> {
    block: &'a [u8; BLOCK],
    at: usize,
}

impl Bits<'_> {
    /// Up to 16 bits. After the last there are only zeros.
    fn read(&mut self, bits: u32) -> u16 {
        let mut own = 0u16;
        for _ in 0..bits {
            let byte = self.at.wrapping_shr(3) ^ 1;
            let byte = self.block.get(byte).copied().unwrap_or(0);
            let bit =
                byte.wrapping_shr(7u32.wrapping_sub(u32::try_from(self.at & 7).unwrap_or(0))) & 1;
            own = own.wrapping_shl(1) | u16::from(bit);
            self.at = self.at.saturating_add(1);
        }
        own
    }

    fn is_set(&mut self) -> bool {
        self.read(1) == 1
    }

    fn step(&mut self, book: &Book) -> Step {
        let (mut own, mut size) = (0u16, 0u8);
        for (bits, code, step) in book {
            let more = self.read(u32::from(bits.saturating_sub(size)));
            own = own.wrapping_shl(u32::from(bits.saturating_sub(size))) | more;
            size = *bits;
            if own == *code {
                return *step;
            }
        }
        Step::Empty
    }
}

/// How a block tells its levels.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Levels {
    /// Each by how it differs from that band's in the block before.
    Before,
    /// The first as it is, and the others each from the band below.
    Below,
    /// All as they are, and nothing else is in the block.
    Only,
}

/// What a block begins with.
struct Head {
    levels: Levels,
    /// It uses the second set of books and tables.
    is_second: bool,
    /// Loud bands need more bits, or a bit less.
    flag: bool,
}

/// The bits of a block after its head, if it is one of this format, and whether two channels are told as their sum and their difference.
fn head(kind: Kind, block: &[u8; BLOCK]) -> Option<(Bits<'_>, Head, bool)> {
    let mut bits = Bits { block, at: 0 };
    // Two bits of nothing, one for the two channels, and six that stand for the size of the block.
    let (none, is_joint, size) = (bits.read(2), bits.is_set(), bits.read(6));
    let own = match kind {
        Kind::Music => 33,
        Kind::Indeo => 34,
    };
    let (is_whole, is_second, is_raw, flag) =
        (bits.is_set(), bits.is_set(), bits.is_set(), bits.is_set());
    let levels = match (is_raw, is_whole) {
        (true, _) => Levels::Only,
        (false, true) => Levels::Below,
        (false, false) => Levels::Before,
    };
    let head = Head { levels, is_second, flag };
    (none == 0 && size == own).then_some((bits, head, is_joint))
}

/// Lines that are left out of bands that say so.
fn left_out(bits: &mut Bits<'_>, flags: &[bool; USED], shared: &[u8; LINES]) -> [bool; LINES] {
    let (mut all, mut shared) = ([false; LINES], *shared);
    for (flag, band) in flags.iter().zip(0usize..USED) {
        if !flag {
            continue;
        }
        let sum = lines_of(&mut shared, band)
            .iter()
            .fold(0i32, |sum, own| sum.saturating_add((*own).into()));
        // Less than one and a half for each line: then two at a time have a short code.
        let is_short = sum > 0 && sum < width(band).wrapping_mul(3).wrapping_shr(1);
        for two in lines_of(&mut all, band).chunks_mut(2) {
            match two {
                [first, second] if is_short => {
                    (*first, *second) = if !bits.is_set() {
                        (true, true)
                    } else if bits.is_set() {
                        (false, true)
                    } else {
                        (!bits.is_set(), false)
                    };
                }
                two => two.iter_mut().for_each(|own| *own = bits.is_set()),
            }
        }
    }
    all
}

/// The spectrum of a block. What cannot be read is silent: then it says no.
fn spectrum(
    (kind, masks): (Kind, &Masks),
    block: &[u8; BLOCK],
    levels: &mut Option<[f64; BANDS]>,
    lines: &mut [f32; LINES],
) -> bool {
    *lines = [0.0; LINES];
    let Some((mut bits, head, _)) = head(kind, block) else {
        *levels = None;
        return false;
    };
    if head.levels == Levels::Only {
        raw(&mut bits, levels);
        return true;
    }
    if head.levels == Levels::Before && levels.is_none() {
        return false;
    }
    let (now, empty) = loud(&mut bits, &head, levels);
    // After the levels: a bit for each band that has something in it; but the later format counts the last band too, which has none, and 16 more bits for
    // the first set.
    let (spare, counted) = match (kind, head.is_second) {
        (Kind::Music, _) => (USED, USED),
        (Kind::Indeo, true) => (BANDS, BANDS),
        (Kind::Indeo, false) => (BANDS.saturating_add(16), BANDS),
    };
    let none =
        empty.iter().take(counted).filter(|own| **own).fold(0i32, |sum, _| sum.saturating_add(1));
    let left = BITS.saturating_sub(bits.at).saturating_sub(spare);
    let left = i32::try_from(left).unwrap_or(0).saturating_add(none);
    let known = Heard {
        levels: &now,
        empty: &empty,
        is_second: head.is_second,
        is_whole: head.levels == Levels::Below,
        flag: head.flag,
    };
    let mut shared = share(&known, masks, left);
    let mut flags = [false; USED];
    for (flag, is_empty) in flags.iter_mut().zip(&empty) {
        *flag = !is_empty && bits.is_set();
    }
    let before = bits.at;
    let is_out = left_out(&mut bits, &flags, &shared.bits);
    let used = i32::try_from(bits.at.saturating_sub(before)).unwrap_or(0);
    let mut free = used.saturating_neg();
    for (own, _) in shared.bits.iter_mut().zip(&is_out).filter(|(_, is_out)| **is_out) {
        free = free.saturating_add((*own).into());
        *own = 0;
    }
    give(&mut shared, &is_out, free);
    for (((band, level), flag), empty) in (0usize..USED).zip(&now).zip(&flags).zip(&empty) {
        if *empty {
            continue;
        }
        let first = EDGES.get(band).copied().map_or(0, usize::from);
        let all = f64::from(width(band));
        let kept = is_out.iter().skip(first).take(lines_of(lines, band).len()).filter(|own| !**own);
        let kept = kept.fold(0.0, |sum, _| sum + 1.0);
        // (A band of which lines are left out is as loud as it says all the same.)
        let size = 10f64.powf(level / STEPS) / 32768.0 * (all / f64::max(kept, 1.0)).sqrt();
        for (to, own) in lines_of(lines, band).iter_mut().zip(shared.bits.iter().skip(first)) {
            if *own > 0 {
                let code = bits.read((*own).into());
                *to = line(head.is_second, *flag, *own, code) * single(size);
            }
        }
    }
    true
}

/// A level of 7 bits, in steps of 5 dB.
fn first(bits: &mut Bits<'_>) -> f64 {
    STEPS * (LOUDEST.log10() - FINE * f64::from(bits.read(7)))
}

/// A block that has only levels.
fn raw(bits: &mut Bits<'_>, levels: &mut Option<[f64; BANDS]>) {
    let (place, top) = (usize::from(bits.read(5)), first(bits));
    let mut own = [top; BANDS];
    for (to, _) in own.iter_mut().zip(0usize..BANDS).filter(|(_, band)| *band != place) {
        *to = top - STEPS * COARSE * f64::from(bits.read(4));
    }
    *levels = Some(own);
}

/// The levels of a block, which are kept for the next one, and bands with nothing in them.
fn loud(
    bits: &mut Bits<'_>,
    head: &Head,
    levels: &mut Option<[f64; BANDS]>,
) -> ([f64; BANDS], [bool; BANDS]) {
    let is_whole = head.levels == Levels::Below;
    let (mut now, mut empty) = (levels.unwrap_or([0.0; BANDS]), [false; BANDS]);
    let mut below = None;
    for ((to, empty), band) in now.iter_mut().zip(&mut empty).zip(0usize..BANDS) {
        if is_whole && band == 0 {
            *to = first(bits);
        } else {
            let more = match bits.step(book(is_whole, head.is_second, band)) {
                Step::By(own) => own.into(),
                Step::Empty => {
                    *empty = true;
                    0.0
                }
                // -15 to -8, and 9 to 16.
                Step::More => match bits.read(4) {
                    own @ 0..=7 => f64::from(own) - 15.0,
                    own => f64::from(own) + 1.0,
                },
            };
            *to = (below.unwrap_or(*to) + more).clamp(-FARTHEST, FARTHEST);
        }
        below = is_whole.then_some(*to);
    }
    // (A band with nothing in it is at 0 for the next block, if the levels are told one from the other.)
    let mut keep = now;
    for (to, _) in keep.iter_mut().zip(&empty).filter(|(_, is_empty)| is_whole && **is_empty) {
        *to = 0.0;
    }
    *levels = Some(keep);
    (now, empty)
}

impl Decoder {
    /// `rate` is how many samples a second the file says it has: Indeo Audio gives out its bits by that.
    ///
    /// # Errors
    /// [`Error::Channels`], and [`Error::OutOfMemory`]: it takes some 280 KB.
    pub fn new(kind: Kind, rate: u32, channels: u16) -> Result<Self, Error> {
        let count = usize::from(channels);
        if !(1..=CHANNELS).contains(&count) {
            return Err(Error::Channels);
        }
        let mut all = Vec::new();
        all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        all.resize(count, Channel::NEW);
        // (A turn has 2048 parts, and all angles are some of those.)
        let mut turn = [0f32; 2048];
        for (to, at) in turn.iter_mut().zip(0u32..) {
            *to = single((f64::from(at) * PI / 1024.0).cos());
        }
        let mut waves = Vec::new();
        waves.try_reserve_exact(LINES).map_err(|_e| Error::OutOfMemory)?;
        for line in (0usize..LINES).map(|own| own.wrapping_mul(2).wrapping_add(1)) {
            let mut own = [0.0; SAMPLES];
            for (to, at) in own.iter_mut().zip(0usize..SAMPLES) {
                let at = at.wrapping_mul(2).wrapping_add(1).wrapping_mul(line) & 2047;
                *to = turn.get(at).copied().unwrap_or(0.0);
            }
            waves.push(own);
        }
        let mut slope = [0.0; SAMPLES];
        for (to, at) in slope.iter_mut().zip(0u32..) {
            *to = single(((f64::from(at) + 0.5) * PI / 512.0).sin());
        }
        Ok(Self { kind, masks: masks(kind, rate), waves, slope, channels: all, own: Vec::new() })
    }

    /// Whether a packet can be read without the one before it. Who goes to a place begins at such a one, and as the first 256 samples are only right with
    /// the block before, at one that ends earlier.
    #[must_use]
    pub fn starts(&self, packet: &[u8]) -> bool {
        let (blocks, _) = packet.as_chunks::<BLOCK>();
        let is_first = |block| {
            head(self.kind, block).is_some_and(|(_, head, _)| head.levels != Levels::Before)
        };
        blocks.get(..self.channels.len()).is_some_and(|blocks| blocks.iter().all(is_first))
    }

    /// Forgets all sound that came before, for what comes after a jump.
    pub fn reset(&mut self) {
        self.channels.fill(Channel::NEW);
    }

    /// The sound of a packet, which has any number of blocks for each channel.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn frame(&mut self, packet: &[u8]) -> Result<Frame<'_>, Error> {
        let (blocks, rest) = packet.as_chunks::<BLOCK>();
        self.own.clear();
        let all = blocks.len().saturating_mul(SAMPLES);
        self.own.try_reserve_exact(all).map_err(|_e| Error::OutOfMemory)?;
        let mut is_damaged = !rest.is_empty();
        for blocks in blocks.chunks(self.channels.len().max(1)) {
            if blocks.len() == self.channels.len() {
                is_damaged |= !self.moment(blocks);
            } else {
                is_damaged = true;
            }
        }
        Ok(Frame { samples: &self.own, is_damaged })
    }

    /// One block for each channel. Says no if one could not be read.
    fn moment(&mut self, blocks: &[[u8; BLOCK]]) -> bool {
        let mut is_whole = true;
        for (channel, block) in self.channels.iter_mut().zip(blocks) {
            let mut lines = [0.0; LINES];
            is_whole &= spectrum((self.kind, &self.masks), block, &mut channel.levels, &mut lines);
            let mut sound = [0f32; SAMPLES];
            for (line, wave) in lines.iter().zip(&self.waves).filter(|(line, _)| line.abs() > 0.0) {
                for (to, wave) in sound.iter_mut().zip(wave) {
                    *to += line * wave;
                }
            }
            channel.join(&sound, &self.slope);
        }
        let is_joint =
            blocks.first().and_then(|block| head(self.kind, block)).is_some_and(|(_, _, own)| own);
        match self.channels.as_slice() {
            [one] => self.own.extend_from_slice(&one.now),
            [one, two] => {
                for (one, two) in one.now.iter().zip(&two.now) {
                    let both = if is_joint { [one + two, one - two] } else { [*one, *two] };
                    self.own.extend_from_slice(&both);
                }
            }
            _ => {}
        }
        is_whole
    }
}

impl Channel {
    /// Adds the sound of a spectrum: it is as long as two blocks, and lies over the one before and the next. What is given is the part from which all of it
    /// follows: turned round at its ends, once with the other sign.
    fn join(&mut self, sound: &[f32; SAMPLES], slope: &[f32; SAMPLES]) {
        let (first, second) = sound.split_at(SAMPLES / 2);
        let own = second.iter().copied().chain(second.iter().rev().map(|own| -own));
        let slopes = slope.iter().zip(slope.iter().rev());
        for (((to, own), last), (up, down)) in
            self.now.iter_mut().zip(own).zip(&self.last).zip(slopes)
        {
            *to = own * up + last * down;
        }
        let next = first.iter().rev().chain(first).map(|own| -own);
        for (to, own) in self.last.iter_mut().zip(next) {
            *to = own;
        }
    }
}
