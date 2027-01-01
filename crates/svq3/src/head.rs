//! What a film says of itself, and each piece of a picture.

use crate::bits::Bits;
use crate::{Error, many};

/// The widths and heights that the format has a number for; the one after them says that the size itself comes.
const SIZES: [(u32, u32); 7] =
    [(160, 120), (128, 96), (176, 144), (352, 288), (704, 576), (240, 180), (320, 240)];
/// The most bytes of the mark that a protected film has: a small picture, of which some 20 KB were seen.
const MARK: usize = 1 << 20;
/// With how many bits at least a piece says where it begins.
const PLACE_BITS: u32 = 6;
/// As many bytes of a piece as its head can need, up to what is read of it before its picture is decoded.
pub(crate) const HEAD: usize = 16;

/// What a picture is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Nothing else.
    Alone,
    /// The one before it.
    Forward,
    /// Those on both sides of it.
    Between,
}

/// What is said of a film once.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Setup {
    pub(crate) size: (u32, u32),
    /// Whether motions may be in halves of samples, and in thirds.
    pub(crate) halves: bool,
    pub(crate) thirds: bool,
    /// What four bytes of each piece are mixed with, if the film is protected.
    key: Option<u16>,
}

/// What a piece of a picture says before its macroblocks.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Head {
    pub(crate) kind: Kind,
    /// The macroblock it begins with, if it says so.
    pub(crate) first: Option<usize>,
    /// The number of its picture, of 256 that begin anew.
    pub(crate) number: u8,
    pub(crate) scale: u8,
    /// Macroblocks may say that the scale changes.
    pub(crate) has_scales: bool,
}

/// How many macroblocks a picture has across and down.
pub(crate) fn blocks((width, height): (u32, u32)) -> (usize, usize) {
    let of = |own: u32| usize::try_from(own.div_ceil(16)).unwrap_or(0);
    (of(width), of(height))
}

/// What comes after the name `SEQH` and its length.
fn named(data: &[u8]) -> Option<&[u8]> {
    let mut rest = data;
    loop {
        if let Some(own) = rest.strip_prefix(b"SEQH") {
            let (long, own) = own.split_first_chunk::<4>()?;
            let long = usize::try_from(u32::from_be_bytes(*long)).ok()?;
            return Some(own.get(..long).unwrap_or(own));
        }
        (_, rest) = rest.split_first()?;
    }
}

/// The remainder that CCITT's 16 bit polynomial leaves of some bytes, beginning with 0.
fn remainder(data: &[u8]) -> u16 {
    /// x^16 + x^12 + x^5 + 1, as ITU-T V.41 has it.
    const DIVISOR: u16 = 0x1021;
    data.iter().fold(0u16, |sum, own| {
        let mut sum = sum ^ u16::from(*own).wrapping_shl(8);
        for _ in 0..8 {
            let is_over = sum & 0x8000 > 0;
            sum = sum.wrapping_shl(1) ^ if is_over { DIVISOR } else { 0 };
        }
        sum
    })
}

/// Bytes that come after bits, each a flag before 8 that nobody needs.
fn skip_more(bits: &mut Bits<'_>) {
    while bits.flag() {
        bits.skip(8);
    }
}

impl Setup {
    /// `size` is what the file says, for films that say nothing themselves.
    pub(crate) fn read(size: (u32, u32), data: &[u8]) -> Result<Self, Error> {
        let Some(own) = named(data) else {
            return Self { size, halves: true, thirds: true, key: None }.checked();
        };
        let mut bits = Bits::new(own);
        let number = usize::try_from(bits.read(3)).unwrap_or(0);
        let size =
            if let Some(size) = SIZES.get(number) { *size } else { (bits.read(12), bits.read(12)) };
        let (halves, thirds) = (bits.flag(), bits.flag());
        // (Four flags that nobody knows, that no picture is between two others, and one more.)
        bits.skip(6);
        skip_more(&mut bits);
        let mut key = None;
        if bits.flag() {
            // A picture, of which this says the size and more.
            for _ in 0..3 {
                let _told = bits.woven();
            }
            bits.skip(10);
            let _told = bits.woven();
            let packed = own.get(bits.bytes()..).ok_or(Error::Truncated)?;
            let mark = paranoid_inflate::zlib(packed, MARK).data;
            if mark.is_empty() {
                return Err(Error::Corrupt("its mark"));
            }
            key = Some(remainder(&mark));
        }
        Self { size, halves, thirds, key }.checked()
    }

