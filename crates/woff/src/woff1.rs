//! WOFF 1.0: each table packed by itself with zlib, or as it is.

use crate::sfnt::Sfnt;
use crate::{Bytes, Error, Meter};
use paranoid_inflate::{Options, zlib_with};

/// Work for an entry of the directory, which may be a table with nothing in it.
const ENTRY_WORK: u64 = 200;

/// `whole` is the file, and `head` what follows its first four bytes.
pub(crate) fn unpack(
    whole: &[u8],
    mut head: Bytes<'_>,
    max: usize,
    meter: &mut Meter<'_>,
) -> Result<Vec<u8>, Error> {
    let flavour = head.u32()?;
    if flavour == u32::from_be_bytes(*b"ttcf") {
        return Err(Error::Collection);
    }
    let length = head.length()?;
    // What stands behind the font is none of it.
    let whole = whole.get(..length).ok_or(Error::Cut)?;
    let count = head.u16()?;
    // Reserved; the font's size as it was; versions; where notes and private things are.
    head.take(2 + 4 + 4 + 12 + 8)?;
    let mut font = Sfnt::new(flavour, count, max)?;
    for _ in 0..count {
        meter.spend(ENTRY_WORK)?;
        let tag = head.array()?;
        let (at, packed, plain) = (head.length()?, head.length()?, head.length()?);
        let _sum = head.u32()?;
        let end = at.checked_add(packed).ok_or(Error::Cut)?;
        let data = whole.get(at..end).ok_or(Error::Cut)?;
        if plain > font.room() {
            return Err(Error::TooLarge);
        }
        meter.bytes(plain.saturating_add(packed))?;
        font.begin(tag)?;
        if packed == plain {
            font.write(data)?;
            continue;
        }
        if packed > plain {
            return Err(Error::Wrong("a table is larger packed than not"));
        }
        let mut work = 0;
        // Its sum is not looked at, as browsers do not: what counts is that it has its size.
        let max_work = meter.left;
        let options =
            Options { limit: plain, max_work, reserve: plain, verify: false, accept_raw: false };
        let table = zlib_with(data, options, &mut work);
        meter.spend(work)?;
        if table.problem.is_some() || table.data.len() != plain {
            return Err(Error::Wrong("a table does not unpack to its size"));
        }
        font.write(&table.data)?;
    }
    font.finish(meter)
}
