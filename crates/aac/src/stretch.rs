//! High sounds of USAC that are low ones stretched (ISO/IEC 23003-3, 7.5.4, the "harmonic transposer" of a bank of bands): each tone comes back at
//! two, three and four times its height, so that high tones are where an instrument has them. A few low bands are made sound again, with as few
//! samples as they need, and heard by a bank of bands half as wide; products of its values are the high ones.

use crate::bands::{CROSSES, Crosses};
use crate::banks::{BANDS, Banks, Slot};
use crate::transform::{Pair, real, single, times, turn};
use crate::{OutOfMemory, grow};

/// Low bands that are made sound, at the most.
const MOST: usize = 20;
/// Values that a window's part has for each of its bands: ten of them make a window.
const PARTS: usize = 10;
/// Values of narrow bands around the one that others are multiplied with, on both sides.
const AROUND: usize = 6;
/// So many of the last frame are still needed.
const BEFORE: usize = 2 * AROUND;
/// How many values of high bands later than its first one a product goes, at the most.
const AFTER: usize = 12;
/// From which low band on they are made sound, by the first high band.
const STARTS: [u8; 33] = [
    0, 0, 0, 0, 0, 0, 0, 2, 2, 2, 4, 4, 4, 4, 4, 6, 6, 6, 8, 8, 8, 8, 8, 10, 10, 10, 12, 12, 12,
    12, 12, 12, 12,
];
/// How strong products of two are, for each value: they are ten.
const TWICE: f32 = 0.333_333_33;
/// The same of three, which are eight.
const THRICE: f32 = 0.471_404_5;
/// The same of four, which are six.
const FOURFOLD: f32 = 0.666_666_7;
/// How strong products of two different bands are, by how many times higher they are: two, three, four.
const CROSSED: [f32; 3] = [1.666_666_7, 1.885_6, 2.0];
/// What makes a value between two others of them.
const BETWEEN: f32 = 0.398_403_34;
/// So little that it counts only where there would be nothing.
const LITTLE: f64 = 1e-17;

/// One channel's stretching.
#[derive(Clone, Debug)]
pub(crate) struct Stretch {
    /// Values of a frame.
    frame: usize,
    /// Low bands that are made sound: from which on, and how many.
    from: usize,
    count: usize,
    /// How they are turned before, and high ones after.
    before: [Pair; MOST],
    after: [Pair; BANDS],
    /// Sums of so many cosines each, for all numbers that sound is made of; and cosines and sines that narrow bands are.
    speaking: Vec<f32>,
    hearing: Vec<Pair>,
    /// The windows of both, for the most bands.
    window: [f32; PARTS * MOST],
    narrow: [f32; 2 * PARTS * MOST],
    /// The last numbers that sound is made of, for each time; and the sound.
    numbers: Vec<[f32; 2 * MOST]>,
    sound: Vec<f32>,
    /// Values of narrow bands, and of high ones, which are added up for the next frame too.
    ears: Vec<Slot>,
    made: Vec<Slot>,
    at: usize,
}

/// Values as strong as a root of what they were.
fn rooted(own: Pair, root: Root) -> Pair {
    let all = f64::from(own.0) * f64::from(own.0) + f64::from(own.1) * f64::from(own.1) + LITTLE;
    let by = match root {
        Root::Second => all.sqrt().sqrt(),
        Root::Third => all.cbrt(),
        Root::Fourth => {
            let half = all.sqrt().sqrt();
            half * half.sqrt()
        }
    };
    let by = single(1.0 / by);
    (own.0 * by, own.1 * by)
}

/// Which root.
#[derive(Clone, Copy, Debug)]
enum Root {
    Second,
    Third,
    Fourth,
}

fn add(to: &mut [Slot], (row, band): (usize, usize), own: Pair, by: f32) {
    if let Some(to) = to.get_mut(row).and_then(|row| row.get_mut(band)) {
        *to = (to.0 + own.0 * by, to.1 + own.1 * by);
    }
}

