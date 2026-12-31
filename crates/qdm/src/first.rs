//! The first format, of `QuickTime` 3. A packet has 32 steps. Each has noise, whose loudness goes in straight lines, both between a few places of the spectrum
//! and from one time to the next; and tones, which swell and fade over 31, 15, 7 or 3 steps, or last for one.

mod tables;

use crate::bits::Bits;
use crate::spectrum::{Line, SIZE, Turns, single};
use crate::tables::ESCAPE;
use crate::tones::{far, level};
use crate::{Error, Head, MOST_CHANNELS, MOST_LINES, byte};
use std::f64::consts::PI;
use tables::{LENGTHS, LEVELS, NOISE, PLACES, SIDE_LEVELS, SIDE_PHASES};

/// Steps of a packet, for each of which there is a spectrum.
pub(crate) const STEPS: usize = 32;
/// Steps that are made ready: those of a packet, and of the next, into which tones go on.
const AHEAD: usize = 2 * STEPS;
/// Times of a packet for which the loudness of noise is told: each is two steps.
const TIMES: usize = STEPS / 2;
/// The most bands of noise.
const MOST_BANDS: usize = 19;
/// Lengths of tones: each is half as long as the one before.
const KINDS: u8 = 5;
/// The bytes before what a packet says: four that are always the same, and a sum.
const BEFORE: usize = 6;

/// Where bands of noise begin, are loudest, and end: each band has three of these, and the next begins one further. There are more bands the more bits there
/// are. (A line below 2 has no noise, so that the first of all is only known to be below 2 where the second is 1 or 2.)
const NODES: [&[u16]; 5] = [
    &[0, 4, 16, 32, 64, 256],
    &[0, 4, 8, 16, 32, 48, 64, 96, 144, 208, 256],
    &[0, 2, 4, 8, 16, 32, 48, 64, 80, 112, 160, 208, 256],
    &[0, 2, 4, 8, 16, 24, 32, 48, 56, 64, 80, 104, 128, 160, 208, 256],
    &[0, 1, 2, 4, 6, 8, 12, 16, 24, 32, 48, 56, 64, 80, 96, 120, 144, 176, 208, 240, 256],
];

/// How loud each band is at each time.
type Noise = [[i16; TIMES]; MOST_BANDS];

/// One tone, or what one adds to a second channel.
#[derive(Clone, Copy, Debug)]
struct Tone {
    /// The step at which it begins.
    begins: usize,
    channel: usize,
    /// How long it is: 0 for 31 steps, 1 for 15, and so on.
    kind: u8,
    /// Its place, in as many parts of a line as it has steps in halves.
    place: u32,
    level: u8,
    /// In eighths of a round.
    phase: u8,
}

/// Decodes the first format.
#[derive(Clone, Debug)]
pub(crate) struct First {
    turns: Turns,
    nodes: &'static [u16],
    noise: [Noise; MOST_CHANNELS],
    tones: Vec<Tone>,
    /// The spectra of steps, those of the first channel first: a round of [`AHEAD`] steps for each.
    spectra: Vec<[Line; MOST_LINES]>,
    /// Whether the packet's steps are in the second half of that round.
    is_second: bool,
    /// The second half of the last step's wave.
    last: [[f32; MOST_LINES]; MOST_CHANNELS],
    /// The last number by lot.
    lot: u32,
}

/// What a packet has is not what it was.
struct Damaged;

/// A number by lot from -½ to ½: as an old compiler of C makes them, but for the bits that it takes.
fn next(lot: &mut u32) -> f32 {
    *lot = lot.wrapping_mul(214_013).wrapping_add(2_531_011);
    let [low, high, ..] = lot.to_le_bytes();
    f32::from(u16::from_le_bytes([low, high & 0x7F])) / 32768.0 - 0.5
}

/// How loud a number is, by samples of 16 bits. (They are the levels of the second format, but for the lowest four.)
fn loud(number: u8) -> f32 {
    /// So many are left out.
    const LOWER: u8 = 4;
    /// Numbers from here on are silent, up to 63; and then they begin again.
    const SILENT: u8 = 46;
    let number = number & 63;
    let own = number.saturating_add(LOWER);
    match number {
        SILENT.. => 0.0,
        // (The second format has none that is as loud as the last ones here, but they go on in the same way.)
        43.. => level(own.wrapping_sub(LOWER)) * 4.0,
        _ => level(own),
    }
}

