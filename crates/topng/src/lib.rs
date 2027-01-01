#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
//! Writes PNG files (the W3C's third edition, 2025): of 1 to 16 bits, grey or coloured, with opacity or with a palette, and with what is to be known of their
//! colours.
//!
//! - [`encode`] makes a file of a whole picture, in the smallest form that has all of it.
//! - [`Writer`] makes one row by row, in a form that is asked for, and has no more than a few rows at a time.
//! - What they make is read by any reader of PNG, `paranoid-png` among them.

mod chunks;
mod filter;
mod whole;

use chunks::Chunk;
use filter::Filters;
pub use paranoid_deflate::Effort;
use paranoid_deflate::Zlib;
use std::fmt;
pub use whole::{Picture, encode};

/// Why no file is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// Memory could not be reserved.
    AllocationFailed,
    /// A side of 0, or of more than 2^31 - 1.
    BadSize,
    /// Bits that there are not for pixels of this kind.
    BadDepth,
    /// A palette of no colours, or of more than its bits can tell.
    BadPalette,
    /// What is told of it does not fit into a file.
    BadFacts,
    /// More samples or fewer than it has, or others than its bits can tell.
    BadSamples,
    /// More rows than it has, or fewer.
    BadRows,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AllocationFailed => "memory could not be reserved",
            Self::BadSize => "a PNG cannot have this size",
            Self::BadDepth => "a PNG cannot have so many bits for these pixels",
            Self::BadPalette => {
                "a palette has to have a colour, and no more than its bits can tell"
            }
            Self::BadFacts => "what is told of the picture does not fit into a PNG",
            Self::BadSamples => "these are not the samples of a row",
            Self::BadRows => "these are not all rows, or more than that",
        })
    }
}

impl std::error::Error for Error {}

impl From<paranoid_deflate::Error> for Error {
    fn from(_: paranoid_deflate::Error) -> Self {
        Self::AllocationFailed
    }
}

/// What a pixel is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pixels<'a> {
    Grey,
    GreyAlpha,
    Rgb,
    Rgba,
    /// A number of one of these colours: red, green, blue, and how opaque it is.
    Palette(&'a [[u8; 4]]),
}

impl Pixels<'_> {
    /// How many samples each has.
    fn count(self) -> usize {
        match self {
            Self::Grey | Self::Palette(_) => 1,
            Self::GreyAlpha => 2,
            Self::Rgb => 3,
            Self::Rgba => 4,
        }
    }

    /// The number that PNG has for it.
    fn number(self) -> u8 {
        match self {
            Self::Grey => 0,
            Self::Rgb => 2,
            Self::Palette(_) => 3,
            Self::GreyAlpha => 4,
            Self::Rgba => 6,
        }
    }
}

/// The form of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Form<'a> {
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels<'a>,
    /// Bits of a sample: 8, or 16 but with a palette; and for grey alone and with a palette 1, 2 and 4 too.
    pub depth: u8,
}

/// The screen that the colours were made on (`mDCV`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mastering {
    /// x and y of red, green, blue and white, each times 50,000.
    pub colours: [u16; 8],
    /// The brightest and the darkest that it shows, in 1/10,000 of a candela for each square metre.
    pub brightest: u32,
    pub darkest: u32,
}

/// What is to be told of a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Facts<'a> {
    /// What the colours are, by the numbers of ITU-T H.273: primaries, transfer, matrix, which has to be 0, and 1 if the whole range is used (`cICP`).
    pub cicp: Option<[u8; 4]>,
    /// The colours' ICC profile: of RGB for colours and palettes, and of grey for the others.
    pub icc: Option<&'a [u8]>,
    /// They are sRGB, and meant to be shown in this way: 0 to 3. Not written if there is a profile, as only one of them can be there.
    pub srgb: Option<u8>,
    /// Gamma times 100,000 (`gAMA`).
    pub gamma: Option<u32>,
    /// White, red, green and blue, x and y of each, times 100,000 (`cHRM`).
    pub chromaticities: Option<[u32; 8]>,
    pub mastering: Option<Mastering>,
    /// How bright the brightest pixel is, and the brightest picture on average, in 1/10,000 of a candela for each square metre (`cLLI`).
    pub light: Option<[u32; 2]>,
    /// Pixels across and down for each metre, or, if this is `false`, only how wide one is for its height (`pHYs`).
    pub density: Option<(u32, u32, bool)>,
    /// What a camera tells of it, as TIFF has it.
    pub exif: Option<&'a [u8]>,
    /// XMP, as text.
    pub xmp: Option<&'a str>,
}

/// Samples, from left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Samples<'a> {
    /// Each in a byte, also if it has fewer bits.
    Eight(&'a [u8]),
    Sixteen(&'a [u16]),
}

/// How much of a row's samples is put together before it is a chunk.
const CHUNK: usize = 1 << 16;
/// The largest number that PNG can have.
const LARGEST: u32 = i32::MAX.cast_unsigned();

/// Makes a file row by row.
pub struct Writer {
    samples: usize,
    depth: u8,
    /// Colours of the palette, or how many there are numbers for.
    numbers: u16,
    rows: u32,
    filters: Filters,
    zlib: Zlib,
    /// The chunk that is being made.
    chunk: Vec<u8>,
}

/// Makes room for so many more.
fn reserve<T>(to: &mut Vec<T>, more: usize) -> Result<(), Error> {
    to.try_reserve(more).map_err(|_e| Error::AllocationFailed)
}

impl fmt::Debug for Writer {
    /// (What it is made of is long, and says nothing.)
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Writer").finish_non_exhaustive()
    }
}

