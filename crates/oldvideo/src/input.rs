//! Reading bytes.

/// What is left of a sample.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Input<'a>(pub(crate) &'a [u8]);

impl<'a> Input<'a> {
    pub(crate) fn some<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (own, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*own)
    }

    pub(crate) fn byte(&mut self) -> Option<u8> {
        self.some().map(|[own]| own)
    }

    /// Two bytes, the higher first.
    pub(crate) fn two(&mut self) -> Option<u16> {
        self.some().map(u16::from_be_bytes)
    }

    /// Four bytes, the highest first.
    pub(crate) fn four(&mut self) -> Option<u32> {
        self.some().map(u32::from_be_bytes)
    }

    pub(crate) fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (own, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(own)
    }

    /// As many as there are, if they are fewer.
    pub(crate) fn up_to(&mut self, count: usize) -> &'a [u8] {
        self.take(count.min(self.0.len())).unwrap_or_default()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
