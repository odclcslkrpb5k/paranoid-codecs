//! What is said of a film and of each picture before its data (§6.2.2, §6.2.3).

use crate::bits::Bits;
use crate::tables::{INTRA_WEIGHTS, OTHER_WEIGHTS, SCANS};
use crate::{Chroma, Colour, Error, Info, Limits, Motion};

/// Start codes (Table 6-1).
pub(crate) const PICTURE: u8 = 0x00;
pub(crate) const SEQUENCE: u8 = 0xB3;
pub(crate) const EXTENSION: u8 = 0xB5;
pub(crate) const GROUP: u8 = 0xB8;
/// Those of slices, which say in which row each begins.
pub(crate) const SLICES: std::ops::RangeInclusive<u8> = 0x01..=0xAF;

/// What an extension is, by its first 4 bits (Table 6-2).
pub(crate) const OF_SEQUENCE: u32 = 1;
pub(crate) const OF_DISPLAY: u32 = 2;
pub(crate) const OF_WEIGHTS: u32 = 3;
pub(crate) const OF_LAYERS: u32 = 5;
pub(crate) const OF_PICTURE: u32 = 8;

/// The four tables of weights: for blocks made of nothing else and for others, of brightness; and the same of colour.
pub(crate) type Weights = [[u8; 64]; 4];

/// What is said of a film, or of a part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sequence {
    pub(crate) size: (u32, u32),
    /// As written: what it means is another thing in MPEG-1 and MPEG-2.
    aspect: u32,
    /// Pictures a second, as a fraction.
    rate: Option<(u32, u32)>,
    pub(crate) is_two: bool,
    pub(crate) is_progressive: bool,
    pub(crate) chroma: Chroma,
    colour: Option<Colour>,
    /// What part of a picture is meant to be seen, by which its aspect is to be understood.
    display: Option<(u32, u32)>,
}

/// The largest height at which a slice's start code can say in which row it is (§6.3.16).
const TALL: u32 = 2800;
/// Pictures a second for each code (Table 6-4).
const RATES: [(u32, u32); 8] =
    [(24000, 1001), (24, 1), (25, 1), (30000, 1001), (30, 1), (50, 1), (60000, 1001), (60, 1)];
/// How high a pixel is for its width, of 10,000, for each code of MPEG-1 (ISO/IEC 11172-2, 2.4.3.2).
const HEIGHTS: [u32; 14] =
    [10000, 6735, 7031, 7615, 8055, 8437, 8935, 9157, 9815, 10255, 10695, 10950, 11575, 12015];
/// The shape of a picture for each code of MPEG-2, from the second on (Table 6-3).
const SHAPES: [(u32, u32); 3] = [(4, 3), (16, 9), (221, 100)];

impl Sequence {
    /// A sequence header: all of MPEG-1's, and the first part of MPEG-2's. It comes with weights.
    pub(crate) fn read(data: &[u8]) -> Result<(Self, Weights), Error> {
        let mut bits = Bits::new(data);
        let size = (bits.read(12), bits.read(12));
        let aspect = bits.read(4);
        let code = usize::try_from(bits.read(4)).unwrap_or(0);
        // (The rate of bits, a 1, the size of a buffer, and whether some limits are kept.)
        bits.skip(18 + 1 + 10 + 1);
        let mut weights = [INTRA_WEIGHTS, OTHER_WEIGHTS, INTRA_WEIGHTS, OTHER_WEIGHTS];
        load(&mut bits, &mut weights, [&[0, 2], &[1, 3]]);
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        let own = Self {
            size,
            aspect,
            rate: code.checked_sub(1).and_then(|code| RATES.get(code)).copied(),
            is_two: false,
            is_progressive: true,
            chroma: Chroma::Quarter,
            colour: None,
            display: None,
        };
        Ok((own, weights))
    }

