//! The other half of the sound: 32 bands, as those of MPEG's first layers. Every band has 128 numbers a packet, which are written, or noise as loud as the
//! packet says.

use crate::bits::Bits;
use crate::tables::{COARSE, FINE, FIRSTS, LINES, MIDDLE, RUNS, STEPS, TURNS};
use crate::tones::level;

/// Bands that can have sound; two more never have.
pub(crate) const BANDS: usize = 30;
/// Numbers of a band in a packet.
pub(crate) const TIMES: usize = 128;
/// Half as many: those of one level.
const LEVELS: usize = TIMES / 2;
/// Parts of a packet that levels are told of.
const EIGHTHS: usize = 8;
/// Entries of levels at the most: the first stands in the part of finer ones.
const ENTRIES: usize = 10;

/// The band at which each entry is alone. Those between two have some of both, and those behind the last one less and less, to none at 30. They hang on how many
/// bits a second there are: less than 8001, less than 16000, or more.
const CORNERS: [&[u8]; 3] =
    [&[0, 2, 7, 21], &[0, 1, 2, 5, 8, 15, 24], &[0, 1, 2, 3, 5, 6, 9, 13, 18, 24]];
/// The bands just before a corner that have all of its entry nevertheless, behind how many corners there are.
const EARLY: [(usize, u8); 2] = [(4, 1), (10, 4)];
/// How many entries of each a packet has, where there are 8, 16 or 30 bands.
const COUNTS: [[usize; 3]; 3] = [[3, 4, 4], [5, 6, 7], [6, 8, 10]];
/// The band behind the last, where nothing is heard.
const NONE: u8 = 30;

/// How loud the noise of each band is; from the seventh on it is 1. The lowest two have none.
const NOISE: [f32; 6] = [0.0, 0.0, 0.3, 0.4, 0.5, 0.7];
/// Numbers of noise: those of all bands of a packet of one channel, and what a band can need beyond them.
const NOISES: usize = 4096;
/// Those after which it begins again, with the next band.
const ROUND: usize = BANDS * TIMES;

/// How the numbers of a band are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Each as how far it is from the last.
    Step,
    /// One of eight.
    Eight,
    /// Three together, one of five each.
    Five,
    /// Five together, one of three each.
    Three,
    /// Only its sign, with some noise.
    Sign,
}

/// How many bands each kind has, from the lowest on, by how many bits there are for a channel. (There are five classes, but the first two are the same.)
const KINDS: [[u8; 5]; 5] =
    [[1, 1, 2, 4, 22], [1, 1, 2, 4, 22], [1, 3, 2, 6, 18], [2, 2, 4, 14, 8], [2, 6, 12, 10, 0]];

/// What numbers of a kind of eight are.
const EIGHT: [f32; 8] = [-1.0, -0.625, -7.0 / 24.0, 0.0, 0.25, 0.5, 0.75, 1.0];
/// How far a number is from the last one.
const STEP: [f32; 10] =
    [-1.0, -0.609_474, -1.0 / 3.0, -0.138_07, 0.0, 0.138_07, 1.0 / 3.0, 0.609_474, 1.0, 0.0];
/// How far from 0 one of three is: in a band that channels have for themselves, and in one that they share.
const THREE: [f32; 2] = [0.92, 0.89];
/// How far from 0 a sign alone is, and how much of the noise is taken off.
const SIGN: (f32, f32) = (0.81, 9.0 / 40.0);

/// What is the same for all packets.
#[derive(Clone, Debug)]
pub(crate) struct Tables {
    noise: [f32; NOISES],
    /// How much of each entry a band has, in parts of 256.
    shares: [[u16; ENTRIES]; BANDS],
    entries: usize,
    bands: usize,
    kinds: [Kind; BANDS],
}

/// The random numbers that all the noise comes from, from -1 to 1: those of the `rand` of old compilers of C, which begins at 0.
fn random() -> impl Iterator<Item = f32> {
    /// What the last number is multiplied with, and what is added.
    const BY: u32 = 214_013;
    /// See there.
    const MORE: u32 = 2_531_011;
    let mut own = 0u32;
    core::iter::repeat_with(move || {
        own = own.wrapping_mul(BY).wrapping_add(MORE);
        let high = u16::try_from(own.wrapping_shr(16) & 0x7fff).unwrap_or(0);
        f32::from(high) / 16384.0 - 1.0
    })
}

