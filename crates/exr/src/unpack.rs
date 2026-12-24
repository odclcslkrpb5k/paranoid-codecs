//! Pieces of a picture unpacked.

use crate::head::{Channel, Kind};
use crate::{Error, Meter, b44, dwa, many, piz};

/// Units of work a byte unpacked, for what is packed simply; and a byte of what is packed.
const BYTE_WORK: u64 = 2;
const PACKED_WORK: u64 = 1;

/// In what order the samples of a piece are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Order {
    /// A row after the other, in each of which there are all channels, one after the other.
    Rows,
    /// A channel after the other.
    Channels,
}

/// A piece: where it is in the picture, and what is in it.
pub(crate) struct Block<'a> {
    pub(crate) channels: &'a [Channel<'a>],
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) columns: usize,
    pub(crate) rows: usize,
}

/// One channel's samples in a piece.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Plane {
    pub(crate) kind: Kind,
    pub(crate) even: bool,
    pub(crate) columns: usize,
    pub(crate) rows: usize,
}

impl Plane {
    /// How many bytes a row has, and all.
    pub(crate) fn row(self) -> usize {
        self.columns.saturating_mul(self.kind.bytes())
    }

    pub(crate) fn len(self) -> usize {
        self.row().saturating_mul(self.rows)
    }
}

/// How many of `len` from `from` on are at a multiple of `every`.
pub(crate) fn sampled(from: i32, len: usize, every: u32) -> usize {
    let (from, every) = (i64::from(from), i64::from(every).max(1));
    let end = from.saturating_add(i64::try_from(len).unwrap_or(i64::MAX));
    let before = |v: i64| v.saturating_sub(1).div_euclid(every);
    usize::try_from(before(end).saturating_sub(before(from))).unwrap_or(0)
}

/// Whether a channel has samples in a row.
pub(crate) fn has(channel: &Channel<'_>, y: i32) -> bool {
    i64::from(y).rem_euclid(i64::from(channel.every.1).max(1)) == 0
}

impl Block<'_> {
    pub(crate) fn planes(&self) -> impl Iterator<Item = Plane> {
        self.channels.iter().map(|own| Plane {
            kind: own.kind,
            even: own.even,
            columns: sampled(self.left, self.columns, own.every.0),
            rows: sampled(self.top, self.rows, own.every.1),
        })
    }

    /// How many bytes it has when not packed.
    pub(crate) fn len(&self) -> usize {
        self.planes().fold(0, |all: usize, own| all.saturating_add(own.len()))
    }

    /// The numbers of its rows.
    pub(crate) fn ys(&self) -> impl Iterator<Item = i32> + use<> {
        (self.top..=i32::MAX).take(self.rows)
    }
}

/// Unpacks a piece into `out`, which is as long as it is; in what order it is then, and whether all was there.
pub(crate) fn unpack(
    packing: u8,
    data: &[u8],
    block: &Block<'_>,
    (out, room): (&mut [u8], &mut Room),
    meter: &mut Meter,
) -> Result<(Order, bool), Error> {
    out.fill(0);
    meter.each(out.len(), BYTE_WORK)?;
    meter.each(data.len(), PACKED_WORK)?;
    // (What would not get smaller is as it is.)
    if packing == 0 || data.len() >= out.len() {
        let len = out.len().min(data.len());
        for (slot, &v) in out.iter_mut().zip(data) {
            *slot = v;
        }
        return Ok((Order::Rows, len == out.len()));
    }
    match packing {
        1 => {
            let mut own = many(out.len(), 0)?;
            let known = runs(data, &mut own);
            mend(&mut own, out);
            Ok((Order::Rows, known == out.len()))
        }
        2 | 3 => {
            let (mut own, good) = inflate(data, out.len(), meter)?;
            mend(&mut own, out);
            Ok((Order::Rows, good))
        }
        4 => Ok((Order::Channels, piz::unpack(data, block, out, meter)?)),
        5 => Ok((Order::Rows, pxr24(data, block, out, meter)?)),
        6 | 7 => Ok((Order::Channels, b44::unpack(data, block, out, meter)?)),
        8 | 9 => Ok((Order::Channels, dwa::unpack(data, block, (out, room), meter)?)),
        _ => Err(Error::Unsupported("a packing that is not known")),
    }
}

/// What is worked out once for a file, when it is first wanted.
#[derive(Default)]
pub(crate) struct Room {
    pub(crate) light: Vec<u16>,
}