/// Reads a number of a code, if there is anything left to read.
fn code(bits: &mut Bits<'_>, codes: &[crate::tables::Code]) -> Result<u8, Damaged> {
    if bits.left() == 0 { Err(Damaged) } else { Ok(bits.code(codes)) }
}

/// Reads how far the next tone is.
fn place(bits: &mut Bits<'_>) -> Result<u32, Damaged> {
    if bits.left() == 0 {
        return Err(Damaged);
    }
    let own = match bits.plain(PLACES) {
        // (This code is longer than 16 bits, after which there are three.)
        ESCAPE => match (bits.flag(), !bits.is_over() && bits.left() > 0) {
            (true, _) => 45,
            (false, _) if !bits.flag() => 43,
            (false, _) => bits.escaped(),
        },
        own => own,
    };
    distance(bits, own)
}

/// Reads the rest of a far place.
fn distance(bits: &mut Bits<'_>, own: u8) -> Result<u32, Damaged> {
    /// Numbers from here on are farther than any packet is long: 4 times 4095.
    const FARTHER: u8 = 48;
    if own < FARTHER { Ok(far(bits, own)) } else { Err(Damaged) }
}

impl First {
    /// Makes one for what a film says.
    pub(crate) fn new(head: &Head) -> Result<Self, Error> {
        // How many bits a third of a class is, for one channel and for two.
        let (fewest, one) = match head.rate {
            32000.. => (8192, 28000u64),
            16000.. => (4096, 20000),
            _ => (2048, 16000),
        };
        if head.samples != fewest || head.lines.saturating_mul(STEPS) != fewest {
            return Err(Error::Unknown);
        }
        let one = if head.channels == 2 { one.wrapping_mul(3) / 2 } else { one };
        // (To the nearest.)
        let class = u64::from(head.bits).wrapping_mul(6).wrapping_add(one);
        let class = class.checked_div(one.wrapping_mul(2)).unwrap_or(0).min(4);
        let nodes = usize::try_from(class).ok().and_then(|own| NODES.get(own));
        let mut spectra = Vec::new();
        let count = AHEAD.saturating_mul(head.channels);
        spectra.try_reserve_exact(count).map_err(|_unavailable| Error::OutOfMemory)?;
        spectra.resize(count, [(0.0, 0.0); MOST_LINES]);
        Ok(Self {
            turns: Turns::new(),
            nodes: nodes.copied().unwrap_or_default(),
            noise: [[[0; TIMES]; MOST_BANDS]; MOST_CHANNELS],
            tones: Vec::new(),
            spectra,
            is_second: false,
            last: [[0.0; MOST_LINES]; MOST_CHANNELS],
            lot: 0,
        })
    }

    /// Begins again as at first.
    pub(crate) fn reset(&mut self) {
        self.silence();
        self.lot = 0;
    }

    /// Forgets all sound, but not which number by lot comes next.
    fn silence(&mut self) {
        self.spectra.fill([(0.0, 0.0); MOST_LINES]);
        self.last = [[0.0; MOST_LINES]; MOST_CHANNELS];
        self.is_second = false;
    }

    /// Makes the sound of a packet, and tells whether it is damaged: then it is silent, and nothing goes on after it.
    pub(crate) fn packet(
        &mut self,
        packet: &[u8],
        head: &Head,
        to: &mut [f32],
    ) -> Result<bool, Error> {
        let packet = packet.get(..head.size).unwrap_or_default();
        match self.read(packet, head) {
            Ok(()) => {}
            Err(Some(own)) => return Err(own),
            Err(None) => {
                self.silence();
                return Ok(true);
            }
        }
        let lines = head.lines;
        for own in &self.tones {
            let from = if self.is_second { STEPS } else { 0 };
            own.add(&self.turns, &mut self.spectra, from, lines);
        }
        let long = lines.saturating_mul(head.channels).max(1);
        let mut shapes = [[0.0; MOST_LINES]; MOST_CHANNELS];
        for (to, step) in to.chunks_exact_mut(long).zip(0..STEPS) {
            if step & 1 == 0 {
                for (to, own) in shapes.iter_mut().zip(&self.noise).take(head.channels) {
                    *to = shape(self.nodes, own, step / 2);
                }
            }
            for side in 0..head.channels.min(MOST_CHANNELS) {
                let to = to.iter_mut().skip(side).step_by(head.channels.max(1));
                self.step(side, step, lines, shapes.get(side), to);
            }
        }
        self.is_second = !self.is_second;
        Ok(false)
    }

