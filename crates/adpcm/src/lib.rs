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
//! Sound of which only differences are stored, mostly four bits each (ADPCM), as WAV, AVI, `QuickTime` and Flash files have it: Microsoft's own, that of the
//! Interactive Multimedia Association, and Flash's, which was made of that. Held to the Paranoid standard (docs/plan.md): no `unsafe` and no panics.

use std::fmt;

/// Channels at the most: of the IMA's, 7.1.
const CHANNELS: usize = 8;
/// Bytes that a block of `QuickTime`'s has for each channel: two that say where it begins, and 64 differences.
const APPLES: usize = 34;
/// Samples that such a block has of each channel.
const APPLES_SAMPLES: usize = 64;
/// Bytes at which a block of Microsoft's or the IMA's for WAV can begin: 16 bits can say no more.
const LONGEST: usize = 0xFFFF;

/// Step sizes of the IMA's: each is about 1.1 of the one before (Recommended Practices for Enhancing Digital Audio Compatibility, 1992, table 2).
const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
/// By how much the place in that table changes after a difference of this size (table 1 there).
const TURNS: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
/// Flash's: the same for differences of 2 to 5 bits, without their sign (Adobe SWF File Format Specification 19, "ADPCM sound data").
const FLASH_TURNS: [[i32; 16]; 4] = [
    [-1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [-1, -1, 2, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [-1, -1, -1, -1, 2, 4, 6, 8, 0, 0, 0, 0, 0, 0, 0, 0],
    [-1, -1, -1, -1, -1, -1, -1, -1, 1, 2, 4, 6, 8, 10, 13, 16],
];
/// Flash's: so many differences of each channel come after a sample that is stored whole, but at the end.
const FLASH_LONG: usize = 4095;
/// Microsoft's: what the step is multiplied with after each difference, 256 for one (Multimedia Data Standards Update, 1994).
const GROWTH: [i32; 16] =
    [230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230];
/// Microsoft's: how much of the last sample and of the one before it make the next, 256 for one. These come first in every file.
const PAIRS: [(i32, i32); 7] =
    [(256, 0), (512, -256), (0, 0), (192, 64), (240, 0), (460, -208), (392, -232)];
/// Microsoft's: the smallest step.
const LEAST: i32 = 16;
/// Microsoft's: the largest that is kept. Any beyond it make the loudest sample already, and so nothing is too large for its number.
const MOST: i32 = 1 << 20;
/// Pairs that a file can have at the most: a byte tells which.
const LOTS: usize = 256;

/// Why there is no decoder, or no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// It is of a kind that is not known, or what is said of it cannot be.
    Unknown,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutOfMemory => "no memory for the sound",
            Self::Unknown => "sound of a kind that is not known",
        })
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Microsoft,
    Ima,
    Apple,
    Flash,
}

/// Reads packets of whole blocks.
#[derive(Clone, Debug)]
pub struct Decoder {
    kind: Kind,
    channels: usize,
    /// Bytes of a block, all channels together.
    block: usize,
    pairs: Vec<(i32, i32)>,
    /// `QuickTime`'s: what each channel had at the end of its last block.
    last: [Option<State>; CHANNELS],
    own: Vec<i16>,
}

/// The sound of a packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    pub channels: usize,
    /// One of each channel for a time, and then those for the next.
    pub samples: &'a [i16],
    /// Something said what cannot be, or the last block was not whole. What could be read of it is there.
    pub is_damaged: bool,
}

/// Where the IMA's way is: the last sample, and which step is next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct State {
    sample: i32,
    step: i32,
}

/// The step at a place, of which there are 0 to 88.
fn kept(step: i32) -> i32 {
    step.clamp(0, 88)
}

/// To 16 bits, the nearest there is.
fn short(own: i32) -> i16 {
    i16::try_from(own).unwrap_or(if own < 0 { i16::MIN } else { i16::MAX })
}

impl State {
    /// Goes on by a difference of four bits, the highest of which is its sign.
    fn next(&mut self, own: u8) -> i16 {
        let at = usize::try_from(self.step).unwrap_or(0);
        let step = STEPS.get(at).copied().unwrap_or(0);
        // (Each part is rounded by itself, as is written there.)
        let mut by = step >> 3;
        for (bit, part) in [(4, step), (2, step >> 1), (1, step >> 2)] {
            if own & bit > 0 {
                by = by.saturating_add(part);
            }
        }
        let by = if own & 8 > 0 { by.saturating_neg() } else { by };
        let sample = short(self.sample.saturating_add(by));
        self.sample = sample.into();
        let turn = TURNS.get(usize::from(own & 7)).copied().unwrap_or(0);
        self.step = kept(self.step.saturating_add(turn));
        sample
    }

