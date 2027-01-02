//! The container of `.xz` (its specification, version 1.2.1).

use crate::branch::Processor;
use crate::lzma2;
use crate::sum::{crc64, sha256};
use crate::{Error, Meter, take};
use paranoid_inflate::crc32;
use paranoid_window::Out;

/// What a stream begins and ends with.
const MAGIC: [u8; 6] = [0xFD, b'7', b'z', b'X', b'Z', 0];
const LAST: [u8; 2] = *b"YZ";
/// Numbers of filters: of differences, and LZMA2.
const DELTA: u64 = 3;
const LZMA2: u64 = 0x21;
/// The most filters before LZMA2.
const MAX_BEFORE: usize = 3;

/// Units for a stream or a block, however small.
const HEAD_WORK: u64 = 1000;
/// Units for each byte of an index.
const INDEX_WORK: u64 = 4;
/// Units for each byte of a CRC, of SHA-256, and for a filter.
const CRC_WORK: u64 = 2;
const SHA_WORK: u64 = 12;
const FILTER_WORK: u64 = 4;

/// A number in pieces of 7 bits, the lowest first (1.2).
fn number(data: &mut &[u8]) -> Result<u64, Error> {
    let mut out = 0u64;
    for at in 0..9u32 {
        let [byte] = take(data)?;
        out |= u64::from(byte & 0x7F).wrapping_shl(at.wrapping_mul(7));
        if byte < 0x80 {
            // (Written as short as can be.)
            return if byte == 0 && at > 0 {
                Err(Error::Damaged("a number in a head"))
            } else {
                Ok(out)
            };
        }
    }
    Err(Error::Damaged("a number in a head"))
}

/// Takes what ends with its CRC-32, `len` bytes without that.
fn summed<'a>(data: &mut &'a [u8], len: usize) -> Result<&'a [u8], Error> {
    let (own, mut rest) = data.split_at_checked(len).ok_or(Error::CutShort)?;
    if u32::from_le_bytes(take(&mut rest)?) != crc32(&[own]) {
        return Err(Error::Damaged("the checksum of a head"));
    }
    *data = rest;
    Ok(own)
}

fn to_u64(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

/// The sizes of a block, as the index has them too.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Sizes {
    unpadded: u64,
    unpacked: u64,
}

/// What is done before packing.
#[derive(Clone, Copy)]
enum Filter {
    /// Each byte is told as the difference from the one this far back.
    Delta(usize),
    /// The targets of jumps, in code that begins here.
    Branch(Processor, u32),
}

/// What the head of a block says.
struct Head {
    packed: Option<u64>,
    unpacked: Option<u64>,
    window: u64,
    /// What was done before packing, in that order.
    filters: [Option<Filter>; MAX_BEFORE],
}

impl Head {
    fn read(data: &mut &[u8]) -> Result<Self, Error> {
        let len = data.first().map_or(0, |byte| usize::from(*byte).wrapping_mul(4));
        let mut own = summed(data, len)?;
        let [_, how] = take(&mut own)?;
        if how & 0x3C != 0 {
            return Err(Error::Unsupported("a block with a flag that is not known"));
        }
        let packed = if how & 0x40 != 0 { Some(number(&mut own)?) } else { None };
        let unpacked = if how & 0x80 != 0 { Some(number(&mut own)?) } else { None };
        let (mut filters, mut window) = ([None; MAX_BEFORE], None);
        for at in 0..=usize::from(how % 4) {
            let (kind, len) = (number(&mut own)?, number(&mut own)?);
            let len = usize::try_from(len).unwrap_or(usize::MAX);
            let bad = Error::Damaged("the filters of a block");
            let (about, rest) =
                own.split_at_checked(len).ok_or(Error::Damaged("the head of a block"))?;
            own = rest;
            let is_last = at == usize::from(how % 4);
            match (kind, about, filters.get_mut(at)) {
                (LZMA2, [size], _) if is_last => window = lzma2::window(*size),
                (DELTA, [less], Some(to)) if !is_last => {
                    *to = Some(Filter::Delta(usize::from(*less).wrapping_add(1)));
                }
                (DELTA | LZMA2, ..) => return Err(bad),
                (kind, about, to) => {
                    let processor = Processor::of(kind)
                        .ok_or(Error::Unsupported("a filter that is not known"))?;
                    let start = match *about {
                        [] => 0,
                        [a, b, c, d] => u32::from_le_bytes([a, b, c, d]),
                        _ => return Err(bad),
                    };
                    let Some(to) =
                        to.filter(|_| !is_last && start.is_multiple_of(processor.alignment()))
                    else {
                        return Err(bad);
                    };
                    *to = Some(Filter::Branch(processor, start));
                }
            }
        }
        if own.iter().any(|&b| b != 0) {
            return Err(Error::Unsupported("a block with more in its head"));
        }
        let window = window.ok_or(Error::Damaged("the filters of a block"))?;
        Ok(Self { packed, unpacked, window, filters })
    }
}

/// Adds to each byte the one that is `far` bytes before, 1 to 256: undoes a filter of differences.
pub fn undelta(data: &mut [u8], far: usize) {
    let mut before = [0u8; 256];
    for run in data.chunks_mut(far.clamp(1, 256)) {
        for (own, before) in run.iter_mut().zip(&mut before) {
            *own = own.wrapping_add(*before);
            *before = *own;
        }
    }
}

