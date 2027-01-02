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
//! `PPMd`, variant H, as 7z archives have it: each byte is predicted by those before it.

mod decode;
mod model;

pub use decode::RarRange;
use decode::{Range, byte};
use model::{MOST_ORDER, Model};
use std::fmt;

/// Why unpacking ended before the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// It ends too early.
    CutShort,
    /// It is damaged: what is wrong with it.
    Damaged(&'static str),
    /// It unpacks to more than the limit, or needs more memory.
    Limit,
    /// More work than the caller allows.
    WorkLimit,
    /// Memory could not be reserved.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CutShort => f.write_str("it ends too early"),
            Self::Damaged(what) => write!(f, "damaged: {what}"),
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
    /// The most bytes to unpack.
    pub max_output: usize,
    /// The most bytes of memory for the model, beside the output.
    pub max_memory: usize,
    /// The most work, in units of about a nanosecond.
    pub max_work: u64,
}

/// What was unpacked, also if there was a problem on the way.
#[derive(Debug)]
pub struct Unpacked {
    /// The bytes up to the end, or to the problem.
    pub data: Vec<u8>,
    /// Why it ended before the end.
    pub problem: Option<Error>,
    /// How much work it was.
    pub spent: u64,
}

/// How the packer was set.
#[derive(Debug, Clone, Copy)]
pub struct Settings {
    /// How many bytes before a byte are looked at, at most: 2 to 64.
    pub order: u8,
    /// How much memory the model has, in bytes: from 2 KB to nearly 4 GB. When it is full, all is forgotten.
    pub memory: u32,
}

impl Settings {
    /// The five bytes that 7z keeps them in.
    #[must_use]
    pub const fn from_7z(properties: [u8; 5]) -> Self {
        let [order, a, b, c, d] = properties;
        Self { order, memory: u32::from_le_bytes([a, b, c, d]) }
    }
}

/// The least and the most memory that there may be.
const LEAST_MEMORY: u32 = 1 << 11;
const MOST_MEMORY: u32 = u32::MAX - 36;
/// Units for each byte, and for each byte of memory that is made zero.
const BYTE_WORK: u64 = 120;
const ZERO_WORK: u64 = 1;
/// Bytes that are kept before they are added to the output.
const AT_ONCE: usize = 4096;
/// More memory than this, and for each byte more than this and for each byte of the order, is never filled.
///
/// A byte makes at most one context of 12 bytes for each order, and adds itself to as many lists. Lists grow in steps, and
/// all steps to the longest together are 2,150 units for 256 bytes: 101 bytes for each. A list may also be cut
/// down once for each byte, and grow again to its 128 units. An eighth of the memory is not for these, and the
/// text has less of it than there is.
const MEMORY_AT_LEAST: usize = 16_384;
const MEMORY_A_BYTE: usize = 1_800;
const MEMORY_AN_ORDER: usize = 140;

/// Unpacks `size` bytes.
///
/// # Examples
/// ```
/// use paranoid_ppmd::{Error, Limits, Settings, unpack};
/// let limits = Limits { max_output: 1000, max_memory: 1 << 24, max_work: 1_000_000 };
/// let out = unpack(&[0, 1], Settings { order: 6, memory: 1 << 24 }, 5, limits);
/// assert_eq!(out.problem, Some(Error::CutShort));
/// ```
#[must_use]
pub fn unpack(input: &[u8], settings: Settings, size: u64, limits: Limits) -> Unpacked {
    let mut out = Unpacked { data: Vec::new(), problem: None, spent: 0 };
    out.problem = all(input, settings, size, limits, &mut out).err();
    out
}

/// The model for RAR 3, whose packed data has bytes and orders in one: they are read one by one.
pub struct RarModel(Model);

impl fmt::Debug for RarModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RarModel").finish_non_exhaustive()
    }
}

