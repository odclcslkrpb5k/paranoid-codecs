//! What is before the tiles (RFC 9924, 5.3): the units of a sample, and the header of a frame.

use crate::{Colour, Error, Info, Kind, Limits, Unit, What};

/// What each sample begins with, after how long it is.
const SIGNATURE: &[u8; 4] = b"aPv1";
/// Samples of a piece of a picture across and down.
pub(crate) const PIECE: u32 = 16;
/// How rough waves are if no matrix is told.
const PLAIN: u8 = 16;
/// Bytes of a unit that are before what is in it: what it is, its group, and one that is 0.
const UNIT: usize = 4;

/// The units of a sample, one after the other.
#[derive(Clone, Debug)]
pub struct Units<'a> {
    rest: &'a [u8],
}

impl<'a> Units<'a> {
    /// Of a sample: as films have it, with its length before it or without.
    pub(crate) fn new(sample: &'a [u8]) -> Result<Self, Error> {
        if let Some((_, rest)) = sample.split_first_chunk::<4>().filter(|own| own.0 == SIGNATURE) {
            return Ok(Self { rest });
        }
        let (long, rest) = sample.split_first_chunk::<4>().ok_or(Error::Truncated)?;
        let long = usize::try_from(u32::from_be_bytes(*long)).unwrap_or(usize::MAX);
        let rest = rest.get(..long).unwrap_or(rest);
        let (name, rest) = rest.split_first_chunk::<4>().ok_or(Error::Truncated)?;
        if name != SIGNATURE {
            return Err(Error::Corrupt("no signature"));
        }
        Ok(Self { rest })
    }
}

impl<'a> Iterator for Units<'a> {
    type Item = Unit<'a>;

    fn next(&mut self) -> Option<Unit<'a>> {
        let (long, rest) = self.rest.split_first_chunk::<4>()?;
        let long = usize::try_from(u32::from_be_bytes(*long)).unwrap_or(usize::MAX);
        // (Of one that is cut off, what there is.)
        let (own, rest) = rest.split_at_checked(long).unwrap_or((rest, &[]));
        self.rest = rest;
        let (head, data) = own.split_first_chunk::<UNIT>()?;
        let [what, high, low, other] = *head;
        // (What has another number in the last byte is of a later version, and to be passed over.)
        let what = match what {
            _ if other != 0 => What::Other(what),
            1 => What::Primary,
            2 => What::Second,
            25 => What::Preview,
            26 => What::Depth,
            27 => What::Alpha,
            65 => What::About,
            66 => What::Notes,
            67 => What::Filler,
            _ => What::Other(what),
        };
        Some(Unit { what, group: u16::from_be_bytes([high, low]), data })
    }
}

/// The notes of a unit, one after the other: what each is, and its bytes.
#[derive(Clone, Debug)]
pub struct Notes<'a> {
    rest: &'a [u8],
}

impl<'a> Notes<'a> {
    pub(crate) fn new(own: &Unit<'a>) -> Self {
        let rest = match (own.what, own.data.split_first_chunk::<4>()) {
            (What::Notes, Some((long, rest))) => {
                let long = usize::try_from(u32::from_be_bytes(*long)).unwrap_or(usize::MAX);
                rest.get(..long).unwrap_or(rest)
            }
            _ => &[],
        };
        Self { rest }
    }

    /// A number of which each byte 255 says that there is more.
    fn number(&mut self) -> Option<u32> {
        let mut all = 0u32;
        loop {
            let (own, rest) = self.rest.split_first()?;
            self.rest = rest;
            all = all.checked_add((*own).into())?;
            if *own < 0xFF {
                return Some(all);
            }
        }
    }
}

impl<'a> Iterator for Notes<'a> {
    type Item = (u32, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let what = self.number()?;
        let long = usize::try_from(self.number()?).ok()?;
        let (own, rest) = self.rest.split_at_checked(long)?;
        self.rest = rest;
        Some((what, own))
    }
}