impl Tables {
    /// For sound of so many bits a second, bands (8, 16 or 30) and channels.
    pub(crate) fn new(rate: u32, bands: usize, channels: usize) -> Self {
        /// All noise is this much louder.
        const LOUDER: f32 = 1.3;
        let mut noise = [0.0; NOISES];
        for (to, own) in noise.iter_mut().zip(random()) {
            *to = own * LOUDER;
        }
        let (corners, [few, some, all]) = match rate {
            0..=8000 => (CORNERS[0], COUNTS[0]),
            8001..=15_999 => (CORNERS[1], COUNTS[1]),
            _ => (CORNERS[2], COUNTS[2]),
        };
        let entries = match bands {
            0..=8 => few,
            9..=16 => some,
            _ => all,
        };
        let mut shares = [[0; ENTRIES]; BANDS];
        for (own, band) in shares.iter_mut().zip(0u8..) {
            *own = share(corners, band);
        }

        // Thousands of bits a second from which on there are more than plain numbers.
        let plain: u32 = match (bands, channels) {
            (0..=8, 1) => 40,
            (0..=8, _) => 48,
            (9..=16, 1) => 56,
            (9..=16, _) => 72,
            (_, 1) => 80,
            _ => 100,
        };
        let class = [1000, 1440, 1760, 2240].iter().filter(|by| plain.wrapping_mul(**by) < rate);
        let counts = KINDS.get(class.count()).copied().unwrap_or(KINDS[0]);
        let mut kinds = [Kind::Sign; BANDS];
        let all = [Kind::Step, Kind::Eight, Kind::Five, Kind::Three, Kind::Sign];
        let row = all.iter().zip(counts).flat_map(|(own, n)| core::iter::repeat_n(*own, n.into()));
        for (to, own) in kinds.iter_mut().zip(row) {
            *to = own;
        }
        Self { noise, shares, entries, bands, kinds }
    }
}

/// How much of each entry a band has.
fn share(corners: &[u8], band: u8) -> [u16; ENTRIES] {
    let band = if EARLY.contains(&(corners.len(), band)) { band.saturating_add(1) } else { band };
    let mut own = [0u16; ENTRIES];
    let ends = corners.iter().skip(1).chain(core::iter::once(&NONE));
    let mut rest = 0;
    for ((to, from), end) in own.iter_mut().zip(corners).zip(ends) {
        *to = rest;
        rest = 0;
        if (*from..*end).contains(&band) {
            let long = u16::from(end.saturating_sub(*from)).max(1);
            let past = u16::from(band.saturating_sub(*from));
            // (To the nearest.)
            let twice = past.saturating_mul(512).checked_div(long).unwrap_or(0);
            rest = twice.saturating_add(1) / 2;
            *to = 256u16.saturating_sub(rest);
        }
    }
    own
}

/// All of a channel's bands.
#[derive(Clone, Debug)]
pub(crate) struct Side {
    levels: Levels,
    /// How loud they are in this packet, and what they have.
    loud: [[f32; LEVELS]; BANDS],
    pub(crate) sound: [[f32; TIMES]; BANDS],
}

impl Side {
    /// Before all packets.
    pub(crate) const NEW: Self =
        Self { levels: Levels::NEW, loud: [[0.0; LEVELS]; BANDS], sound: [[0.0; TIMES]; BANDS] };

    /// A packet begins: until it says something else, entries are as they were in the middle, and a little less.
    pub(crate) fn begin(&mut self, tables: &Tables) {
        self.levels.begin(tables);
    }

    /// All that tells how loud bands are was read. What they have comes next.
    pub(crate) fn told(&mut self, tables: &Tables) {
        self.levels.loud(tables, &mut self.loud);
        self.sound = [[0.0; TIMES]; BANDS];
    }
}

/// What a channel keeps from packet to packet, and what a packet says of how loud it is.
#[derive(Clone, Debug)]
struct Levels {
    /// Entries, eight times a packet.
    entries: [[i8; EIGHTHS]; ENTRIES],
    /// How much less loud: by 64 times, for the bands from the fifth on in eights; by eighths, for each; and for all of a packet.
    fine: [[i8; LEVELS]; 3],
    middle: [[i8; EIGHTHS]; BANDS],
    coarse: [i8; BANDS],
}

/// A number of a code less another.
fn less(own: u8, by: i8) -> i8 {
    own.cast_signed().wrapping_sub(by)
}

