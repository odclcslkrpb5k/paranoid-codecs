//! Numbers that are left after all predictions: each told by which part of what is usual it is in, and then where in it (`read_words.c`).

use crate::bits::Bits;

/// So many ones before a zero, and it is a longer number that follows.
const LONG: u32 = 16;
/// What the three numbers that tell what is usual grow and shrink by: each is reckoned in sixteenths of a sample, and is made more or less by so
/// many parts of itself (`DIV0` to `DIV2`).
const PARTS: [u32; 3] = [128, 64, 32];
/// Fractions of a power of two: how many 256ths a number is above it, and of its logarithm.
static POWERS: ([u8; 256], [u8; 256]) = powers();

/// Both to the nearest: 2^(i/256) - 1, and the logarithm of 1 + i/256 to the base of 2.
#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "made while it is built"
)]
const fn powers() -> ([u8; 256], [u8; 256]) {
    /// One, as numbers with a point are here.
    const ONE: u128 = 1 << 60;
    /// Bits of a logarithm: some more than are needed to round it.
    const LOG: u32 = 24;
    // The 256th root of 2.
    let mut root = 2 * ONE;
    let mut i = 0;
    while i < 8 {
        root = (root * ONE).isqrt();
        i += 1;
    }
    let (mut above, mut logs) = ([0; 256], [0; 256]);
    let mut own = ONE;
    let mut i = 0;
    while i < 256 {
        above[i] = (((own - ONE) * 256 + ONE / 2) / ONE) as u8;
        own = own * root / ONE;
        // Each time that a number is squared, its logarithm is told another bit of.
        let mut left = ONE + ONE / 256 * i as u128;
        let (mut log, mut bit) = (0u32, 0);
        while bit < LOG {
            left = left * left / ONE;
            log *= 2;
            if left >= 2 * ONE {
                left /= 2;
                log += 1;
            }
            bit += 1;
        }
        logs[i] = ((log + (1 << (LOG - 9))) >> (LOG - 8)) as u8;
        i += 1;
    }
    (above, logs)
}

/// The number that has this logarithm, in 256ths (`wp_exp2s`).
pub(crate) fn power(log: i32) -> i32 {
    let size = log.unsigned_abs();
    let own = POWERS.0.get(crate::size(size & 0xFF)).copied().unwrap_or(0);
    let own = u32::from(own) | 0x100;
    let up = size.wrapping_shr(8);
    let own = if up <= 9 {
        own.wrapping_shr(9u32.wrapping_sub(up))
    } else {
        own.wrapping_shl(up.wrapping_sub(9))
    };
    let own = own.cast_signed();
    if log < 0 { own.wrapping_neg() } else { own }
}

/// And the other way round (`wp_log2`).
fn logarithm(own: u32) -> u32 {
    let own = own.wrapping_add(own.wrapping_shr(9));
    let long = u32::BITS.wrapping_sub(own.leading_zeros());
    let part = if long <= 9 {
        own.wrapping_shl(9u32.wrapping_sub(long))
    } else {
        own.wrapping_shr(long.wrapping_sub(9))
    };
    let part = POWERS.1.get(crate::size(part & 0xFF)).copied().unwrap_or(0);
    long.wrapping_shl(8).wrapping_add(part.into())
}

/// What is usual in a channel.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Usual {
    pub(crate) medians: [u32; 3],
    /// Of sound with losses: how loud it is of late, as a logarithm; and how far off a number may be.
    pub(crate) level: u32,
    limit: u32,
}

/// An eighth of an eighth and so on: how slowly a level follows (`SLS`).
const SLOWLY: u32 = 8;

impl Usual {
    fn slow(&self) -> u32 {
        self.level.wrapping_add(1 << (SLOWLY - 1)).wrapping_shr(SLOWLY)
    }

    fn fade(&mut self) {
        self.level = self.level.wrapping_sub(self.slow());
    }

    /// The part of the numbers that is told by so many: its first number, and how many more it has. What is usual is reckoned anew.
    #[inline]
    fn part(&mut self, which: u32) -> (u32, u32) {
        let [one, two, three] = self.medians.map(|own| own.wrapping_shr(4).wrapping_add(1));
        let more = |own: &mut u32, parts: u32| {
            let by = own.wrapping_add(parts).checked_div(parts).unwrap_or(0);
            *own = own.wrapping_add(by.wrapping_mul(5));
        };
        let less = |own: &mut u32, parts: u32| {
            let by = own.wrapping_add(parts.wrapping_sub(2)).checked_div(parts).unwrap_or(0);
            *own = own.wrapping_sub(by.wrapping_mul(2));
        };
        let [first, second, third] = &mut self.medians;
        let (from, long) = match which {
            0 => {
                less(first, PARTS[0]);
                (0, one)
            }
            1 => {
                more(first, PARTS[0]);
                less(second, PARTS[1]);
                (one, two)
            }
            _ => {
                more(first, PARTS[0]);
                more(second, PARTS[1]);
                if which == 2 {
                    less(third, PARTS[2]);
                } else {
                    more(third, PARTS[2]);
                }
                let up = which.wrapping_sub(2).wrapping_mul(three);
                (one.wrapping_add(two).wrapping_add(up), three)
            }
        };
        // (Only what is damaged has more than 31 bits.)
        let end = from.wrapping_add(long).wrapping_sub(1) & 0x7FFF_FFFF;
        let from = from & 0x7FFF_FFFF;
        (from, end.saturating_sub(from))
    }
}

