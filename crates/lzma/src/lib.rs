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
//! LZMA, as `.xz` and as `.lzma` have it: all of a file, held to its sizes and checksums.

mod branch;
mod lzma2;
mod model;
mod range;
mod sum;
mod xz;

pub use branch::{Bcj2, Processor, unpack_bcj2};
pub use xz::undelta;

use model::{Ended, Model, Properties};
use paranoid_window::Out;
use range::Range;
use std::fmt;

/// Why unpacking ended before the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// It does not begin as the format does.
    NotLzma,
    /// It is right, as far as is known here, and cannot be read here.
    Unsupported(&'static str),
    /// It ends too early.
    CutShort,
    /// It is damaged: what is wrong with it.
    Damaged(&'static str),
    /// What was unpacked has another checksum or another size than is said.
    Sum,
    /// It unpacks to more than the limit.
    Limit,
    /// More work than the caller allows.
    WorkLimit,
    /// Memory could not be reserved.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotLzma => f.write_str("not XZ or LZMA"),
            Self::Unsupported(what) => write!(f, "cannot be read here: {what}"),
            Self::CutShort => f.write_str("it ends too early"),
            Self::Damaged(what) => write!(f, "damaged: {what}"),
            Self::Sum => f.write_str("the checksum or the size is another"),
            Self::Limit => f.write_str("more than the limit"),
            Self::WorkLimit => f.write_str("it takes too much work"),
            Self::OutOfMemory => f.write_str("out of memory"),
        }
    }
}

impl std::error::Error for Error {}

impl From<paranoid_window::Error> for Error {
    fn from(error: paranoid_window::Error) -> Self {
        match error {
            paranoid_window::Error::TooFar => Self::Damaged("a copy from before the beginning"),
            paranoid_window::Error::TooMuch => Self::Damaged("more than it says"),
            paranoid_window::Error::Limit => Self::Limit,
            paranoid_window::Error::OutOfMemory => Self::OutOfMemory,
        }
    }
}

/// What the caller allows.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The most bytes that it may unpack to.
    pub max_output: usize,
    /// The most work, in units of about a nanosecond.
    pub max_work: u64,
}

/// What came of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpacked {
    /// All that was unpacked, up to the problem if there is one. **With [`Error::Sum`], the last of it is there and wrong.**
    pub data: Vec<u8>,
    /// Why it ended before the end.
    pub problem: Option<Error>,
    /// The work it took.
    pub spent: u64,
}

/// What may still be done.
#[derive(Debug)]
pub(crate) struct Meter {
    allowed: u64,
    spent: u64,
}

impl Meter {
    /// Charges `each` for so many, before it is done.
    #[inline]
    pub(crate) fn spend(&mut self, count: usize, each: u64) -> Result<(), Error> {
        let units = u64::try_from(count).unwrap_or(u64::MAX).saturating_mul(each);
        self.spent = self.spent.saturating_add(units);
        if self.spent > self.allowed { Err(Error::WorkLimit) } else { Ok(()) }
    }
}

/// Takes the first `N` bytes.
pub(crate) fn take<const N: usize>(data: &mut &[u8]) -> Result<[u8; N], Error> {
    let (first, rest) = data.split_first_chunk::<N>().ok_or(Error::CutShort)?;
    *data = rest;
    Ok(*first)
}

fn run(limits: Limits, all: impl FnOnce(&mut Out, &mut Meter) -> Result<(), Error>) -> Unpacked {
    let mut meter = Meter { allowed: limits.max_work, spent: 0 };
    let mut out = Out::new(limits.max_output);
    let problem = all(&mut out, &mut meter).err();
    Unpacked { data: out.into_data(), problem, spent: meter.spent }
}

/// Unpacks a file of XZ: all streams in it, each held to its checksums and its index.
#[must_use]
pub fn unpack_xz(input: &[u8], limits: Limits) -> Unpacked {
    run(limits, |out, meter| xz::unpack(input, out, meter))
}

/// The smallest window that LZMA has, whatever a file says.
const SMALLEST_WINDOW: u32 = 1 << 12;
/// How many bytes are unpacked before more room is made.
const PIECE: usize = 1 << 16;

/// Unpacks a file of LZMA alone (`.lzma`), which has no checksum: damage is found only where it makes nonsense.
#[must_use]
pub fn unpack_lzma(input: &[u8], limits: Limits) -> Unpacked {
    run(limits, |out, meter| {
        let mut data = input;
        let [properties] = take(&mut data).map_err(|_e| Error::NotLzma)?;
        let properties = Properties::read(properties).ok_or(Error::NotLzma)?;
        let window = u32::from_le_bytes(take(&mut data)?).max(SMALLEST_WINDOW);
        let size = u64::from_le_bytes(take(&mut data)?);
        // All ones: it is not known, and a mark says where it ends.
        let size = Some(size).filter(|size| *size != u64::MAX);
        if data.len() < 5 {
            return Err(Error::CutShort);
        }
        alone(properties, window, size, data, out, meter)
    })
}

/// Unpacks LZMA as it is within other formats: `properties` and the size are told apart from it.
#[must_use]
pub fn unpack_raw(properties: [u8; 5], size: u64, input: &[u8], limits: Limits) -> Unpacked {
    run(limits, |out, meter| {
        let [first, window @ ..] = properties;
        let properties = Properties::read(first).ok_or(Error::NotLzma)?;
        alone(
            properties,
            u32::from_le_bytes(window).max(SMALLEST_WINDOW),
            Some(size),
            input,
            out,
            meter,
        )
    })
}

/// Unpacks LZMA2 as it is within other formats: `window` is the byte that says how far back copies are from.
#[must_use]
pub fn unpack_lzma2(window: u8, input: &[u8], limits: Limits) -> Unpacked {
    run(limits, |out, meter| {
        let window = lzma2::window(window).ok_or(Error::NotLzma)?;
        lzma2::unpack(input, window, out, meter).map(|_| ())
    })
}

/// All of LZMA, without a head.
fn alone(
    properties: Properties,
    window: u32,
    size: Option<u64>,
    data: &[u8],
    out: &mut Out,
    meter: &mut Meter,
) -> Result<(), Error> {
    let mut range =
        Range::new(data).ok_or(if data.len() < 5 { Error::CutShort } else { Error::NotLzma })?;
    let mut model = Model::new(properties, meter)?;
    out.begin_frame(window.into(), size, data.len());
    let mut left = size.map_or(usize::MAX, |size| usize::try_from(size).unwrap_or(usize::MAX));
    // (A copy may reach 272 bytes over the end of a piece: room is made for these, and the next piece is as much shorter.)
    loop {
        let before = out.len();
        out.begin_piece(PIECE.min(left), left)?;
        let ended = model.run(&mut range, out, meter)?;
        left = left.saturating_sub(out.len().saturating_sub(before));
        if ended == Ended::Marked {
            break;
        }
        if left == 0 {
            // There may be a mark all the same.
            if !range.is_done() {
                let mark = model.mark(&mut range, out);
                if range.rest().is_none() {
                    return Err(Error::CutShort);
                }
                mark?;
            }
            break;
        }
    }
    if size.is_some() && left > 0 {
        return Err(Error::Sum);
    }
    if range.rest().is_none() {
        return Err(Error::CutShort);
    }
    if range.is_done() { Ok(()) } else { Err(Error::Damaged("the packed data")) }
}