/// Reads an entry: a level, and how it goes on over the eighths of a packet. Tells whether it was whole.
fn entry(bits: &mut Bits<'_>, to: &mut [i8; EIGHTHS], least: usize) -> bool {
    if bits.left() < least {
        return false;
    }
    let mut now = i32::from(bits.code(FIRSTS));
    let byte = |own: i32| {
        let [own, ..] = own.to_le_bytes();
        own.cast_signed()
    };
    let mut left = to.iter_mut();
    if let Some(to) = left.next() {
        *to = byte(now);
    }
    while left.len() > 0 {
        if bits.left() < least {
            return false;
        }
        let run = bits.code(RUNS).saturating_add(1);
        if usize::from(run) > left.len() || bits.left() < least {
            // (The bits of the turn are read all the same, but nothing comes of them.)
            return false;
        }
        let turn = i32::from(bits.code(TURNS));
        let turn =
            if turn & 1 == 1 { (turn / 2).wrapping_add(1) } else { (turn / 2).wrapping_neg() };
        for (at, to) in (1..=i32::from(run)).zip(left.by_ref()) {
            let part = turn.wrapping_mul(at).checked_div(run.into()).unwrap_or(0);
            *to = byte(now.wrapping_add(part));
        }
        now = now.wrapping_add(turn);
    }
    true
}

impl Levels {
    /// As silent as it begins.
    const NEW: Self = Self {
        entries: [[0; EIGHTHS]; ENTRIES],
        fine: [[0; LEVELS]; 3],
        middle: [[0; EIGHTHS]; BANDS],
        coarse: [0; BANDS],
    };

    fn begin(&mut self, tables: &Tables) {
        for own in self.entries.iter_mut().take(tables.entries) {
            let sum = own.iter().fold(0i16, |sum, own| sum.wrapping_add((*own).into())) / 8;
            let sum = if sum > 0 { sum.wrapping_sub(1) } else { sum };
            own.fill(i8::try_from(sum).unwrap_or(0));
        }
        self.fine = [[0; LEVELS]; 3];
        self.middle = [[0; EIGHTHS]; BANDS];
        self.coarse = [0; BANDS];
    }

    /// How loud each band is.
    fn loud(&self, tables: &Tables, loud: &mut [[f32; LEVELS]; BANDS]) {
        let rows = tables.shares.iter().zip(&self.middle).zip(&self.coarse).zip(0usize..BANDS);
        for ((((shares, middle), coarse), band), to) in rows.zip(loud).take(tables.bands) {
            let fine = match band {
                0..=3 => None,
                4..=23 => self.fine.get(band / 8),
                _ => self.fine.get(2),
            };
            for ((to, at), middle) in
                to.as_chunks_mut::<8>().0.iter_mut().zip(0usize..8).zip(middle)
            {
                let mut own = 0i32;
                for (entry, share) in self.entries.iter().zip(shares) {
                    let entry = entry.get(at).copied().unwrap_or(0);
                    own = own.wrapping_add(i32::from(entry).wrapping_mul((*share).into()));
                }
                // (Below 0 it is rounded otherwise: QuickTime's sums do so.)
                let own = if own < 0 { own.wrapping_add(255) } else { own };
                let [own, ..] = own.wrapping_div(256).to_le_bytes();
                let own = i32::from(own.cast_signed())
                    .wrapping_sub((*middle).into())
                    .wrapping_sub((*coarse).into());
                let fine =
                    fine.and_then(|own| own.as_chunks::<8>().0.get(at)).copied().unwrap_or([0; 8]);
                for (to, fine) in to.iter_mut().zip(fine) {
                    let own = own.wrapping_sub(fine.into());
                    *to = u8::try_from(own & 63)
                        .map_or(0.0, |low| if own < 0 { 0.0 } else { level(low) });
                }
            }
        }
    }
}

/// Part 9: the entries, but for the first. False if they are not what they were.
pub(crate) fn entries(tables: &Tables, sides: &mut [Side], bits: &mut Bits<'_>) -> bool {
    for at in 1..tables.entries {
        for own in sides.iter_mut() {
            let Some(to) = own.levels.entries.get_mut(at) else { return false };
            if !entry(bits, to, 0) {
                return false;
            }
        }
    }
    for own in sides {
        own.levels.entries[0] = [0; EIGHTHS];
    }
    true
}

/// Bits that must be left where one of the finer codes is to be read.
const ENOUGH: usize = 16;