    fn checked(self) -> Result<Self, Error> {
        if self.size.0 == 0 || self.size.1 == 0 {
            return Err(Error::Corrupt("a film without a size"));
        }
        Ok(self)
    }
}

/// A piece of a picture as it is stored: its last bytes, as many as its length has but one, belong at its beginning.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Piece<'a> {
    has_place: bool,
    own: &'a [u8],
    tail: &'a [u8],
}

/// Takes the next piece of a sample from it: `None` at its end, and an error if what comes is none.
pub(crate) fn piece<'a>(rest: &mut &'a [u8]) -> Option<Result<Piece<'a>, Error>> {
    let (first, after) = rest.split_first()?;
    if *first == 0xFF {
        return None;
    }
    let cut = || {
        // (Its length, in 1 to 3 bytes.)
        let many = usize::from(first.wrapping_shr(5) & 3);
        let (long, _) = after.split_at_checked(many)?;
        let long = long.iter().fold(0usize, |sum, own| sum.wrapping_shl(8) | usize::from(*own));
        // (The bits begin in the length.)
        let (all, next) = after.split_at_checked(many.checked_add(long)?)?;
        let moved = many.checked_sub(1)?;
        let (own, tail) = all.split_at_checked(all.len().checked_sub(moved)?)?;
        Some((own.get(1..)?, tail, next))
    };
    let has_place = match first & 31 {
        1 => false,
        2 => true,
        _ => return Some(Err(Error::Corrupt("the version of a piece"))),
    };
    let Some((own, tail, next)) = cut() else { return Some(Err(Error::Truncated)) };
    *rest = next;
    Some(Ok(Piece { has_place, own, tail }))
}

impl Piece<'_> {
    /// Its bytes as they are to be read, or as many as are asked for.
    pub(crate) fn open(&self, setup: &Setup, most: usize) -> Result<Vec<u8>, Error> {
        let mut to = many(self.own.len().min(most), 0u8)?;
        for (to, own) in
            to.iter_mut().zip(self.tail.iter().chain(self.own.iter().skip(self.tail.len())))
        {
            *to = *own;
        }
        if let Some(key) = setup.key {
            let [low, high] = key.to_le_bytes();
            for (to, own) in to.iter_mut().skip(1).zip([low, high, low, high]) {
                *to ^= own;
            }
        }
        Ok(to)
    }

    /// Reads the head of a piece that was opened, if only its first [`HEAD`] bytes.
    pub(crate) fn head(&self, setup: &Setup, bits: &mut Bits<'_>) -> Result<Head, Error> {
        let kind = match bits.woven() {
            Some(0) => Kind::Forward,
            Some(1) => Kind::Between,
            Some(2) => Kind::Alone,
            _ if bits.is_over() => return Err(Error::Truncated),
            _ => return Err(Error::Corrupt("the kind of a picture")),
        };
        let first = if self.has_place {
            let (across, down) = blocks(setup.size);
            let last = across.saturating_mul(down).saturating_sub(1);
            let long = usize::BITS.saturating_sub(last.leading_zeros()).clamp(PLACE_BITS, 32);
            Some(usize::try_from(bits.read(long)).unwrap_or(usize::MAX))
        } else {
            bits.skip(1);
            None
        };
        let number = u8::try_from(bits.read(8)).unwrap_or(0);
        let scale = u8::try_from(bits.read(5)).unwrap_or(0);
        let has_scales = bits.flag();
        // (Of what comes only its length is known.)
        bits.skip(if setup.key.is_some() { 5 } else { 4 });
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        skip_more(bits);
        Ok(Head { kind, first, number, scale, has_scales })
    }
}