fn get(from: &[Slot], row: usize, band: usize) -> Pair {
    from.get(row).and_then(|row| row.get(band)).copied().unwrap_or_default()
}

/// The value of a band between a time and the next one.
fn between(from: &[Slot], row: usize, band: usize) -> Pair {
    let by = match band.wrapping_add(1) & 3 {
        0 => (BETWEEN, BETWEEN),
        1 => (BETWEEN, -BETWEEN),
        2 => (-BETWEEN, -BETWEEN),
        _ => (-BETWEEN, BETWEEN),
    };
    let one = times(get(from, row, band), (by.0, -by.1));
    let next = times(get(from, row.wrapping_add(1), band), by);
    (one.0 + next.0, one.1 + next.1)
}

fn power(own: Pair) -> f32 {
    own.0 * own.0 + own.1 * own.1
}

/// So many of the same multiplied.
fn product(own: Pair, count: usize) -> Pair {
    (1..count).fold(own, |all, _| times(all, own))
}

impl Stretch {
    /// That of a sound with so many values of a band in each frame.
    pub(crate) fn new(frame: usize) -> Result<Self, OutOfMemory> {
        let mut own = Self {
            frame,
            from: 0,
            count: 0,
            before: [(0.0, 0.0); MOST],
            // (127/512 of a turn, and for each band 129/256 less.)
            after: std::array::from_fn(|at| turn(127.0 / 512.0 - real(at) * 129.0 / 256.0)),
            speaking: Vec::new(),
            hearing: Vec::new(),
            window: [0.0; PARTS * MOST],
            narrow: [0.0; 2 * PARTS * MOST],
            numbers: Vec::new(),
            sound: Vec::new(),
            ears: Vec::new(),
            made: Vec::new(),
            at: 0,
        };
        grow(&mut own.speaking, 2 * MOST * MOST, 0.0)?;
        grow(&mut own.hearing, (2 * MOST + 1) * 2 * MOST, (0.0, 0.0))?;
        grow(&mut own.numbers, frame.saturating_add(PARTS - 1), [0.0; 2 * MOST])?;
        let sound = frame.saturating_add(2 * PARTS).saturating_mul(MOST);
        grow(&mut own.sound, sound, 0.0)?;
        grow(&mut own.ears, frame.wrapping_shr(1).saturating_add(BEFORE), [(0.0, 0.0); BANDS])?;
        grow(&mut own.made, frame.saturating_add(AFTER), [(0.0, 0.0); BANDS])?;
        Ok(own)
    }

    pub(crate) fn reset(&mut self) {
        self.quiet();
        self.ears.fill([(0.0, 0.0); BANDS]);
        self.made.fill([(0.0, 0.0); BANDS]);
    }

    /// Forgets the sound that is made of low bands.
    fn quiet(&mut self) {
        self.numbers.fill([0.0; 2 * MOST]);
        self.sound.fill(0.0);
        self.at = 0;
    }

    /// High sounds begin at another band.
    pub(crate) fn start(&mut self, banks: &Banks, first: usize) {
        let first = first.min(STARTS.len().saturating_sub(1));
        let count = first.saturating_add(4).wrapping_shr(3).saturating_add(1).saturating_mul(4);
        self.count = count.min(MOST).min(banks.low);
        let from = STARTS.get(first).copied().map_or(0, usize::from);
        self.from = from.min(banks.low.saturating_sub(self.count));
        let (count, wide) = (self.count, real(self.count.max(1)));
        // (191/512 of a turn, and for each band 1/256 less, and for each after the first a quarter less.)
        for (at, to) in (0..count).zip(&mut self.before) {
            let band = real(self.from.saturating_add(at));
            *to = turn(-(191.0 / 512.0 - band / 256.0 - real(at) / 4.0));
        }
        for (at, to) in (0..BANDS).zip(self.speaking.chunks_exact_mut(count.max(1))) {
            for (band, to) in (0..BANDS).zip(to) {
                let place = (real(at) - wide / 2.0) * (real(band) + 0.5) / (2.0 * wide);
                *to = single(f64::from(turn(place).0) / wide);
            }
        }
        for (at, to) in
            (0..2 * BANDS).zip(self.hearing.chunks_exact_mut(count.max(1).wrapping_mul(2)))
        {
            for (band, to) in (0..BANDS).zip(to) {
                *to = turn((real(at) - 2.0 * wide) * (real(band) + 0.5) / (4.0 * wide));
            }
        }
        banks.window(count.saturating_mul(PARTS), &mut self.window);
        banks.window(count.saturating_mul(2 * PARTS), &mut self.narrow);
        self.quiet();
    }