/// Which parts are told together: what is left over of one for the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Left {
    #[default]
    Nothing,
    Zero,
    One,
}

/// How far off numbers may be, of sound with losses.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Loss {
    /// By the bits that each number has, not by how loud the noise is; and as those of both channels together.
    pub(crate) is_rate: bool,
    pub(crate) is_shared: bool,
    pub(crate) rates: [u32; 2],
    pub(crate) grows: [i32; 2],
}

/// The numbers of a block.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Words {
    pub(crate) usual: [Usual; 2],
    pub(crate) loss: Option<Loss>,
    is_one: bool,
    /// So many zeros come next, with this one.
    zeros: u32,
    left: Left,
}

impl Words {
    pub(crate) fn new(loss: Option<Loss>, is_one: bool) -> Self {
        Self { loss, is_one, ..Self::default() }
    }

    /// How far off the next numbers may be (`update_error_limit`).
    fn limits(&mut self) {
        let Some(loss) = &mut self.loss else { return };
        let mut rates = [0; 2];
        for ((to, rate), grows) in rates.iter_mut().zip(&mut loss.rates).zip(loss.grows) {
            *rate = rate.wrapping_add_signed(grows);
            *to = rate.cast_signed().wrapping_shr(16);
        }
        if !loss.is_rate {
            for (own, rate) in self.usual.iter_mut().zip(rates) {
                own.limit = power(rate).cast_unsigned();
            }
            return;
        }
        let levels = self.usual.map(|own| own.slow().cast_signed());
        if loss.is_shared && !self.is_one {
            let [one, two] = rates;
            let apart = levels[1].wrapping_sub(levels[0]).wrapping_add(two).wrapping_add(1);
            let apart = apart.wrapping_shr(1);
            rates = if apart > one {
                [0, one.wrapping_mul(2)]
            } else if apart.wrapping_neg() > one {
                [one.wrapping_mul(2), 0]
            } else {
                [one.wrapping_sub(apart), one.wrapping_add(apart)]
            };
        }
        for ((own, rate), level) in self.usual.iter_mut().zip(rates).zip(levels) {
            let far = level.wrapping_sub(rate);
            own.limit =
                if far > -0x100 { power(far.wrapping_add(0x100)).cast_unsigned() } else { 0 };
        }
    }

    /// The next number, that is of the first channel or of the second. `None` if there is no such.
    #[inline]
    pub(crate) fn next(&mut self, bits: &mut Bits<'_>, is_second: bool) -> Option<i32> {
        if self.left == Left::Nothing && self.usual.iter().all(|own| own.medians[0] < 2) {
            // (Where nearly nothing is heard, zeros are counted.)
            let is_begun = self.zeros > 0;
            self.zeros = if is_begun { self.zeros.wrapping_sub(1) } else { bits.number()? };
            if self.zeros > 0 {
                if !is_begun {
                    self.usual.iter_mut().for_each(|own| own.medians = [0; 3]);
                }
                let [one, two] = &mut self.usual;
                if is_second { two } else { one }.fade();
                return Some(0);
            }
        }
        let which = if self.left == Left::Zero {
            self.left = Left::Nothing;
            0
        } else {
            let own = match bits.ones(LONG + 1) {
                own @ 0..LONG => own,
                LONG => bits.number()?.wrapping_add(LONG),
                _ => return None,
            };
            let more = u32::from(self.left == Left::One);
            self.left = if own & 1 == 1 { Left::One } else { Left::Zero };
            own.wrapping_shr(1).wrapping_add(more)
        };
        if self.loss.is_some() && !is_second {
            self.limits();
        }
        let is_rate = self.loss.is_some_and(|own| own.is_rate);
        let [one, two] = &mut self.usual;
        let usual = if is_second { two } else { one };
        let (mut low, long) = usual.part(which);
        let own = if usual.limit == 0 {
            low.wrapping_add(bits.among(long))
        } else {
            // The middle of what is left of it, once it is near enough.
            let mut high = low.wrapping_add(long);
            loop {
                let middle = high.wrapping_add(low).wrapping_add(1).wrapping_shr(1);
                if high.wrapping_sub(low) <= usual.limit {
                    break middle;
                }
                if bits.flag() {
                    low = middle;
                } else {
                    high = middle.wrapping_sub(1);
                }
            }
        };
        let is_less = bits.flag();
        if is_rate {
            usual.fade();
            usual.level = usual.level.wrapping_add(logarithm(own));
        }
        Some(if is_less { !own } else { own }.cast_signed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As it says of itself, and no more than a 225th off when it is turned back.
    #[test]
    fn logarithms_are_turned_back() {
        let from = |own: &[u8]| own.to_vec();
        assert_eq!(from(&POWERS.0[..8]), [0, 1, 1, 2, 3, 3, 4, 5]);
        assert_eq!(from(&POWERS.0[248..]), [245, 246, 248, 249, 250, 252, 253, 255]);
        assert_eq!(from(&POWERS.1[..8]), [0, 1, 3, 4, 6, 7, 9, 10]);
        assert_eq!(POWERS.1[255], 255);
        for own in (0..3000).chain((12..31).flat_map(|up| [1 << up, (1 << up) + (1 << up) / 3])) {
            let log = i32::try_from(logarithm(own)).unwrap();
            let far = i64::from(power(log)) - i64::from(own);
            assert!(far.abs() <= 1 + i64::from(own) / 225, "{own}: {far}");
            assert_eq!(power(-log), -power(log));
        }
    }
}
