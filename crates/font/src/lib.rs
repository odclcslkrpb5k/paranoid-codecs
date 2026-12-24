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
//! Copied from <https://github.com/odclcslkrpb5k/mainsheet/blob/2daabb7319cfd5b4f0826c82ccf72c50cb5a7dce/crates/font/src/lib.rs>
//! (MIT, the same owner), and adapted (docs/provenance.md).
//!
//! Font files, every byte of which is hostile (docs/plan.md §4.1j): glyph outlines, character maps and
//! metrics, from TrueType and CFF data.
//!
//! - Reading goes through [`Reader`](reader): a field past the end is an error, never a panic;
//!   counts and offsets are checked against what is there before anything is allocated, and memory
//!   is reserved fallibly.
//! - Work is metered: every point, operator and component draws on a [`Fuel`] the caller funds, so
//!   no glyph can cost more than the drawing allows.
//! - Recursion is bounded by explicit depth limits (composite glyphs, subroutines).
//! - No hinting: outlines are taken as designed, and no program in a font is ever run.

mod apply;
pub mod cff;
mod face;
mod indic;
mod khmer;
mod layout;
mod myanmar;
mod picture;
mod reader;
mod syllable;
pub mod truetype;
mod universal;
mod vary;

pub use face::{Face, Metrics, Style};
pub use layout::{Char, Glyph, Shaping};
pub use picture::Picture;

use std::fmt;

/// A point in font units, y up.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// One step of an outline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    MoveTo(Point),
    LineTo(Point),
    /// A quadratic Bézier (TrueType): control point, end.
    QuadTo(Point, Point),
    /// A cubic Bézier (CFF): two control points, end.
    CurveTo(Point, Point, Point),
    Close,
}

/// A glyph's outline, in font units; filled with the non-zero rule.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outline {
    pub ops: Vec<Op>,
}

impl Outline {
    pub(crate) fn push(&mut self, op: Op) -> Result<(), Error> {
        push(&mut self.ops, op)
    }
}

/// Why a font or a glyph could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The data ended, or an offset or count points outside it.
    Truncated,
    /// A required table or structure is missing or malformed.
    Malformed,
    /// A kind of font or table this reader does not handle.
    Unsupported,
    /// Nested deeper than allowed (composite glyphs, subroutines).
    TooDeep,
    /// The fuel ran out.
    Exhausted,
    /// Memory could not be reserved.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Truncated => "the font data is truncated",
            Self::Malformed => "the font data is malformed",
            Self::Unsupported => "a font format this reader does not handle",
            Self::TooDeep => "the font nests deeper than allowed",
            Self::Exhausted => "the work allowed for the font ran out",
            Self::OutOfMemory => "out of memory",
        })
    }
}

impl std::error::Error for Error {}

/// Work a font may still do, in units of about one point or operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fuel {
    left: u64,
}

impl Fuel {
    #[must_use]
    pub const fn new(units: u64) -> Self {
        Self { left: units }
    }

    /// Draws `units`.
    ///
    /// # Errors
    /// [`Error::Exhausted`] if fewer were left (which empties it).
    pub fn spend(&mut self, units: u64) -> Result<(), Error> {
        if let Some(left) = self.left.checked_sub(units) {
            self.left = left;
            Ok(())
        } else {
            self.left = 0;
            Err(Error::Exhausted)
        }
    }

    /// Draws one unit per item of `count`.
    ///
    /// # Errors
    /// [`Error::Exhausted`].
    pub fn spend_usize(&mut self, count: usize) -> Result<(), Error> {
        self.spend(u64::try_from(count).unwrap_or(u64::MAX))
    }

    #[must_use]
    pub fn remaining(&self) -> u64 {
        self.left
    }
}

pub(crate) fn push<T>(v: &mut Vec<T>, item: T) -> Result<(), Error> {
    v.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    v.push(item);
    Ok(())
}

/// An empty list with room for `len`, which is no more than what is there to read.
pub(crate) fn reserved<T>(len: usize) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    Ok(v)
}