    /// Hears the next values of low bands: a frame of them, before [`Self::make`].
    pub(crate) fn hear(&mut self, row: &Slot) {
        let count = self.count.max(1);
        let place = self.at.saturating_add(PARTS - 1);
        let mut own = [0.0f32; 2 * MOST];
        let lows = row.iter().skip(self.from).zip(&self.before).take(count);
        let mut parts = [0.0f32; MOST];
        for (to, (low, by)) in parts.iter_mut().zip(lows) {
            *to = times(*low, *by).0;
        }
        for (to, cosines) in
            own.iter_mut().zip(self.speaking.chunks_exact(count)).take(count.wrapping_mul(2))
        {
            *to = cosines.iter().zip(&parts).fold(0.0, |all, (one, other)| all + one * other);
        }
        if let Some(to) = self.numbers.get_mut(place) {
            *to = own;
        }
        // (Of each two times the first half of the newer and the second of the older one.)
        let start = self.at.saturating_add(2 * PARTS).saturating_mul(count);
        let to = self.sound.get_mut(start..start.saturating_add(count)).unwrap_or_default();
        to.fill(0.0);
        for (back, window) in (0..PARTS).zip(self.window.chunks_exact(count)) {
            let from = self.numbers.get(place.saturating_sub(back)).unwrap_or(&own);
            let half = if back & 1 == 0 { 0 } else { count };
            for ((to, own), by) in to.iter_mut().zip(from.iter().skip(half)).zip(window) {
                *to += own * by;
            }
        }
        self.at = self.at.saturating_add(1);
    }

    /// Makes narrow bands of the sound.
    fn listen(&mut self) {
        let count = self.count.max(1);
        let two = count.saturating_mul(2);
        for (at, row) in (0..BANDS).zip(self.ears.iter_mut().skip(BEFORE)) {
            // (Up to one sample after those of the first of two times.)
            let end = two.saturating_mul(at).saturating_add(two.wrapping_mul(PARTS));
            let end = end.saturating_add(count).saturating_add(1);
            let start = end.saturating_sub(two.wrapping_mul(PARTS));
            let own = self.sound.get(start..end).unwrap_or_default();
            let mut sums = [0.0f32; 4 * MOST];
            let mut place = 0usize;
            for (own, by) in own.iter().rev().zip(&self.narrow) {
                if let Some(to) = sums.get_mut(place) {
                    *to += own * by;
                }
                place = place.wrapping_add(1);
                if place >= two.wrapping_mul(2) {
                    place = 0;
                }
            }
            let mut to = [(0.0f32, 0.0f32); 2 * MOST];
            let other = |at: usize| {
                let own = two.wrapping_mul(2).checked_sub(at).filter(|own| *own != at);
                own.and_then(|own| sums.get(own)).copied().unwrap_or(0.0)
            };
            for ((at, own), turns) in (0..=two).zip(&sums).zip(self.hearing.chunks_exact(two)) {
                let (even, odd) = (own + other(at), own - other(at));
                for (to, by) in to.iter_mut().zip(turns) {
                    *to = (to.0 + even * by.0, to.1 + odd * by.1);
                }
            }
            row.fill((0.0, 0.0));
            let from = self.from.saturating_mul(2);
            for (to, own) in row.iter_mut().skip(from).zip(to).take(two) {
                *to = own;
            }
        }
    }

