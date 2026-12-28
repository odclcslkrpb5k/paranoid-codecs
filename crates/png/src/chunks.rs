//! The chunk layer (PNG specification, third edition, §5.3): length, type, data and CRC, walked
//! without trusting any length.

use crate::Error;
use paranoid_inflate::crc32;
use std::ops::Range;

/// The PNG signature (§5.2).
pub(crate) const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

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
    /// short. A chunk whose data or CRC is cut short comes back with what there is of its data,
    /// marked [`Chunk::cut`]: a damaged length, past the specification's 2^31 - 1 or not, is one
    /// such.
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
