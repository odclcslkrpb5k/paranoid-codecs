//! 32 bands of sound to samples (ISO/IEC 11172-3, Figure 3-A.2).

use crate::window::{COSINES, WINDOW};

/// How many bands there are, and samples that come of one of each.
pub const BANDS: usize = 32;
/// How many times bands reach into the sound that comes after them.
const REACH: usize = 16;

/// The numbers the filter needs, put in the order in which they are used.
#[derive(Clone, Debug)]
pub(crate) struct Table {
    /// The window, 32 of them for each time.
    window: [[f32; BANDS]; REACH],
    /// Cosines: for each of 32 waves, its height at the first 16 bands' middles. At the others it is the same, or its opposite.
    waves: [[f32; 16]; BANDS],
}

impl Table {
    pub(crate) fn new() -> Self {
        let window = std::array::from_fn(|time: usize| {
            std::array::from_fn(|at: usize| {
                let own = time.wrapping_mul(BANDS).wrapping_add(at);
                let half = own.min(512usize.wrapping_sub(own));
                let height = WINDOW.get(half).copied().unwrap_or(0.0) / 65536.0;
                // (Of every other 64 the sign is turned: the waves below are half a turn on by then.)
                if time & 2 == 0 { height } else { -height }
            })
        });
        let waves = std::array::from_fn(|wave: usize| {
            std::array::from_fn(|band: usize| {
                cosine(wave.wrapping_mul(band.wrapping_mul(2).wrapping_add(1)))
            })
        });
        Self { window, waves }
    }
}

/// Of so many 64ths of a half turn.
fn cosine(steps: usize) -> f32 {
    let steps = steps & 127;
    // (The second half of a turn is the first backwards, and the second fourth the first backwards and below zero.)
    let steps = steps.min(128usize.wrapping_sub(steps));
    let own = |at: usize| COSINES.get(at).copied().unwrap_or(0.0);
    if steps <= 32 { own(steps) } else { -own(64usize.wrapping_sub(steps)) }
}

/// What one channel's filter remembers: the last 16 times that it was given bands.
#[derive(Clone, Debug)]
pub(crate) struct Filter {
    times: [[f32; 64]; REACH],
    /// The latest of them.
    at: usize,
}

impl Filter {
    pub(crate) fn new() -> Self {
        Self { times: [[0.0; 64]; REACH], at: 0 }
    }

    /// Takes one sample of each band, and gives the next 32 of the sound.
    pub(crate) fn sound(&mut self, table: &Table, bands: &[f32; BANDS]) -> [f32; BANDS] {
        self.at = self.at.wrapping_sub(1) & 15;
        if let Some(own) = self.times.get_mut(self.at) {
            *own = spread(table, bands);
        }
        let mut sound = [0.0; BANDS];
        let (after, before) = self.times.split_at_checked(self.at).unwrap_or((&[], &[]));
        for ((own, window), time) in before.iter().chain(after).zip(&table.window).zip(0u8..) {
            // (Of every other time the second half.)
            let (first, second) = own.split_at_checked(BANDS).unwrap_or((own, &[]));
            let own = if time & 1 == 0 { first } else { second };
            for ((to, own), by) in sound.iter_mut().zip(own).zip(window) {
                *to += own * by;
            }
        }
        sound
    }
}

/// The filters of two channels.
#[derive(Clone, Debug)]
pub struct Bands {
    table: Table,
    filters: [Filter; 2],
}

impl Default for Bands {
    fn default() -> Self {
        Self::new()
    }
}

impl Bands {
    /// Both begin with nothing.
    #[must_use]
    pub fn new() -> Self {
        Self { table: Table::new(), filters: std::array::from_fn(|_| Filter::new()) }
    }

    /// Forgets what was before.
    pub fn reset(&mut self) {
        self.filters = std::array::from_fn(|_| Filter::new());
    }

    /// Takes one sample of each band of a channel, 0 or 1, and gives the next 32 of its sound: 481 samples later than they were cut into bands.
    pub fn sound(&mut self, channel: usize, bands: &[f32; BANDS]) -> [f32; BANDS] {
        let own = self.filters.get_mut(channel);
        own.map_or([0.0; BANDS], |own| own.sound(&self.table, bands))
    }
}

/// The matrix of the standard: 64 sums of all bands, each times a cosine. 32 of them are enough, as the others are the same.
fn spread(table: &Table, bands: &[f32; BANDS]) -> [f32; 64] {
    let (low, high) = bands.split_at_checked(16).unwrap_or((bands, &[]));
    let mut sums = [0.0; 16];
    let mut differences = [0.0; 16];
    let both = low.iter().zip(high.iter().rev());
    for ((sum, difference), (low, high)) in sums.iter_mut().zip(&mut differences).zip(both) {
        (*sum, *difference) = (low + high, low - high);
    }
    let mut waves = [0.0; 33];
    for ((to, wave), at) in waves.iter_mut().zip(&table.waves).zip(0u8..) {
        let own = if at & 1 == 0 { &sums } else { &differences };
        *to = add(wave, own);
    }
    // (The one after them is 0 at every band.)
    std::array::from_fn(|at: usize| {
        let own = at.wrapping_add(16);
        let wave = |own: usize| waves.get(own).copied().unwrap_or(0.0);
        match own {
            0..=32 => wave(own),
            33..=64 => -wave(64usize.wrapping_sub(own)),
            _ => -wave(own.wrapping_sub(64)),
        }
    })
}

/// The sum of all products, four at a time.
#[inline]
fn add(one: &[f32; 16], other: &[f32; 16]) -> f32 {
    let mut four = [0.0; 4];
    for (one, other) in one.as_chunks::<4>().0.iter().zip(other.as_chunks::<4>().0) {
        for ((to, one), other) in four.iter_mut().zip(one).zip(other) {
            *to += one * other;
        }
    }
    four.iter().sum()
}
