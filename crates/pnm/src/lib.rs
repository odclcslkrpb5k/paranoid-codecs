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
//! A decoder of Netpbm's formats held to the Paranoid standard (docs/plan.md): PBM, PGM and PPM, written out
//! and binary (P1 to P6), and PAM (P7). No `unsafe`, no panics, every limit enforced and all work paid for
//! before it is done.
//!
//! [`probe`] reads the header; [`decode`] gives the picture, grey or in colours and with alpha as the file
//! has it, its samples brought to eight bits. They are Netpbm's, checked in the gate. A file cut
//! short is given as far as it goes: what is missing is 0, and [`Image::complete`] says so.

pub use paranoid_pixels::{Channels, Raster, Size};
use std::fmt;

/// Units of work a sample made, and a byte of the file.
const SAMPLE_WORK: u64 = 4;
const BYTE_WORK: u64 = 3;

/// Why a PNM could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
    Truncated,
    /// Not a valid PNM.
    Corrupt(&'static str),
    /// Larger than the [`Limits`] allow; refused before anything was allocated.
    TooLarge { width: u32, height: u32 },
    /// The work would pass [`Limits::max_work`]; refused before it began.
    WorkLimit,
    /// Memory for the decode could not be had.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the PNM data is truncated"),
            Self::Corrupt(what) => write!(f, "corrupt PNM: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} PNM is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the PNM needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the PNM"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_side: u32,
    pub max_pixels: u64,
    /// The most work, in units of about a nanosecond.
    pub max_work: u64,
}

impl Default for Limits {
    /// 2^24 a side, 200 MP (Cartouche's default), and 2^34 units of work (about 17 seconds).
    fn default() -> Self {
        Self { max_side: 1 << 24, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// What the header says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub channels: Channels,
    /// The number that is all of a channel: 1 to 65535.
    pub most: u16,
}

/// A decoded picture. (Of a file that holds several the first.)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub raster: Raster,
    /// Whether all of it was there and right.
    pub complete: bool,
}

/// How samples are written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    /// As numbers, with white space between.
    Written,
    /// As single digits, 1 for black, with or without white space.
    WrittenBits,
    /// Eight to a byte, 1 for black, each row from a byte of its own.
    Bits,
    /// A byte each, or two, the high one first.
    Bytes,
    Pairs,
}

/// What is said of a file that is something else.
const NONE: Error = Error::Corrupt("it does not begin as a PNM does");
/// And of one whose header is wrong.
const WRONG: Error = Error::Corrupt("a header that says nothing");

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C)
}

/// Text with white space and remarks, which go from `#` to the end of the line.
struct Text<'a> {
    rest: &'a [u8],
}

impl Text<'_> {
    fn skip(&mut self) {
        while let Some((&b, rest)) = self.rest.split_first() {
            if b == b'#' {
                let end = rest.iter().position(|&b| b == b'\n' || b == b'\r');
                self.rest = end.and_then(|end| rest.get(end..)).unwrap_or_default();
            } else if is_space(b) {
                self.rest = rest;
            } else {
                return;
            }
        }
    }

    /// The next number; `None` at the end, or where there is none. (One too large is as large as can be.)
    fn number(&mut self) -> Option<u32> {
        self.skip();
        let mut v: Option<u32> = None;
        while let Some((&b, rest)) = self.rest.split_first()
            && b.is_ascii_digit()
        {
            let digit = u32::from(b.wrapping_sub(b'0'));
            v = Some(v.unwrap_or(0).saturating_mul(10).saturating_add(digit));
            self.rest = rest;
        }
        v
    }

    fn header(&mut self) -> Result<u32, Error> {
        let v = self.number();
        v.ok_or(if self.rest.is_empty() { Error::Truncated } else { WRONG })
    }
}

/// A picture's header, and what is after it.
struct File<'a> {
    info: Info,
    size: Size,
    how: How,
    rest: &'a [u8],
}

impl<'a> File<'a> {
    fn read(data: &'a [u8], limits: Limits) -> Result<Self, Error> {
        let Some((&[p, kind, after], _)) = data.split_first_chunk::<3>() else {
            let short = data.first().is_none_or(|&b| b == b'P')
                && data.get(1).is_none_or(|b| (b'1'..=b'7').contains(b));
            return Err(if short { Error::Truncated } else { NONE });
        };
        if p != b'P' || !(b'1'..=b'7').contains(&kind) || !(is_space(after) || after == b'#') {
            return Err(NONE);
        }
        let mut text = Text { rest: data.get(2..).unwrap_or_default() };
        if kind == b'7' {
            return Self::pam(text.rest, limits);
        }
        let (width, height) = (text.header()?, text.header()?);
        let bits = matches!(kind, b'1' | b'4');
        let most = if bits { 1 } else { text.header()? };
        let written = kind <= b'3';
        // One byte of white space ends the header; a remark right here is part of it, with its line.
        let rest = match text.rest.split_first() {
            _ if written => text.rest,
            Some((&b, rest)) if is_space(b) => rest,
            Some((&b'#', rest)) => {
                let end = rest.iter().position(|&b| b == b'\n').ok_or(Error::Truncated)?;
                rest.get(end.saturating_add(1)..).unwrap_or_default()
            }
            Some(_) => return Err(WRONG),
            None => return Err(Error::Truncated),
        };
        let channels = if matches!(kind, b'3' | b'6') { Channels::RGB } else { Channels::GREY };
        let how = match kind {
            b'1' => How::WrittenBits,
            b'2' | b'3' => How::Written,
            b'4' => How::Bits,
            _ if most < 256 => How::Bytes,
            _ => How::Pairs,
        };
        Self::new((width, height), channels, most, how, rest, limits)
    }

