//! The range coder (3.8.1): a bit is worth less than one bit of the data where the state that it goes by says that it is likely.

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

/// Which state follows a bit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Steps {
    one: [u8; 256],
    zero: [u8; 256],
}

impl Steps {
    /// The usual ones, each changed by so much.
    pub(crate) fn new(changes: &[u8; 256]) -> Self {
        let mut own = Self { one: USUAL, zero: [0; 256] };
        for (to, more) in own.one.iter_mut().zip(changes) {
            *to = to.wrapping_add(*more);
        }
        // (The state after a 0 is that after a 1 seen from the other end: 256 less it.)
        for (to, from) in own.zero.iter_mut().skip(1).zip(own.one.iter().rev()) {
            *to = from.wrapping_neg();
        }
        own
    }

    pub(crate) fn usual() -> Self {
        Self::new(&[0; 256])
    }
}

/// States for the bits of a number.
pub(crate) type States = [u8; 32];
/// Where all states begin.
pub(crate) const FRESH: States = [128; 32];

/// Bytes that may be missing at the end: the coder reads some more than those that matter.
const MISSING: u32 = 2;

pub(crate) struct Coder<'a> {
    data: &'a [u8],
    /// How many were read.
    read: usize,
    missing: u32,
    low: u32,
    range: u32,
}

impl<'a> Coder<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        /// The range at first.
        const RANGE: u32 = 0xFF00;
        let mut own = Self { data, read: 0, missing: 0, low: 0, range: RANGE };
        own.low = own.byte() << 8;
        own.low |= own.byte();
        if own.low >= RANGE {
            // (No data is like that: nothing after it is read.)
            own.low = RANGE;
            own.data = &[];
        }
        own
    }

    fn byte(&mut self) -> u32 {
        if let Some((own, rest)) = self.data.split_first() {
            self.data = rest;
            self.read = self.read.saturating_add(1);
            return u32::from(*own);
        }
        self.missing = self.missing.saturating_add(1);
        0
    }

    #[inline]
    #[expect(clippy::indexing_slicing, reason = "a byte is less than 256")]
    pub(crate) fn bit(&mut self, state: &mut u8, steps: &Steps) -> bool {
        let part = self.range.wrapping_mul(u32::from(*state)) >> 8;
        let rest = self.range.wrapping_sub(part);
        let is_one = self.low >= rest;
        if is_one {
            self.low = self.low.wrapping_sub(rest);
            self.range = part;
            *state = steps.one[usize::from(*state)];
        } else {
            self.range = rest;
            *state = steps.zero[usize::from(*state)];
        }
        if self.range < 0x100 {
            self.range <<= 8;
            self.low = self.low << 8 | self.byte();
        }
        is_one
    }

    /// A number: whether it is 0, how many bits it has, those below its highest, and whether it is below 0 (figure 21). None, if it has more than 32.
    #[inline]
    pub(crate) fn number(
        &mut self,
        states: &mut States,
        steps: &Steps,
        is_signed: bool,
    ) -> Option<i32> {
        let [zero, rest @ ..] = states;
        if self.bit(zero, steps) {
            return Some(0);
        }
        // Ten for how many bits, eleven for the sign, and ten for the bits.
        let (longs, rest) = rest.split_first_chunk_mut::<10>()?;
        let (signs, places) = rest.split_first_chunk_mut::<11>()?;
        let mut long = 0usize;
        while self.bit(longs.get_mut(long.min(9))?, steps) {
            long = long.saturating_add(1);
            if long > 31 {
                return None;
            }
        }
        let mut own = 1u32;
        for place in (0..long).rev() {
            own = own << 1 | u32::from(self.bit(places.get_mut(place.min(9))?, steps));
        }
        let own = own.cast_signed();
        let is_below = is_signed && self.bit(signs.get_mut(long.min(10))?, steps);
        Some(if is_below { own.wrapping_neg() } else { own })
    }

    /// One that is not below 0.
    pub(crate) fn count(&mut self, states: &mut States, steps: &Steps) -> Option<u32> {
        self.number(states, steps, false).map(i32::cast_unsigned)
    }

    /// Whether all that was read was there.
    pub(crate) fn is_sound(&self) -> bool {
        self.missing <= MISSING
    }

    /// How many bytes were read by now.
    pub(crate) fn read(&self) -> usize {
        self.read
    }
}