impl RarModel {
    /// A new model. `max_work` is for it, and for all that is read with it.
    ///
    /// # Errors
    /// [`Error::Damaged`], [`Error::WorkLimit`], [`Error::OutOfMemory`].
    pub fn new(settings: Settings, max_work: u64) -> Result<Self, Error> {
        let order = usize::from(settings.order);
        if !is_right(settings) {
            return Err(Error::Damaged("the settings"));
        }
        let len = usize::try_from(settings.memory).unwrap_or(usize::MAX);
        let work = u64::try_from(len).unwrap_or(u64::MAX).saturating_mul(ZERO_WORK);
        if work > max_work {
            return Err(Error::WorkLimit);
        }
        let mut model = Model::new(zeros(len)?, order);
        model.work = model.work.saturating_add(work);
        Ok(Self(model))
    }

    /// The next byte. What is made of bytes that are not there is not told from others: see [`RarRange::read`].
    ///
    /// # Errors
    /// [`Error::Damaged`].
    #[inline]
    pub fn byte(&mut self, range: &mut RarRange<'_>) -> Result<u8, Error> {
        self.0.work = self.0.work.saturating_add(BYTE_WORK);
        byte(&mut self.0, range)
    }

    /// The work that was done since this was asked before.
    #[inline]
    pub fn take_work(&mut self) -> u64 {
        std::mem::take(&mut self.0.work)
    }
}

fn is_right(settings: Settings) -> bool {
    (2..=MOST_ORDER).contains(&usize::from(settings.order))
        && (LEAST_MEMORY..=MOST_MEMORY).contains(&settings.memory)
}

fn zeros(len: usize) -> Result<Vec<u8>, Error> {
    let mut memory = Vec::new();
    memory.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    memory.resize(len, 0);
    Ok(memory)
}

fn all(
    input: &[u8],
    settings: Settings,
    size: u64,
    limits: Limits,
    out: &mut Unpacked,
) -> Result<(), Error> {
    let order = usize::from(settings.order);
    if !is_right(settings) {
        return Err(Error::Damaged("the settings"));
    }
    let size = usize::try_from(size).ok().filter(|size| *size <= limits.max_output);
    let size = size.ok_or(Error::Limit)?;
    let mut range = Range::new(input)?;
    // What can never be filled is not taken: what is made is the same.
    let a_byte = order.saturating_mul(MEMORY_AN_ORDER).saturating_add(MEMORY_A_BYTE);
    let needed = size.saturating_mul(a_byte).saturating_add(MEMORY_AT_LEAST);
    let len = usize::try_from(settings.memory).unwrap_or(usize::MAX).min(needed);
    if len > limits.max_memory {
        return Err(Error::Limit);
    }
    out.spent = u64::try_from(len).unwrap_or(u64::MAX).saturating_mul(ZERO_WORK);
    if out.spent > limits.max_work {
        return Err(Error::WorkLimit);
    }
    let mut model = Model::new(zeros(len)?, order);
    let allowed = limits.max_work.saturating_sub(out.spent);
    let mut problem = None;
    let mut piece = [0; AT_ONCE];
    let mut left = size;
    while left > 0 && problem.is_none() {
        let wanted = left.min(AT_ONCE);
        let mut made = 0usize;
        for to in piece.iter_mut().take(wanted) {
            model.work = model.work.saturating_add(BYTE_WORK);
            if model.work > allowed {
                problem = Some(Error::WorkLimit);
                break;
            }
            match byte(&mut model, &mut range) {
                // (What was made of bytes that are not there is nothing.)
                _ if range.is_short() => problem = Some(Error::CutShort),
                Err(why) => problem = Some(why),
                Ok(own) => {
                    *to = own;
                    made = made.wrapping_add(1);
                    continue;
                }
            }
            break;
        }
        left = left.saturating_sub(wanted);
        out.data.try_reserve(made).map_err(|_e| Error::OutOfMemory)?;
        out.data.extend_from_slice(piece.get(..made).unwrap_or_default());
    }
    out.spent = out.spent.saturating_add(model.work);
    if problem.is_none() && model.work > allowed {
        problem = Some(Error::WorkLimit);
    }
    match problem {
        Some(why) => Err(why),
        None if range.is_done() => Ok(()),
        None => Err(Error::Damaged("the end of the packed data")),
    }
}
