//! What is read of macroblocks, in codes of whole bits (CAVLC, §9.1 and §9.2).

use crate::Error;
use crate::bits::Bits;
use crate::header::Kind;
use crate::tables::{
    COLOUR_SQUARE, COLOUR_TALL, Code, Counts, FEW, MANY, PATTERNS, PLAIN_PATTERNS, RUNS, SOME,
    ZEROS, ZEROS_OF_EIGHT, ZEROS_OF_FOUR,
};

/// What there is next to a macroblock or a part of it: to the left, and above.
pub(crate) type Pair<T> = [T; 2];

/// What a square of coefficients is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Which {
    /// The slowest waves of a macroblock that is made as a whole; the others of a square of it; and a square with all of its waves.
    Slowest,
    Others,
    All,
    /// The slowest waves of a colour, and the others of a square of it.
    ColourSlowest,
    ColourOthers,
    /// A square of 8 by 8.
    Large,
}

/// Where coefficients are put, and what is known of them before.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Square<'a> {
    pub(crate) which: Which,
    /// 1 or 2 for colours that are stored like brightness.
    pub(crate) plane: usize,
    pub(crate) is_field: bool,
    /// How many there are in the squares next to it, if these are there.
    pub(crate) next: Pair<Option<u8>>,
    pub(crate) is_own: bool,
    /// Whether it says if there are any (`coded_block_flag`), and not only what the macroblock says of the square.
    pub(crate) has_flag: bool,
    /// The place of each, from the slowest on.
    pub(crate) places: &'a [u8],
}

/// Of which kind the macroblocks next to one are.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Patterns {
    /// For each square of 8 by 8 to the left of the macroblock, and above it: whether it has no coefficients.
    pub(crate) left: [bool; 2],
    pub(crate) above: [bool; 2],
    /// Whether colours have any, and whether not only the slowest: the sum of 1 for the left one and 2 for that above.
    pub(crate) colour: [u8; 2],
}

/// What is read of macroblocks, one after the other. A `count` is of those next to it for which something is so (§9.3.3.1.1).
pub(crate) trait Codes {
    /// Whether numbers are stored by their likelihood.
    const IS_ARITHMETIC: bool;
    /// Whether the next macroblock is skipped.
    fn skip(&mut self, kind: Kind, count: u8) -> bool;
    fn is_field(&mut self, count: u8) -> bool;
    /// The same of the lower one of a pair whose upper one is skipped, if that says it; without going on.
    fn is_field_ahead(&self) -> Option<bool>;
    /// Whether the slice ends here.
    fn ends(&mut self) -> bool;
    /// `mb_type`, as its number in Tables 7-11, 7-13 and 7-14.
    fn made(&mut self, kind: Kind, count: u8) -> u32;
    fn part(&mut self, kind: Kind) -> u32;
    fn is_large(&mut self, count: u8) -> bool;
    /// How a square is made of what is next to it, if not as was to be expected.
    fn mode(&mut self) -> Option<u8>;
    fn colour_mode(&mut self, count: u8) -> u32;
    fn pattern(&mut self, is_own: bool, has_colour: bool, next: Patterns) -> Result<u8, Error>;
    /// By how much the quantizer changes; `is_other` if it did for the macroblock before.
    fn step(&mut self, is_other: bool) -> i32;
    /// Which picture of a list, up to `most`; `count` is 1 for the left one and 2 for that above if they have not the first one.
    fn choice(&mut self, count: u8, most: u8) -> u32;
    /// How far a vector is from what was expected; `sum` is how far those next to it were.
    fn vector(&mut self, sum: Pair<u16>) -> [i32; 2];
    /// Reads coefficients, each as its level times 256 and its place: how many there are.
    fn square(&mut self, own: Square<'_>, out: &mut Vec<i32>) -> Result<u8, Error>;
    /// Samples as they are, of so many bits.
    fn raw(&mut self, count: usize, bits: u32, out: &mut Vec<i32>) -> Result<(), Error>;
    /// Before the samples of a macroblock, and after them.
    fn align(&mut self);
    fn go_on(&mut self);
    /// Whether more was read than there is.
    fn is_over(&self) -> bool;
    /// How many bits were taken so far; and, if numbers are stored by their likelihood, what the last of them come to and how much
    /// that has to be below.
    #[cfg(test)]
    fn taken(&self) -> (usize, u32, u32);
}

/// Not valid: a code, or what one says.
const NO_CODE: Error = Error::Corrupt("a code of coefficients");

pub(crate) struct Plain<'a> {
    bits: Bits<'a>,
    /// How many macroblocks are skipped from here on, if that was read.
    run: Option<u32>,
}

