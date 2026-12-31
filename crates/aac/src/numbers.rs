//! The numbers that depend on the rate: where bands of waves begin, and how far some tools go (ISO/IEC 14496-3, 4.5.4 and 4.6).

use crate::transform::LONG;

/// The rates of the standard, from the highest. (Their numbers are 0 to 12.)
pub(crate) const RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];
/// From where on another rate has the tables of the standard's next (4.5.1.1, Table 4.82): from the first each.
const FROM: [u32; 11] =
    [92_017, 75_132, 55_426, 46_009, 37_566, 27_713, 23_004, 18_783, 13_856, 11_502, 9_391];

/// Where the bands of a long block begin, and where the last ends, for each group of rates.
const LONG_96: &[u16] = &[
    0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 48, 52, 56, 64, 72, 80, 88, 96, 108, 120, 132,
    144, 156, 172, 188, 212, 240, 276, 320, 384, 448, 512, 576, 640, 704, 768, 832, 896, 960, 1024,
];
const LONG_64: &[u16] = &[
    0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 48, 52, 56, 64, 72, 80, 88, 100, 112, 124, 140,
    156, 172, 192, 216, 240, 268, 304, 344, 384, 424, 464, 504, 544, 584, 624, 664, 704, 744, 784,
    824, 864, 904, 944, 984, 1024,
];
const LONG_48: &[u16] = &[
    0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 72, 80, 88, 96, 108, 120, 132, 144, 160,
    176, 196, 216, 240, 264, 292, 320, 352, 384, 416, 448, 480, 512, 544, 576, 608, 640, 672, 704,
    736, 768, 800, 832, 864, 896, 928, 1024,
];
const LONG_32: &[u16] = &[
    0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 72, 80, 88, 96, 108, 120, 132, 144, 160,
    176, 196, 216, 240, 264, 292, 320, 352, 384, 416, 448, 480, 512, 544, 576, 608, 640, 672, 704,
    736, 768, 800, 832, 864, 896, 928, 960, 992, 1024,
];
const LONG_24: &[u16] = &[
    0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 52, 60, 68, 76, 84, 92, 100, 108, 116, 124, 136,
    148, 160, 172, 188, 204, 220, 240, 260, 284, 308, 336, 364, 396, 432, 468, 508, 552, 600, 652,
    704, 768, 832, 896, 960, 1024,
];
const LONG_16: &[u16] = &[
    0, 8, 16, 24, 32, 40, 48, 56, 64, 72, 80, 88, 100, 112, 124, 136, 148, 160, 172, 184, 196, 212,
    228, 244, 260, 280, 300, 320, 344, 368, 396, 424, 456, 492, 532, 572, 616, 664, 716, 772, 832,
    896, 960, 1024,
];
const LONG_8: &[u16] = &[
    0, 12, 24, 36, 48, 60, 72, 84, 96, 108, 120, 132, 144, 156, 172, 188, 204, 220, 236, 252, 268,
    288, 308, 328, 348, 372, 396, 420, 448, 476, 508, 544, 580, 620, 664, 712, 764, 820, 880, 944,
    1024,
];
/// Those of each of the eight short blocks.
const SHORT_96: &[u16] = &[0, 4, 8, 12, 16, 20, 24, 32, 40, 48, 64, 92, 128];
const SHORT_48: &[u16] = &[0, 4, 8, 12, 16, 20, 28, 36, 44, 56, 68, 80, 96, 112, 128];
const SHORT_24: &[u16] = &[0, 4, 8, 12, 16, 20, 24, 28, 36, 44, 52, 64, 76, 92, 108, 128];
const SHORT_16: &[u16] = &[0, 4, 8, 12, 16, 20, 24, 28, 32, 40, 48, 60, 72, 88, 108, 128];
const SHORT_8: &[u16] = &[0, 4, 8, 12, 16, 20, 24, 28, 36, 44, 52, 60, 72, 88, 108, 128];

/// Those of a short one.
pub(crate) const SHORT_BANDS: usize = 15;
/// Short blocks of a frame.
pub(crate) const SHORTS: usize = 8;

