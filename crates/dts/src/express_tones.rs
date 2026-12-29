//! The tones of DTS Express (9.6.2): each has a place, a loudness and a phase, and is there for one of five lengths of time.

use crate::express_bits::{Books, Low};
use crate::express_numbers::NEAR;
use crate::express_sound::single;
use std::f64::consts::PI;

/// Channels at the most: five, a mix of them for two, and one that makes them even.
pub(crate) const CHANNELS: usize = 8;
/// Lengths of tones: those of a length begin at 1, 2, 4, 8 or 16 places of a frame, and are there for twice as long as it is to the next.
const LENGTHS: usize = 5;
/// Parts of a frame of which each is a transform.
pub(crate) const STEPS: usize = 32;
/// How many tones are kept: some of the frame before are still heard.
const KEPT: usize = 512;
/// Loudnesses that there are; one that is none of them is nothing.
const LOUDS: usize = 56;
/// How many parts later than the bands tones are heard: `FFmpeg` has found that out, as the text does not say it.
const LATER: usize = 22;
/// Waves that a tone is in.
const WAVES: usize = 11;
/// The one of them that it is nearest to.
const MIDDLE: usize = 5;
/// Parts of a whole turn that phases are told in.
const TURN: usize = 256;

/// Which loudness of all tones there is for each frequency (table 9-17, `FreqToSf`): those of an octave share one, up to the last.
fn part_of(line: usize) -> usize {
    usize::try_from(usize::BITS.wrapping_sub(line.leading_zeros())).unwrap_or(0).min(MIDDLE)
}

/// How far it is at least by a code, and how many bits more there are (table 9-17, `fstAmp`; its fourth number is 4 there, but 3 in streams).
fn far(code: u8) -> Option<(u32, u32)> {
    /// Codes that there are.
    const CODES: u8 = 44;
    if code >= CODES {
        return None;
    }
    let long = u32::from(code.wrapping_shr(2));
    let whole = 1u32.wrapping_shl(long).wrapping_sub(1).wrapping_mul(4);
    Some((whole.wrapping_add(u32::from(code & 3).wrapping_shl(long)), long))
}

/// A tone, with its loudness and its phase in each channel.
#[derive(Clone, Copy, Debug, Default)]
struct Tone {
    line: u8,
    /// How far it is above that line, in parts of 32.
    above: u8,
    turn: u8,
    loud: [u8; CHANNELS],
    phase: [u8; CHANNELS],
}

#[derive(Clone, Debug)]
pub(crate) struct Tones {
    kept: [Tone; KEPT],
    next: usize,
    /// Which tones begin at which place, by lengths: the first, and how many.
    begins: [[(usize, usize); STEPS]; LENGTHS],
    /// What is added to the loudness of all in a part of the frequencies.
    all: [u8; 6],
    /// The number of the frame, from which the places are counted.
    frame: usize,
    /// How loud a tone is by its number, how it grows and fades, and the cosines of parts of a turn.
    louds: [f32; LOUDS],
    grows: [f32; STEPS],
    cosines: [f32; TURN],
}

impl Tones {
    pub(crate) fn new() -> Self {
        Self {
            kept: [Tone::default(); KEPT],
            next: 0,
            begins: [[(0, 0); STEPS]; LENGTHS],
            all: [0; 6],
            frame: 0,
            louds: louds(),
            // (Table 9-42: a sine twice.)
            grows: std::array::from_fn(|at| {
                let own = (f64::from(u32::try_from(at).unwrap_or(0)) + 1.0) * PI / 64.0;
                single(own.sin() * own.sin())
            }),
            cosines: std::array::from_fn(|at| {
                single((f64::from(u32::try_from(at).unwrap_or(0)) * PI / 128.0).cos())
            }),
        }
    }

    pub(crate) fn reset(&mut self) {
        (self.next, self.frame) = (0, 0);
        self.begins = [[(0, 0); STEPS]; LENGTHS];
    }

    pub(crate) fn begin(&mut self) {
        self.frame = self.frame.wrapping_add(1) % STEPS;
        self.all = [0; 6];
        for length in 0..LENGTHS {
            for at in 0..1usize.wrapping_shl(shift(length)) {
                self.begin_at(length, self.place(length, at));
            }
        }
    }

    /// The number of a place of this frame.
    fn place(&self, length: usize, at: usize) -> usize {
        self.frame.wrapping_shl(shift(length)).wrapping_add(at) % STEPS
    }

    /// No tone begins there yet.
    fn begin_at(&mut self, length: usize, place: usize) {
        let next = self.next;
        if let Some(to) = self.begins.get_mut(length).and_then(|own| own.get_mut(place)) {
            *to = (next, 0);
        }
    }

