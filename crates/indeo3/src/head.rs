//! What a picture says before its planes.

use crate::Error;

/// The bytes of the two heads: one for who reads the film, and one of the picture.
const OUTER: usize = 16;
const INNER: usize = 48;
/// What the first head is checked by: all its numbers and this, one by one exclusive or, are nothing.
const MARK: u32 = 0x4652_4D48;
/// The one version there is.
const VERSION: u16 = 0x20;
/// Bits that say what a picture is: one that stands alone, and the same again.
const ALONE: u16 = 1 << 2 | 1;
/// Its motions are of halves of samples, across or down.
const HALVES: u16 = 1 << 4 | 1 << 5;
/// Its samples have all 8 bits.
const ALL_BITS: u16 = 1 << 1;
/// Which of two places it is kept in. It is made of what is in the other one.
const PLACE: u16 = 1 << 9;
/// So many bits are there when there is no picture, and the one before it stays.
const NOTHING: u32 = 128;
/// The sizes that there are: of whole blocks of 4 by 4.
const LEAST: u32 = 16;
const WIDEST: u32 = 640;
const HIGHEST: u32 = 480;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Head<'a> {
    pub(crate) is_alone: bool,
    /// Which of two places it is kept in.
    pub(crate) place: usize,
    pub(crate) size: (u32, u32),
    /// What is added to the number of each table.
    pub(crate) first_table: u8,
    /// Pairs of tables, for cells that have two.
    pub(crate) tables: [u8; 16],
    /// What is stored of each plane, and perhaps of those after it: how light it is, and the colours blue and red.
    pub(crate) planes: [&'a [u8]; 3],
}

fn two(data: &[u8], at: usize) -> Option<u16> {
    data.get(at..)?.first_chunk().map(|own| u16::from_le_bytes(*own))
}

fn four(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..)?.first_chunk().map(|own| u32::from_le_bytes(*own))
}

/// Reads the head; `None` where there is no picture.
pub(crate) fn head(data: &[u8]) -> Result<Option<Head<'_>>, Error> {
    let outer = |at| four(data, at).ok_or(Error::Truncated);
    if outer(0)? ^ outer(4)? ^ outer(8)? ^ outer(12)? != MARK {
        return Err(Error::Corrupt("a head that does not fit its sum"));
    }
    // (Damage may have left something after it, where nothing is to be read.)
    let long = usize::try_from(outer(12)?).unwrap_or(usize::MAX);
    let own = data.get(OUTER..).unwrap_or_default();
    let own = own.get(..long).unwrap_or(own);
    let (Some(version), Some(flags), Some(bits)) = (two(own, 0), two(own, 2), four(own, 4)) else {
        return Err(Error::Truncated);
    };
    if version != VERSION {
        return Err(Error::Unsupported("another version"));
    }
    if bits == NOTHING {
        return Ok(None);
    }
    let Some(tables) = own.get(32..).and_then(<[u8]>::first_chunk) else {
        return Err(Error::Truncated);
    };
    if flags & ALL_BITS != 0 {
        return Err(Error::Unsupported("samples of 8 bits"));
    }
    if flags & HALVES != 0 {
        return Err(Error::Unsupported("motions of halves of samples"));
    }
    let side = |at| two(own, at).map_or(0, u32::from);
    let (width, height) = (side(14), side(12));
    let is_one = |own: u32, most: u32| own >= LEAST && own <= most && own.is_multiple_of(4);
    if !is_one(width, WIDEST) || !is_one(height, HIGHEST) {
        return Err(Error::Corrupt("a size that there is not"));
    }
    // (They come in the order of light, red and blue.)
    let plane = |at| {
        let from = usize::try_from(four(own, at)?).ok()?;
        own.get(from..).filter(|_| from >= INNER)
    };
    let (Some(light), Some(red), Some(blue)) = (plane(16), plane(20), plane(24)) else {
        return Err(Error::Corrupt("a plane that lies outside"));
    };
    Ok(Some(Head {
        is_alone: flags & ALONE != 0,
        place: usize::from(flags & PLACE != 0),
        size: (width, height),
        first_table: own.get(8).copied().unwrap_or(0),
        tables: *tables,
        planes: [light, blue, red],
    }))
}