/// How far a slice is read, and how many macroblocks are skipped from there on.
pub(crate) type Kept = ((usize, usize), Option<u32>);

impl<'a> Plain<'a> {
    pub(crate) fn new(bits: Bits<'a>) -> Self {
        Self { bits, run: None }
    }

    /// Goes on in the same data, from what [`Self::kept`] said.
    pub(crate) fn again(data: &'a [u8], (place, run): Kept) -> Self {
        Self { bits: Bits::again(data, place), run }
    }

    pub(crate) fn kept(&self) -> Kept {
        (self.bits.kept(), self.run)
    }

    fn look(&mut self, table: &[Code], bits: u32) -> Result<u8, Error> {
        let at = self.bits.peek().wrapping_shr(32u32.wrapping_sub(bits));
        let own = usize::try_from(at).ok().and_then(|at| table.get(at));
        let own = own.filter(|own| own.long > 0).ok_or(NO_CODE)?;
        self.bits.skip(own.long.into());
        Ok(own.value)
    }

    /// How many zeros come before a coefficient, of so many that are left (`run_before`).
    #[inline]
    fn zeros(&mut self, left: usize) -> Result<usize, Error> {
        let next = self.bits.peek();
        if left > 6 && next.leading_zeros() >= 3 {
            let zeros = next.leading_zeros();
            self.bits.skip(zeros.wrapping_add(1));
            // (`0001` is 7, and with each zero more it is one more.)
            return usize::try_from(zeros.wrapping_add(4)).map_err(|_e| NO_CODE);
        }
        let table = RUNS.get(left.min(7).wrapping_sub(1)).ok_or(NO_CODE)?;
        self.look(table, 3).map(usize::from)
    }

    /// How many coefficients there are, and how many of the last ones are 1 or -1.
    #[inline]
    fn counts(&mut self, own: &Square<'_>) -> Result<(u8, u8), Error> {
        let next = self.bits.peek();
        let table: &Counts = if own.which == Which::ColourSlowest {
            if own.places.len() == 8 {
                &COLOUR_TALL
            } else if next.leading_zeros() >= 7 {
                // (The one code without a 1: see there. What comes after it may begin with one.)
                self.bits.skip(7);
                return Ok((4, 3));
            } else {
                &COLOUR_SQUARE
            }
        } else {
            let near = match own.next {
                [Some(left), Some(above)] => {
                    left.wrapping_add(above).wrapping_add(1).wrapping_shr(1)
                }
                [Some(own), None] | [None, Some(own)] => own,
                [None, None] => 0,
            };
            match near {
                0 | 1 => &FEW,
                2 | 3 => &SOME,
                4..=7 => &MANY,
                _ => {
                    self.bits.skip(6);
                    let own = next.wrapping_shr(26).to_le_bytes()[0];
                    let (all, ones) = (own.wrapping_shr(2), own & 3);
                    // (What would be one, of which three are ones, is none. More ones than there are is no code: one with 2, two with 3.)
                    return match own {
                        3 => Ok((0, 0)),
                        2 | 7 => Err(NO_CODE),
                        _ => Ok((all.wrapping_add(1), ones)),
                    };
                }
            }
        };
        let zeros = next.leading_zeros();
        let after = next.checked_shl(zeros.wrapping_add(1)).unwrap_or(0).wrapping_shr(29);
        let row = usize::try_from(zeros).ok().and_then(|at| table.get(at));
        let own = usize::try_from(after).ok().and_then(|at| row?.get(at));
        let own = own.filter(|own| own.long > 0).ok_or(NO_CODE)?;
        self.bits.skip(own.long.into());
        Ok((own.all, own.ones))
    }

    /// The levels of coefficients, from the last on (§9.2.2).
    #[inline]
    fn levels(&mut self, levels: &mut [i32], ones: u8) {
        let mut long = u32::from(levels.len() > 10 && ones < 3);
        for (own, at) in levels.iter_mut().zip(0u8..) {
            if at < ones {
                *own = if self.bits.flag() { -1 } else { 1 };
                continue;
            }
            let zeros = self.bits.peek().leading_zeros();
            self.bits.skip(zeros.wrapping_add(1));
            let mut code = zeros.min(15).wrapping_shl(long);
            let after = match zeros {
                ..14 => long,
                14 => {
                    if long == 0 {
                        4
                    } else {
                        long
                    }
                }
                // (No level has 28 bits: §9.2.2.1.)
                _ => zeros.min(28).wrapping_sub(3),
            };
            code = code.wrapping_add(self.bits.number(after));
            if zeros >= 15 && long == 0 {
                code = code.wrapping_add(15);
            }
            if zeros >= 16 {
                let more = 1u32.wrapping_shl(zeros.min(28).wrapping_sub(3));
                code = code.wrapping_add(more).wrapping_sub(4096);
            }
            if at == ones && ones < 3 {
                code = code.wrapping_add(2);
            }
            let size = code.wrapping_shr(1).wrapping_add(1);
            *own = size.cast_signed();
            if code & 1 == 1 {
                *own = own.wrapping_neg();
            }
            long = long.max(1);
            if size > 3u32.wrapping_shl(long.wrapping_sub(1)) && long < 6 {
                long = long.wrapping_add(1);
            }
        }
    }
}

