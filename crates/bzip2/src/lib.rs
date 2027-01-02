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
//! bzip2: all streams of a file, each block held to its checksum.

mod bits;
mod block;
mod codes;
mod sum;

use bits::Bits;
use block::Tables;
use paranoid_window::Out;
use std::fmt;

/// Why unpacking ended before the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// It does not begin as bzip2 does.
    NotBzip2,
    /// It is right, as far as is known here, and cannot be read here.
    Unsupported(&'static str),
    /// It ends too early.
    CutShort,
    /// It is damaged: what is wrong with it.
    Damaged(&'static str),
    /// What was unpacked has another checksum than is said.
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
            Self::NotBzip2 => f.write_str("not bzip2"),
            Self::Unsupported(what) => write!(f, "cannot be read here: {what}"),
            Self::CutShort => f.write_str("it ends too early"),
            Self::Damaged(what) => write!(f, "damaged: {what}"),
            Self::Sum => f.write_str("the checksum is another"),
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
            paranoid_window::Error::TooFar | paranoid_window::Error::TooMuch => {
                Self::Damaged("a block")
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
    /// All that was unpacked, up to the problem if there is one. **With [`Error::Sum`], the last of it is there and wrong.**
    pub data: Vec<u8>,
    /// Why it ended before the end.
    pub problem: Option<Error>,
    /// How many streams were whole.
    pub streams: usize,
    /// How many bytes are behind the last stream that do not belong to it. Zeros are not counted.
    pub behind: usize,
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

/// What a stream begins with, before a digit that says how long its blocks are.
const MAGIC: [u8; 3] = *b"BZh";
/// How long a block is for each step of that digit.
const LEVEL: usize = 100_000;
/// What a block begins with, in two parts of 24 bits: the digits of pi.
const BLOCK: [u32; 2] = [0x31_4159, 0x26_5359];
/// What a stream ends with: those of the square root of it.
const END: [u32; 2] = [0x17_7245, 0x38_5090];

/// Units for a stream, however small, and for each byte of a checksum.
const STREAM_WORK: u64 = 500;
const SUM_WORK: u64 = 2;

/// The length of the blocks, if a stream begins here.
fn begins(data: &[u8]) -> Option<(usize, &[u8])> {
    let (&level, rest) = data.strip_prefix(&MAGIC)?.split_first()?;
    (b'1'..=b'9')
        .contains(&level)
        .then(|| (LEVEL.saturating_mul(usize::from(level.wrapping_sub(b'0'))), rest))
}

/// One stream; what comes behind it.
fn stream<'a>(
    data: &'a [u8],
    most: usize,
    tables: &mut Tables,
    out: &mut Out,
    meter: &mut Meter,
) -> Result<&'a [u8], Error> {
    meter.spend(1, STREAM_WORK)?;
    let mut bits = Bits::new(data);
    let mut all = 0u32;
    loop {
        let (mark, sum) = ([bits.take(24), bits.take(24)], bits.take(32));
        bits.check()?;
        if mark == END {
            return if sum == all { Ok(bits.rest(data)) } else { Err(Error::Sum) };
        }
        if mark != BLOCK {
            return Err(Error::Damaged("what a block begins with"));
        }
        let begin = out.len();
        let read = block::read(&mut bits, tables, most, out, meter);
        // (Zeros stand for what is missing, and make nonsense: that is not what is wrong.)
        bits.check()?;
        read?;
        meter.spend(out.len().saturating_sub(begin), SUM_WORK)?;
        if sum::crc32(out.from(begin)) != sum {
            return Err(Error::Sum);
        }
        all = all.rotate_left(1) ^ sum;
    }
}

/// Unpacks a file of bzip2: all streams in it, behind each other.
#[must_use]
pub fn unpack(input: &[u8], limits: Limits) -> Unpacked {
    let mut meter = Meter { allowed: limits.max_work, spent: 0 };
    let mut out = Out::new(limits.max_output);
    let mut tables = Tables::new();
    let (mut streams, mut problem, mut data) = (0usize, None, input);
    while let Some((most, rest)) = begins(data) {
        match stream(rest, most, &mut tables, &mut out, &mut meter) {
            Ok(rest) => {
                streams = streams.saturating_add(1);
                data = rest;
            }
            Err(error) => {
                problem = Some(error);
                break;
            }
        }
    }
    if streams == 0 && problem.is_none() {
        problem = Some(Error::NotBzip2);
    }
    let behind =
        if problem.is_none() && data.iter().any(|&byte| byte != 0) { data.len() } else { 0 };
    Unpacked { data: out.into_data(), problem, streams, behind, spent: meter.spent }
}