    /// What is added to all (table 9-14).
    pub(crate) fn louder(&mut self, bits: &mut Low<'_>) {
        for to in &mut self.all {
            *to = bits.byte(6);
        }
    }

    /// Those of all lengths, one after another.
    pub(crate) fn read_all(
        &mut self,
        bits: &mut Low<'_>,
        books: &Books,
        ways: (usize, u32),
    ) -> Option<()> {
        (0..LENGTHS).try_for_each(|length| self.read(bits, books, length, ways))
    }

    /// The tones of a length (table 9-17), of so many channels and with so many more bits of the number of a band than three.
    pub(crate) fn read(
        &mut self,
        bits: &mut Low<'_>,
        books: &Books,
        length: usize,
        (channels, range): (usize, u32),
    ) -> Option<()> {
        let book = books.far.get(length)?;
        let lines = 32usize.wrapping_shl(range).wrapping_sub(6);
        let long = usize::BITS.wrapping_sub(channels.saturating_sub(1).leading_zeros());
        let finer = 5u32.wrapping_sub(shift(length));
        let mut at = 0usize;
        while at < 1usize.wrapping_shl(shift(length)) {
            let place = self.place(length, at);
            self.begin_at(length, place);
            let mut count = 0usize;
            let mut line = 1usize;
            let step = loop {
                if bits.left() == 0 {
                    return None;
                }
                let (least, more) = far(book.read(bits))?;
                let own = usize::try_from(least.wrapping_add(bits.read(more))).ok()?;
                let Some(own) = own.checked_sub(2) else {
                    break if own == 0 { 1 } else { 8 };
                };
                line = line.wrapping_add(own);
                if line.wrapping_shr(finer) > lines {
                    return None;
                }
                let part = part_of(line.wrapping_shr(finer.wrapping_add(2)));
                let all = u32::from(*self.all.get(part)?).wrapping_add(range);
                if let Some(own) = tone(bits, books, (channels, long), all) {
                    let own = placed(own, line, length);
                    *self.kept.get_mut(self.next)? = own;
                    self.next = self.next.wrapping_add(1) % KEPT;
                    count = count.wrapping_add(1) % KEPT;
                }
                line = line.wrapping_add(1);
            };
            self.begins.get_mut(length)?.get_mut(place)?.1 = count;
            at = at.wrapping_add(step);
        }
        Some(())
    }

    /// Adds the tones that are heard in a channel in a part of a frame to its waves, and turns them on to the next part.
    pub(crate) fn sound(&mut self, channel: usize, step: usize, to: &mut [f32]) {
        // (Counted from a frame before, so that nothing is less than 0.)
        let own = step.wrapping_add(STEPS - LATER);
        let last = STEPS - 1;
        for length in 0..LENGTHS {
            let by = shift(length);
            let since = own.wrapping_shl(by) % STEPS;
            let grown = since.wrapping_add(1usize.wrapping_shl(by)).wrapping_sub(1);
            let place = own.wrapping_shr(5u32.wrapping_sub(by));
            let before = self.frame.wrapping_add(last).wrapping_shl(by).wrapping_add(place);
            // Those that began before this place fade, and those that begin here grow.
            if let Some(fades) = (last - 1).checked_sub(grown) {
                self.heard(channel, (length, before.wrapping_add(last) % STEPS), fades, to);
            }
            self.heard(channel, (length, before % STEPS), grown, to);
        }
    }

    fn heard(
        &mut self,
        channel: usize,
        (length, place): (usize, usize),
        grown: usize,
        to: &mut [f32],
    ) {
        let begins = self.begins.get(length).and_then(|own| own.get(place));
        let (first, count) = begins.copied().unwrap_or_default();
        let grown = self.grows.get(grown).copied().unwrap_or(0.0);
        for at in 0..count {
            let Some(tone) = self.kept.get_mut(first.wrapping_add(at) % KEPT) else { continue };
            let Some(phase) = tone.phase.get_mut(channel) else { continue };
            let now = usize::from(*phase);
            *phase = phase.wrapping_add(tone.turn);
            let loud = tone.loud.get(channel).copied().unwrap_or(0);
            if loud == 0 {
                continue;
            }
            let loud = self.louds.get(usize::from(loud)).copied().unwrap_or(0.0) * grown;
            let of = |at: usize| self.cosines.get(at % TURN).copied().unwrap_or(0.0);
            let (cosine, sine) = (loud * of(now), loud * of(now.wrapping_add(TURN / 4)));
            let Some(near) = NEAR.get(usize::from(tone.above)) else { continue };
            // (Each wave is a quarter of a turn after the one before.)
            let turns = [-sine, cosine, sine, -cosine];
            let line = usize::from(tone.line);
            for ((own, by), at) in near.iter().zip(turns.iter().cycle()).zip(0..WAVES) {
                let wave = match line.wrapping_add(at).checked_sub(MIDDLE) {
                    Some(own) => own,
                    // Those below the first are mirrored; but not of a tone at the very lowest.
                    None if line == 0 => continue,
                    None => MIDDLE.wrapping_sub(line.wrapping_add(at)).wrapping_sub(1),
                };
                if let Some(to) = to.get_mut(wave) {
                    *to += own * by;
                }
            }
        }
    }
}