    /// The same by Flash's differences, whose highest bit but for the sign is given.
    fn flash(&mut self, own: u16, highest: u16, turns: &[i32; 16]) -> i16 {
        let at = usize::try_from(self.step).unwrap_or(0);
        let mut step = STEPS.get(at).copied().unwrap_or(0);
        let mut by = 0i32;
        let mut bit = highest;
        while bit > 0 {
            if own & bit > 0 {
                by = by.saturating_add(step);
            }
            (step, bit) = (step >> 1, bit >> 1);
        }
        let by = by.saturating_add(step);
        let sign = highest.wrapping_shl(1);
        let by = if own & sign > 0 { by.saturating_neg() } else { by };
        let sample = short(self.sample.saturating_add(by));
        self.sample = sample.into();
        let turn = turns.get(usize::from(own & sign.wrapping_sub(1))).copied().unwrap_or(0);
        self.step = kept(self.step.saturating_add(turn));
        sample
    }
}

/// Where Microsoft's way is.
#[derive(Clone, Copy, Debug, Default)]
struct Pair {
    own: (i32, i32),
    step: i32,
    last: i32,
    before: i32,
}

impl Pair {
    fn next(&mut self, own: u8) -> i16 {
        let four = i32::from(own & 15);
        let four = if four > 7 { four.saturating_sub(16) } else { four };
        let part = |by: i32, own: i32| by.saturating_mul(own);
        // (Two products of 16 bits each fit, and are rounded towards 0.)
        let guess = part(self.own.0, self.last).saturating_add(part(self.own.1, self.before));
        let sample = short(guess.wrapping_div(256).saturating_add(part(four, self.step)));
        self.before = self.last;
        self.last = sample.into();
        let growth = GROWTH.get(usize::from(own & 15)).copied().unwrap_or(256);
        self.step = (part(self.step, growth) >> 8).clamp(LEAST, MOST);
        sample
    }
}

/// Bits of a packet, the first of a byte being its highest.
#[derive(Clone, Copy, Debug)]
struct Bits<'a> {
    from: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    /// The next bits, 1 to 16 of them; `None` if there are not as many.
    fn read(&mut self, bits: u32) -> Option<u16> {
        let rest = self.from.get(self.at >> 3..)?;
        let mut four = [0u8; 4];
        for (to, own) in four.iter_mut().zip(rest) {
            *to = *own;
        }
        let past = u32::try_from(self.at & 7).ok()?;
        let end = self.at.checked_add(usize::try_from(bits).ok()?)?;
        if end > self.from.len().saturating_mul(8) {
            return None;
        }
        self.at = end;
        let own = u32::from_be_bytes(four).wrapping_shl(past);
        u16::try_from(own.wrapping_shr(32u32.wrapping_sub(bits))).ok()
    }
}

/// Two bytes at a place, the lowest first, with a sign.
fn two(from: &[u8], at: usize) -> Option<i16> {
    from.get(at..)?.first_chunk().map(|own| i16::from_le_bytes(*own))
}