/// Part 10: the first entry, and how much less loud than all entries say the parts of it are.
pub(crate) fn finer(tables: &Tables, sides: &mut [Side], bits: &mut Bits<'_>) {
    for own in sides.iter_mut() {
        let _is_whole = entry(bits, &mut own.levels.entries[0], ENOUGH);
        if bits.left() < ENOUGH {
            own.levels.entries[0] = [0; EIGHTHS];
            break;
        }
    }
    let rows = match tables.bands {
        0..=8 => 1,
        9..=16 => 2,
        _ => 3,
    };
    for at in 0..rows {
        for own in sides.iter_mut() {
            let Some(own) = own.levels.fine.get_mut(at) else { continue };
            for own in own.as_chunks_mut::<8>().0 {
                if bits.left() < 1 {
                    break;
                }
                if bits.flag() {
                    for to in own {
                        if bits.left() < ENOUGH {
                            break;
                        }
                        *to = bits.code(FINE).cast_signed();
                    }
                }
            }
        }
    }
    // The bands from the fifth on; from the 25th on there is one number for a band, and it is less by 16.
    for band in 4..tables.bands {
        for Side { levels: own, .. } in sides.iter_mut() {
            if bits.left() < ENOUGH {
                break;
            }
            let number = bits.code(COARSE);
            let (Some(to), Some(middle)) = (own.coarse.get_mut(band), own.middle.get_mut(band))
            else {
                continue;
            };
            if band > 23 {
                *to = less(number, 16);
            } else {
                *to = number.cast_signed();
                middle.fill(-16);
            }
        }
    }
    for band in 4..tables.bands.saturating_sub(1) {
        for own in sides.iter_mut() {
            let Some(own) = own.levels.middle.get_mut(band) else { continue };
            for to in own {
                if bits.left() < ENOUGH {
                    break;
                }
                *to = less(bits.code(MIDDLE), 32);
            }
        }
    }
    // (Those of the last bands are read, but not heard.)
    for own in sides {
        own.levels.middle.iter_mut().skip(24).for_each(|own| *own = [0; EIGHTHS]);
    }
}

/// Where the noise is, and what goes on from band to band and from packet to packet.
#[derive(Clone, Debug)]
pub(crate) struct Lines {
    noise: usize,
    /// Kinds of bands are only known after a packet said that it has some.
    is_told: bool,
}

/// Something is not as it can be.
pub(crate) struct Broken;

/// The state in which numbers of one kind are read.
struct Reading<'a, 'b> {
    tables: &'a Tables,
    bits: &'a mut Bits<'b>,
    /// How loud the noise of the band is, and where in all of it.
    noise: f32,
    at: usize,
    /// The band, counted from 1, and what is added to the place of a number by its channel.
    band: usize,
    side: usize,
    is_shared: bool,
    /// (Two kinds of many numbers together have another way for bands that are mostly 0.)
    is_sparse: bool,
}

impl Reading<'_, '_> {
    /// The next of the noise.
    fn noise(&mut self) -> f32 {
        let own = self.tables.noise.get(self.at).copied().unwrap_or(0.0);
        self.at = self.at.saturating_add(1);
        own * self.noise
    }

    /// All numbers of a band.
    fn band(&mut self, kind: Option<Kind>, to: &mut [f32; TIMES]) -> Result<(), Broken> {
        match kind {
            None => to.iter_mut().for_each(|to| *to = self.noise()),
            Some(Kind::Step) => {
                let mut last = None;
                for to in to {
                    *to = self.step(&mut last)?;
                }
            }
            Some(Kind::Eight) => {
                for to in to {
                    *to = if self.bits.left() < 4 {
                        self.noise()
                    } else {
                        let number = self.bits.code(LINES);
                        *EIGHT.get(usize::from(number)).ok_or(Broken)?
                    };
                }
            }
            Some(Kind::Five) => {
                for to in to.chunks_mut(3) {
                    if self.bits.left() < 7 {
                        // (All three are drawn, even where the packet has room for one.)
                        let own = [self.noise(), self.noise(), self.noise()];
                        to.iter_mut().zip(own).for_each(|(to, own)| *to = own);
                        continue;
                    }
                    let own = self.bits.read(7);
                    if own >= 125 {
                        return Err(Broken);
                    }
                    for (to, by) in to.iter_mut().zip([25, 5, 1]) {
                        let digit = own.checked_div(by).unwrap_or(0) % 5;
                        *to = (f32::from(digit) - 2.0) / 2.0;
                    }
                }
            }
            Some(Kind::Three) => {
                for to in to.chunks_mut(5) {
                    self.three(to)?;
                }
            }
            Some(Kind::Sign) => {
                for (to, at) in to.iter_mut().zip(1usize..=TIMES) {
                    *to = if self.bits.left() < 1 {
                        self.noise()
                    } else {
                        let own = if self.bits.flag() { -SIGN.0 } else { SIGN.0 };
                        let from = self.band.wrapping_mul(at.wrapping_add(self.side)) & 127;
                        // (The same noise, but as it was before it was made louder.)
                        own - self.tables.noise.get(from).copied().unwrap_or(0.0) / 1.3 * SIGN.1
                    };
                }
            }
        }
        Ok(())
    }