    /// Makes a frame's high bands, for the `rows` that they go to. There may be a tone whose multiples all others are: `pitch` is how high it
    /// is, in parts of a band.
    pub(crate) fn make(&mut self, crosses: &Crosses, pitch: Option<(u8, u8)>, rows: &mut [Slot]) {
        self.listen();
        let all = &crosses.all;
        for ((low, high), kind) in all.iter().zip(all.iter().skip(1)).zip(2..=4usize) {
            if kind > crosses.most {
                break;
            }
            for band in usize::from(*low)..usize::from(*high) {
                for at in 0..self.frame.wrapping_shr(1) {
                    match kind {
                        2 => self.twice(at, band),
                        3 => self.thrice(at, band),
                        _ => self.fourfold(at, band),
                    }
                    if let Some(pitch) = pitch {
                        self.cross((at, band), kind, pitch);
                    }
                }
            }
        }
        for (to, own) in rows.iter_mut().zip(&self.made) {
            for ((to, own), by) in to.iter_mut().zip(own).zip(&self.after) {
                *to = times(*own, *by);
            }
        }
        self.next();
    }

    /// The next frame goes on from this one.
    pub(crate) fn next(&mut self) {
        Self::pass(&mut self.made, self.frame, [(0.0, 0.0); BANDS]);
        Self::pass(&mut self.ears, self.frame.wrapping_shr(1), [(0.0, 0.0); BANDS]);
        Self::pass(&mut self.numbers, self.frame, [0.0; 2 * MOST]);
        Self::pass(&mut self.sound, self.frame.saturating_mul(self.count), 0.0);
        self.at = 0;
    }

    /// Moves what is after so many to the beginning; `none` is what comes after it.
    fn pass<T: Copy>(all: &mut [T], count: usize, none: T) {
        let size = all.len();
        all.copy_within(count.min(size).., 0);
        all.iter_mut().skip(size.saturating_sub(count)).for_each(|own| *own = none);
    }

    fn twice(&mut self, at: usize, band: usize) {
        let middle = rooted(get(&self.ears, at.saturating_add(AROUND), band), Root::Second);
        for by in 0..10usize {
            let own = get(&self.ears, at.saturating_add(by).saturating_add(1), band);
            let own = times(rooted(own, Root::Second), middle);
            let row = at.saturating_mul(2).saturating_add(by).saturating_add(1);
            add(&mut self.made, (row, band), own, TWICE);
        }
    }

    fn thrice(&mut self, at: usize, band: usize) {
        let low = band.saturating_mul(2).checked_div(3).unwrap_or(0);
        let of = |band: usize| -> [Pair; 8] {
            std::array::from_fn(|by| {
                // (Every one and a half times.)
                let row = at.saturating_add(by.saturating_mul(3).wrapping_shr(1));
                let own = if by & 1 == 0 {
                    get(&self.ears, row, band)
                } else {
                    between(&self.ears, row, band)
                };
                rooted(own, Root::Third)
            })
        };
        let one = of(low);
        let is_between = band.saturating_mul(2).saturating_sub(low.saturating_mul(3)) == 2;
        let (own, by) = if is_between {
            // (It is between two narrow ones: each is multiplied with the other's middle.)
            let other = of(low.saturating_add(1));
            let (first, second) = (product(one[4], 2), product(other[4], 2));
            let own: [Pair; 8] = std::array::from_fn(|at| {
                let get = |own: &[Pair; 8]| own.get(at).copied().unwrap_or_default();
                let (one, other) = (times(get(&one), second), times(get(&other), first));
                (one.0 + other.0, one.1 + other.1)
            });
            (own, THRICE / 2.0)
        } else {
            (one.map(|own| times(own, product(one[4], 2))), THRICE)
        };
        let first = at.saturating_mul(2).saturating_add(2);
        for (at, own) in (0..own.len()).zip(own) {
            add(&mut self.made, (first.saturating_add(at), band), own, by);
        }
    }

