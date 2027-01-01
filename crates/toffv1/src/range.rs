//! The range coder (RFC 9043, 3.8.1): a bit takes less than one bit of the data where the state that it goes by says that it is likely.

/// Which state follows a 1, by default (figure 24).
#[rustfmt::skip]
const USUAL: [u8; 256] = [
    0, 0, 0, 0, 0, 0, 0, 0, 20, 21, 22, 23, 24, 25, 26, 27,
    28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 37, 38, 39, 40, 41, 42,
    43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 56, 57,
    58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73,
    74, 75, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88,
    89, 90, 91, 92, 93, 94, 94, 95, 96, 97, 98, 99, 100, 101, 102, 103,
    104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 114, 115, 116, 117, 118,
    119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 130, 131, 132, 133, 133,
    134, 135, 136, 137, 138, 139, 140, 141, 142, 143, 144, 145, 146, 147, 148, 149,
    150, 151, 152, 152, 153, 154, 155, 156, 157, 158, 159, 160, 161, 162, 163, 164,
    165, 166, 167, 168, 169, 170, 171, 171, 172, 173, 174, 175, 176, 177, 178, 179,
    180, 181, 182, 183, 184, 185, 186, 187, 188, 189, 190, 190, 191, 192, 194, 194,
    195, 196, 197, 198, 199, 200, 201, 202, 202, 204, 205, 206, 207, 208, 209, 209,
    210, 211, 212, 213, 215, 215, 216, 217, 218, 219, 220, 220, 222, 223, 224, 225,
    226, 227, 227, 229, 229, 230, 231, 232, 234, 234, 235, 236, 237, 238, 239, 240,
    241, 242, 243, 244, 245, 246, 247, 248, 248, 0, 0, 0, 0, 0, 0, 0,
];

/// Which state follows a 0: that after a 1 seen from the other end, 256 less it.
#[expect(clippy::indexing_slicing, reason = "a const: the compiler refuses what is out of bounds")]
const AFTER_ZERO: [u8; 256] = {
    let mut all = [0; 256];
    let mut own = 1;
    while own < 256 {
        all[own] = USUAL[256 - own].wrapping_neg();
        own += 1;
    }
    all
};

/// States for the bits of a number.
pub(crate) type States = [u8; 32];
/// Where all states begin.
pub(crate) const FRESH: States = [128; 32];

/// Writes bits. What memory it needs is reserved before, line by line ([`Self::reserve`]).
pub(crate) struct Coder {
    data: Vec<u8>,
    /// The next 16 bits, and above them one that is to be carried over.
    low: u32,
    range: u32,
    /// There was room for all that was written.
    is_whole: bool,
}

impl Coder {
    pub(crate) fn new() -> Self {
        /// The range at first.
        const RANGE: u32 = 0xFF00;
        Self { data: Vec::new(), low: 0, range: RANGE, is_whole: true }
    }

    /// Makes room for so many bytes more: whether there is.
    pub(crate) fn reserve(&mut self, more: usize) -> bool {
        self.data.try_reserve(more).is_ok()
    }

    /// The upper 8 of the 16 bits are known, but for what may be carried over later.
    fn out(&mut self) {
        let [_, carry, own, _] = self.low.to_be_bytes();
        if carry > 0 {
            // (Each byte that turns to 0 here was written since the last time it did, so that all of this takes no longer than writing.)
            for before in self.data.iter_mut().rev() {
                *before = before.wrapping_add(1);
                if *before > 0 {
                    break;
                }
            }
        }
        if self.data.len() < self.data.capacity() {
            self.data.push(own);
        } else {
            self.is_whole = false;
        }
        self.low = (self.low & 0xFF) << 8;
    }

    #[inline]
    #[expect(clippy::indexing_slicing, reason = "a byte is less than 256")]
    pub(crate) fn bit(&mut self, state: &mut u8, is_one: bool) {
        let part = self.range.wrapping_mul(u32::from(*state)) >> 8;
        let rest = self.range.wrapping_sub(part);
        if is_one {
            self.low = self.low.wrapping_add(rest);
            self.range = part;
            *state = USUAL[usize::from(*state)];
        } else {
            self.range = rest;
            *state = AFTER_ZERO[usize::from(*state)];
        }
        if self.range < 0x100 {
            self.range <<= 8;
            self.out();
        }
    }

    /// A number: whether it is 0, how many bits it has, those below its highest, and whether it is below 0 (figure 21).
    #[inline]
    pub(crate) fn number(&mut self, states: &mut States, own: i32, is_signed: bool) {
        let [zero, rest @ ..] = states;
        self.bit(zero, own == 0);
        let size = own.unsigned_abs();
        let Some(long) = size.checked_ilog2() else { return };
        // Ten for how many bits, eleven for the sign, and ten for the bits.
        let Some((longs, rest)) = rest.split_first_chunk_mut::<10>() else { return };
        let Some((signs, places)) = rest.split_first_chunk_mut::<11>() else { return };
        for place in 0..long {
            self.at(longs, place, true);
        }
        self.at(longs, long, false);
        for place in (0..long).rev() {
            self.at(places, place, size.wrapping_shr(place) & 1 > 0);
        }
        if is_signed {
            self.at(signs, long, own < 0);
        }
    }

    /// A bit by the state of its place, or by the last for all further ones.
    #[inline]
    fn at(&mut self, states: &mut [u8], place: u32, is_one: bool) {
        let place = usize::try_from(place).unwrap_or(0).min(states.len().saturating_sub(1));
        if let Some(own) = states.get_mut(place) {
            self.bit(own, is_one);
        }
    }

    /// One that is not below 0.
    pub(crate) fn count(&mut self, states: &mut States, own: u32) {
        self.number(states, own.cast_signed(), false);
    }

    /// All that was written, in a way that a reader knows where it ends ("Sentinel mode", 3.8.1.1.1): a 0 of a certain state, and then no more than the first byte of a
    /// number that what is left of the range has, whatever comes after it. None, if there was no room for it.
    pub(crate) fn close(mut self) -> Option<Vec<u8>> {
        /// The state of that 0.
        const LAST: u8 = 129;
        self.bit(&mut { LAST }, false);
        self.low = self.low.wrapping_add(0xFF);
        self.out();
        self.is_whole.then_some(self.data)
    }

    /// All that was written, with the last 16 bits as they are, for where its length is told ("Closed mode").
    pub(crate) fn end(mut self) -> Option<Vec<u8>> {
        self.out();
        self.out();
        self.is_whole.then_some(self.data)
    }
}