/// How loud a tone is in each channel, and its phase there as it was told; or `None` if it is not heard at all.
fn tone(
    bits: &mut Low<'_>,
    books: &Books,
    (channels, long): (usize, u32),
    all: u32,
) -> Option<Tone> {
    let main = usize::try_from(bits.read(long)).unwrap_or(0);
    let loudest = u32::from(books.loud.read(bits)).wrapping_add(all).checked_sub(2);
    let loudest = loudest.and_then(heard).unwrap_or(0);
    let phase = bits.byte(3);
    let mut own = Tone::default();
    for (at, (loud, turned)) in (0..channels).zip(own.loud.iter_mut().zip(&mut own.phase)) {
        if at == main {
            (*loud, *turned) = (loudest, phase);
        } else if bits.flag() {
            *loud = loudest.saturating_sub(books.less.read(bits));
            *turned = phase.wrapping_sub(books.turned.read(bits));
        }
    }
    (loudest > 0).then_some(own)
}

/// The number of a loudness, if it is one.
fn heard(own: u32) -> Option<u8> {
    u8::try_from(own).ok().filter(|own| usize::from(*own) < LOUDS)
}

/// Puts a tone where it is, and says what its phases are at the first part (9.6.2.3.3).
fn placed(mut own: Tone, line: usize, length: usize) -> Tone {
    /// What a tone's phase begins with, by its line and whether it is above it (9.6.2.3.3, `ph0_shift`).
    const BEGINS: [i32; 8] = [-32, 96, -96, 32, 96, -32, 32, -96];
    let finer = 5u32.wrapping_sub(shift(length));
    let whole = line.wrapping_shr(finer);
    let above = line.wrapping_sub(whole.wrapping_shl(finer)).wrapping_shl(shift(length));
    let low = |own: usize| i32::try_from(own).unwrap_or(0);
    let turn = 256i32
        .wrapping_sub(low(whole & 1).wrapping_mul(128))
        .wrapping_sub(low(above).wrapping_mul(4));
    let which = (whole & 3).wrapping_mul(2).wrapping_add(line & 1);
    let begins = BEGINS
        .get(which)
        .copied()
        .unwrap_or(0)
        .wrapping_sub(turn.wrapping_shl(finer).wrapping_sub(turn));
    for phase in &mut own.phase {
        let told = i32::from(*phase).wrapping_mul(32);
        *phase = 128i32.wrapping_sub(told).wrapping_add(begins).to_le_bytes()[0];
    }
    own.line = u8::try_from(whole).unwrap_or(0);
    own.above = u8::try_from(above).unwrap_or(0);
    own.turn = turn.to_le_bytes()[0];
    own
}

fn shift(own: usize) -> u32 {
    u32::try_from(own).unwrap_or(0)
}

/// How loud each number is (table 9-41, whose numbers are rounded and 362 times as large): half as loud again two numbers before, but for the
/// first two.
pub(crate) fn louds() -> [f32; LOUDS] {
    /// How many numbers before half of 1 is.
    const ONE: f64 = 19.5;
    /// The first of all is so much, and the second three times that.
    const LEAST: f32 = 1.0 / 2048.0;
    let mut to: [f32; LOUDS] =
        std::array::from_fn(|at| single(((f64::from(shift(at)) - ONE) / 2.0).exp2()));
    (to[0], to[1]) = (LEAST, LEAST * 3.0);
    to
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Those of the text's list (`fstAmp`), with how many bits follow.
    #[test]
    fn tones_are_so_far_apart() {
        let own = [3, 4, 5, 9, 12, 43].map(|own| far(own).unwrap());
        assert_eq!(own, [(3, 0), (4, 1), (6, 1), (16, 2), (28, 3), (7164, 10)]);
        assert_eq!(far(44), None);
    }

    #[test]
    fn an_octave_shares_a_loudness() {
        assert_eq!([0, 1, 2, 3, 4, 7, 8, 15, 16, 31].map(part_of), [0, 1, 2, 2, 3, 3, 4, 4, 5, 5]);
    }

    /// Some of table 9-41, by the first that is not rounded.
    #[test]
    fn loudness_is_by_halves() {
        let own = louds();
        for (at, told) in [(8, 4.75f32), (16, 76.0), (30, 9728.0), (46, 2_490_368.0)] {
            assert!((own[at] / own[20] * 304.0 / told - 1.0).abs() < 1e-4, "{at}");
        }
    }
}
