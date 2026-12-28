//! Bits, the first of a byte being its highest.

/// The fewest zero bits before the 1 that a marker of a new packet ends with (§6.3.6).
pub(crate) const MARKER: u32 = 16;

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

    /// The same for up to 16 bits, as a number that can be less than others.
    #[inline]
    pub(crate) fn number(&mut self, bits: u32) -> i32 {
        i32::try_from(self.read(bits)).unwrap_or(0)
    }

    #[inline]
    pub(crate) fn flag(&mut self) -> bool {
        self.read(1) == 1
    }

    /// Whether more was read than there was.
    pub(crate) fn is_over(&self) -> bool {
        self.at > self.data.len().saturating_mul(8)
    }

    /// How many bits were read.
    pub(crate) fn at(&self) -> u32 {
        u32::try_from(self.at).unwrap_or(u32::MAX)
    }

    /// How many bits are left until a byte begins, after at least one: 0 and then 1s fill them up.
    fn filling(&self) -> u32 {
        8u32.wrapping_sub(u32::try_from(self.at & 7).unwrap_or(0))
    }

    /// Whether a marker of just so many zeros comes after what fills up the last byte; if so, goes to it.
    pub(crate) fn marker_of(&mut self, zeros: u32) -> bool {
        let long = self.filling();
        let filled = self.next().wrapping_shr(32u32.wrapping_sub(long));
        if filled != 1u32.wrapping_shl(long.wrapping_sub(1)).wrapping_sub(1) {
            return false;
        }
        let mut own = *self;
        own.skip(long);
        if own.next().leading_zeros() != zeros || own.is_over() {
            return false;
        }
        *self = own;
        true
    }

    /// Goes to the next byte that a marker of so many zeros could begin with, from here on, but for this one.
    pub(crate) fn find(&mut self, zeros: u32) -> bool {
        let mut at = self.at.wrapping_shr(3).saturating_add(1);
        while let Some(&[a, b, c, ..]) = self.data.get(at..) {
            if b != 0 {
                at = at.saturating_add(2);
                continue;
            }
            let next = u32::from_be_bytes([a, b, c, 0xFF]);
            if next.leading_zeros() == zeros {
                self.at = at.saturating_mul(8);
                return true;
            }
            at = at.saturating_add(1);
        }
        false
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