/// The numbers of a rate.
#[derive(Clone, Copy, Debug)]
struct Row {
    long: &'static [u16],
    short: &'static [u16],
    /// Bands that noise can be shaped in, of long blocks and of short ones (Table 4.103).
    shaped: (usize, usize),
    /// Bands that can be foretold (Table 4.97).
    foretold: usize,
}

/// Those of each rate, as in [`RATES`].
const ROWS: [Row; 13] = [
    Row { long: LONG_96, short: SHORT_96, shaped: (31, 9), foretold: 33 },
    Row { long: LONG_96, short: SHORT_96, shaped: (31, 9), foretold: 33 },
    Row { long: LONG_64, short: SHORT_96, shaped: (34, 10), foretold: 38 },
    Row { long: LONG_48, short: SHORT_48, shaped: (40, 14), foretold: 40 },
    Row { long: LONG_48, short: SHORT_48, shaped: (42, 14), foretold: 40 },
    Row { long: LONG_32, short: SHORT_48, shaped: (51, 14), foretold: 40 },
    Row { long: LONG_24, short: SHORT_24, shaped: (46, 14), foretold: 41 },
    Row { long: LONG_24, short: SHORT_24, shaped: (46, 14), foretold: 41 },
    Row { long: LONG_16, short: SHORT_16, shaped: (42, 14), foretold: 37 },
    Row { long: LONG_16, short: SHORT_16, shaped: (42, 14), foretold: 37 },
    Row { long: LONG_16, short: SHORT_16, shaped: (42, 14), foretold: 37 },
    Row { long: LONG_8, short: SHORT_8, shaped: (39, 14), foretold: 34 },
    Row { long: LONG_8, short: SHORT_8, shaped: (39, 14), foretold: 34 },
];

/// The bands of a stream's blocks of one length.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bands {
    starts: &'static [u16],
    /// Waves of a block: what would be beyond them is not there.
    pub(crate) waves: usize,
    pub(crate) count: usize,
    pub(crate) shaped: usize,
    pub(crate) foretold: usize,
}

impl Bands {
    /// Those of a rate, for frames of so many samples.
    pub(crate) fn new(rate: u32, samples: usize, is_short: bool) -> Self {
        let number = FROM.iter().take_while(|own| rate < **own).map(|_| 1usize).sum::<usize>();
        let row = ROWS.get(number).or(ROWS.first());
        let empty = Row { long: &[], short: &[], shaped: (0, 0), foretold: 0 };
        let row = row.copied().unwrap_or(empty);
        let (starts, waves, shaped) = if is_short {
            (row.short, samples.wrapping_shr(3), row.shaped.1)
        } else {
            (row.long, samples.min(LONG), row.shaped.0)
        };
        let count = starts.iter().take_while(|own| usize::from(**own) < waves).map(|_| 1usize);
        Self { starts, waves, count: count.sum(), shaped, foretold: row.foretold }
    }

    /// Those of USAC: noise can be shaped in all of low rates, where AAC leaves out the last.
    pub(crate) fn unified(rate: u32, samples: usize, is_short: bool) -> Self {
        /// Rates from this one on have the numbers of 32,000 samples a second and more.
        const HIGH: u32 = 27_713;
        // (A wave of a shorter frame is as high as one of a longer one at a higher rate.)
        let rate = if samples < LONG {
            rate.saturating_mul(4).checked_div(3).unwrap_or(rate)
        } else {
            rate
        };
        let own = Self::new(rate, samples, is_short);
        Self { shaped: if rate < HIGH { own.count } else { own.shaped }, ..own }
    }

    /// The first wave of a band, or where the last band ends.
    pub(crate) fn start(&self, band: usize) -> usize {
        self.starts.get(band).map_or(self.waves, |own| usize::from(*own).min(self.waves))
    }

    /// The waves of a band.
    pub(crate) fn of(&self, band: usize) -> std::ops::Range<usize> {
        self.start(band)..self.start(band.saturating_add(1))
    }
}
