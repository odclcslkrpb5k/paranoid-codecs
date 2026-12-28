//! What is said of a frame before its slices (§5.1.1, §6.1.1).

use crate::{Colour, Error, Info, Limits};

/// Where the numbers of a block belong, in their order, a column after the other: of whole pictures, and of fields (figures 4 and 5).
const SCANS: [[u8; 64]; 2] = [
    [
        0, 8, 1, 9, 16, 24, 17, 25, 2, 10, 3, 11, 18, 26, 19, 27, 32, 40, 33, 34, 41, 48, 56, 49,
        42, 35, 43, 50, 57, 58, 51, 59, 4, 12, 5, 6, 13, 20, 28, 21, 14, 7, 15, 22, 29, 36, 44, 37,
        30, 23, 31, 38, 45, 52, 60, 53, 46, 39, 47, 54, 61, 62, 55, 63,
    ],
    [
        0, 1, 8, 9, 2, 3, 10, 11, 16, 17, 24, 25, 18, 19, 26, 27, 4, 5, 12, 20, 13, 6, 7, 14, 21,
        28, 29, 22, 15, 23, 30, 31, 32, 33, 40, 48, 41, 34, 35, 42, 49, 56, 57, 50, 43, 36, 37, 44,
        51, 58, 59, 52, 45, 38, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
    ],
];
/// All weights, where none are told.
const WEIGHT: u8 = 4;
/// Pictures a second by their number (table 4).
const RATES: [(u32, u32); 11] = [
    (24000, 1001),
    (24, 1),
    (25, 1),
    (30000, 1001),
    (30, 1),
    (50, 1),
    (60000, 1001),
    (60, 1),
    (100, 1),
    (120_000, 1001),
    (120, 1),
];

/// A frame's header.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Header {
    pub(crate) size: (u16, u16),
    /// There is as much of colour as of brightness, and not half as much across.
    pub(crate) is_full: bool,
    /// Whether it is made of two fields, and then whether the first is the upper one.
    pub(crate) fields: Option<bool>,
    /// None, of 8 bits, or of 16.
    pub(crate) alpha: u8,
    /// Of brightness and of colour, a column after the other.
    pub(crate) weights: [[u8; 64]; 2],
    shape: u8,
    rate: u8,
    colour: [u8; 3],
}

impl Header {
    /// Of a frame: with that, what comes after its header.
    pub(crate) fn read(frame: &[u8]) -> Result<(Self, &[u8]), Error> {
        let (Some(size), Some(rest)) = (frame.first_chunk::<4>(), frame.get(8..)) else {
            return Err(Error::Truncated);
        };
        if frame.get(4..8) != Some(b"icpf") {
            return Err(Error::Corrupt("not a ProRes frame"));
        }
        // (What comes after the size that is told is not the frame's.)
        let size = usize::try_from(u32::from_be_bytes(*size)).unwrap_or(usize::MAX);
        let rest = rest.get(..size.saturating_sub(8)).unwrap_or(rest);
        let &[
            h0,
            h1,
            _,
            version,
            _,
            _,
            _,
            _,
            w0,
            w1,
            l0,
            l1,
            kinds,
            shapes,
            primaries,
            transfer,
            matrix,
            alpha,
            _,
            loads,
            ref weights @ ..,
        ] = rest
        else {
            return Err(Error::Truncated);
        };
        if version > 1 {
            return Err(Error::Unsupported("a newer ProRes"));
        }
        let is_full = match kinds.wrapping_shr(6) {
            2 => false,
            3 => true,
            _ => return Err(Error::Corrupt("colours of no known size")),
        };
        let fields = match kinds.wrapping_shr(2) & 3 {
            0 => None,
            1 => Some(true),
            2 => Some(false),
            _ => return Err(Error::Corrupt("fields in no known order")),
        };
        let alpha = alpha & 15;
        if alpha > 2 {
            return Err(Error::Corrupt("alpha of no known kind"));
        }
        let size = (u16::from_be_bytes([w0, w1]), u16::from_be_bytes([l0, l1]));
        if size.0 == 0 || size.1 == 0 {
            return Err(Error::Corrupt("a frame without samples"));
        }
        let mut told = weights.as_chunks::<64>().0.iter();
        let mut load = |has: bool, other: [u8; 64]| {
            if !has {
                return Ok(other);
            }
            let own = told.next().ok_or(Error::Truncated)?;
            let mut turned = [0; 64];
            for (row, x) in own.as_chunks::<8>().0.iter().zip(0..usize::MAX) {
                for (to, own) in turned.iter_mut().skip(x).step_by(8).zip(row) {
                    *to = *own;
                }
            }
            Ok(turned)
        };
        let light = load(loads & 2 > 0, [WEIGHT; 64])?;
        let weights = [light, load(loads & 1 > 0, light)?];
        let long = usize::from(u16::from_be_bytes([h0, h1]));
        let after = rest.get(long..).filter(|_| long >= 20).ok_or(Error::Truncated)?;
        let own = Self {
            size,
            is_full,
            fields,
            alpha,
            weights,
            shape: shapes.wrapping_shr(4),
            rate: shapes & 15,
            colour: [primaries, transfer, matrix],
        };
        Ok((own, after))
    }

    pub(crate) fn check(&self, limits: Limits) -> Result<(), Error> {
        let (width, height) = (u32::from(self.size.0), u32::from(self.size.1));
        let pixels = u64::from(width).saturating_mul(height.into());
        if width.max(height) > limits.max_side || pixels > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(())
    }

    pub(crate) fn scan(&self) -> &'static [u8; 64] {
        let [whole, fields] = &SCANS;
        if self.fields.is_some() { fields } else { whole }
    }

    /// How many bits a sample has: as many as the kinds of `ProRes` are made of (its 4:2:2 of 10, and its 4:4:4 of 12).
    pub(crate) fn depth(&self) -> u32 {
        if self.is_full { 12 } else { 10 }
    }

    /// What is shown where there is nothing: the middle.
    pub(crate) fn grey(&self) -> u16 {
        1u16.wrapping_shl(self.depth().wrapping_sub(1))
    }

    /// Alpha where there is nothing: what else is there of the picture is seen.
    pub(crate) fn opaque(&self) -> u16 {
        if self.alpha > 1 { u16::MAX } else { u8::MAX.into() }
    }

    pub(crate) fn info(&self) -> Info {
        let (width, height) = (u32::from(self.size.0), u32::from(self.size.1));
        // (Of the whole picture it says what shape it has.)
        let shaped =
            |across: u32, down: u32| (across.wrapping_mul(height), down.wrapping_mul(width));
        let pixel = match self.shape {
            1 => Some((1, 1)),
            2 => Some(shaped(4, 3)),
            3 => Some(shaped(16, 9)),
            _ => None,
        };
        let [primaries, transfer, matrix] = self.colour;
        let rate = usize::from(self.rate).checked_sub(1).and_then(|own| RATES.get(own)).copied();
        Info {
            width,
            height,
            is_full: self.is_full,
            depth: self.depth(),
            alpha_depth: match self.alpha {
                0 => None,
                1 => Some(8),
                _ => Some(16),
            },
            is_progressive: self.fields.is_none(),
            top_first: self.fields.unwrap_or(true),
            pixel,
            rate,
            colour: Colour { primaries, transfer, matrix },
        }
    }
}