    /// The other part of MPEG-2's.
    pub(crate) fn extend(&mut self, mut bits: Bits<'_>) -> Result<(), Error> {
        bits.skip(8);
        self.is_two = true;
        self.is_progressive = bits.flag();
        self.chroma = match bits.read(2) {
            1 => Chroma::Quarter,
            2 => Chroma::Half,
            3 => Chroma::Full,
            _ => return Err(Error::Corrupt("colours of no known size")),
        };
        let more = |low: u32, high: u32| low & 0xFFF | high.wrapping_shl(12);
        self.size = (more(self.size.0, bits.read(2)), more(self.size.1, bits.read(2)));
        // (More of the rate of bits, a 1, more of the size of the buffer, and that no picture waits for a later one.)
        bits.skip(12 + 1 + 8 + 1);
        let (n, d) = (bits.read(2).wrapping_add(1), bits.read(5).wrapping_add(1));
        self.rate = self.rate.map(|own| (own.0.wrapping_mul(n), own.1.wrapping_mul(d)));
        if bits.is_over() { Err(Error::Truncated) } else { Ok(()) }
    }

    /// How it is to be shown.
    pub(crate) fn show(&mut self, mut bits: Bits<'_>) {
        bits.skip(3);
        let colour = bits.flag().then(|| {
            let mut own = || u8::try_from(bits.read(8)).unwrap_or(0);
            Colour { primaries: own(), transfer: own(), matrix: own() }
        });
        let width = bits.read(14);
        bits.skip(1);
        let height = bits.read(14);
        if !bits.is_over() {
            self.colour = colour;
            self.display = (width > 0 && height > 0).then_some((width, height));
        }
    }

    pub(crate) fn check(&self, limits: Limits) -> Result<(), Error> {
        let (width, height) = self.size;
        if width == 0 || height == 0 {
            return Err(Error::Corrupt("a picture of no size"));
        }
        let pixels = u64::from(width).saturating_mul(height.into());
        if width.max(height) > limits.max_side || pixels > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(())
    }

    /// Slices say apart in which row they are.
    pub(crate) fn is_tall(&self) -> bool {
        self.is_two && self.size.1 > TALL
    }

    /// How many macroblocks there are in a row, and rows.
    pub(crate) fn blocks(&self) -> (usize, usize) {
        let of = |own: u32, by: u32| usize::try_from(own.div_ceil(by)).unwrap_or(usize::MAX);
        let rows = if self.is_progressive {
            of(self.size.1, 16)
        } else {
            // (So that each of its two fields has whole ones.)
            of(self.size.1, 32).saturating_mul(2)
        };
        (of(self.size.0, 16), rows)
    }

    pub(crate) fn info(&self) -> Info {
        let (width, height) = self.size;
        let code = usize::try_from(self.aspect).unwrap_or(0);
        let pixel = if self.is_two {
            match code.checked_sub(2) {
                None => (self.aspect == 1).then_some((1, 1)),
                Some(code) => SHAPES.get(code).map(|own| {
                    let seen = self.display.unwrap_or(self.size);
                    lowest(own.0.saturating_mul(seen.1), own.1.saturating_mul(seen.0))
                }),
            }
        } else {
            let own = code.checked_sub(1).and_then(|code| HEIGHTS.get(code));
            own.map(|&own| lowest(10000, own))
        };
        Info {
            width,
            height,
            chroma: self.chroma,
            pixel,
            rate: self.rate.map(|own| lowest(own.0, own.1)),
            colour: self.colour,
            is_mpeg2: self.is_two,
            is_progressive: self.is_progressive,
        }
    }
}

/// A fraction in its lowest terms.
fn lowest(a: u32, b: u32) -> (u32, u32) {
    let (mut x, mut y) = (a, b);
    while let Some(rest) = x.checked_rem(y) {
        (x, y) = (y, rest);
    }
    (a.checked_div(x).unwrap_or(a), b.checked_div(x).unwrap_or(b))
}

/// Tables of weights, each if a bit says that it comes, and for whom it is.
fn load<const N: usize>(bits: &mut Bits<'_>, weights: &mut Weights, whose: [&[usize]; N]) {
    for whose in whose {
        if !bits.flag() {
            continue;
        }
        let mut own = [0; 64];
        for &place in SCANS.first().into_iter().flatten() {
            if let Some(slot) = own.get_mut(usize::from(place)) {
                *slot = u8::try_from(bits.read(8)).unwrap_or(0);
            }
        }
        for &which in whose {
            if let Some(slot) = weights.get_mut(which) {
                *slot = own;
            }
        }
    }
}