    /// Reads all that a packet has. An error that is none: it is damaged.
    fn read(&mut self, packet: &[u8], head: &Head) -> Result<(), Option<Error>> {
        /// What each begins with.
        const NAME: &[u8] = b"QMC\x01";
        /// The sum of nothing.
        const NOTHING: u16 = 226;
        let own = packet.get(BEFORE..).filter(|_| packet.starts_with(NAME)).ok_or(None)?;
        let sum = own.iter().fold(NOTHING, |sum, own| sum.wrapping_add((*own).into()));
        if u16::from_le_bytes([byte(packet, 4), byte(packet, 5)]) != sum {
            return Err(None);
        }
        let mut bits = Bits::new(packet, BEFORE, packet.len());
        let bands = self.nodes.len().saturating_sub(2);
        for own in self.noise.iter_mut().take(head.channels) {
            for own in own.iter_mut().take(bands) {
                read_noise(&mut bits, own).map_err(|_damaged| None)?;
            }
        }
        self.tones.clear();
        for kind in 0..KINDS {
            self.read_tones(&mut bits, head, kind)?;
        }
        Ok(())
    }

    /// Reads all tones of a length.
    fn read_tones(
        &mut self,
        bits: &mut Bits<'_>,
        head: &Head,
        kind: u8,
    ) -> Result<(), Option<Error>> {
        let parts = 4u32.saturating_sub(kind.into());
        let samples = u32::try_from(head.samples).unwrap_or(0);
        // Places go up to the end of the spectrum, and then on at its beginning, half as long later as such a tone is.
        let round = samples.wrapping_shr(u32::from(kind).wrapping_add(1)).wrapping_sub(2).max(1);
        let rounds = 2u32.wrapping_shl(kind.into());
        let mut at = 0u32;
        loop {
            at = at.wrapping_add(1).wrapping_add(place(bits).map_err(|_damaged| None)?);
            // (The first place is 1.)
            let past = at.wrapping_sub(1).checked_div(round).unwrap_or(rounds);
            if past >= rounds {
                return Ok(());
            }
            let place = at.wrapping_sub(past.wrapping_mul(round));
            let sides = if head.channels == 2 { bits.read(2) } else { 0 };
            let damaged = |_damaged| None;
            let level = code(bits, LEVELS).map_err(damaged)?;
            let [phase, _] = bits.read(3).to_le_bytes();
            let mut second = None;
            if sides > 1 {
                let less = code(bits, SIDE_LEVELS).map_err(damaged)?;
                let behind = code(bits, SIDE_PHASES).map_err(damaged)?;
                second = Some((level.wrapping_sub(less), phase.wrapping_sub(behind)));
            }
            let line = usize::try_from(place.wrapping_shr(parts)).unwrap_or(usize::MAX);
            if line.saturating_add(1) >= head.lines {
                continue;
            }
            let begins = past.wrapping_shl(parts);
            let begins = usize::try_from(begins).unwrap_or(0);
            let channel = usize::from(sides & 1);
            let one = Tone { begins, channel, kind, place, level, phase };
            self.tones.try_reserve(2).map_err(|_unavailable| Some(Error::OutOfMemory))?;
            self.tones.push(one);
            if let Some((level, phase)) = second {
                self.tones.push(Tone { channel: channel ^ 1, level, phase, ..one });
            }
        }
    }

    /// Makes the sound of a channel in one step.
    fn step<'a>(
        &mut self,
        side: usize,
        step: usize,
        lines: usize,
        shape: Option<&[f32; MOST_LINES]>,
        to: impl Iterator<Item = &'a mut f32>,
    ) {
        let round = if self.is_second { step.wrapping_add(STEPS) } else { step };
        let own = self.spectra.get_mut(side.wrapping_mul(AHEAD).wrapping_add(round));
        let (Some(own), Some(shape), Some(last)) = (own, shape, self.last.get_mut(side)) else {
            return;
        };
        // (The noise of a line is in the next one too, the other way round.)
        let mut before = (0.0, 0.0);
        let used = lines.saturating_sub(1);
        for (to, loud) in own.iter_mut().zip(shape).take(used).skip(2) {
            let imaginary = next(&mut self.lot) * loud;
            let real = next(&mut self.lot) * loud;
            to.0 += real - before.0;
            to.1 += imaginary - before.1;
            before = (real, imaginary);
        }
        if let Some(to) = own.get_mut(used) {
            to.0 -= before.0;
            to.1 -= before.1;
        }
        let apart = MOST_LINES.checked_div(lines).unwrap_or(1).max(1);
        let mut wave = [(0.0, 0.0); SIZE];
        for (to, own) in wave.iter_mut().step_by(apart).zip(own.iter().take(lines)) {
            *to = *own;
        }
        *own = [(0.0, 0.0); MOST_LINES];
        self.turns.wave(&mut wave);
        for ((to, wave), last) in to.zip(&wave).zip(&*last) {
            *to = wave.0 + last;
        }
        for (to, wave) in last.iter_mut().zip(wave.iter().skip(lines)).take(lines) {
            *to = wave.0;
        }
    }
}