/// Bits of a header, the highest of each byte first.
struct Bits<'a> {
    own: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    /// A number of at most 32 bits.
    fn number(&mut self, bits: usize) -> Result<u32, Error> {
        let mut all = 0u32;
        for at in self.at..self.at.saturating_add(bits) {
            let byte = self.own.get(at >> 3).ok_or(Error::Truncated)?;
            let place = u32::try_from(at & 7).unwrap_or(0);
            all = all.wrapping_shl(1) | u32::from(byte.wrapping_shl(place) >> 7);
        }
        self.at = self.at.saturating_add(bits);
        Ok(all)
    }

    fn byte(&mut self) -> Result<u8, Error> {
        Ok(u8::try_from(self.number(8)?).unwrap_or(0))
    }

    /// Passes over whole bytes.
    fn skip(&mut self, bytes: u32) {
        let bits = usize::try_from(bytes).unwrap_or(usize::MAX).saturating_mul(8);
        self.at = self.at.saturating_add(bits);
    }

    /// What begins at the next whole byte.
    fn rest(&self) -> usize {
        self.at.div_ceil(8)
    }
}

/// What is told of a frame before its tiles.
#[derive(Clone, Debug)]
pub(crate) struct Header<'a> {
    pub(crate) info: Info,
    /// How rough each wave is, line by line, for each plane.
    pub(crate) rough: [[u8; 64]; 4],
    /// The size of a tile in pieces, and how many there are across and down.
    pub(crate) tile: (u32, u32),
    pub(crate) tiles: (u32, u32),
    /// The tiles, each with its length before it.
    pub(crate) data: &'a [u8],
}

impl<'a> Header<'a> {
    pub(crate) fn read(data: &'a [u8]) -> Result<Self, Error> {
        /// What is 0 in all that there is now has another number.
        const OTHER: Error = Error::Unsupported("a later version");
        let mut bits = Bits { own: data, at: 0 };
        let (profile, level, band) = (bits.byte()?, bits.byte()?, bits.number(3)?);
        if bits.number(5)? != 0 {
            return Err(OTHER);
        }
        let (width, height) = (bits.number(24)?, bits.number(24)?);
        let kind = match bits.number(4)? {
            0 => Kind::Grey,
            2 => Kind::Half,
            3 => Kind::Full,
            4 => Kind::Four,
            _ => return Err(Error::Unsupported("another order of colours")),
        };
        let depth = bits.number(4)?.saturating_add(8);
        // (How many milliseconds it is from the picture before, which the film says better.)
        bits.skip(1);
        if bits.byte()? != 0 || bits.byte()? != 0 {
            return Err(OTHER);
        }
        if width == 0 || height == 0 || (kind == Kind::Half && width & 1 > 0) {
            return Err(Error::Corrupt("the size"));
        }
        if depth < 10 {
            return Err(Error::Corrupt("the bits of a sample"));
        }
        let mut colour = Colour { primaries: 2, transfer: 2, matrix: 2, is_full: false };
        if bits.number(1)? > 0 {
            colour.primaries = bits.byte()?;
            colour.transfer = bits.byte()?;
            colour.matrix = bits.byte()?;
            colour.is_full = bits.number(1)? > 0;
        }
        let mut rough = [[PLAIN; 64]; 4];
        if bits.number(1)? > 0 {
            for own in rough.iter_mut().take(kind.planes()).flatten() {
                *own = bits.byte()?;
            }
        }
        let tile = (bits.number(20)?, bits.number(20)?);
        if tile.0 == 0 || tile.1 == 0 {
            return Err(Error::Corrupt("the size of tiles"));
        }
        let across = width.div_ceil(PIECE).div_ceil(tile.0);
        let down = height.div_ceil(PIECE).div_ceil(tile.1);
        // (Each tile has its number in 16 bits.)
        let count = across.saturating_mul(down);
        if count > 1 << 16 {
            return Err(Error::Corrupt("the number of tiles"));
        }
        if bits.number(1)? > 0 {
            // (The length of each tile, which is before it too.)
            bits.skip(count.saturating_mul(4));
        }
        if bits.byte()? != 0 {
            return Err(OTHER);
        }
        let info = Info { width, height, kind, depth, colour, profile, level, band };
        let data = data.get(bits.rest()..).unwrap_or_default();
        Ok(Self { info, rough, tile, tiles: (across, down), data })
    }

    pub(crate) fn check(&self, limits: Limits) -> Result<(), Error> {
        let Info { width, height, .. } = self.info;
        let pixels = u64::from(width).saturating_mul(height.into());
        if width.max(height) > limits.max_side || pixels > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(())
    }
}