/// New weights with a picture, for it and those after it (§6.2.3.2).
pub(crate) fn reload(mut bits: Bits<'_>, weights: &mut Weights) {
    let mut own = *weights;
    load(&mut bits, &mut own, [&[0, 2], &[1, 3], &[2], &[3]]);
    if !bits.is_over() {
        *weights = own;
    }
}

/// What a picture is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Of nothing else.
    Intra,
    /// Of an earlier one too.
    Forward,
    /// Of an earlier one and a later one too.
    Both,
    /// Of nothing else, and only the first number of each block (MPEG-1's pictures for a quick look).
    Rough,
}

/// Which lines of a frame a picture has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lines {
    All,
    Top,
    Bottom,
}

impl Lines {
    /// The first line, of the two that each pair of lines is; or none if it has both.
    pub(crate) fn first(self) -> Option<usize> {
        match self {
            Self::All => None,
            Self::Top => Some(0),
            Self::Bottom => Some(1),
        }
    }
}

/// What a picture says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "as the format has them")]
pub(crate) struct Head {
    pub(crate) kind: Kind,
    /// How many bits of each motion are given apart (`f_code`), forward and backward, across and down.
    pub(crate) reach: [[u8; 2]; 2],
    /// Motions are in whole samples (MPEG-1).
    pub(crate) whole: [bool; 2],
    /// By how much the first number of a block is multiplied, as a power of 2.
    pub(crate) coarse: u32,
    pub(crate) lines: Lines,
    /// Its macroblocks do not say whether they are made field by field: none is.
    pub(crate) no_fields: bool,
    /// Macroblocks that are made of nothing else have a motion all the same, for one that is lost.
    pub(crate) spare_motion: bool,
    pub(crate) other_scales: bool,
    pub(crate) other_codes: bool,
    pub(crate) other_scan: bool,
    pub(crate) motion: Motion,
}

impl Head {
    /// A picture header: all of MPEG-1's.
    pub(crate) fn read(data: &[u8]) -> Result<Self, Error> {
        let mut bits = Bits::new(data);
        // (Its turn, which the container tells better.)
        bits.skip(10);
        let kind = match bits.read(3) {
            1 => Kind::Intra,
            2 => Kind::Forward,
            3 => Kind::Both,
            4 => Kind::Rough,
            _ => return Err(Error::Corrupt("a picture of no known kind")),
        };
        // (How long to wait.)
        bits.skip(16);
        let (mut whole, mut reach) = ([false; 2], [[0; 2]; 2]);
        let ways = match kind {
            Kind::Intra | Kind::Rough => 0,
            Kind::Forward => 1,
            Kind::Both => 2,
        };
        for (whole, reach) in whole.iter_mut().zip(&mut reach).take(ways) {
            *whole = bits.flag();
            *reach = [u8::try_from(bits.read(3)).unwrap_or(0); 2];
        }
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        Ok(Self {
            kind,
            reach,
            whole,
            coarse: 3,
            lines: Lines::All,
            no_fields: true,
            spare_motion: false,
            other_scales: false,
            other_codes: false,
            other_scan: false,
            motion: Motion { is_progressive: true, top_first: false, repeats: false },
        })
    }

    /// What MPEG-2 adds.
    pub(crate) fn extend(&mut self, mut bits: Bits<'_>) -> Result<(), Error> {
        for reach in self.reach.iter_mut().flatten() {
            *reach = u8::try_from(bits.read(4)).unwrap_or(0);
        }
        self.whole = [false; 2];
        self.coarse = 3u32.wrapping_sub(bits.read(2));
        self.lines = match bits.read(2) {
            1 => Lines::Top,
            2 => Lines::Bottom,
            3 => Lines::All,
            _ => return Err(Error::Corrupt("a picture of no lines")),
        };
        let top_first = bits.flag();
        self.no_fields = bits.flag();
        self.spare_motion = bits.flag();
        self.other_scales = bits.flag();
        self.other_codes = bits.flag();
        self.other_scan = bits.flag();
        let repeats = bits.flag();
        bits.skip(1);
        self.motion = Motion { is_progressive: bits.flag(), top_first, repeats };
        if self.kind == Kind::Rough {
            return Err(Error::Corrupt("a rough picture in MPEG-2"));
        }
        if bits.is_over() { Err(Error::Truncated) } else { Ok(()) }
    }
}
