//! Bits, the first of each byte first.

use crate::Error;

#[derive(Clone, Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// Where the next bit is, and where the last one was.
    at: usize,
    end: usize,
}

impl<'a> Bits<'a> {
    /// The bits from one place to another.
    pub(crate) fn new(data: &'a [u8], from: usize, end: usize) -> Self {
        Self { data, at: from, end: end.min(data.len().saturating_mul(8)) }
    }

    pub(crate) fn data(&self) -> &'a [u8] {
        self.data
    }

    pub(crate) fn at(&self) -> usize {
        self.at
    }

    pub(crate) fn left(&self) -> usize {
        self.end.saturating_sub(self.at)
    }

    /// More were read than there are.
    pub(crate) fn is_over(&self) -> bool {
        self.at > self.end
    }

    /// The next 32 bits. Past the end there are zeros.
    #[inline]
    pub(crate) fn peek(&self) -> u32 {
        let rest = self.data.get(self.at.wrapping_shr(3)..).unwrap_or_default();
        let own = rest.first_chunk::<8>().map_or_else(
            || {
                let mut own = [0; 8];
                for (to, from) in own.iter_mut().zip(rest) {
                    *to = *from;
                }
                u64::from_be_bytes(own)
            },
            |own| u64::from_be_bytes(*own),
        );
        let within = u32::from(self.at.to_le_bytes()[0] & 7);
        let [a, b, c, d, ..] = own.wrapping_shl(within).to_be_bytes();
        u32::from_be_bytes([a, b, c, d])
    }

    #[inline]
    pub(crate) fn skip(&mut self, count: usize) {
        self.at = self.at.saturating_add(count);
    }

    /// So many bits, 32 at the most, as a number.
    #[inline]
    pub(crate) fn get(&mut self, count: u8) -> u32 {
        let own = u64::from(self.peek()).wrapping_shl(count.into());
        self.skip(count.into());
        let [a, b, c, d, ..] = own.to_be_bytes();
        u32::from_be_bytes([a, b, c, d])
    }

    #[inline]
    pub(crate) fn place(&mut self, count: u8) -> usize {
        usize::try_from(self.get(count)).unwrap_or(usize::MAX)
    }

    #[inline]
    pub(crate) fn flag(&mut self) -> bool {
        self.get(1) == 1
    }

    /// To where the next byte begins.
    pub(crate) fn align(&mut self) {
        self.at = self.at.saturating_add(7) & !7;
    }
}

/// A frame of which not all is there.
#[derive(Clone, Debug, Default)]
pub(crate) struct Kept {
    data: Vec<u8>,
    /// Where in its first byte it begins, for version 1 goes on where bytes begin; and where it ends.
    from: usize,
    end: usize,
}

impl Kept {
    /// Adds the rest of these bits. False if it is longer than any frame, which has `most` bits.
    pub(crate) fn add(&mut self, bits: &mut Bits<'_>, most: usize) -> Result<bool, Error> {
        let count = bits.left();
        if self.end.saturating_add(count) > most {
            return Ok(false);
        }
        self.data
            .try_reserve(count.div_ceil(8).saturating_add(1))
            .ok()
            .ok_or(Error::OutOfMemory)?;
        while bits.left() > 0 {
            // (Up to where a byte of what is kept begins, and then whole ones.)
            let free = 8usize.saturating_sub(self.end & 7);
            let count = free.min(bits.left());
            let own = bits.get(u8::try_from(count).unwrap_or(0));
            let own = own.wrapping_shl(u32::try_from(free.saturating_sub(count)).unwrap_or(0));
            let own = own.to_le_bytes()[0];
            match self.data.last_mut() {
                Some(last) if free < 8 => *last |= own,
                _ => self.data.push(own),
            }
            self.end = self.end.saturating_add(count);
        }
        Ok(true)
    }

    /// None yet, of a frame that begins where this is.
    pub(crate) fn new(bits: &Bits<'_>) -> Self {
        let from = bits.at() & 7;
        Self { data: Vec::new(), from, end: from }
    }

    pub(crate) fn bits(&self) -> Bits<'_> {
        Bits::new(&self.data, self.from, self.end)
    }
}