/// How what was unpacked is summed: the last four bits of the flags of a stream.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    None,
    Crc32,
    Crc64,
    Sha256,
}

impl Check {
    fn of(number: u8) -> Option<Self> {
        match number {
            0 => Some(Self::None),
            1 => Some(Self::Crc32),
            4 => Some(Self::Crc64),
            10 => Some(Self::Sha256),
            _ => None,
        }
    }

    /// Takes the sum, and compares it.
    fn check(self, content: &[u8], data: &mut &[u8], meter: &mut Meter) -> Result<(), Error> {
        let is_right = match self {
            Self::None => true,
            Self::Crc32 => {
                meter.spend(content.len(), CRC_WORK)?;
                u32::from_le_bytes(take(data)?) == crc32(&[content])
            }
            Self::Crc64 => {
                meter.spend(content.len(), CRC_WORK)?;
                u64::from_le_bytes(take(data)?) == crc64(content)
            }
            Self::Sha256 => {
                meter.spend(content.len(), SHA_WORK)?;
                take::<32>(data)? == sha256(content)
            }
        };
        if is_right { Ok(()) } else { Err(Error::Sum) }
    }
}

/// Takes zeros until `len` bytes are a multiple of four.
fn padding(data: &mut &[u8], len: usize) -> Result<(), Error> {
    if len.is_multiple_of(4) {
        return Ok(());
    }
    for _ in len % 4..4 {
        if take(data)? != [0] {
            return Err(Error::Damaged("what fills up a block"));
        }
    }
    Ok(())
}

/// One block.
fn block(data: &mut &[u8], check: Check, out: &mut Out, meter: &mut Meter) -> Result<Sizes, Error> {
    let (all, begin) = (data.len(), out.len());
    meter.spend(1, HEAD_WORK)?;
    let head = Head::read(data)?;
    let before = data.len();
    *data = lzma2::unpack(data, head.window, out, meter)?;
    let packed = before.saturating_sub(data.len());
    let unpacked = to_u64(out.len().saturating_sub(begin));
    if head.packed.is_some_and(|said| said != to_u64(packed))
        || head.unpacked.is_some_and(|said| said != unpacked)
    {
        return Err(Error::Sum);
    }
    // (The last that was used is undone first.)
    for filter in head.filters.iter().rev().flatten() {
        meter.spend(out.from(begin).len(), FILTER_WORK)?;
        match *filter {
            Filter::Delta(far) => undelta(out.from_mut(begin), far),
            Filter::Branch(processor, start) => processor.undo(start, out.from_mut(begin)),
        }
    }
    let in_block = all.saturating_sub(data.len());
    padding(data, packed)?;
    let before = data.len();
    check.check(out.from(begin), data, meter)?;
    let unpadded = to_u64(in_block.saturating_add(before.saturating_sub(data.len())));
    Ok(Sizes { unpadded, unpacked })
}

/// One stream.
fn stream(data: &mut &[u8], out: &mut Out, meter: &mut Meter) -> Result<(), Error> {
    meter.spend(1, HEAD_WORK)?;
    if take(data)? != MAGIC {
        return Err(Error::NotLzma);
    }
    let &[0, flags] = summed(data, 2)? else {
        return Err(Error::Unsupported("a stream with a flag that is not known"));
    };
    let check = Check::of(flags).ok_or(Error::Unsupported("a checksum that is not known"))?;
    let mut blocks: Vec<Sizes> = Vec::new();
    // (The index begins with a 0, where a block has its size.)
    while *data.first().ok_or(Error::CutShort)? != 0 {
        let sizes = block(data, check, out, meter)?;
        blocks.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        blocks.push(sizes);
    }
    let whole = *data;
    let mut index = data.get(1..).unwrap_or_default();
    let bad = Error::Damaged("the index");
    if number(&mut index)? != to_u64(blocks.len()) {
        return Err(bad);
    }
    for own in &blocks {
        meter.spend(20, INDEX_WORK)?;
        let said = Sizes { unpadded: number(&mut index)?, unpacked: number(&mut index)? };
        if said != *own {
            return Err(bad);
        }
    }
    let used = whole.len().saturating_sub(index.len());
    padding(&mut index, used)?;
    let len = whole.len().saturating_sub(index.len());
    summed(data, len)?;
    // The end: its own sum first, the size of the index, and the flags again.
    let sum = u32::from_le_bytes(take(data)?);
    let end = data.get(..6).ok_or(Error::CutShort)?;
    let size = u32::from_le_bytes(take(data)?);
    let again = take::<2>(data)?;
    let is_right =
        sum == crc32(&[end]) && usize::try_from(size) == Ok(len / 4) && again == [0, flags];
    if is_right && take(data)? == LAST {
        Ok(())
    } else {
        Err(Error::Damaged("the end of a stream"))
    }
}

/// All streams, and zeros between and behind them.
pub(crate) fn unpack(mut data: &[u8], out: &mut Out, meter: &mut Meter) -> Result<(), Error> {
    if !data.starts_with(&MAGIC) {
        return Err(Error::NotLzma);
    }
    while !data.is_empty() {
        stream(&mut data, out, meter)?;
        while let Some(rest) = data.strip_prefix(&[0; 4]) {
            data = rest;
        }
    }
    Ok(())
}