/// Reads how loud a band of noise is over the time of a packet.
fn read_noise(bits: &mut Bits<'_>, to: &mut [i16; TIMES]) -> Result<(), Damaged> {
    let step = |bits: &mut Bits<'_>| {
        code(bits, NOISE).map(|own| {
            let half = i16::from(own.div_ceil(2));
            if own & 1 == 1 { half } else { half.wrapping_neg() }
        })
    };
    let mut last = step(bits)?;
    let mut at = 0u8;
    let mut to = to.iter_mut();
    if let Some(to) = to.next() {
        *to = last.wrapping_sub(1);
    }
    while at < 15 {
        let own = code(bits, LENGTHS)?;
        let long = u8::try_from(distance(bits, own)?).unwrap_or(u8::MAX).saturating_add(1);
        let more = step(bits)?;
        at = at.saturating_add(long);
        if at > 15 {
            return Err(Damaged);
        }
        for (past, to) in (1..=long).zip(to.by_ref()) {
            let part = more.wrapping_mul(past.into()).checked_div(long.into()).unwrap_or(0);
            *to = last.wrapping_add(part).wrapping_sub(1);
        }
        last = last.wrapping_add(more);
    }
    Ok(())
}

/// How loud the noise of each line is at a time.
fn shape(nodes: &[u16], noise: &Noise, time: usize) -> [f32; MOST_LINES] {
    let mut to = [0.0; MOST_LINES];
    for (nodes, own) in nodes.windows(3).zip(noise) {
        let &[begin, top, end] = nodes else { continue };
        let own = own.get(time).copied().unwrap_or(0);
        let [number, _] = own.to_le_bytes();
        let level = if own > 0 { loud(number) / 2.0 } else { continue };
        let (up, down) = (f32::from(top.wrapping_sub(begin)), f32::from(end.wrapping_sub(top)));
        for (to, line) in to.iter_mut().zip(0u16..256).skip(begin.into()) {
            let part = if line < top {
                f32::from(line.wrapping_sub(begin)) / up
            } else if line < end {
                f32::from(end.wrapping_sub(line)) / down
            } else {
                break;
            };
            *to += level * part;
        }
    }
    to
}

impl Tone {
    /// Adds its lines to all steps in which it sounds.
    fn add(&self, turns: &Turns, spectra: &mut [[Line; MOST_LINES]], from: usize, lines: usize) {
        let parts = 4u32.saturating_sub(self.kind.into());
        let place = i32::try_from(self.place).unwrap_or(0);
        let line = place.wrapping_shr(parts);
        let steps = 2u16.wrapping_shl(parts);
        let turn = place.wrapping_mul(2).wrapping_add(1).wrapping_shl(7u32.wrapping_sub(parts));
        let mut phase = i32::from(self.phase).wrapping_mul(64);
        // (The shortest is as its phase says; of others the first step is half a turn of its line, and one of its own, on.)
        if parts > 0 {
            phase = phase.wrapping_sub(line.wrapping_mul(2).wrapping_add(1).wrapping_mul(128));
        }
        let level = f64::from(loud(self.level));
        let line = usize::try_from(line).unwrap_or(usize::MAX);
        let Some(own) = spectra.as_chunks_mut::<AHEAD>().0.get_mut(self.channel) else { return };
        let mut at = from.wrapping_add(self.begins);
        for age in 1..steps {
            let mut loud = level;
            if parts > 0 {
                phase = phase.wrapping_add(turn);
                loud *= (f64::from(age) * PI / f64::from(steps)).sin();
            }
            let (cosine, sine) = turns.turn(phase);
            let (real, imaginary) = (cosine * single(loud), sine * single(loud));
            let Some(own) = own.get_mut(at % AHEAD).and_then(|own| own.get_mut(..lines)) else {
                return;
            };
            at = at.wrapping_add(1);
            if let Some([one, two]) = own.get_mut(line..).and_then(<[_]>::first_chunk_mut) {
                one.0 += real;
                one.1 += imaginary;
                two.0 -= real;
                two.1 -= imaginary;
            }
        }
    }
}
