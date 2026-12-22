//! Copied from <https://github.com/odclcslkrpb5k/mainsheet/blob/2daabb7319cfd5b4f0826c82ccf72c50cb5a7dce/crates/bytes/src/lib.rs>
//! (MIT, the same owner), and adapted (docs/provenance.md).
//!
//! Bounds-checked reading. A read either returns the bytes asked for or [`Error::Truncated`]; nothing
//! here indexes, slices or adds without a check.

use crate::Error;

/// A cursor over a byte slice whose every read is checked.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    /// One at `position` of `data`, which may be its end and no more.
    pub(crate) fn at(data: &'a [u8], position: usize) -> Result<Self, Error> {
        if position > data.len() { Err(Error::Truncated) } else { Ok(Self { data, position }) }
    }

    /// The offset of the next byte to read.
    pub(crate) fn position(&self) -> usize {
        self.position
    }

    fn rest(&self) -> &'a [u8] {
        self.data.get(self.position..).unwrap_or_default()
    }

    /// How many bytes are not yet read.
    pub(crate) fn remaining(&self) -> usize {
        self.rest().len()
    }

    pub(crate) fn is_at_end(&self) -> bool {
        self.remaining() == 0
    }

    /// Consumes and returns the next `count` bytes; without enough of them, none.
    pub(crate) fn take(&mut self, count: usize) -> Result<&'a [u8], Error> {
        let (taken, _) = self.rest().split_at_checked(count).ok_or(Error::Truncated)?;
        // `count <= remaining`, so this cannot exceed the length.
        self.position = self.position.saturating_add(count);
        Ok(taken)
    }

    pub(crate) fn skip(&mut self, count: usize) -> Result<(), Error> {
        self.take(count).map(|_| ())
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.take(N)?.first_chunk().copied().ok_or(Error::Truncated)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, Error> {
        self.array::<1>().map(|[b]| b)
    }

    pub(crate) fn u16_be(&mut self) -> Result<u16, Error> {
        self.array().map(u16::from_be_bytes)
    }

    pub(crate) fn i16_be(&mut self) -> Result<i16, Error> {
        self.array().map(i16::from_be_bytes)
    }

    pub(crate) fn u32_be(&mut self) -> Result<u32, Error> {
        self.array().map(u32::from_be_bytes)
    }

    /// An offset or length of 32 bits.
    pub(crate) fn offset(&mut self) -> Result<usize, Error> {
        usize::try_from(self.u32_be()?).map_err(|_e| Error::Truncated)
    }
}
