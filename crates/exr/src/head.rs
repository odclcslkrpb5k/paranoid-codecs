//! What comes before the pixels: attributes, each with a name, a kind and a length, for each part of a file.

use crate::{Error, Meter, push};
use paranoid_pixels::Primaries;

/// What a file begins with.
const MARK: [u8; 4] = [0x76, 0x2F, 0x31, 0x01];
/// Units of work an attribute, and a byte of the list of channels.
const ATTRIBUTE_WORK: u64 = 32;
const CHANNEL_WORK: u64 = 4;
/// Flags beside the version: one part in tiles; pixels of many depths; more than one part.
const TILES: u32 = 0x200;
const DEEP: u32 = 0x800;
const PARTS: u32 = 0x1000;
/// The most parts a file may have.
const MAX_PARTS: usize = 1024;

/// What samples are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Whole,
    Half,
    Float,
}

impl Kind {
    pub(crate) fn of(number: u32) -> Option<Self> {
        match number {
            0 => Some(Self::Whole),
            1 => Some(Self::Half),
            2 => Some(Self::Float),
            _ => None,
        }
    }

    pub(crate) fn bytes(self) -> usize {
        if self == Self::Half { 2 } else { 4 }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Channel<'a> {
    pub(crate) name: &'a [u8],
    pub(crate) kind: Kind,
    /// Its numbers are in proportion to what is seen, and some ways of packing need not bend them.
    pub(crate) even: bool,
    /// Of so many columns and rows there is one sample.
    pub(crate) every: (u32, u32),
}

/// From one corner to the other, both within.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Window {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) right: i32,
    pub(crate) bottom: i32,
}

impl Window {
    /// Columns and rows; nothing if there are none, or more than there can be.
    pub(crate) fn size(self) -> Option<(u32, u32)> {
        let side = |from: i32, to: i32| {
            let len = i64::from(to).checked_sub(from.into())?.checked_add(1)?;
            u32::try_from(len).ok().filter(|&len| len > 0)
        };
        Some((side(self.left, self.right)?, side(self.top, self.bottom)?))
    }

    pub(crate) fn meets(self, other: Self) -> bool {
        self.left <= other.right
            && other.left <= self.right
            && self.top <= other.bottom
            && other.top <= self.bottom
    }
}

#[derive(Debug)]
pub(crate) struct Part<'a> {
    pub(crate) channels: Vec<Channel<'a>>,
    pub(crate) packing: u8,
    /// Where its pixels are, and what of it is to be seen.
    pub(crate) data: Window,
    pub(crate) display: Window,
    pub(crate) tile: Option<(u32, u32)>,
    pub(crate) colours: Option<Primaries>,
    /// Pixels have any number of samples each, at depths of their own.
    pub(crate) deep: bool,
    /// How many pieces it says it is in.
    pub(crate) pieces: Option<u32>,
    /// Where its list of the pieces' places is.
    pub(crate) places: usize,
}

pub(crate) struct Document<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) parts: Vec<Part<'a>>,
    /// Whether each piece says which part it is of.
    pub(crate) many: bool,
    /// Where the pieces begin.
    pub(crate) pieces: usize,
}

pub(crate) fn long(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..)?.first_chunk().map(|four| u32::from_le_bytes(*four))
}

fn signed(data: &[u8], at: usize) -> Option<i32> {
    long(data, at).map(u32::cast_signed)
}

/// Up to a 0, and what is after it.
fn text(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = data.iter().zip(0usize..256).find_map(|(&v, at)| (v == 0).then_some(at))?;
    let (own, rest) = data.split_at_checked(end)?;
    Some((own, rest.get(1..)?))
}

fn window(data: &[u8]) -> Option<Window> {
    let [left, top, right, bottom] = [0, 4, 8, 12].map(|at| signed(data, at));
    Some(Window { left: left?, top: top?, right: right?, bottom: bottom? })
}

fn colours(data: &[u8]) -> Option<Primaries> {
    let mut all = [[0.0; 2]; 4];
    for (slot, own) in all.iter_mut().flatten().zip(data.as_chunks::<4>().0) {
        *slot = f32::from_le_bytes(*own);
    }
    (data.len() >= 32).then_some(Primaries(all))
}

fn channels<'a>(mut data: &'a [u8], meter: &mut Meter) -> Result<Vec<Channel<'a>>, Error> {
    meter.each(data.len(), CHANNEL_WORK)?;
    let mut all = Vec::new();
    while let Some((name, rest)) = text(data).filter(|(name, _)| !name.is_empty()) {
        let bad = Error::Corrupt("a channel is not one");
        let (Some(kind), Some(own)) = (long(rest, 0).and_then(Kind::of), rest.get(4..16)) else {
            return Err(bad);
        };
        let every = (long(own, 4).unwrap_or(0), long(own, 8).unwrap_or(0));
        if every.0 == 0 || every.1 == 0 {
            return Err(bad);
        }
        push(&mut all, Channel { name, kind, even: own.first() == Some(&1), every })?;
        data = rest.get(16..).unwrap_or_default();
    }
    Ok(all)
}

