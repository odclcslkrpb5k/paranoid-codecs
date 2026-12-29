//! What a film says of itself, and each piece of a picture.

use crate::Error;
use crate::bits::Bits;

/// Where in what the container has of a film's pictures their size is, and what the codec says itself.
const SIZE_AT: usize = 12;
const OWN_AT: usize = 26;
/// How many sizes a film of `RealVideo` 3 can have besides its first.
const SIZES: usize = 7;
/// The widths and heights that `RealVideo` 4 has a number for. A 0 is told with its picture. Heights of the last two numbers are of two kinds, which one
/// more bit says.
const WIDTHS: [u32; 8] = [160, 172, 240, 320, 352, 640, 704, 0];
const HEIGHTS: [u32; 6] = [120, 132, 144, 240, 288, 480];
const MORE_HEIGHTS: [[u32; 2]; 2] = [[180, 360], [576, 0]];

/// Which of the two formats a film has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Version {
    Third,
    Fourth,
}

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
    pub(crate) version: Version,
    /// That of the film as it is to be seen, and those of its pictures, by number: `None` where it says of none.
    pub(crate) size: (u32, u32),
    sizes: [Option<(u32, u32)>; SIZES],
    /// With how many bits a picture says which size it has.
    size_bits: u32,
}

/// What a piece of a picture says before its macroblocks: all but the first two are the same for all pieces of one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Head {
    /// The macroblock it begins with.
    pub(crate) first: usize,
    pub(crate) scale: u8,
    /// Which codes it has, besides those its scale says.
    pub(crate) codes: u32,
    pub(crate) kind: Kind,
    /// When it is seen, of 8192 moments that begin anew.
    pub(crate) time: u32,
    pub(crate) size: (u32, u32),
}

/// How many macroblocks a picture has across and down.
pub(crate) fn blocks((width, height): (u32, u32)) -> (usize, usize) {
    let of = |own: u32| usize::try_from(own.div_ceil(16)).unwrap_or(0);
    (of(width), of(height))
}

/// With how many bits the place of a macroblock is told, by the highest there is (as in ITU-T H.263, table K.2).
fn place_bits(all: usize) -> u32 {
    match all.saturating_sub(1) {
        0..=47 => 6,
        48..=98 => 7,
        99..=395 => 9,
        396..=1583 => 11,
        1584..=6335 => 13,
        _ => 14,
    }
}

impl Setup {
    pub(crate) fn read(data: &[u8]) -> Result<Self, Error> {
        let cut = Error::Truncated;
        let version = match data.get(8..12).ok_or(cut)? {
            b"RV30" => Version::Third,
            b"RV40" => Version::Fourth,
            _ => return Err(Error::Unsupported("another version of RealVideo")),
        };
        let size = data.get(SIZE_AT..).and_then(<[u8]>::first_chunk::<4>).ok_or(cut)?;
        let [a, b, c, d] = *size;
        let size = (u16::from_be_bytes([a, b]).into(), u16::from_be_bytes([c, d]).into());
        let own = data.get(OWN_AT..).unwrap_or_default();
        let count = own.get(1).map_or(0, |own| u32::from(own & 7));
        if version == Version::Third && own.len() < 2 {
            return Err(cut);
        }
        let mut sizes = [None; SIZES];
        for (to, [wide, high]) in
            sizes.iter_mut().zip(own.get(8..).unwrap_or_default().as_chunks::<2>().0)
        {
            // (In fours.)
            let four = |own: u8| u32::from(own).wrapping_mul(4);
            *to = Some((four(*wide), four(*high)));
        }
        let size_bits = 32u32.wrapping_sub((count | 1).leading_zeros());
        Ok(Self { version, size, sizes, size_bits })
    }

    /// The head of a piece, and what is left of its data. `last` is the size of the picture before.
    pub(crate) fn piece<'a>(
        &self,
        data: &'a [u8],
        last: (u32, u32),
    ) -> Result<(Head, Bits<'a>), Error> {
        let mut bits = Bits::new(data);
        let head = match self.version {
            Version::Third => self.third(&mut bits)?,
            Version::Fourth => fourth(&mut bits, last)?,
        };
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        Ok((head, bits))
    }

    fn third(&self, bits: &mut Bits<'_>) -> Result<Head, Error> {
        let mark = bits.read(3);
        let kind = kind(bits);
        if mark > 0 || bits.flag() {
            return Err(Error::Corrupt("no picture"));
        }
        let scale = scale(bits);
        // (Says nothing that is known.)
        bits.skip(1);
        let time = bits.read(13);
        let number = usize::try_from(bits.read(self.size_bits)).unwrap_or(0);
        let size = match number.checked_sub(1) {
            None => self.size,
            Some(own) => {
                let own = self.sizes.get(own).copied().flatten();
                own.ok_or(Error::Corrupt("a size that is not told"))?
            }
        };
        let first = first(bits, size)?;
        bits.skip(1);
        Ok(Head { first, scale, codes: 0, kind, time, size })
    }
}

