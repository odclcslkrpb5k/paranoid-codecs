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
//! WOFF (1.0) and WOFF2, the packed fonts of the web: [`unpack`] gives back the font that one was made of.
//!
//! What comes out is a font file as any other, as far as this crate can tell: tables are put where the directory
//! says, but what is in them is read by whoever reads fonts, with the same distrust as before.

mod glyphs;
mod sfnt;
mod woff1;
mod woff2;

use std::fmt;

/// Why there is no font.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// It does not begin as a packed font does.
    NotWoff,
    /// It ends before it should.
    Cut,
    /// It is not as the standard has it.
    Wrong(&'static str),
    /// Several fonts in one file.
    Collection,
    /// The font would be larger than allowed.
    TooLarge,
    /// It takes more work than allowed.
    WorkLimit,
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotWoff => "not a packed font",
            Self::Cut => "the font ends too early",
            Self::Wrong(what) => return write!(f, "the packed font is wrong: {what}"),
            Self::Collection => "several fonts in one file",
            Self::TooLarge => "the font is larger than allowed",
            Self::WorkLimit => "the font takes too much work",
            Self::OutOfMemory => "no memory",
        })
    }
}

impl std::error::Error for Error {}

/// What a font may cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes of the font that comes out. While a WOFF2 is unpacked as much again is held.
    pub max_bytes: usize,
    /// The most units of work, of about a nanosecond.
    pub max_work: u64,
}

/// What a file begins with, and so what it is.
const WOFF: &[u8] = b"wOFF";
const WOFF2: &[u8] = b"wOF2";

/// Whether a file begins as a packed font does.
#[must_use]
pub fn is_packed(data: &[u8]) -> bool {
    data.starts_with(WOFF) || data.starts_with(WOFF2)
}

/// The font that a WOFF or WOFF2 was made of. What it took is added to `work`, whatever comes of it.
///
/// # Errors
/// Any [`Error`]: there is no part of a font.
pub fn unpack(data: &[u8], limits: Limits, work: &mut u64) -> Result<Vec<u8>, Error> {
    let mut meter = Meter { left: limits.max_work, work };
    if let Some(rest) = data.strip_prefix(WOFF) {
        woff1::unpack(data, Bytes(rest), limits.max_bytes, &mut meter)
    } else if let Some(rest) = data.strip_prefix(WOFF2) {
        woff2::unpack(Bytes(rest), limits.max_bytes, &mut meter)
    } else {
        Err(Error::NotWoff)
    }
}

/// The work that is left, and where it is added up.
struct Meter<'w> {
    left: u64,
    work: &'w mut u64,
}

impl Meter<'_> {
    fn spend(&mut self, units: u64) -> Result<(), Error> {
        *self.work = self.work.saturating_add(units);
        self.left = self.left.checked_sub(units).ok_or(Error::WorkLimit)?;
        Ok(())
    }

    /// One unit for each byte that is read or written, and what is asked besides.
    fn bytes(&mut self, count: usize) -> Result<(), Error> {
        self.spend(u64::try_from(count).unwrap_or(u64::MAX))
    }
}

/// Bytes that are read from the front, the highest first in each number.
#[derive(Clone, Copy)]
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], Error> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or(Error::Cut)?;
        self.0 = rest;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let (taken, rest) = self.0.split_first_chunk().ok_or(Error::Cut)?;
        self.0 = rest;
        Ok(*taken)
    }

    fn u8(&mut self) -> Result<u8, Error> {
        self.array::<1>().map(|[byte]| byte)
    }

    fn u16(&mut self) -> Result<u16, Error> {
        self.array().map(u16::from_be_bytes)
    }

    fn u32(&mut self) -> Result<u32, Error> {
        self.array().map(u32::from_be_bytes)
    }

    /// A length, of four bytes.
    fn length(&mut self) -> Result<usize, Error> {
        self.u32().map(size)
    }
}

/// What a file says of a size. (One that is larger than memory is larger than any limit.)
fn size(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

/// Appends bytes, as long as there is memory.
fn append(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), Error> {
    out.try_reserve(bytes.len()).map_err(|_e| Error::OutOfMemory)?;
    out.extend_from_slice(bytes);
    Ok(())
}