impl<'a> Document<'a> {
    pub(crate) fn read(data: &'a [u8], meter: &mut Meter) -> Result<Self, Error> {
        let Some((mark, _)) = data.split_first_chunk::<4>().filter(|(mark, _)| **mark == MARK)
        else {
            let short = MARK.starts_with(data);
            return Err(if short {
                Error::Truncated
            } else {
                Error::Corrupt("it does not begin as one")
            });
        };
        let flags = long(data, mark.len()).ok_or(Error::Truncated)?;
        if flags & 0xFF > 2 {
            return Err(Error::Unsupported("a version after 2"));
        }
        let many = flags & PARTS != 0;
        let mut at = 8;
        let mut parts = Vec::new();
        loop {
            if many && data.get(at) == Some(&0) {
                at = at.saturating_add(1);
                break;
            }
            if parts.len() >= MAX_PARTS {
                return Err(Error::Unsupported("more parts than there may be"));
            }
            let (part, end) = Part::read(data, at, flags, meter)?;
            push(&mut parts, part)?;
            at = end;
            if !many {
                break;
            }
        }
        // Then each part's list of places. (One part's is as long as what comes of its size.)
        for part in &mut parts {
            part.places = at;
            let pieces =
                part.count().or(part.pieces).ok_or(Error::Corrupt("pixels in no order"))?;
            let pieces = if many { part.pieces.unwrap_or(pieces) } else { pieces };
            let len = usize::try_from(pieces).unwrap_or(usize::MAX).saturating_mul(8);
            at = at.saturating_add(len);
        }
        Ok(Self { data, parts, many, pieces: at })
    }
}

impl<'a> Part<'a> {
    fn read(
        data: &'a [u8],
        mut at: usize,
        flags: u32,
        meter: &mut Meter,
    ) -> Result<(Self, usize), Error> {
        let (mut list, mut packing, mut own, mut display) = (None, None, None, None);
        let (mut tile, mut primaries, mut pieces) = (None, None, None);
        let mut deep = flags & DEEP != 0 && flags & PARTS == 0;
        let mut tiled = flags & TILES != 0;
        loop {
            meter.spend(ATTRIBUTE_WORK)?;
            let rest = data.get(at..).ok_or(Error::Truncated)?;
            let (name, rest) = text(rest).ok_or(Error::Truncated)?;
            if name.is_empty() {
                at = at.saturating_add(1);
                break;
            }
            let (_, rest) = text(rest).ok_or(Error::Truncated)?;
            let len = usize::try_from(long(rest, 0).ok_or(Error::Truncated)?).unwrap_or(usize::MAX);
            let end = len.checked_add(4).ok_or(Error::Truncated)?;
            let inside = rest.get(4..end).ok_or(Error::Truncated)?;
            at = data.len().saturating_sub(rest.len()).saturating_add(end);
            match name {
                b"channels" => list = Some(channels(inside, meter)?),
                b"compression" => packing = inside.first().copied(),
                b"dataWindow" => own = window(inside),
                b"displayWindow" => display = window(inside),
                b"tiles" => tile = long(inside, 0).zip(long(inside, 4)),
                b"chromaticities" => primaries = colours(inside),
                b"chunkCount" => pieces = long(inside, 0),
                b"type" => {
                    deep |= inside.starts_with(b"deep");
                    tiled |= inside.ends_with(b"tile") || inside.starts_with(b"tiled");
                }
                _ => {}
            }
        }
        let lacks = Error::Corrupt("it lacks something every file has");
        let (Some(channels), Some(packing), Some(own)) = (list, packing, own) else {
            return Err(lacks);
        };
        if tiled && tile.is_none_or(|(width, height)| width == 0 || height == 0) {
            return Err(lacks);
        }
        let part = Self {
            channels,
            packing,
            data: own,
            display: display.unwrap_or(own),
            tile: tile.filter(|_| tiled),
            colours: primaries,
            deep,
            pieces,
            places: 0,
        };
        Ok((part, at))
    }

    /// How many rows are packed together.
    pub(crate) fn rows(&self) -> u32 {
        match self.packing {
            3 | 5 => 16,
            4 | 6 | 7 | 8 => 32,
            9 => 256,
            _ => 1,
        }
    }

    /// How large each piece is, at most, and how many there are across and down (of the largest picture, if there
    /// are smaller ones too).
    pub(crate) fn grid(&self) -> Option<((u32, u32), (u32, u32))> {
        let (width, height) = self.data.size()?;
        let (across, down) = self.tile.unwrap_or((width, self.rows()));
        let (across, down) = (across.max(1), down.max(1));
        Some(((across, down), (width.div_ceil(across), height.div_ceil(down))))
    }

    /// How many pieces there are of the largest picture.
    fn count(&self) -> Option<u32> {
        let (_, (across, down)) = self.grid()?;
        across.checked_mul(down)
    }
}
