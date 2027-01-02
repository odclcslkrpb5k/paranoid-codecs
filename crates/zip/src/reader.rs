//! Copied from <https://github.com/odclcslkrpb5k/mainsheet/blob/71f534315472dbcc5e19e3456eb90a554fe0728c/crates/bytes/src/lib.rs>
//! (MIT, the same owner), and adapted (docs/provenance.md).
//!
//! Bounds-checked reading. A read either returns the bytes asked for or [`Ended`]; nothing here indexes, slices or adds without a check.

/// The bytes ended before what was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ended;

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

    pub(crate) fn position(&self) -> usize {
        self.position
    }

    /// The bytes not yet read.
    pub(crate) fn rest(&self) -> &'a [u8] {
        self.data.get(self.position..).unwrap_or_default()
    }

    pub(crate) fn remaining(&self) -> usize {
        self.rest().len()
    }

    pub(crate) fn is_at_end(&self) -> bool {
        self.remaining() == 0
    }

    /// Consumes the next `count` bytes; if there are fewer, the position stays.
    pub(crate) fn take(&mut self, count: usize) -> Result<&'a [u8], Ended> {
        let (taken, _) = self.rest().split_at_checked(count).ok_or(Ended)?;
        // `count <= remaining`, so this cannot exceed the length.
        self.position = self.position.saturating_add(count);
        Ok(taken)
    }

    pub(crate) fn skip(&mut self, count: usize) -> Result<(), Ended> {
        self.take(count).map(|_| ())
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], Ended> {
        let taken = self.rest().first_chunk::<N>().ok_or(Ended)?;
        self.position = self.position.saturating_add(N);
        Ok(*taken)
    }

    pub(crate) fn u16_le(&mut self) -> Result<u16, Ended> {
        self.array().map(u16::from_le_bytes)
    }

    pub(crate) fn u32_le(&mut self) -> Result<u32, Ended> {
        self.array().map(u32::from_le_bytes)
    }
}