    fn step(&mut self, last: &mut Option<(f32, f32)>) -> Result<f32, Broken> {
        if self.bits.left() < 7 {
            return Ok(self.noise());
        }
        let (own, by) = if let Some((last, by)) = *last {
            let number = self.bits.code(STEPS);
            (last + STEP.get(usize::from(number)).ok_or(Broken)? * by, by)
        } else {
            let by = f32::from(1u16.wrapping_shl(self.bits.read(2).into())).recip();
            ((f32::from(self.bits.read(5)) - 16.0) / 15.0, by)
        };
        *last = Some((own, by));
        Ok(own)
    }

    fn three(&mut self, to: &mut [f32]) -> Result<(), Broken> {
        let far = if self.is_shared { THREE[1] } else { THREE[0] };
        if self.bits.left() < 10 {
            let own: [f32; 5] = core::array::from_fn(|_| self.noise());
            to.iter_mut().zip(own).for_each(|(to, own)| *to = own);
        } else if self.is_sparse {
            for to in to {
                *to = if !self.bits.flag() {
                    0.0
                } else if self.bits.flag() {
                    far
                } else {
                    -far
                };
            }
        } else {
            let own = self.bits.read(8);
            if own >= 243 {
                return Err(Broken);
            }
            for (to, by) in to.iter_mut().zip([81, 27, 9, 3, 1]) {
                let digit = own.checked_div(by).unwrap_or(0) % 3;
                *to = (f32::from(digit) - 1.0) * far;
            }
        }
        Ok(())
    }
}

impl Lines {
    pub(crate) const NEW: Self = Self { noise: 0, is_told: false };

    /// Parts 11 and 12: the numbers of some bands, for each channel. Without bits it is all noise.
    pub(crate) fn read(
        &mut self,
        tables: &Tables,
        bits: Option<Bits<'_>>,
        bands: core::ops::Range<usize>,
        sides: &mut [Side],
    ) -> Result<(), Broken> {
        /// The first band that two channels can share.
        const CAN: usize = 12;
        /// The first that they always share.
        const ALWAYS: usize = 24;
        let is_noise = bits.is_none();
        let mut bits = bits.unwrap_or_else(|| Bits::new(&[], 0, 0));
        if bands.start == 0 && bits.left() >= 32 && bits.read(13) > 3 {
            self.is_told = true;
        }
        let mut signs = [false; 16];
        for band in bands {
            let is_pair = sides.len() > 1 && !is_noise;
            let is_shared =
                is_pair && band >= CAN && (band >= ALWAYS || bits.left() >= 1 && bits.flag());
            if is_shared && bits.left() >= 16 {
                signs = core::array::from_fn(|_| bits.flag());
            }
            // (As long as no kinds are known, shared bands are as if there were no part.)
            let is_noise = is_noise || is_shared && !self.is_told;
            let is_shared = is_shared && self.is_told;
            let kind = tables.kinds.get(band).copied().filter(|_| self.is_told && !is_noise);
            let mut own = [[0.0; TIMES]; 2];
            let count = if is_shared { 1 } else { sides.len() };
            for (own, side) in own.iter_mut().zip(0..count) {
                // (Noise of two channels is not cut in two.)
                if self.noise >= ROUND && (side == 0 || !is_noise) {
                    self.noise = self.noise.wrapping_sub(ROUND);
                }
                let is_sparse = !is_noise && bits.left() >= 1 && bits.flag();
                let mut reading = Reading {
                    tables,
                    bits: &mut bits,
                    noise: NOISE.get(band).copied().unwrap_or(1.0),
                    at: self.noise,
                    band: band.saturating_add(1),
                    side: side.wrapping_mul(5),
                    is_shared,
                    is_sparse,
                };
                let done = reading.band(kind, own);
                self.noise = reading.at;
                done?;
            }
            let [one, two] = &own;
            for (Side { loud, sound, .. }, side) in sides.iter_mut().zip(0usize..2) {
                let (Some(to), Some(loud)) = (sound.get_mut(band), loud.get(band)) else {
                    continue;
                };
                let from = if side == 0 || is_shared { one } else { two };
                for (((to, own), at), loud) in to
                    .iter_mut()
                    .zip(from)
                    .zip(0usize..TIMES)
                    .zip(loud.iter().flat_map(|own| [own, own]))
                {
                    let is_turned =
                        is_shared && side == 1 && signs.get(at / 8).copied().unwrap_or(false);
                    *to = if is_turned { -own } else { *own } * loud;
                }
            }
        }
        Ok(())
    }
}
