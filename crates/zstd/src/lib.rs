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
//! Zstandard (RFC 8878): all frames of a file, each held to what it says of its size and its checksum.

mod bits;
mod block;
mod fse;
mod hash;
mod huffman;

pub use hash::xxh64;

use block::Tables;
use paranoid_window::Out;
use std::fmt;

/// Why unpacking ended before the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// It does not begin as Zstandard does.
    NotZstd,
    /// It is right, as far as is known here, and cannot be read here.
    Unsupported(&'static str),
    /// It ends too early.
    CutShort,
    /// The packed data is damaged: what is wrong with it.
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
            Self::NotZstd => f.write_str("not Zstandard"),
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
            paranoid_window::Error::TooMuch => {
                Self::Damaged("a block that unpacks to more than one may")
            }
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
    /// All that was unpacked, up to the problem if there is one. **With [`Error::Sum`], the last frame's data is there and
    /// wrong.**
    pub data: Vec<u8>,
    /// Why it ended before the end.
    pub problem: Option<Error>,
    /// How many frames there were, without one that has a problem.
    pub frames: usize,
    /// How many bytes were passed over as the format has it: frames that say nothing of the content, and are for other uses.
    pub skipped: usize,
    /// How many bytes stand behind the last frame that are none.
    pub behind: usize,
    /// The work it took.
    pub spent: u64,
}

/// What a frame begins with.
const MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];
/// What a frame that is passed over begins with, behind a byte from 0x50 to 0x5F.
const SKIPPED: [u8; 3] = [0x2A, 0x4D, 0x18];
/// The most bytes that a block unpacks to.
const MAX_BLOCK: usize = 128 << 10;

/// Units for a frame, however small: memory for its tables.
const FRAME_WORK: u64 = 3000;
/// Units for a block, however small.
const BLOCK_WORK: u64 = 200;
/// Units for each packed byte.
const PACKED_WORK: u64 = 8;
/// Units for each byte that it unpacks to: room made and filled, written, and read for the checksum.
const BYTE_WORK: u64 = 2;

/// What may still be done.
#[derive(Debug)]
pub(crate) struct Meter {
    allowed: u64,
    spent: u64,
}

impl Meter {
    /// Charges `each` for so many, before it is done.
    pub(crate) fn spend(&mut self, count: usize, each: u64) -> Result<(), Error> {
        let units = u64::try_from(count).unwrap_or(u64::MAX).saturating_mul(each);
        self.spent = self.spent.saturating_add(units);
        if self.spent > self.allowed { Err(Error::WorkLimit) } else { Ok(()) }
    }
}

/// Takes the first `N` bytes.
fn take<const N: usize>(data: &mut &[u8]) -> Result<[u8; N], Error> {
    let (first, rest) = data.split_first_chunk::<N>().ok_or(Error::CutShort)?;
    *data = rest;
    Ok(*first)
}

/// Takes `count` bytes of a number of eight, the lowest first.
fn number(data: &mut &[u8], count: usize) -> Result<u64, Error> {
    let (first, rest) = data.split_at_checked(count).ok_or(Error::CutShort)?;
    *data = rest;
    let mut all = [0; 8];
    for (to, from) in all.iter_mut().zip(first) {
        *to = *from;
    }
    Ok(u64::from_le_bytes(all))
}

/// What a frame says of itself.
struct Head {
    /// How far back its content may refer.
    window: u64,
    size: Option<u64>,
    has_sum: bool,
}

impl Head {
    fn read(data: &mut &[u8]) -> Result<Self, Error> {
        let [how] = take(data)?;
        if how & 8 != 0 {
            return Err(Error::Unsupported("a frame with a flag that is not known"));
        }
        let is_single = how & 0x20 != 0;
        let mut window = 0;
        if !is_single {
            let [about] = take(data)?;
            let base = 1u64.wrapping_shl(u32::from(about / 8).wrapping_add(10));
            window = base.saturating_add((base / 8).saturating_mul(u64::from(about % 8)));
        }
        let of_dictionary = match how & 3 {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 4,
        };
        // (0 is none.)
        if number(data, of_dictionary)? != 0 {
            return Err(Error::Unsupported("a frame that needs a dictionary"));
        }
        let size = match how / 64 {
            0 if !is_single => None,
            0 => Some(number(data, 1)?),
            1 => Some(number(data, 2)?.saturating_add(256)),
            2 => Some(number(data, 4)?),
            _ => Some(number(data, 8)?),
        };
        if is_single {
            window = size.unwrap_or(0);
        }
        Ok(Self { window, size, has_sum: how & 4 != 0 })
    }
}