impl Writer {
    /// Puts all that is before the pixels behind what is in `to`.
    ///
    /// # Errors
    ///
    /// If there is no such PNG, or no memory.
    pub fn new(
        form: &Form<'_>,
        facts: &Facts<'_>,
        effort: Effort,
        to: &mut Vec<u8>,
    ) -> Result<Self, Error> {
        if !(1..=LARGEST).contains(&form.width) || !(1..=LARGEST).contains(&form.height) {
            return Err(Error::BadSize);
        }
        let is_right = match (form.pixels, form.depth) {
            (_, 8) | (Pixels::Grey | Pixels::Palette(_), 1 | 2 | 4) => true,
            (own, 16) => !matches!(own, Pixels::Palette(_)),
            _ => false,
        };
        if !is_right {
            return Err(Error::BadDepth);
        }
        let most = 1u16.checked_shl(form.depth.into()).unwrap_or(u16::MAX);
        let numbers = match form.pixels {
            Pixels::Palette(own) => u16::try_from(own.len())
                .ok()
                .filter(|own| (1..=most).contains(own))
                .ok_or(Error::BadPalette)?,
            Pixels::Grey | Pixels::GreyAlpha | Pixels::Rgb | Pixels::Rgba => most,
        };
        let width = usize::try_from(form.width).map_err(|_e| Error::BadSize)?;
        let samples = width.checked_mul(form.pixels.count()).ok_or(Error::BadSize)?;
        let bits = samples.checked_mul(form.depth.into()).ok_or(Error::BadSize)?;
        // (Those of fewer bits than 8 are as small as they are if they are left as they are, and so are numbers of colours.)
        let is_plain = form.depth < 8 || matches!(form.pixels, Pixels::Palette(_));
        let step = form.pixels.count().saturating_mul((form.depth / 8).max(1).into());
        let filters = Filters::new(bits.div_ceil(8), step, is_plain, effort)?;
        let zlib = Zlib::new(effort)?;
        let mut chunk = Vec::new();
        reserve(&mut chunk, CHUNK)?;
        chunks::head(form, facts, to)?;
        Ok(Self { samples, depth: form.depth, numbers, rows: form.height, filters, zlib, chunk })
    }

    /// The next row, whose chunks are put behind what is in `to`, if there are any yet.
    ///
    /// # Errors
    ///
    /// If it is not as long as the form says, or has samples of more bits; if there are no more rows; or no memory. After the first two nothing was
    /// done, and another row can be given.
    pub fn row(&mut self, own: Samples<'_>, to: &mut Vec<u8>) -> Result<(), Error> {
        let rows = self.rows.checked_sub(1).ok_or(Error::BadRows)?;
        let count = match own {
            Samples::Eight(own) => own.len(),
            Samples::Sixteen(own) => own.len(),
        };
        if count != self.samples {
            return Err(Error::BadSamples);
        }
        let row = self.filters.row();
        match own {
            Samples::Eight(own) if self.depth == 8 => {
                // (A number without a colour is nothing that readers agree on.)
                if self.numbers < 256 && own.iter().any(|own| u16::from(*own) >= self.numbers) {
                    return Err(Error::BadSamples);
                }
                row.iter_mut().zip(own).for_each(|(to, own)| *to = *own);
            }
            Samples::Eight(own) if self.depth < 8 => {
                if own.iter().any(|own| u16::from(*own) >= self.numbers) {
                    return Err(Error::BadSamples);
                }
                let depth = u32::from(self.depth);
                let each = usize::try_from(8u32.wrapping_div(depth.max(1))).unwrap_or(1).max(1);
                for (to, own) in row.iter_mut().zip(own.chunks(each)) {
                    // The first is highest. What a last byte has more is 0.
                    let all = (0..each).map(|at| own.get(at).copied().unwrap_or(0));
                    *to = all.fold(0, |to: u8, own| to.wrapping_shl(depth) | own);
                }
            }
            Samples::Sixteen(own) if self.depth == 16 => {
                let pairs = row.as_chunks_mut::<2>().0;
                pairs.iter_mut().zip(own).for_each(|(to, own)| *to = own.to_be_bytes());
            }
            Samples::Eight(_) | Samples::Sixteen(_) => return Err(Error::BadSamples),
        }
        self.zlib.push(self.filters.best(), &mut self.chunk)?;
        self.rows = rows;
        if self.chunk.len() >= CHUNK {
            self.flush(to)?;
        }
        Ok(())
    }

    /// Puts the rest of the file behind what is in `to`.
    ///
    /// # Errors
    ///
    /// If there were not all rows, or there is no memory.
    pub fn finish(mut self, to: &mut Vec<u8>) -> Result<(), Error> {
        if self.rows > 0 {
            return Err(Error::BadRows);
        }
        self.zlib.finish(&mut self.chunk)?;
        for own in self.chunk.chunks(CHUNK) {
            Chunk::new(*b"IDAT", to, own.len())?.put(own)?.end()?;
        }
        Chunk::new(*b"IEND", to, 0)?.end()
    }

    fn flush(&mut self, to: &mut Vec<u8>) -> Result<(), Error> {
        for own in self.chunk.chunks(CHUNK) {
            Chunk::new(*b"IDAT", to, own.len())?.put(own)?.end()?;
        }
        self.chunk.clear();
        Ok(())
    }
}
