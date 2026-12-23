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
//! Paths to coverage, for untrusted drawings (docs/plan.md §4.1h): SVG's shapes, and whatever else
//! draws with lines and curves.
//!
//! A [`Path`] is flattened to an [`Outline`] of straight lines, which may be dashed, stroked and
//! transformed; [`fill`] gives the share of each pixel it covers, a row at a time. Nothing here knows
//! of colour.
//!
//! All work is charged to a [`Meter`], memory is reserved fallibly, and there is no recursion. Any
//! numbers are safe: those that are not finite are taken for 0, and far ones are brought near.

mod fill;
mod geometry;
mod outline;
mod path;
mod stroke;

pub use fill::{Rule, fill};
pub use geometry::{Point, Transform};
pub use outline::Outline;
pub use path::{Path, Segment};
pub use stroke::{Cap, Join, Stroke};

use std::fmt;

/// Why something was not drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// More work than [`Meter::max`].
    WorkLimit,
    /// Memory could not be reserved.
    OutOfMemory,
    /// An outline of more points than [`Outline::MAX_POINTS`].
    TooLarge,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::WorkLimit => "the drawing takes too much work",
            Self::OutOfMemory => "out of memory",
            Self::TooLarge => "a shape has too many points",
        })
    }
}

impl std::error::Error for Error {}

/// The work done, and the most there may be. A unit is about a nanosecond or less.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meter {
    pub spent: u64,
    pub max: u64,
}

impl Meter {
    #[must_use]
    pub fn new(max: u64) -> Self {
        Self { spent: 0, max }
    }

    /// Charges `units`, before the work is done.
    ///
    /// # Errors
    /// [`Error::WorkLimit`] when that is more than is left: the work is then not to be done, and what was
    /// left is gone, so that nothing smaller goes on in its place.
    pub fn spend(&mut self, units: u64) -> Result<(), Error> {
        if units > self.max.saturating_sub(self.spent) {
            self.spent = self.spent.max(self.max);
            return Err(Error::WorkLimit);
        }
        self.spent = self.spent.saturating_add(units);
        Ok(())
    }

    /// Adds `units` of work that is done already, by something that was told what was left.
    ///
    /// # Errors
    /// [`Error::WorkLimit`] when it was more than that.
    pub fn did(&mut self, units: u64) -> Result<(), Error> {
        self.spent = self.spent.saturating_add(units);
        if self.spent > self.max { Err(Error::WorkLimit) } else { Ok(()) }
    }

    pub(crate) fn spend_each(&mut self, count: usize, units: u64) -> Result<(), Error> {
        self.spend(u64::try_from(count).unwrap_or(u64::MAX).saturating_mul(units))
    }
}

pub(crate) fn push<T>(v: &mut Vec<T>, item: T) -> Result<(), Error> {
    v.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    v.push(item);
    Ok(())
}
