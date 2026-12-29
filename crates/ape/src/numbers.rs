//! The numbers that a frame stores: a range coder, that knows how large numbers were of late.

/// The coder's range is kept above this.
const LOW: u32 = 1 << 23;
/// More bytes than there are may be read ahead, but not more than this.
const AHEAD: usize = 8;
/// Parts that are likely are told apart by so many steps of the range.
const STEPS: u32 = 16;
/// The last of these parts says that what follows is told in another way.
const LAST: usize = 63;

/// Where each of the first parts ends, of 65,536: how often a number is so many times as large as was thought. All parts after them have one step each. From
/// version 3.99 on,
static NEW: [u16; 21] = [
    19578, 36160, 48417, 56323, 60899, 63265, 64435, 64971, 65232, 65351, 65416, 65447, 65466,
    65476, 65482, 65485, 65488, 65490, 65491, 65492, 65493,
];
/// and before.
static OLD: [u16; 21] = [
    14824, 28224, 39348, 47855, 53994, 58171, 60926, 62682, 63786, 64463, 64878, 65126, 65276,
    65365, 65419, 65450, 65469, 65480, 65487, 65491, 65493,
];

/// What is stored is not what it was.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Damaged;

/// How large the numbers of a channel are of late.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Size {
    /// Before version 3.99: their bits, and one more.
    bits: u32,
    /// 16 times as large as they are.
    sum: u32,
}

impl Size {
    /// At the start of each frame: the format takes numbers to have 10 bits until it has seen some.
    pub(crate) const NEW: Self = Self { bits: 10, sum: 16 << 10 };

    #[inline]
    fn learn(&mut self, own: i64) {
        let half = low(own.wrapping_add(1).wrapping_shr(1));
        let less = self.sum.wrapping_add(16).wrapping_shr(5);
        self.sum = self.sum.wrapping_add(half).wrapping_sub(less);
        let mark = |bits: u32| 16u32.wrapping_shl(bits);
        if self.bits > 0 && self.sum < mark(self.bits) {
            self.bits = self.bits.wrapping_sub(1);
        } else if self.bits < 27 && self.sum >= mark(self.bits.wrapping_add(1)) {
            self.bits = self.bits.wrapping_add(1);
        }
    }
}

/// The lowest 32 bits.
fn low(own: i64) -> u32 {
    let [a, b, c, d, ..] = own.to_le_bytes();
    u32::from_le_bytes([a, b, c, d])
}

/// Where in a frame its numbers are read.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Coder {
    at: usize,
    low: u32,
    range: u32,
    /// The last byte, of which one bit is still to come.
    last: u32,
    is_new: bool,
}

impl Coder {
    /// From this byte on, which has seven bits of use.
    pub(crate) fn new(own: &[u8], at: usize, is_new: bool) -> Self {
        let last = u32::from(own.get(at).copied().unwrap_or(0));
        Self { at: at.saturating_add(1), low: last.wrapping_shr(1), range: 1 << 7, last, is_new }
    }

    #[inline]
    fn fill(&mut self, own: &[u8]) {
        while self.range <= LOW && self.range > 0 {
            let next = u32::from(own.get(self.at).copied().unwrap_or(0));
            self.at = self.at.saturating_add(1);
            let bits = self.last.wrapping_shl(7) & 0x80 | next.wrapping_shr(1);
            self.low = self.low.wrapping_shl(8) | bits;
            self.range = self.range.wrapping_shl(8);
            self.last = next;
        }
    }

    /// A number below `count`, all of which are as likely.
    #[inline]
    fn even(&mut self, own: &[u8], count: u32) -> Result<u32, Damaged> {
        self.fill(own);
        self.range = self.range.checked_div(count).ok_or(Damaged)?;
        let made = self.low.checked_div(self.range).ok_or(Damaged)?;
        self.low = self.low.wrapping_sub(made.wrapping_mul(self.range));
        Ok(made)
    }

    /// The number of the part that comes next.
    #[inline]
    fn part(&mut self, own: &[u8]) -> Result<usize, Damaged> {
        self.fill(own);
        self.range = self.range.wrapping_shr(STEPS);
        let step = self.low.checked_div(self.range).ok_or(Damaged)?;
        let step = u16::try_from(step).map_err(|_beyond| Damaged)?;
        let ends = if self.is_new { &NEW } else { &OLD };
        let mut from = 0;
        for (end, number) in ends.iter().zip(0usize..) {
            if step < *end {
                self.take(from, end.wrapping_sub(from));
                return Ok(number);
            }
            from = *end;
        }
        self.take(step, 1);
        Ok(usize::from(step.wrapping_sub(from)).wrapping_add(ends.len()))
    }

    #[inline]
    fn take(&mut self, from: u16, count: u16) {
        self.low = self.low.wrapping_sub(self.range.wrapping_mul(from.into()));
        self.range = self.range.wrapping_mul(count.into());
    }

    /// The next number of a channel.
    #[inline]
    pub(crate) fn next(&mut self, own: &[u8], size: &mut Size) -> Result<i64, Damaged> {
        let made =
            if self.is_new { self.new_number(own, *size)? } else { self.old_number(own, *size)? };
        if self.at > own.len().saturating_add(AHEAD) {
            return Err(Damaged);
        }
        size.learn(made);
        // (1, -1, 2, -2 and so on; and first 0.)
        let half = made.wrapping_shr(1);
        Ok(if made & 1 == 1 { half.wrapping_add(1) } else { half.wrapping_neg() })
    }

    fn new_number(&mut self, own: &[u8], size: Size) -> Result<i64, Damaged> {
        let mut unit = size.sum.wrapping_shr(5).max(1);
        let mut times = self.part(own)?;
        let mut many = u32::try_from(times).unwrap_or(0);
        while times == LAST {
            let high = self.even(own, 1 << 16)?;
            many = high.wrapping_shl(16) | self.even(own, 1 << 16)?;
            if many != 1 {
                break;
            }
            // (It says that it is much larger than was thought.)
            unit = 1 << 15;
            times = self.part(own)?;
            many = u32::try_from(times).unwrap_or(0);
            if self.at > own.len().saturating_add(AHEAD) {
                return Err(Damaged);
            }
        }
        let bits = u32::BITS.wrapping_sub(unit.leading_zeros());
        let rest = if bits > 16 {
            let down = bits.wrapping_sub(16);
            let high = self.even(own, unit.wrapping_shr(down).wrapping_add(1))?;
            high.wrapping_shl(down).wrapping_add(self.even(own, 1u32.wrapping_shl(down))?)
        } else {
            self.even(own, unit)?
        };
        Ok(i64::from(many).wrapping_mul(unit.into()).wrapping_add(rest.into()))
    }

    fn old_number(&mut self, own: &[u8], size: Size) -> Result<i64, Damaged> {
        let times = self.part(own)?;
        let (times, bits) = if times == LAST {
            (0, self.even(own, 1 << 5)?)
        } else {
            (i64::try_from(times).unwrap_or(0), size.bits.saturating_sub(1))
        };
        // (31 bits at the most.)
        let first = self.even(own, 1u32.wrapping_shl(bits.min(16)))?;
        let rest = if bits > 16 {
            self.even(own, 1u32.wrapping_shl(bits.wrapping_sub(16)))?.wrapping_shl(16)
        } else {
            0
        };
        Ok(times.wrapping_shl(bits).wrapping_add((first | rest).into()))
    }
}