impl Decoder {
    /// Of what a film calls it (`Track::codec`), of so many channels, and of what the film has to set it up with: the head of a WAV
    /// (`WAVEFORMATEX`); `QuickTime`'s and Flash's have none.
    ///
    /// # Errors
    /// If it is none of these, or its head is damaged, or there is no memory.
    pub fn new(codec: [u8; 4], channels: u32, setup: &[u8]) -> Result<Self, Error> {
        let (kind, most) = match &codec {
            b"ms\0\x02" => (Kind::Microsoft, 2),
            b"ms\0\x11" => (Kind::Ima, CHANNELS),
            b"ima4" => (Kind::Apple, CHANNELS),
            b"SWFA" => (Kind::Flash, 2),
            _ => return Err(Error::Unknown),
        };
        let channels = usize::try_from(channels).unwrap_or(usize::MAX);
        if !(1..=most).contains(&channels) {
            return Err(Error::Unknown);
        }
        if kind == Kind::Flash {
            let (last, own) = ([None; CHANNELS], Vec::new());
            return Ok(Self { kind, channels, block: 0, pairs: Vec::new(), last, own });
        }
        let block = if kind == Kind::Apple {
            APPLES.saturating_mul(channels)
        } else {
            // (`nBlockAlign`, and before it how many bits: other than 4 are hardly ever there.)
            let bits = two(setup, 14);
            let own = two(setup, 12).map_or(0, |own| usize::from(own.cast_unsigned()));
            if bits != Some(4) {
                return Err(Error::Unknown);
            }
            own.min(LONGEST)
        };
        let head = if kind == Kind::Microsoft { 7 } else { 4 };
        if block < channels.saturating_mul(head) {
            return Err(Error::Unknown);
        }
        let mut pairs = Vec::new();
        if kind == Kind::Microsoft {
            let count = two(setup, 20).and_then(|own| usize::try_from(own).ok()).unwrap_or(0);
            let own = setup.get(22..).unwrap_or_default().as_chunks::<4>().0;
            pairs.try_reserve_exact(LOTS).ok().ok_or(Error::OutOfMemory)?;
            pairs.extend(own.iter().take(count.min(LOTS)).map(|[a, b, c, d]| {
                (i16::from_le_bytes([*a, *b]).into(), i16::from_le_bytes([*c, *d]).into())
            }));
            // (Some leave them out, as they are always the same.)
            if pairs.is_empty() {
                pairs.extend(PAIRS);
            }
        }
        Ok(Self { kind, channels, block, pairs, last: [None; CHANNELS], own: Vec::new() })
    }

    /// Bytes of a block, all channels together: a packet should have a whole number of them. 0 for Flash's, whose packets are one each.
    #[must_use]
    pub fn block(&self) -> usize {
        self.block
    }

    /// Forgets the last packet: for one that does not follow it.
    pub fn reset(&mut self) {
        self.last = [None; CHANNELS];
    }

