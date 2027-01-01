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
//! Writes JPEG files (ITU-T T.81), grey or coloured, whose picture comes at once or finer and finer (progressive).
//!
//! [`encode`] makes a file of a whole picture, and [`encode_planes`] one of light and colours as films have them: a picture of Motion JPEG. Its codes are always made for that picture, so that it is as small as its quality allows.
//! What it makes is read by any reader of JPEG, `paranoid-jpeg` among them.

mod codes;
mod head;
mod planes;
mod scans;
mod turn;

use std::fmt;

/// Why no file is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// Memory could not be reserved.
    AllocationFailed,
    /// A side of 0, or of more than 65,535.
    BadSize,
    /// Other samples than it should have, or so many for each pixel that there is no JPEG of them.
    BadSamples,
    /// What is told of it does not fit into a file.
    BadFacts,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AllocationFailed => "memory could not be reserved",
            Self::BadSize => "a JPEG cannot have this size",
            Self::BadSamples => "these are not the samples of such a picture",
            Self::BadFacts => "what is told of the picture does not fit into a JPEG",
        })
    }
}

impl std::error::Error for Error {}

/// A picture, whose samples are row by row, those of a pixel together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture<'a> {
    pub width: u32,
    pub height: u32,
    /// Samples of a pixel: 1 is grey, and 3 is red, green and blue. (JPEG has nothing for how opaque it is.)
    pub channels: u8,
    pub samples: &'a [u8],
}

/// A plane of a picture, line by line from the top.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plane<'a> {
    pub samples: &'a [u8],
    /// How many samples it is from a line to the next: as many as it is wide, or more.
    pub pitch: usize,
}

/// A picture as films have it: light, and then how blue and how red it is, each in a plane of its own. Nothing is turned into other colours, and none is made rougher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Planes<'a> {
    pub width: u32,
    pub height: u32,
    /// Light alone, or all three; of colours as many as `colours` says, rounded up.
    pub planes: &'a [Plane<'a>],
    pub colours: Colours,
    /// Black is 0 and white 255, as JPEG has it, and not 16 and 235: then a comment says so, which programs for films know (`CS=ITU601`).
    pub is_full: bool,
}

/// How fine colours are, apart from light and dark, which is always as fine as the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Colours {
    /// As fine as the picture (4:4:4): for drawings and text.
    Full,
    /// Half as many across (4:2:2).
    HalfAcross,
    /// Half as many across and down (4:2:0), as cameras have it. In photographs hardly anybody sees it.
    #[default]
    Half,
}

/// How a file is to be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ways {
    /// 1 to 100: what other programs call it too, whose tables these are. What is lower or higher counts as one of these.
    pub quality: u8,
    pub colours: Colours,
    /// All of the picture comes early, and then finer and finer. Mostly smaller, and slower to make and to read.
    pub is_progressive: bool,
}

impl Default for Ways {
    /// Quality 85, with half the colours, finer and finer.
    fn default() -> Self {
        Self { quality: 85, colours: Colours::Half, is_progressive: true }
    }
}

/// What is to be told of a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Facts<'a> {
    /// The colours' ICC profile: of RGB, or of grey for a grey picture. Without one they are sRGB.
    pub icc: Option<&'a [u8]>,
    /// What a camera tells of it, as TIFF has it.
    pub exif: Option<&'a [u8]>,
    /// XMP, as text.
    pub xmp: Option<&'a str>,
    /// Pixels across and down for each inch.
    pub density: Option<(u16, u16)>,
}

/// Makes room for so many more.
pub(crate) fn reserve<T>(to: &mut Vec<T>, more: usize) -> Result<(), Error> {
    to.try_reserve(more).map_err(|_e| Error::AllocationFailed)
}

/// Makes a JPEG of a picture.
///
/// # Errors
///
/// If there are not as many samples as it says, or there is no such JPEG, or no memory.
pub fn encode(own: &Picture<'_>, ways: &Ways, facts: &Facts<'_>) -> Result<Vec<u8>, Error> {
    let sizes = (u16::try_from(own.width), u16::try_from(own.height));
    let (Ok(width @ 1..), Ok(height @ 1..)) = sizes else { return Err(Error::BadSize) };
    let (wide, high) = (usize::from(width), usize::from(height));
    let count = usize::from(own.channels);
    let all = wide.checked_mul(high).and_then(|own| own.checked_mul(count));
    if !matches!(count, 1 | 3) || all != Some(own.samples.len()) {
        return Err(Error::BadSamples);
    }
    let tables = turn::tables(ways.quality);
    let parts = planes::parts(own.samples, (wide, high), count, ways.colours, &tables)?;
    let mut to = Vec::new();
    head::facts(facts, &mut to)?;
    write(to, (width, height), &parts, (&tables, ways))
}

/// Makes a JPEG of light and colours that are there already, which is a picture of Motion JPEG: for that, [`Ways::is_progressive`] has to be false, and nothing need be told.
/// [`Ways::colours`] counts for nothing here.
///
/// # Errors
///
/// As [`encode`].
pub fn encode_planes(own: &Planes<'_>, ways: &Ways, facts: &Facts<'_>) -> Result<Vec<u8>, Error> {
    let sizes = (u16::try_from(own.width), u16::try_from(own.height));
    let (Ok(width @ 1..), Ok(height @ 1..)) = sizes else { return Err(Error::BadSize) };
    let tables = turn::tables(ways.quality);
    let parts = planes::given(own, (width.into(), height.into()), &tables)?;
    let mut to = Vec::new();
    head::facts(facts, &mut to)?;
    if !own.is_full {
        head::comment(b"CS=ITU601\0", &mut to)?;
    }
    write(to, (width, height), &parts, (&tables, ways))
}

/// Writes all that comes after what is told of the picture.
fn write(
    mut to: Vec<u8>,
    size: (u16, u16),
    parts: &[planes::Part],
    (tables, ways): (&[turn::Table; 2], &Ways),
) -> Result<Vec<u8>, Error> {
    head::frame(size, parts, tables, ways.is_progressive, &mut to)?;
    for scan in scans::of(parts.len(), ways.is_progressive) {
        scans::write(scan, parts, ways.is_progressive, &mut to)?;
    }
    head::end(&mut to)?;
    Ok(to)
}
