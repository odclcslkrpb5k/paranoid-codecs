//! What a picture says before its blocks.

use crate::Error;
use crate::bits::Bits;

/// The widths and heights that the format has a number for; the one after them says that the size itself comes.
const SIZES: [(u32, u32); 7] =
    [(160, 120), (128, 96), (176, 144), (352, 288), (704, 576), (240, 180), (320, 240)];
/// What the first 22 bits are in all films at hand.
const FIRST: u32 = 0x20;

/// What a picture is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Nothing else.
    Alone,
    /// The one before it.
    Forward,
    /// The same, but nothing is made of it.
    Aside,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Head {
    pub(crate) kind: Kind,
    /// Its size, which only those say that are made of nothing else.
    pub(crate) size: Option<(u32, u32)>,
}

/// Reads the head, after which the blocks follow.
pub(crate) fn head(bits: &mut Bits<'_>) -> Result<Head, Error> {
    let first = bits.read(22);
    // (And the number of the picture, of 256.)
    bits.skip(8);
    let kind = bits.read(2);
    if bits.is_over() {
        return Err(Error::Truncated);
    }
    if first & 0x60 == 0 {
        return Err(Error::Corrupt("the first bits"));
    }
    if first != FIRST {
        return Err(Error::Unsupported("a head that says more"));
    }
    let kind = match kind {
        0 => Kind::Alone,
        1 => Kind::Forward,
        2 => Kind::Aside,
        _ => return Err(Error::Corrupt("the kind of a picture")),
    };
    let mut size = None;
    if kind == Kind::Alone {
        // (Five bits that nobody knows.)
        bits.skip(5);
        let number = usize::try_from(bits.read(3)).unwrap_or(0);
        let own = SIZES.get(number).copied().unwrap_or_else(|| (bits.read(12), bits.read(12)));
        if own.0 == 0 || own.1 == 0 {
            return Err(if bits.is_over() {
                Error::Truncated
            } else {
                Error::Corrupt("a picture without a size")
            });
        }
        size = Some(own);
    }
    if bits.flag() {
        // (Whether there are sums to check it by, of which nobody knows how they are made; and two bits that are always 0.)
        bits.skip(2);
        if bits.read(2) > 0 {
            return Err(Error::Corrupt("what is after the size"));
        }
    }
    if bits.flag() {
        // (What nobody knows, and then bytes, each after a 1.)
        bits.skip(8);
        while bits.flag() {
            bits.skip(8);
        }
    }
    if bits.is_over() { Err(Error::Truncated) } else { Ok(Head { kind, size }) }
}