    fn fourfold(&mut self, at: usize, band: usize) {
        let low = band.wrapping_shr(1);
        let near = if band & 1 == 1 { low.saturating_add(1) } else { low.saturating_sub(1) };
        let middle = rooted(get(&self.ears, at.saturating_add(AROUND), low), Root::Fourth);
        let middle = product(middle, 3);
        for by in 0..6usize {
            let own = get(&self.ears, at.saturating_add(by.saturating_mul(2)), near);
            let own = times(rooted(own, Root::Fourth), middle);
            let row = at.saturating_mul(2).saturating_add(by).saturating_add(3);
            add(&mut self.made, (row, band), own, FOURFOLD);
        }
    }

    /// Adds the product of two bands that are a tone of the instrument apart, if both are louder than the one between them.
    fn cross(&mut self, (at, band): (usize, usize), kind: usize, (pitch, parts): (u8, u8)) {
        let now = at.saturating_add(AROUND);
        let own = band.saturating_mul(2).checked_div(kind).unwrap_or(0);
        let mut best = (power(get(&self.ears, now, own)), None);
        // (In parts of a band: `part` of the `kind` are the upper of the two.)
        let (pitch, parts) = (usize::from(pitch), usize::from(parts));
        let middle = band.saturating_mul(2).saturating_add(1).saturating_mul(parts);
        let whole = parts.saturating_mul(kind);
        for part in 1..kind {
            let rest = kind.saturating_sub(part);
            let low = middle.saturating_add(whole).checked_sub(part.saturating_mul(pitch));
            // (Less than one band below the first is the first, too.)
            let Some(low) = low.filter(|own| *own > 0) else { continue };
            let low = low.checked_div(whole).unwrap_or(0).saturating_sub(1);
            let high = middle.saturating_add(rest.saturating_mul(pitch));
            let high = high.checked_div(whole).unwrap_or(0);
            if high >= BANDS {
                continue;
            }
            let both = power(get(&self.ears, now, low)).min(power(get(&self.ears, now, high)));
            if both > best.0 {
                best = (both, Some((part, low, high)));
            }
        }
        let Some((part, low, high)) = best.1 else { return };
        let rest = kind.saturating_sub(part);
        // (The one that is taken more often stays where it is, and the other one moves in time.)
        let (still, moving, often, seldom) =
            if part <= rest { (low, high, rest, part) } else { (high, low, part, rest) };
        let (root, before) = match (kind, seldom) {
            (2, _) => (Root::Second, get(&self.ears, now.saturating_sub(1), moving)),
            (3, _) => (Root::Third, between(&self.ears, now.saturating_sub(2), moving)),
            (_, 1) => (Root::Fourth, get(&self.ears, now.saturating_sub(2), moving)),
            _ => (Root::Fourth, get(&self.ears, now.saturating_sub(1), moving)),
        };
        let still = product(rooted(get(&self.ears, now, still), root), often);
        let angle = real(pitch) / real(parts.max(1)) * real(often) / 4.0;
        let angle = if part <= rest { angle } else { -angle };
        let before = times(product(rooted(before, root), seldom), still);
        let after = product(rooted(get(&self.ears, now, moving), root), seldom);
        let by = kind.checked_sub(2).and_then(|at| CROSSED.get(at)).copied().unwrap_or(0.0);
        let row = at.saturating_mul(2).saturating_add(AROUND - 1);
        add(&mut self.made, (row, band), times(before, turn(angle)), by);
        add(&mut self.made, (row.saturating_add(1), band), times(after, still), by);
    }
}

