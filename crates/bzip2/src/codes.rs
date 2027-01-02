//! The codes of Huffman's kind: canonical ones, as all know them, up to 20 bits long.

use crate::Error;
use crate::bits::Bits;

/// The most symbols: two for runs, 255 for places in the list of bytes, and the end.
pub(crate) const MOST_SYMBOLS: usize = 258;
/// The longest code.
const LONGEST: u32 = 20;
/// And so the number of lengths.
const LENGTHS: usize = 20;
/// Codes up to this length are found at once.
const QUICK: u32 = 10;

/// What is wrong with codes that are none.
const BAD: Error = Error::Damaged("the codes of a block");

/// The codes of one length.
#[derive(Debug, Clone, Copy)]
struct Length {
    /// The first code that is longer, written in [`LONGEST`] bits.
    end: u32,
    /// The first code of this length.
    first: u32,
    /// Where its symbol is, in their order.
    at: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct Codes {
    /// For the next bits, the symbol times 32 and the length; 0 if the code is longer.
    quick: [u16; 1 << QUICK],
    lengths: [Length; LENGTHS],
    /// The symbols, by their codes.
    order: [u16; MOST_SYMBOLS],
}

impl Codes {
    pub(crate) const NONE: Self = Self {
        quick: [0; 1 << QUICK],
        lengths: [Length { end: 0, first: 0, at: 0 }; LENGTHS],
        order: [0; MOST_SYMBOLS],
    };

    /// Reads the lengths of `count` codes, and makes the codes. What a length takes in steps is counted in `steps`.
    pub(crate) fn read(
        &mut self,
        bits: &mut Bits<'_>,
        count: usize,
        steps: &mut usize,
    ) -> Result<(), Error> {
        let mut lengths = [0u8; MOST_SYMBOLS];
        let mut len = bits.take(5);
        for to in lengths.iter_mut().take(count) {
            loop {
                *steps = steps.saturating_add(1);
                if !(1..=LONGEST).contains(&len) {
                    return Err(BAD);
                }
                // 0: this is it; 10: one longer; 11: one shorter.
                match bits.peek().wrapping_shr(30) {
                    0 | 1 => break,
                    2 => len = len.wrapping_add(1),
                    _ => len = len.wrapping_sub(1),
                }
                bits.skip(2);
                bits.check()?;
            }
            bits.skip(1);
            *to = u8::try_from(len).unwrap_or(0);
        }
        self.make(&lengths)
    }

    /// (Codes that leave some bits without a meaning are let through, as some programs wrote such: those bits are an error
    /// where they come. Codes of which one begins as another are not.)
    fn make(&mut self, lengths: &[u8; MOST_SYMBOLS]) -> Result<(), Error> {
        self.quick = [0; 1 << QUICK];
        let (mut code, mut at) = (0u32, 0u32);
        for (len, own) in (1..=LONGEST).zip(&mut self.lengths) {
            let first = code;
            for (symbol, _) in (0..u16::MAX).zip(lengths).filter(|(_, own)| u32::from(**own) == len)
            {
                if let Some(to) = usize::try_from(at).ok().and_then(|at| self.order.get_mut(at)) {
                    *to = symbol;
                }
                if len <= QUICK {
                    let each = 1u32.wrapping_shl(QUICK.wrapping_sub(len));
                    let from = usize::try_from(code.wrapping_mul(each)).unwrap_or(usize::MAX);
                    let entry = symbol.wrapping_mul(32) | u16::try_from(len).unwrap_or(0);
                    for to in
                        self.quick.iter_mut().skip(from).take(usize::try_from(each).unwrap_or(0))
                    {
                        *to = entry;
                    }
                }
                code = code.wrapping_add(1);
                at = at.wrapping_add(1);
            }
            if code > 1u32.wrapping_shl(len) {
                return Err(BAD);
            }
            let end = code.wrapping_shl(LONGEST.wrapping_sub(len));
            *own = Length { end, first, at: at.wrapping_sub(code.wrapping_sub(first)) };
            code = code.wrapping_mul(2);
        }
        Ok(())
    }

    /// The next symbol.
    #[inline]
    pub(crate) fn next(&self, bits: &mut Bits<'_>) -> Result<u16, Error> {
        let next = bits.peek();
        let quick = usize::try_from(next.wrapping_shr(32 - QUICK))
            .ok()
            .and_then(|at| self.quick.get(at))
            .copied()
            .unwrap_or(0);
        if quick != 0 {
            bits.skip(u32::from(quick % 32));
            return Ok(quick / 32);
        }
        let code = next.wrapping_shr(32 - LONGEST);
        for (len, own) in (1..=LONGEST).zip(&self.lengths) {
            if code < own.end {
                let at = code
                    .wrapping_shr(LONGEST.wrapping_sub(len))
                    .wrapping_sub(own.first)
                    .wrapping_add(own.at);
                bits.skip(len);
                return usize::try_from(at)
                    .ok()
                    .and_then(|at| self.order.get(at))
                    .copied()
                    .ok_or(BAD);
            }
        }
        Err(Error::Damaged("a code that is none"))
    }
}
