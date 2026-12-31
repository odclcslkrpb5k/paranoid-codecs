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
//! SVG to pixels, for untrusted files (docs/plan.md §4.1i).
//!
//! [`probe`] gives a drawing's size; [`render`] draws it at any other. Nothing is ever fetched: no
//! file, no address, no font but those the caller hands in. A drawing within another document is handed over
//! element by element ([`Elements`]). All work is charged, memory is reserved
//! fallibly and bounded by [`Limits`], and a damaged drawing shows what comes before the damage
//! ([`Image::complete`] is then false, as it is when it uses something not drawn here yet;
//! [`Image::missing`] tells which).

mod apart;
mod blend;
mod blur;
mod canvas;
mod colour;
mod css;
mod document;
mod draw;
mod effects;
mod elements;
mod filter;
mod fonts;
mod gradient;
mod image;
mod keys;
mod light;
mod marker;
mod missing;
mod noise;
mod paint;
mod shapes;
mod style;
mod text;
mod values;

pub use elements::{Drawing, Elements};
pub use fonts::{Family, Font, Fonts, Library, NoFonts, Query};
pub use image::{NoPictures, Pictures};
pub use missing::Missing;
pub use paranoid_pixels::{Channels, Raster, Size};

use std::fmt;

/// Why a file gives no picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// It is not SVG, or damaged before anything could be drawn.
    NotSvg,
    /// It has no size, or one that is not positive.
    NoSize,
    /// The picture asked for is over [`Limits::max_side`] or [`Limits::max_pixels`].
    TooLarge {
        width: u32,
        height: u32,
    },
    /// Reading it alone takes more than [`Limits::max_work`]. (Drawing that does ends early.)
    WorkLimit,
    OutOfMemory,
    /// In an encoding that is not read.
    Encoding,
    /// No font could be read ([`Library::add`]).
    NoFont,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSvg => f.write_str("not an SVG drawing"),
            Self::NoSize => f.write_str("the drawing has no size"),
            Self::TooLarge { width, height } => {
                write!(f, "a picture of {width} by {height} is over the limit")
            }
            Self::WorkLimit => f.write_str("the drawing takes too much work"),
            Self::OutOfMemory => f.write_str("out of memory"),
            Self::Encoding => f.write_str("an encoding that is not read"),
            Self::NoFont => f.write_str("no font that can be read"),
        }
    }
}

impl std::error::Error for Error {}

impl From<paranoid_vector::Error> for Error {
    fn from(e: paranoid_vector::Error) -> Self {
        match e {
            // (A shape too large is left out where it is drawn; elsewhere, as in a clip path, it ends the work.)
            paranoid_vector::Error::WorkLimit | paranoid_vector::Error::TooLarge => Self::WorkLimit,
            paranoid_vector::Error::OutOfMemory => Self::OutOfMemory,
        }
    }
}

/// What a drawing may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_side: u32,
    pub max_pixels: u64,
    /// Units of work, about a nanosecond each.
    pub max_work: u64,
    /// Elements read; what comes after them is left out. (Each takes some 200 bytes of memory.)
    pub max_elements: usize,
    /// Entities a file may declare, as Illustrator does for its namespaces; with 0, none is expanded, and a file ends where one is used.
    pub max_entities: usize,
    /// Elements within elements while drawing, those `use` brings in included.
    pub max_depth: usize,
    /// Layers at once, for groups that are drawn apart: each as large as the picture.
    pub max_layers: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_side: 1 << 16,
            max_pixels: 1 << 28,
            max_work: 1 << 32,
            max_elements: 1 << 20,
            max_entities: 256,
            max_depth: 128,
            max_layers: 8,
        }
    }
}

/// A drawing's own size, in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Info {
    pub width: f64,
    pub height: f64,
}

/// A picture of a drawing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// RGBA, straight alpha, transparent where nothing is drawn.
    pub raster: Raster,
    /// Whether all of the drawing is there: nothing is [`missing`](Self::missing).
    pub complete: bool,
    /// Why it is not, when it is not. (That it is not does not mean that the file is damaged.)
    pub missing: Missing,
}

/// The size of the drawing in `data`.
///
/// # Errors
/// [`Error`], as [`render`].
pub fn probe(data: &[u8], limits: Limits, work: &mut u64) -> Result<Info, Error> {
    draw::probe(data, limits, work)
}

/// Draws `data` as a picture of `size`, stretched to fill it, its text with `fonts`. The work done is
/// added to `work`, whatever the outcome.
///
/// # Errors
/// [`Error`], when there is nothing to show.
pub fn render(
    data: &[u8],
    size: Size,
    fonts: &dyn Fonts,
    limits: Limits,
    work: &mut u64,
) -> Result<Image, Error> {
    draw::render(data, size, Sources { fonts, pictures: &NoPictures }, limits, work)
}

/// What a drawing only names, and the caller has.
#[derive(Clone, Copy)]
#[expect(missing_debug_implementations, reason = "the caller's own types, which need not have it")]
pub struct Sources<'s> {
    pub fonts: &'s dyn Fonts,
    pub pictures: &'s dyn Pictures,
}

/// As [`render`], with pictures the caller has, by their addresses.
///
/// # Errors
/// [`Error`], when there is nothing to show.
pub fn render_with(
    data: &[u8],
    size: Size,
    sources: Sources<'_>,
    limits: Limits,
    work: &mut u64,
) -> Result<Image, Error> {
    draw::render(data, size, sources, limits, work)
}

pub(crate) fn push<T>(v: &mut Vec<T>, item: T) -> Result<(), Error> {
    v.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    v.push(item);
    Ok(())
}