    /// Reads a packet's blocks.
    ///
    /// # Errors
    /// If there is no memory for it.
    pub fn frame(&mut self, packet: &[u8]) -> Result<Frame<'_>, Error> {
        self.own.clear();
        // Two samples of each byte, and those of `QuickTime` are all there at once. (Flash's can have four.)
        let each = if self.kind == Kind::Flash { 4 } else { 2 };
        let most = packet.len().saturating_mul(each);
        self.own.try_reserve(most).ok().ok_or(Error::OutOfMemory)?;
        let mut is_damaged = false;
        let size = if self.kind == Kind::Flash { packet.len() } else { self.block };
        for block in packet.chunks(size.max(1)) {
            let is_right = match self.kind {
                Kind::Microsoft => self.microsoft(block),
                Kind::Ima => self.ima(block),
                Kind::Apple => self.apple(block),
                Kind::Flash => self.flash(block),
            };
            is_damaged |= is_right.is_none();
        }
        Ok(Frame { channels: self.channels, samples: &self.own, is_damaged })
    }

    /// Adds a sample. (There is room for all that a packet can have.)
    fn add(&mut self, own: i16) {
        if self.own.len() < self.own.capacity() {
            self.own.push(own);
        }
    }

    /// Which of the pairs, the step and the two samples before, of each channel; and then differences, the first in the higher bits.
    fn microsoft(&mut self, block: &[u8]) -> Option<()> {
        let by = self.channels;
        let mut all = [Pair::default(); 2];
        let mut is_right = Some(());
        for (own, at) in all.iter_mut().take(by).zip(0..) {
            let which = usize::from(*block.get(at)?);
            let known = self.pairs.get(which).copied();
            let place = |number: usize| {
                by.saturating_add(number.saturating_mul(by).saturating_add(at).saturating_mul(2))
            };
            let (step, last) = (two(block, place(0))?, two(block, place(1))?);
            let before = two(block, place(2))?;
            is_right = is_right.and(known.map(|_| ()));
            *own = Pair {
                own: known.unwrap_or_default(),
                step: i32::from(step).max(LEAST),
                last: last.into(),
                before: before.into(),
            };
        }
        for own in all.iter().take(by) {
            self.add(short(own.before));
        }
        for own in all.iter().take(by) {
            self.add(short(own.last));
        }
        let [left, right] = &mut all;
        for own in block.get(by.saturating_mul(7)..)? {
            let first = left.next(own >> 4);
            self.add(first);
            let second = if by == 2 { right.next(*own) } else { left.next(*own) };
            self.add(second);
        }
        is_right.filter(|()| block.len() == self.block)
    }

    /// Of each channel its first sample and step; and then four bytes of each in turn, the first difference in the lower bits.
    fn ima(&mut self, block: &[u8]) -> Option<()> {
        let by = self.channels;
        let (heads, rest) = block.split_at_checked(by.saturating_mul(4))?;
        let mut all = [State::default(); CHANNELS];
        let mut is_right = true;
        for (own, [low, high, step, _]) in all.iter_mut().zip(heads.as_chunks::<4>().0) {
            let step = i32::from(*step);
            is_right &= step == kept(step);
            *own = State { sample: i16::from_le_bytes([*low, *high]).into(), step: kept(step) };
        }
        for own in all.iter().take(by) {
            self.add(short(own.sample));
        }
        for turn in rest.chunks_exact(by.saturating_mul(4).max(1)) {
            let mut sound = [[0i16; 8]; CHANNELS];
            for ((own, to), from) in all.iter_mut().zip(&mut sound).zip(turn.as_chunks::<4>().0) {
                spread(own, from, to);
            }
            self.weave(&sound);
        }
        (is_right && block.len() == self.block).then_some(())
    }

    /// Of each channel one part after the other: two bytes with its first sample (the lower seven bits are left out) and step, and 64 differences.
    fn apple(&mut self, block: &[u8]) -> Option<()> {
        let mut sound = [[0i16; APPLES_SAMPLES]; CHANNELS];
        if block.len() != self.block {
            return None;
        }
        let mut is_right = true;
        let parts = block.as_chunks::<APPLES>().0;
        for ((last, to), own) in self.last.iter_mut().zip(&mut sound).zip(parts) {
            let [high, low, own @ ..] = own;
            let step = i32::from(low & 0x7F);
            is_right &= step == kept(step);
            let sample = i32::from(i16::from_be_bytes([*high, low & 0x80]));
            let mut state = State { sample, step: kept(step) };
            // What was left out is known if this goes on from the last block.
            if let Some(last) = last
                && last.step == state.step
                && last.sample.saturating_sub(sample).saturating_abs() < 0x80
            {
                state.sample = last.sample;
            }
            spread(&mut state, own, to);
            *last = Some(state);
        }
        self.weave(&sound);
        is_right.then_some(())
    }

    /// How many bits each difference has; and then of each channel a sample and step, and the differences of all in turns, as often as there are
    /// more. The bits that are left fill up the last byte.
    fn flash(&mut self, packet: &[u8]) -> Option<()> {
        let mut bits = Bits { from: packet, at: 0 };
        let more = bits.read(2)?;
        let turns = FLASH_TURNS.get(usize::from(more))?;
        let long = u32::from(more).saturating_add(2);
        let highest = 1u16 << more;
        let mut all = [State::default(); 2];
        loop {
            for number in 0..self.channels {
                let sample = bits.read(16).zip(bits.read(6));
                // (Hardly any packet ends right after its last difference.)
                let Some((sample, step)) = sample else {
                    let is_over =
                        number == 0 && packet.len().saturating_mul(8).saturating_sub(bits.at) < 16;
                    return is_over.then_some(());
                };
                if let Some(own) = all.get_mut(number) {
                    *own = State { sample: sample.cast_signed().into(), step: step.into() };
                }
            }
            for own in all.iter().take(self.channels) {
                self.add(short(own.sample));
            }
            for _ in 0..FLASH_LONG {
                // (Of all channels, or of none.)
                let mut next = [0u16; 2];
                for to in next.iter_mut().take(self.channels) {
                    let Some(own) = bits.read(long) else { return Some(()) };
                    *to = own;
                }
                for (own, next) in all.iter_mut().zip(next).take(self.channels) {
                    let next = own.flash(next, highest, turns);
                    self.add(next);
                }
            }
        }
    }

    /// Adds what was read of each channel, in turns.
    fn weave<const N: usize>(&mut self, sound: &[[i16; N]; CHANNELS]) {
        for at in 0..N {
            for own in sound.iter().take(self.channels) {
                self.add(own.get(at).copied().unwrap_or(0));
            }
        }
    }
}

/// Reads differences, two of each byte, the lower bits first.
fn spread(state: &mut State, from: &[u8], to: &mut [i16]) {
    for (to, own) in to.as_chunks_mut::<2>().0.iter_mut().zip(from) {
        *to = [state.next(own & 15), state.next(own >> 4)];
    }
}
