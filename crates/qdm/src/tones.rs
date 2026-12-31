//! The tones of a packet. Each lies at one of the places between two lines of the spectrum, swells and fades over 32, 16, 8 or 4 steps, and its wave is made
//! of the few lines around it.

use crate::OutOfMemory;
use crate::bits::Bits;
use crate::spectrum::{Line, SIZE, Turns, single};
use crate::tables::{LEVELS, LEVELS_OF_FIRST, OFFSETS, SHAPES, SIDE_LEVELS, SIDE_PHASES};
use std::f64::consts::PI;

/// Steps of a packet, for each of which there is a spectrum.
pub(crate) const STEPS: u8 = 16;
/// The step at which the tones of a packet begin: those before belong to the last one.
pub(crate) const FIRST: u8 = 2;
/// Tones of a packet at the most, those of both channels: as many as `FFmpeg` takes.
const MOST: usize = 1000;
/// Tones that sound at one time: three packets of them, as the longest go on so far.
const MOST_AT_ONCE: usize = MOST * 3;
/// How many levels there are for parts of the spectrum.
pub(crate) const PARTS: usize = 6;

/// How loud each number of a level is, by samples of 16 bits: every other one is twice as loud. There are 47.
pub(crate) fn level(number: u8) -> f32 {
    /// The loudness of number 26, from which the other even ones follow. It is that round: the format has all numbers from some table.
    const EVEN: f32 = 2432.0;
    /// That of number 25, and so of all odd ones.
    const ODD: f32 = 1724.0;
    let twice = f32::from(number / 2);
    match number {
        47.. => 0.0,
        _ if number & 1 == 0 => EVEN * (twice - 13.0).exp2(),
        _ => ODD * (twice - 12.0).exp2(),
    }
}

/// One tone.
#[derive(Clone, Copy, Debug)]
struct Tone {
    /// The step at which it begins, from that of its packet.
    begins: u8,
    channel: u8,
    /// How long it is: 0 for 32 steps, 1 for 16, 2 for 8 and 3 for 4.
    kind: u8,
    /// Its place, in as many parts of a line as it has steps in halves.
    place: u16,
    level: f32,
    /// Where its wave is, in parts of a round of 512, and how many steps it has sounded.
    phase: i32,
    age: u8,
}

/// The tones of all channels.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tones {
    waiting: Vec<Tone>,
    sounding: Vec<Tone>,
    /// What the levels of parts of the spectrum add to those of tones.
    pub(crate) levels: [u8; PARTS],
}

/// How loud a tone is by its age.
#[derive(Clone, Debug)]
pub(crate) struct Swell {
    all: [[f32; 31]; 4],
}

impl Swell {
    pub(crate) fn new() -> Self {
        let mut all = [[0.0; 31]; 4];
        for (own, steps) in all.iter_mut().zip([32u8, 16, 8, 4]) {
            for (to, at) in own.iter_mut().zip(1..steps) {
                *to = single((f64::from(at) * PI / f64::from(steps)).sin().powi(2));
            }
        }
        Self { all }
    }
}

/// How far the offset of a tone goes: a number of a code, and as many bits as a quarter of it says.
pub(crate) fn far(bits: &mut Bits<'_>, own: u8) -> u32 {
    /// Numbers from here on are none.
    const NONE: u8 = 60;
    let own = if own < NONE { own } else { 0 };
    let more = own / 4;
    let first = 4u32.wrapping_shl(more.into()).wrapping_sub(4);
    let part = u32::from(own & 3).wrapping_shl(more.into());
    first.wrapping_add(part).wrapping_add(bits.read(more).into())
}

impl Tones {
    /// Forgets all.
    pub(crate) fn reset(&mut self) {
        self.waiting.clear();
        self.sounding.clear();
        self.levels = [0; PARTS];
    }

    /// Reads tones of a kind until the part of the packet is over. Spectra have so many lines; `is_plain` tells which code levels have. False if it is over in
    /// the middle of a tone, or before all of the time is told of.
    pub(crate) fn read(
        &mut self,
        bits: &mut Bits<'_>,
        kind: u8,
        channels: usize,
        lines: u16,
        is_plain: bool,
    ) -> Result<bool, OutOfMemory> {
        let (Some(offsets), true) = (OFFSETS.get(usize::from(kind)), kind < 4) else {
            return Ok(true);
        };
        let parts = 4u8.wrapping_sub(kind);
        let long = 1u8.wrapping_shl(parts.into());
        let mut begins = FIRST;
        let mut place = 1u32;
        while bits.left() > 0 {
            // A tone is told by how far it is from the last one, or that it begins later: 0 by a quarter of a tone's length, 1 by eight.
            let number = bits.code(offsets);
            let steps = match far(bits, number) {
                0 => long,
                1 => long.saturating_mul(8),
                own => {
                    place = place.saturating_add(own.wrapping_sub(2));
                    0
                }
            };
            if steps > 0 {
                place = 1;
                begins = begins.saturating_add(steps);
                if bits.left() == 0 {
                    return Ok(begins >= FIRST.wrapping_add(STEPS));
                }
                continue;
            }
            let line = place.wrapping_shr(parts.into());
            if begins >= FIRST.wrapping_add(STEPS) || line > 255 {
                // (Real films often end with a place that is past the time and not whole.)
                return Ok(begins >= FIRST.wrapping_add(STEPS) || !bits.is_over());
            }
            let (channel, has_both) =
                if channels > 1 { (u8::from(bits.flag()), bits.flag()) } else { (0, false) };
            let own = bits.code(if is_plain { LEVELS } else { LEVELS_OF_FIRST });
            let part = match line {
                0..8 => 0,
                8..16 => 1,
                16..32 => 2,
                32..64 => 3,
                64..128 => 4,
                _ => 5,
            };
            let own =
                u16::from(own).saturating_add(self.levels.get(part).copied().unwrap_or(0).into());
            let [phase, _] = bits.read(3).to_le_bytes();
            let mut both = [Some((channel, own, phase)), None];
            if has_both {
                let quiet = bits.code(SIDE_LEVELS);
                let back = bits.code(SIDE_PHASES);
                let other =
                    (channel ^ 1, own.checked_sub(quiet.into()), phase.wrapping_sub(back) & 7);
                both[1] = other.1.map(|own| (other.0, own, other.2));
            }
            if bits.is_over() {
                return Ok(false);
            }
            // (The highest line of all has no tones.)
            if line.wrapping_add(2) < u32::from(lines) {
                let place = u16::try_from(place).unwrap_or(0);
                for (channel, own, phase) in both.into_iter().flatten() {
                    if self.waiting.len() >= MOST {
                        return Ok(true);
                    }
                    self.waiting.try_reserve(1).map_err(|_unavailable| OutOfMemory)?;
                    self.waiting.push(Tone::new(
                        (begins, channel, kind),
                        place,
                        level(u8::try_from(own & 63).unwrap_or(0)),
                        phase,
                    ));
                }
            }
            place = place.saturating_add(1);
        }
        Ok(true)
    }