    /// A PAM's header: a line for each thing, up to `ENDHDR`.
    fn pam(rest: &'a [u8], limits: Limits) -> Result<Self, Error> {
        let mut rest = rest;
        let [mut width, mut height, mut depth, mut most] = [None; 4];
        loop {
            let end = rest.iter().position(|&b| b == b'\n').ok_or(Error::Truncated)?;
            let (line, after) = rest.split_at_checked(end).ok_or(Error::Truncated)?;
            rest = after.get(1..).unwrap_or_default();
            let line = line.trim_ascii();
            let end = line.iter().position(|&b| is_space(b)).unwrap_or(line.len());
            let (name, value) = line.split_at_checked(end).ok_or(WRONG)?;
            let slot = match name {
                b"ENDHDR" => break,
                b"WIDTH" => &mut width,
                b"HEIGHT" => &mut height,
                b"DEPTH" => &mut depth,
                b"MAXVAL" => &mut most,
                // (What the samples mean is known by how many there are.)
                b"" | b"TUPLTYPE" => continue,
                _ if name.starts_with(b"#") => continue,
                _ => return Err(WRONG),
            };
            *slot = Some(Text { rest: value }.number().ok_or(WRONG)?);
        }
        let of = |v: Option<u32>| v.ok_or(WRONG);
        let depth = of(depth)?;
        let channels = u8::try_from(depth)
            .ok()
            .and_then(|count| Channels::new(count, matches!(count, 2 | 4)))
            .ok_or(Error::Corrupt("a PAM of no or more than four channels"))?;
        let most = of(most)?;
        let how = if most < 256 { How::Bytes } else { How::Pairs };
        Self::new((of(width)?, of(height)?), channels, most, how, rest, limits)
    }

    fn new(
        (width, height): (u32, u32),
        channels: Channels,
        most: u32,
        how: How,
        rest: &'a [u8],
        limits: Limits,
    ) -> Result<Self, Error> {
        let most = u16::try_from(most).ok().filter(|&most| most > 0);
        let most = most.ok_or(Error::Corrupt("samples of 0 or more than 65535 levels"))?;
        let size = Size::new(width, height).ok_or(Error::Corrupt("a picture of no pixels"))?;
        if width > limits.max_side || height > limits.max_side || size.pixels() > limits.max_pixels
        {
            return Err(Error::TooLarge { width, height });
        }
        Ok(Self { info: Info { width, height, channels, most }, size, how, rest })
    }
}

/// What the header says.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    File::read(data, limits).map(|file| file.info)
}

/// The picture.
///
/// # Errors
/// As [`Error`] says.
pub fn decode(data: &[u8], limits: Limits) -> Result<Image, Error> {
    decode_metered(data, limits, &mut 0)
}

/// [`decode`], which also says how much work it was.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(data: &[u8], limits: Limits, work: &mut u64) -> Result<Image, Error> {
    *work = 0;
    let File { info, size, how, rest } = File::read(data, limits)?;
    let len = paranoid_pixels::sample_len(size, info.channels).map_err(|_e| Error::OutOfMemory)?;
    let of =
        |count: usize, units: u64| u64::try_from(count).unwrap_or(u64::MAX).saturating_mul(units);
    let cost = of(len, SAMPLE_WORK).saturating_add(of(data.len(), BYTE_WORK));
    if cost > limits.max_work {
        return Err(Error::WorkLimit);
    }
    *work = cost;
    let mut samples = Vec::new();
    samples.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    samples.resize(len, 0u8);
    let level = |v: u32| {
        let most = u32::from(info.most);
        let sum = v.min(most).saturating_mul(255).saturating_add(most / 2);
        u8::try_from(sum.checked_div(most).unwrap_or(0)).unwrap_or(u8::MAX)
    };
    let complete = match how {
        How::Written => {
            let mut text = Text { rest };
            samples.iter_mut().all(|slot| text.number().map(|v| *slot = level(v)).is_some())
        }
        How::WrittenBits => {
            let mut text = Text { rest };
            samples.iter_mut().all(|slot| {
                text.skip();
                let Some((&b @ (b'0' | b'1'), rest)) = text.rest.split_first() else {
                    return false;
                };
                text.rest = rest;
                *slot = if b == b'1' { 0 } else { 255 };
                true
            })
        }
        How::Bits => {
            let width = usize::try_from(info.width).unwrap_or(usize::MAX).max(1);
            let mut left = rest;
            for row in samples.chunks_mut(width) {
                let (own, after) = left.split_at_checked(width.div_ceil(8)).unwrap_or((left, &[]));
                left = after;
                for (slots, &byte) in row.chunks_mut(8).zip(own) {
                    for (slot, bit) in slots.iter_mut().zip([128u8, 64, 32, 16, 8, 4, 2, 1]) {
                        *slot = if byte & bit == 0 { 255 } else { 0 };
                    }
                }
            }
            let rows = usize::try_from(info.height).unwrap_or(usize::MAX);
            rest.len() >= rows.saturating_mul(width.div_ceil(8))
        }
        How::Bytes => {
            // (A table: there are few levels, and many samples.)
            let mut levels = [0u8; 256];
            for (slot, v) in levels.iter_mut().zip(0..) {
                *slot = level(v);
            }
            for (slot, &v) in samples.iter_mut().zip(rest) {
                *slot = levels.get(usize::from(v)).copied().unwrap_or(0);
            }
            rest.len() >= len
        }
        How::Pairs => {
            let pairs = rest.as_chunks::<2>().0;
            for (slot, &pair) in samples.iter_mut().zip(pairs) {
                *slot = level(u32::from(u16::from_be_bytes(pair)));
            }
            pairs.len() >= len
        }
    };
    let raster = Raster::new(size, info.channels, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok(Image { raster, complete })
}
