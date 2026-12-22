//! The chunk layer (PNG specification, third edition, §5.3): length, type, data and CRC, walked
//! without trusting any length.

use crate::Error;
use std::ops::Range;

/// The PNG signature (§5.2).
pub(crate) const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// The largest chunk length the specification allows: 2^31 − 1 (§5.3).
const MAX_CHUNK_LENGTH: u32 = 0x7FFF_FFFF;

/// The CRC-32 tables for slicing by 8 (ISO 3309, the polynomial 0xEDB88320 reflected), built at
/// compile time: table 0 is the byte-at-a-time table; table k advances a byte through k more
/// zero bytes, so eight input bytes are folded in with eight lookups and no loop-carried shifts.
const CRC_TABLES: [[u32; 256]; 8] = crc_tables();

const fn crc_tables() -> [[u32; 256]; 8] {
    // The reflected CRC-32 polynomial of ISO 3309 and ITU-T V.42, as PNG uses it (§5.3).
    const POLYNOMIAL: u32 = 0xEDB8_8320;
    let mut tables = [[0u32; 256]; 8];
    let mut n = 0usize;
    while n < 256 {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "n < 256 in a const fn, where From is not callable"
        )]
        let mut c = n as u32;
        let mut k = 0u32;
        while k < 8 {
            c = if c & 1 == 1 { POLYNOMIAL ^ (c >> 1) } else { c >> 1 };
            k = k.wrapping_add(1);
        }
        #[expect(clippy::indexing_slicing, reason = "n < 256, the table's length, in a const fn")]
        {
            tables[0][n] = c;
        }
        n = n.wrapping_add(1);
    }
    let mut t = 1usize;
    while t < 8 {
        let mut n = 0usize;
        while n < 256 {
            #[expect(
                clippy::indexing_slicing,
                clippy::as_conversions,
                clippy::arithmetic_side_effects,
                reason = "1 <= t < 8 and n < 256, the tables' sizes, and a byte's index, in a const fn"
            )]
            {
                let previous = tables[t - 1][n];
                tables[t][n] = (previous >> 8) ^ tables[0][(previous & 0xFF) as usize];
            }
            n = n.wrapping_add(1);
        }
        t = t.wrapping_add(1);
    }
    tables
}

/// Table `t`'s entry for `byte`.
fn crc_entry(t: usize, byte: u8) -> u32 {
    CRC_TABLES.get(t).and_then(|table| table.get(usize::from(byte))).copied().unwrap_or(0)
}

/// The CRC-32 of `parts`, in order (§5.3: over the chunk type and data).
pub(crate) fn crc32(parts: &[&[u8]]) -> u32 {
    let mut c = u32::MAX;
    for part in parts {
        let (words, rest) = part.as_chunks::<8>();
        for word in words {
            let [a0, a1, a2, a3, b0, b1, b2, b3] = *word;
            let [x0, x1, x2, x3] = (c ^ u32::from_le_bytes([a0, a1, a2, a3])).to_le_bytes();
            c = crc_entry(7, x0)
                ^ crc_entry(6, x1)
                ^ crc_entry(5, x2)
                ^ crc_entry(4, x3)
                ^ crc_entry(3, b0)
                ^ crc_entry(2, b1)
                ^ crc_entry(1, b2)
                ^ crc_entry(0, b3);
        }
        for &byte in rest {
            let [low, ..] = (c ^ u32::from(byte)).to_le_bytes();
            c = crc_entry(0, low) ^ (c >> 8);
        }
    }
    c ^ u32::MAX
}

/// One chunk, its CRC checked.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Chunk<'a> {
    pub(crate) kind: [u8; 4],
    pub(crate) data: &'a [u8],
    pub(crate) crc_ok: bool,
    /// The data ended inside this chunk: `data` is what there is of it, and it is the last.
    pub(crate) cut: bool,
    /// Where `data` starts in the whole file.
    pub(crate) start: usize,
}

impl Chunk<'_> {
    /// Where the chunk's data lies in the whole file, after its first `skip` bytes (an `fdAT`
    /// chunk's sequence number): empty if it is no longer than that.
    pub(crate) fn range(&self, skip: usize) -> Range<usize> {
        let end = self.start.saturating_add(self.data.len());
        self.start.saturating_add(skip).min(end)..end
    }

    /// A critical chunk: bit 5 of its first byte clear (an upper-case letter, §5.4).
    pub(crate) fn critical(&self) -> bool {
        self.kind[0] & 0x20 == 0
    }
}

/// The chunks after the signature, in order.
#[derive(Debug)]
pub(crate) struct Walker<'a> {
    rest: &'a [u8],
    /// The whole file's length: where `rest` starts is `len - rest.len()`.
    len: usize,
}

impl<'a> Walker<'a> {
    /// A walker over `data`, which must start with the signature.
    pub(crate) fn new(data: &'a [u8]) -> Result<Self, Error> {
        match data.split_at_checked(SIGNATURE.len()) {
            Some((signature, rest)) if signature == SIGNATURE => Ok(Self { rest, len: data.len() }),
            None if SIGNATURE.starts_with(data) => Err(Error::Truncated),
            Some(_) | None => Err(Error::Corrupt("not a PNG signature")),
        }
    }

    /// The next chunk; `None` at the end of the data; an error for a chunk whose header is cut
    /// short or whose length is past the specification's limit. A chunk whose data or CRC is cut
    /// short comes back with what there is of its data, marked [`Chunk::cut`].
    pub(crate) fn next_chunk(&mut self) -> Option<Result<Chunk<'a>, Error>> {
        if self.rest.is_empty() {
            return None;
        }
        Some(self.read())
    }

    fn read(&mut self) -> Result<Chunk<'a>, Error> {
        let (length, rest) = self.rest.split_first_chunk::<4>().ok_or(Error::Truncated)?;
        let length = u32::from_be_bytes(*length);
        let (kind, rest) = rest.split_first_chunk::<4>().ok_or(Error::Truncated)?;
        // Of image data, all that follows is taken: only its length is damaged. A chunk of any
        // other kind is lost with its length.
        if length > MAX_CHUNK_LENGTH && kind != b"IDAT" {
            return Err(Error::Corrupt("a chunk length past 2^31 - 1"));
        }
        let start = self.len.saturating_sub(rest.len());
        let length = usize::try_from(length).map_err(|_e| Error::Truncated)?;
        let whole = rest
            .split_at_checked(length)
            .and_then(|(data, rest)| Some((data, rest.split_first_chunk::<4>()?)));
        let Some((data, (crc, rest))) = whole else {
            let data = rest.get(..length).unwrap_or(rest);
            self.rest = &[];
            return Ok(Chunk { kind: *kind, data, crc_ok: false, cut: true, start });
        };
        self.rest = rest;
        let crc_ok = crc32(&[kind, data]) == u32::from_be_bytes(*crc);
        Ok(Chunk { kind: *kind, data, crc_ok, cut: false, start })
    }
}