/// A zlib stream that is to give so many bytes; those not there are 0, and it says whether there were any.
pub(crate) fn inflate(
    data: &[u8],
    len: usize,
    meter: &mut Meter,
) -> Result<(Vec<u8>, bool), Error> {
    let mut work = 0;
    let options = paranoid_inflate::Options {
        limit: len,
        max_work: meter.max.saturating_sub(meter.spent),
        reserve: len,
        verify: false,
        accept_raw: false,
    };
    let found = paranoid_inflate::zlib_with(data, options, &mut work).data;
    meter.spend(work)?;
    let good = found.len() == len;
    if good {
        return Ok((found, true));
    }
    let mut out = many(len, 0u8)?;
    for (slot, &v) in out.iter_mut().zip(&found) {
        *slot = v;
    }
    Ok((out, false))
}

/// Runs: less than 0 is so many bytes as they are; else one more than so many of the next. How many it gave.
pub(crate) fn runs(data: &[u8], out: &mut [u8]) -> usize {
    let len = out.len();
    let mut slots = out.iter_mut();
    let mut rest = data;
    while let Some((&how, after)) = rest.split_first().filter(|_| slots.len() > 0) {
        if how >= 128 {
            let count = 256usize.saturating_sub(how.into());
            let (own, after) = after.split_at_checked(count).unwrap_or((after, &[]));
            own.iter().zip(slots.by_ref()).for_each(|(&v, slot)| *slot = v);
            rest = after;
        } else {
            let Some((&v, after)) = after.split_first() else { break };
            slots.by_ref().take(usize::from(how).saturating_add(1)).for_each(|slot| *slot = v);
            rest = after;
        }
    }
    len.saturating_sub(slots.len())
}

/// Undoes what makes bytes easier to pack: each is how far it is from the one before, and those at even
/// places come before the others.
pub(crate) fn mend(data: &mut [u8], out: &mut [u8]) {
    let mut last = 128u8;
    for v in data.iter_mut() {
        last = last.wrapping_add(*v).wrapping_sub(128);
        *v = last;
    }
    let (even, odd) = data.split_at_checked(data.len().div_ceil(2)).unwrap_or_default();
    let (twos, last) = out.as_chunks_mut::<2>();
    for ((two, &a), &b) in twos.iter_mut().zip(even).zip(odd) {
        *two = [a, b];
    }
    if let (Some(slot), Some(&v)) = (last.first_mut(), even.last()) {
        *slot = v;
    }
}

/// Pixar's: floats without their last 8 bits. Of a row of a channel the highest bytes come first, then the next;
/// and each sample is how far it is from the one before.
fn pxr24(data: &[u8], block: &Block<'_>, out: &mut [u8], meter: &mut Meter) -> Result<bool, Error> {
    let stored = |kind: Kind| if kind == Kind::Float { 3 } else { kind.bytes() };
    let len = block.planes().fold(0usize, |all, own| {
        all.saturating_add(own.columns.saturating_mul(own.rows).saturating_mul(stored(own.kind)))
    });
    let (own, good) = inflate(data, len, meter)?;
    let (mut rest, mut out) = (&own[..], out);
    for y in block.ys() {
        for (channel, plane) in block.channels.iter().zip(block.planes()) {
            if !has(channel, y) {
                continue;
            }
            let columns = plane.columns;
            let (own, after) = rest
                .split_at_checked(columns.saturating_mul(stored(plane.kind)))
                .unwrap_or((rest, &[]));
            rest = after;
            let Some((row, after)) = out.split_at_mut_checked(plane.row()) else {
                return Ok(false);
            };
            out = after;
            let part = |i: usize| own.get(columns.saturating_mul(i)..).unwrap_or_default().iter();
            let mut last = 0u32;
            match plane.kind {
                Kind::Half => {
                    let slots = row.as_chunks_mut::<2>().0.iter_mut();
                    for ((slot, &a), &b) in slots.zip(part(0)).zip(part(1)) {
                        last = last.wrapping_add(u32::from_be_bytes([0, 0, a, b]));
                        let [low, high, ..] = last.to_le_bytes();
                        *slot = [low, high];
                    }
                }
                Kind::Float => {
                    let slots = row.as_chunks_mut::<4>().0.iter_mut();
                    for (((slot, &a), &b), &c) in slots.zip(part(0)).zip(part(1)).zip(part(2)) {
                        last = last.wrapping_add(u32::from_be_bytes([a, b, c, 0]));
                        *slot = last.to_le_bytes();
                    }
                }
                Kind::Whole => {
                    let slots = row.as_chunks_mut::<4>().0.iter_mut();
                    let four = part(0).zip(part(1)).zip(part(2)).zip(part(3));
                    for (slot, (((&a, &b), &c), &d)) in slots.zip(four) {
                        last = last.wrapping_add(u32::from_be_bytes([a, b, c, d]));
                        *slot = last.to_le_bytes();
                    }
                }
            }
        }
    }
    Ok(good)
}