fn kind(bits: &mut Bits<'_>) -> Kind {
    match bits.read(2) {
        0 | 1 => Kind::Alone,
        2 => Kind::Forward,
        _ => Kind::Between,
    }
}

fn scale(bits: &mut Bits<'_>) -> u8 {
    u8::try_from(bits.read(5)).unwrap_or(0)
}

/// The number of the macroblock a piece begins with.
fn first(bits: &mut Bits<'_>, size: (u32, u32)) -> Result<usize, Error> {
    let (across, down) = blocks(size);
    let all = across.saturating_mul(down);
    let own = usize::try_from(bits.read(place_bits(all))).unwrap_or(0);
    if own >= all {
        return Err(Error::Corrupt("macroblocks outside the picture"));
    }
    Ok(own)
}

fn fourth(bits: &mut Bits<'_>, last: (u32, u32)) -> Result<Head, Error> {
    let mark = bits.read(1);
    let kind = kind(bits);
    let scale = scale(bits);
    if mark > 0 || bits.read(2) > 0 {
        return Err(Error::Corrupt("no picture"));
    }
    let codes = bits.read(2);
    // (Says nothing that is known.)
    bits.skip(1);
    let time = bits.read(13);
    let mut size = last;
    if kind == Kind::Alone || !bits.flag() {
        let wide = usize::try_from(bits.read(3)).unwrap_or(0);
        let wide = told(bits, WIDTHS.get(wide).copied().unwrap_or(0))?;
        let high = usize::try_from(bits.read(3)).unwrap_or(0);
        let high = match high.checked_sub(HEIGHTS.len()) {
            None => HEIGHTS.get(high).copied().unwrap_or(0),
            Some(more) => {
                let [a, b] = MORE_HEIGHTS.get(more).copied().unwrap_or([0; 2]);
                if bits.flag() { b } else { a }
            }
        };
        size = (wide, told(bits, high)?);
    }
    let first = first(bits, size)?;
    Ok(Head { first, scale, codes, kind, time, size })
}

/// A width or a height: what its number says, or bytes of fours of which all but the last are 255.
fn told(bits: &mut Bits<'_>, own: u32) -> Result<u32, Error> {
    /// The most of those bytes: more than the largest picture there can be has.
    const BYTES: usize = 65;
    if own > 0 {
        return Ok(own);
    }
    let mut sum = 0u32;
    for _ in 0..BYTES {
        let own = bits.read(8);
        sum = sum.saturating_add(own.saturating_mul(4));
        if own < 255 {
            return Ok(sum);
        }
    }
    Err(Error::Corrupt("a size without end"))
}

/// The pieces of a sample: before them there is how many they are, less one, and of each four bytes that say how the next four are to be read, which say
/// where it begins.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pieces<'a> {
    heads: &'a [[u8; 8]],
    data: &'a [u8],
}

impl<'a> Pieces<'a> {
    pub(crate) fn new(sample: &'a [u8]) -> Option<Self> {
        let (count, rest) = sample.split_first()?;
        let long = usize::from(*count).saturating_add(1).saturating_mul(8);
        let (heads, data) = rest.split_at_checked(long)?;
        Some(Self { heads: heads.as_chunks::<8>().0, data })
    }

    pub(crate) fn len(&self) -> usize {
        self.heads.len()
    }

    /// Where a piece begins; the one after the last where all end.
    fn start(&self, number: usize) -> Option<usize> {
        let Some([a, b, c, d, at @ ..]) = self.heads.get(number).copied() else {
            return Some(self.data.len());
        };
        // (A 1 is written before it, in the same order.)
        let is_little = u32::from_le_bytes([a, b, c, d]) == 1;
        let at = if is_little { u32::from_le_bytes(at) } else { u32::from_be_bytes(at) };
        usize::try_from(at).ok().filter(|at| *at <= self.data.len())
    }

    /// All from the beginning of a piece to that of another.
    pub(crate) fn get(&self, from: usize, to: usize) -> Option<&'a [u8]> {
        self.data.get(self.start(from)?..self.start(to)?)
    }
}