impl Codes for Plain<'_> {
    const IS_ARITHMETIC: bool = false;

    fn skip(&mut self, _: Kind, _: u8) -> bool {
        let run = self.run.take().unwrap_or_else(|| self.bits.long());
        self.run = run.checked_sub(1);
        run > 0
    }

    fn is_field(&mut self, _: u8) -> bool {
        self.bits.flag()
    }

    fn is_field_ahead(&self) -> Option<bool> {
        let is_next = self.run == Some(0) && self.bits.has_more();
        is_next.then(|| self.bits.peek().leading_zeros() == 0)
    }

    fn ends(&mut self) -> bool {
        self.run.is_none_or(|own| own == 0) && !self.bits.has_more()
    }

    fn made(&mut self, _: Kind, _: u8) -> u32 {
        self.bits.long()
    }

    fn part(&mut self, _: Kind) -> u32 {
        self.bits.long()
    }

    fn is_large(&mut self, _: u8) -> bool {
        self.bits.flag()
    }

    fn mode(&mut self) -> Option<u8> {
        let is_same = self.bits.flag();
        (!is_same).then(|| self.bits.number(3).to_le_bytes()[0])
    }

    fn colour_mode(&mut self, _: u8) -> u32 {
        self.bits.long()
    }

    fn pattern(&mut self, is_own: bool, has_colour: bool, _: Patterns) -> Result<u8, Error> {
        let code = usize::try_from(self.bits.long()).unwrap_or(usize::MAX);
        let which = usize::from(!is_own);
        let own = if has_colour {
            PATTERNS.get(which).and_then(|own| own.get(code))
        } else {
            PLAIN_PATTERNS.get(which).and_then(|own| own.get(code))
        };
        own.copied().ok_or(Error::Corrupt("which parts have coefficients"))
    }

    fn step(&mut self, _: bool) -> i32 {
        self.bits.signed()
    }

    fn choice(&mut self, _: u8, most: u8) -> u32 {
        if most == 1 { u32::from(!self.bits.flag()) } else { self.bits.long() }
    }

    fn vector(&mut self, _: Pair<u16>) -> [i32; 2] {
        [self.bits.signed(), self.bits.signed()]
    }

    fn square(&mut self, own: Square<'_>, out: &mut Vec<i32>) -> Result<u8, Error> {
        let (all, ones) = self.counts(&own)?;
        let count = usize::from(all);
        if count == 0 {
            return Ok(0);
        }
        let mut levels = [0i32; 16];
        let levels = levels.get_mut(..count).ok_or(NO_CODE)?;
        self.levels(levels, ones);
        let most = own.places.len();
        let which = count.wrapping_sub(1);
        let mut left = if count >= most {
            0
        } else {
            let table = match most {
                4 => ZEROS_OF_FOUR.get(which).map(|own| (&own[..], 3)),
                8 => ZEROS_OF_EIGHT.get(which).map(|own| (&own[..], 5)),
                _ => ZEROS.get(which).map(|own| (&own[..], 9)),
            };
            let (table, bits) = table.ok_or(NO_CODE)?;
            usize::from(self.look(table, bits)?)
        };
        // (From the last one down; before the first there are all zeros that are left.)
        for (level, below) in levels.iter().zip((0..count).rev()) {
            let place = own.places.get(left.wrapping_add(below)).ok_or(NO_CODE)?;
            out.push(level.wrapping_shl(8) | i32::from(*place));
            if left > 0 && below > 0 {
                left = left.checked_sub(self.zeros(left)?).ok_or(NO_CODE)?;
            }
        }
        Ok(all)
    }

    fn raw(&mut self, count: usize, bits: u32, out: &mut Vec<i32>) -> Result<(), Error> {
        for _ in 0..count {
            out.push(self.bits.number(bits).cast_signed());
        }
        Ok(())
    }

    fn align(&mut self) {
        self.bits.align();
    }

    fn go_on(&mut self) {}

    fn is_over(&self) -> bool {
        self.bits.is_over()
    }

    #[cfg(test)]
    fn taken(&self) -> (usize, u32, u32) {
        (self.bits.at(), 0, 0)
    }
}
