//! Bits, the first of a byte being its highest.

/// Bits of data that go on without end: past what there is they are 0, which no code begins with for long.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// How many bits were read.
    at: usize,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// The next 32 bits, the first the highest, and none of them read.
    #[inline]
    pub(crate) fn next(&self) -> u32 {
        let rest = self.data.get(self.at.wrapping_shr(3)..).unwrap_or_default();
        let eight =
            rest.first_chunk::<8>().map_or_else(|| last(rest), |own| u64::from_be_bytes(*own));
        let eight = eight.wrapping_shl(u32::try_from(self.at & 7).unwrap_or(0));
        u32::try_from(eight.wrapping_shr(32)).unwrap_or(0)
    }

    #[inline]
    pub(crate) fn skip(&mut self, bits: u32) {
        self.at = self.at.saturating_add(usize::try_from(bits).unwrap_or(usize::MAX));
    }

    /// The number that the next bits are: 1 to 32 of them.
    #[inline]
    pub(crate) fn read(&mut self, bits: u32) -> u32 {
        let own = self.next().wrapping_shr(32u32.wrapping_sub(bits));
        self.skip(bits);
        own
    }

    #[inline]
    pub(crate) fn flag(&mut self) -> bool {
        self.read(1) == 1
    }

    /// Whether more was read than there was.
    pub(crate) fn is_over(&self) -> bool {
        self.at.wrapping_shr(3) > self.data.len()
            || (self.at.wrapping_shr(3) == self.data.len() && self.at & 7 != 0)
    }
}

/// The last bytes, fewer than 8, and then zeros.
#[cold]
fn last(rest: &[u8]) -> u64 {
    let mut eight = [0; 8];
    for (to, from) in eight.iter_mut().zip(rest) {
        *to = *from;
    }
    u64::from_be_bytes(eight)
}

/// What begins with a start code (§6.2.1): the last byte of the code, and all after it to the end of the data, with where in
/// the data that begins.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Unit<'a> {
    pub(crate) kind: u8,
    pub(crate) rest: &'a [u8],
    pub(crate) at: usize,
}

/// All start codes from some place on, in their order.
#[derive(Debug)]
pub(crate) struct Units<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) at: usize,
}

impl<'a> Iterator for Units<'a> {
    type Item = Unit<'a>;

    fn next(&mut self) -> Option<Unit<'a>> {
        loop {
            let rest = self.data.get(self.at..)?;
            // The third byte of a start code is 1, and those before it are 0: a byte that is more is none of the three.
            let &[a, b, c, kind, ..] = rest else { return None };
            if c > 1 {
                self.at = self.at.saturating_add(3);
            } else if (a, b, c) == (0, 0, 1) {
                let rest = rest.get(4..).unwrap_or_default();
                self.at = self.at.saturating_add(4);
                return Some(Unit { kind, rest, at: self.at });
            } else {
                self.at = self.at.saturating_add(1);
            }
        }
    }
}