    /// Adds the lines of all tones that sound at a step of a packet.
    pub(crate) fn step(
        &mut self,
        step: u8,
        (turns, swell): (&Turns, &Swell),
        lines: &mut [[Line; SIZE]],
        apart: usize,
    ) -> Result<(), OutOfMemory> {
        let free = MOST_AT_ONCE.saturating_sub(self.sounding.len());
        let begin = |own: &&Tone| own.begins == step;
        for tone in self.waiting.iter().filter(begin).take(free) {
            self.sounding.try_reserve(1).map_err(|_unavailable| OutOfMemory)?;
            self.sounding.push(*tone);
        }
        self.waiting.retain(|own| own.begins != step);
        self.sounding.retain_mut(|tone| {
            if let Some(lines) = lines.get_mut(usize::from(tone.channel)) {
                tone.add(turns, swell, lines, apart);
            }
            tone.age = tone.age.wrapping_add(1);
            // (It has one step less than it is long.)
            tone.age < 32u8.wrapping_shr(tone.kind.into()).wrapping_sub(1)
        });
        Ok(())
    }

    /// A packet is over: what begins in the next is nearer now.
    pub(crate) fn next(&mut self) {
        for tone in &mut self.waiting {
            tone.begins = tone.begins.wrapping_sub(STEPS);
        }
    }
}

impl Tone {
    fn new((begins, channel, kind): (u8, u8, u8), place: u16, level: f32, phase: u8) -> Self {
        let line = i32::from(place.wrapping_shr(4u32.wrapping_sub(kind.into())));
        let phase = i32::from(phase).wrapping_mul(64);
        Self {
            begins,
            channel,
            kind,
            place,
            level,
            phase: phase.wrapping_sub(line.wrapping_mul(256)).wrapping_sub(128),
            age: 0,
        }
    }

    /// Adds its lines at the next step. Lines are so many places apart.
    fn add(&mut self, turns: &Turns, swell: &Swell, lines: &mut [Line; SIZE], apart: usize) {
        /// Tones from this line on are as plain as the shortest.
        const PLAIN: usize = 60;
        /// What tones without a shape are: two lines, one against the other. It stands with the lines of the others.
        const TWO: [f32; 6] = [0.0, 0.0, 1.0, -1.0, 0.0, 0.0];
        let parts = 4u32.wrapping_sub(self.kind.into());
        let turn = i32::from(self.place).wrapping_mul(2).wrapping_add(1);
        self.phase = self.phase.wrapping_add(turn.wrapping_shl(7u32.wrapping_sub(parts)));
        let ages = swell.all.get(usize::from(self.kind));
        let loud = ages.and_then(|own| own.get(usize::from(self.age))).copied().unwrap_or(0.0);
        let (cosine, sine) = turns.turn(self.phase);
        let (cosine, sine) = (cosine * loud * self.level, sine * loud * self.level);
        let line = usize::from(self.place.wrapping_shr(parts));
        let part = usize::from(self.place & 1u16.wrapping_shl(parts).wrapping_sub(1));
        let last = 1usize.wrapping_shl(parts).wrapping_sub(1);
        let mut shape = TWO;
        if let Some(own) = SHAPES.get(usize::from(self.kind)).filter(|_| line < PLAIN) {
            if let Some(own) = own.get(part) {
                shape = *own;
            } else if let Some(own) = own.get(last.wrapping_sub(part)) {
                for (to, own) in shape.iter_mut().zip(own.iter().rev()) {
                    *to = -own;
                }
            }
        }
        for (own, at) in shape.iter().zip(line..line.saturating_add(6)) {
            // (Lines below the first are those above it, the other way round.)
            let (at, sign) =
                if at < 2 { (2usize.wrapping_sub(at), -1.0) } else { (at.wrapping_sub(2), 1.0) };
            let at = at.wrapping_mul(apart);
            if let Some(to) = lines.get_mut(at).filter(|_| at < SIZE / 2) {
                to.0 += cosine * own;
                to.1 += sine * own * sign;
            }
        }
    }
}
