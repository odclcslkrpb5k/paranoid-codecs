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
//! Gzip (RFC 1952): one member, or several behind each other, which are one file together.

use std::fmt;

/// Why unpacking ended before the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// It does not begin as gzip does.
    NotGzip,
    /// A head asks for something that is not known, or its own sum is wrong.
    Head,
    /// The packed data is damaged, or ends too early.
    Damaged(paranoid_inflate::Error),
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
            Self::NotGzip => f.write_str("not gzip"),
            Self::Head => f.write_str("a head that is not known, or damaged"),
            Self::Damaged(why) => write!(f, "damaged: {why}"),
            Self::Sum => f.write_str("the checksum or the size is another"),
            Self::Limit => f.write_str("more than the limit"),
            Self::WorkLimit => f.write_str("it takes too much work"),
            Self::OutOfMemory => f.write_str("out of memory"),
        }
    }
}

impl std::error::Error for Error {}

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
    /// All that was unpacked, up to the problem if there is one.
    pub data: Vec<u8>,
    /// Why it ended before the end. **With [`Error::Sum`], the last member's data is there and wrong.**
    pub problem: Option<Error>,
    /// How many members there were, without one that has a problem.
    pub members: usize,
    /// How many bytes stand behind the last member that are no member. Zeros that fill up a tape are not counted.
    pub behind: usize,
    /// The work it took.
    pub spent: u64,
}

/// Units for a member, however small: memory for it, and its tables.
const MEMBER_WORK: u64 = 4000;
/// Units for each byte of packed data.
const PACKED_WORK: u64 = 4;
/// Units for each byte that it unpacks to: written, read for the checksum, and perhaps moved.
const BYTE_WORK: u64 = 4;

/// What gzip begins with, and the only way to pack there is: deflate.
const MAGIC: [u8; 3] = [0x1F, 0x8B, 8];

/// A head of a member, in front of `data`: what comes after it. The outer None is an end within it.
fn after_head(data: &[u8]) -> Option<Result<&[u8], Error>> {
    let (head, mut rest) = data.split_first_chunk::<10>()?;
    let [_, _, _, flags, ..] = *head;
    if flags & 0xE0 != 0 {
        return Some(Err(Error::Head));
    }
    if flags & 4 != 0 {
        let (len, after) = rest.split_first_chunk::<2>()?;
        rest = after.get(usize::from(u16::from_le_bytes(*len))..)?;
    }
    // A name and a remark, each up to a 0.
    for flag in [8, 16] {
        if flags & flag != 0 {
            let mut parts = rest.splitn(2, |&b| b == 0);
            parts.next()?;
            rest = parts.next()?;
        }
    }
    if flags & 2 != 0 {
        let (sum, after) = rest.split_first_chunk::<2>()?;
        let before = data.get(..data.len().saturating_sub(rest.len()))?;
        let [low, high, ..] = paranoid_inflate::crc32(&[before]).to_le_bytes();
        if [low, high] != *sum {
            return Some(Err(Error::Head));
        }
        rest = after;
    }
    Some(Ok(rest))
}

/// Unpacks all members of `input`, each of which is held to its checksum and its size.
#[must_use]
pub fn unpack(input: &[u8], limits: Limits) -> Unpacked {
    let mut out = Unpacked { data: Vec::new(), problem: None, members: 0, behind: 0, spent: 0 };
    let mut rest = input;
    loop {
        match member(rest, limits, &mut out) {
            Ok(after) => rest = after,
            Err(why) => {
                out.problem = Some(why);
                return out;
            }
        }
        out.members = out.members.saturating_add(1);
        if !rest.starts_with(&MAGIC) {
            break;
        }
    }
    let zeros = rest.iter().take_while(|&&b| b == 0);
    if zeros.zip(1..=rest.len()).last().is_none_or(|(_, count)| count != rest.len()) {
        out.behind = rest.len();
    }
    out
}

/// Unpacks the member that `data` begins with, and adds it to `out`; what comes after it.
fn member<'a>(data: &'a [u8], limits: Limits, out: &mut Unpacked) -> Result<&'a [u8], Error> {
    let to_u64 = |count: usize| u64::try_from(count).unwrap_or(u64::MAX);
    let mut spend = |units: u64| {
        out.spent = out.spent.saturating_add(units);
        if out.spent > limits.max_work {
            Err(Error::WorkLimit)
        } else {
            Ok(limits.max_work.saturating_sub(out.spent))
        }
    };
    if !data.starts_with(&MAGIC) {
        return Err(Error::NotGzip);
    }
    spend(MEMBER_WORK)?;
    let cut = Error::Damaged(paranoid_inflate::Error::Truncated);
    let packed = after_head(data).ok_or(cut)??;
    // The head was looked at once, and some of it twice.
    let left = spend(to_u64(data.len().saturating_sub(packed.len())).saturating_mul(PACKED_WORK))?;
    // What it unpacks to is not known before: no more is allowed than can be paid.
    let most = limits.max_output.saturating_sub(out.data.len());
    let paid = usize::try_from(left / BYTE_WORK).unwrap_or(usize::MAX);
    let how = paranoid_inflate::Raw { limit: most.min(paid), reserve: 0, max_work: left };
    let mut work = 0;
    let (new, used) = paranoid_inflate::inflate_used(packed, how, &mut work);
    let bytes = to_u64(new.data.len()).saturating_mul(BYTE_WORK);
    let all = work.saturating_add(bytes).saturating_add(to_u64(used).saturating_mul(PACKED_WORK));
    let is_paid = spend(all);
    let sum = paranoid_inflate::crc32(&[&new.data]);
    // (How many, modulo 2^32.)
    let size = to_u64(new.data.len()) & u64::from(u32::MAX);
    if out.data.is_empty() {
        out.data = new.data;
    } else {
        out.data.try_reserve(new.data.len()).map_err(|_e| Error::OutOfMemory)?;
        out.data.extend_from_slice(&new.data);
    }
    match new.problem {
        None => {}
        Some(paranoid_inflate::Error::OutputLimit { .. }) if paid < most => {
            return Err(Error::WorkLimit);
        }
        Some(paranoid_inflate::Error::OutputLimit { .. }) => return Err(Error::Limit),
        Some(paranoid_inflate::Error::WorkLimit) => return Err(Error::WorkLimit),
        Some(paranoid_inflate::Error::AllocationFailed) => return Err(Error::OutOfMemory),
        Some(why) => return Err(Error::Damaged(why)),
    }
    is_paid?;
    let rest = packed.get(used..).ok_or(cut)?;
    let (said, rest) = rest.split_first_chunk::<4>().ok_or(cut)?;
    let (len, after) = rest.split_first_chunk::<4>().ok_or(cut)?;
    if u32::from_le_bytes(*said) != sum || u64::from(u32::from_le_bytes(*len)) != size {
        return Err(Error::Sum);
    }
    Ok(after)
}