/// Unpacks all frames of `input`, each of which is held to its size and its checksum, if it says them.
#[must_use]
pub fn unpack(input: &[u8], limits: Limits) -> Unpacked {
    let mut meter = Meter { allowed: limits.max_work, spent: 0 };
    let mut out = Out::new(limits.max_output);
    let (mut frames, mut skipped, mut problem) = (0usize, 0usize, None);
    let mut rest = input;
    loop {
        let all = rest.len();
        match one(&mut rest, &mut out, &mut meter) {
            Ok(Some(())) => frames = frames.saturating_add(1),
            Ok(None) => skipped = skipped.saturating_add(all.saturating_sub(rest.len())),
            Err(Error::NotZstd) if frames > 0 || skipped > 0 => break,
            Err(why) => {
                problem = Some(why);
                rest = &[];
                break;
            }
        }
        if rest.is_empty() {
            break;
        }
    }
    Unpacked {
        data: out.into_data(),
        problem,
        frames,
        skipped,
        behind: rest.len(),
        spent: meter.spent,
    }
}

/// Unpacks the frame that `rest` begins with; None if it is one to be passed over.
fn one(rest: &mut &[u8], out: &mut Out, meter: &mut Meter) -> Result<Option<()>, Error> {
    let mut data = *rest;
    let magic = take::<4>(&mut data).map_err(|_e| Error::NotZstd)?;
    let [kind, others @ ..] = magic;
    if others == SKIPPED && kind & 0xF0 == 0x50 {
        meter.spend(1, BLOCK_WORK)?;
        let size = usize::try_from(number(&mut data, 4)?).unwrap_or(usize::MAX);
        *rest = data.get(size..).ok_or(Error::CutShort)?;
        return Ok(None);
    }
    if magic != MAGIC {
        return Err(Error::NotZstd);
    }
    meter.spend(1, FRAME_WORK)?;
    let head = Head::read(&mut data)?;
    let most = usize::try_from(head.window).unwrap_or(usize::MAX).min(MAX_BLOCK);
    out.begin_frame(head.window, head.size, data.len());
    let mut tables = Tables::new()?;
    loop {
        let [a, b, c] = take(&mut data)?;
        let word = u32::from_le_bytes([a, b, c, 0]);
        let size = usize::try_from(word / 8).unwrap_or(usize::MAX);
        if size > most {
            return Err(Error::Damaged("a block that is larger than one may be"));
        }
        meter.spend(1, BLOCK_WORK)?;
        out.begin_block(most)?;
        let has = if word / 2 % 4 == 1 { 1 } else { size };
        let content = data.get(..has).ok_or(Error::CutShort)?;
        data = data.get(has..).unwrap_or_default();
        let before = out.len();
        meter.spend(has, PACKED_WORK)?;
        match word / 2 % 4 {
            0 => out.push(content)?,
            1 => out.fill(content.first().copied().unwrap_or(0), size)?,
            2 => tables.block(content, out, meter)?,
            _ => return Err(Error::Damaged("a block of no kind")),
        }
        meter.spend(out.len().saturating_sub(before), BYTE_WORK)?;
        if word & 1 == 1 {
            break;
        }
    }
    let content = out.frame();
    let size = u64::try_from(content.len()).unwrap_or(u64::MAX);
    if head.size.is_some_and(|said| said != size) {
        return Err(Error::Sum);
    }
    if head.has_sum {
        let [a, b, c, d, ..] = xxh64(content, 0).to_le_bytes();
        if take(&mut data)? != [a, b, c, d] {
            return Err(Error::Sum);
        }
    }
    *rest = data;
    Ok(Some(()))
}