/// Copies bands of the last products to those above them, for which there are none.
pub(crate) fn repeat(crosses: &Crosses, rows: &mut [Slot]) {
    let get = |at: usize| crosses.all.get(at).copied().map_or(0, usize::from);
    let count = crosses
        .all
        .iter()
        .skip(1)
        .filter(|own| **own != 0)
        .fold(0usize, |all, _| all.saturating_add(1));
    let top = get(crosses.most.saturating_sub(1));
    let source = top.saturating_sub(get(crosses.most.saturating_sub(2)));
    for patch in crosses.most.saturating_sub(1)..count.min(CROSSES) {
        let end = get(patch.saturating_add(1)).min(BANDS);
        let mut to = get(patch);
        while to < end {
            let mut bands = source.min(end.saturating_sub(to));
            let mut from = top.saturating_sub(1);
            // (Even ones to even ones.)
            if to.wrapping_add(bands).wrapping_sub(1) & 1 != from & 1 {
                if bands == source {
                    bands = bands.saturating_sub(1);
                } else {
                    from = from.saturating_sub(1);
                }
            }
            if bands == 0 {
                break;
            }
            to = to.saturating_add(bands);
            for row in rows.iter_mut() {
                for back in 1..=bands {
                    let own = from.saturating_add(1).checked_sub(back).and_then(|at| row.get(at));
                    let own = own.copied().unwrap_or_default();
                    if let Some(to) = to.checked_sub(back).and_then(|at| row.get_mut(at)) {
                        *to = own;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Crosses, Stretch};
    use crate::banks::{BANDS, Banks, Ear};
    use std::f64::consts::PI;

    /// Low bands, and as many rows are in a frame.
    const LOW: usize = 32;
    /// Two tones, in halves of a band: no more than a pitch apart, and between them it is silent.
    const TONES: [f64; 2] = [15.6, 19.1];
    /// How far the turn from one time to the next may be from that of a tone, in radians. Seen: 0.002, and 0.062 where one is taken three times.
    const FAR: f64 = 0.08;

    /// All products of the two tones are tones: of twice, three and four times, with either of them taken more often, or both as often.
    #[test]
    fn products_of_tones_are_tones() {
        let banks = Banks::new(LOW).unwrap();
        let crosses = Crosses { all: [12, 24, 30, 40, 0, 0], most: 4 };
        // (3.5 halves of a band, in parts as both rates have them.)
        for pitch in [(42, 12), (84, 24)] {
            let mut stretch = Stretch::new(LOW).unwrap();
            stretch.start(&banks, 12);
            let mut ear = Ear::NEW;
            let mut rows = vec![[(0.0f32, 0.0f32); BANDS]; LOW];
            for frame in 0..4u32 {
                for row in 0..32u32 {
                    let sound: [f32; LOW] = std::array::from_fn(|at| {
                        let at = f64::from(frame * 1024 + row * 32 + u32::try_from(at).unwrap());
                        let own = TONES.map(|own| (PI * own / 64.0 * at).cos());
                        crate::transform::single(own[0] + own[1]) * 1000.0
                    });
                    let mut own = [(0.0, 0.0); BANDS];
                    ear.hear(&banks, &sound, &mut own);
                    stretch.hear(&own);
                }
                stretch.make(&crosses, Some(pitch), &mut rows);
            }
            for (band, [one, two]) in
                [(17, [1.0, 1.0]), (25, [2.0, 1.0]), (34, [2.0, 2.0]), (36, [1.0, 3.0])]
            {
                let turn = PI * (one * TONES[0] + two * TONES[1]) / 2.0;
                for pair in rows.windows(2) {
                    let [(a, b), (c, d)] = [pair[0][band], pair[1][band]]
                        .map(|own| (f64::from(own.0), f64::from(own.1)));
                    let own = (d * a - c * b).atan2(c * a + d * b);
                    let far = (own - turn).sin().abs().max(1.0 - (own - turn).cos());
                    assert!(far < FAR, "{band} {pitch:?}: {far}");
                }
            }
        }
    }
}
