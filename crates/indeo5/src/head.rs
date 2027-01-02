//! What is told before the pictures, and before each part of one.

use crate::Error;
use crate::bits::{Bits, Book, ROWS};
use crate::old;
use crate::tables::{self, NO_BOOK, Symbols, Way, runs};

/// What each picture begins with, in 5 bits.
const BEGIN: u32 = 0x1F;
/// The sizes that have a number; 15 is for one that is told.
const SIZES: [(u32, u32); 12] = [
    (640, 480),
    (320, 240),
    (160, 120),
    (704, 224),
    (352, 240),
    (352, 288),
    (176, 144),
    (240, 180),
    (640, 240),
    (704, 240),
    (80, 60),
    (88, 72),
];
/// The number of a size that is told.
const TOLD: u32 = 15;
/// The side of the smallest slice: others are twice as large, four times and eight.
const SLICE: u32 = 64;
/// The most bands: four of light, and one of each colour.
pub(crate) const BANDS: usize = 6;
/// The most parts of 2 bytes that something at the head may have that nobody knows.
const PARTS: usize = 1 << 12;

/// What a picture is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Nothing else.
    Whole,
    /// The last that was whole or of this kind.
    Chain,
    /// The last of any kind but the next.
    Side,
    /// The same, and nothing is made of it.
    Loose,
}

/// What holds for all pictures from a whole one to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Group {
    pub(crate) size: (u32, u32),
    /// Light is in four bands, each of half the sides.
    pub(crate) is_split: bool,
    /// For blocks of light and of colours: four of them have one head.
    pub(crate) has_four: [bool; 2],
    /// Of each band: whether motions are of halves of samples,
    pub(crate) halves: [bool; BANDS],
    /// and what its blocks are. (That is known but where a film is damaged.)
    pub(crate) ways: [Option<Way>; BANDS],
    /// It is Indeo 4.
    pub(crate) is_old: bool,
}

impl Group {
    /// How many bands there are.
    pub(crate) fn bands(&self) -> usize {
        if self.is_split { BANDS } else { 3 }
    }

    /// Whether a band is of a colour: the last two are.
    pub(crate) fn is_colour(&self, band: usize) -> bool {
        band.saturating_add(2) >= self.bands()
    }
}

/// The head of a picture.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Head<'a> {
    pub(crate) kind: Kind,
    pub(crate) group: Group,
    /// Blocks of the first band that have nothing stored have a step too, for those of other bands.
    pub(crate) has_all_steps: bool,
    /// Bands say how long they are.
    pub(crate) has_sizes: bool,
    /// The codes of motions and steps.
    pub(crate) book: Book,
    /// All after the head.
    pub(crate) rest: &'a [u8],
}

/// The head of a band.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Own<'a> {
    /// Motions are those of the first band, and so is what blocks are made of.
    pub(crate) as_first: bool,
    /// Blocks have steps of their own,
    pub(crate) has_steps: bool,
    /// which are those of the first band.
    pub(crate) steps_as_first: bool,
    /// The runs and numbers that codes stand for.
    pub(crate) symbols: Symbols,
    pub(crate) book: Book,
    pub(crate) sum: Option<u16>,
    pub(crate) step: u8,
    /// What is stored of its blocks.
    pub(crate) data: &'a [u8],
}

/// Which codes are used: one of the eight that there are, or one that is told.
pub(crate) fn book(bits: &mut Bits<'_>, known: &[&[u8]; 8]) -> Result<Book, Error> {
    let number = bits.read(3);
    if number < 7 {
        return own(usize::try_from(number).ok().and_then(|own| known.get(own)));
    }
    let count = usize::from(bits.small(4));
    let mut rows = [0; ROWS];
    for to in rows.iter_mut().take(count) {
        *to = bits.small(4);
    }
    rows.get(..count).and_then(Book::new).ok_or(NO_BOOK)
}

/// The one that is used if none is named.
pub(crate) fn usual(known: &[&[u8]; 8]) -> Result<Book, Error> {
    own(known.last())
}

fn own(own: Option<&&[u8]>) -> Result<Book, Error> {
    own.and_then(|own| Book::new(own)).ok_or(NO_BOOK)
}

/// Goes over parts that say how long they are, of which nobody knows what they are for.
fn pass(bits: &mut Bits<'_>, goes_on: fn(&mut Bits<'_>, usize) -> bool) {
    while !bits.is_over() {
        let long = usize::from(bits.small(8));
        bits.pass(long);
        if !goes_on(bits, long) {
            return;
        }
    }
}

/// What is told of a band: whether motions are of halves, whether each block has its own head, and whether blocks are of 4 by 4.
fn told(bits: &mut Bits<'_>) -> Result<[bool; 3], Error> {
    let own = [bits.flag(), bits.flag(), bits.flag()];
    if bits.flag() {
        return Err(Error::Unsupported("another transform than the usual one"));
    }
    if bits.read(2) != 0 {
        return Err(Error::Corrupt("a head"));
    }
    Ok(own)
}

fn group(bits: &mut Bits<'_>) -> Result<Group, Error> {
    let flags = bits.read(8);
    if flags & 1 != 0 {
        // (How long this head is.)
        let _long = bits.read(16);
    }
    if flags & 0x20 != 0 {
        // (Somebody locked the film. Its pictures are as those of others.)
        let _lock = bits.read(32);
    }
    let slice = (flags & 0x40 != 0).then(|| SLICE.wrapping_shl(bits.read(2)));
    let levels = (bits.read(2), bits.read(1));
    let is_split = match levels {
        (0, 0) => false,
        (1, 0) => true,
        _ => return Err(Error::Unsupported("more bands than six")),
    };
    let number = bits.read(4);
    let size = if number == TOLD {
        let height = bits.read(13);
        (bits.read(13), height)
    } else {
        let own = usize::try_from(number).ok().and_then(|own| SIZES.get(own));
        *own.ok_or(Error::Corrupt("a size"))?
    };
    if size.0 == 0 || size.1 == 0 {
        return Err(Error::Corrupt("a picture without a size"));
    }
    if slice.is_some_and(|own| own < size.0.max(size.1)) {
        return Err(Error::Unsupported("pictures in slices"));
    }
    let mut halves = [false; BANDS];
    let mut ways = [None; BANDS];
    let mut light = None;
    let (bands, light_bands) = if is_split { (BANDS, 4) } else { (3, 1) };
    for to in halves.iter_mut().take(light_bands) {
        let [half, is_alone, is_small] = told(bits)?;
        *to = half;
        if light.is_some_and(|own| own != (is_alone, is_small)) {
            return Err(Error::Unsupported("bands with blocks of several kinds"));
        }
        light = Some((is_alone, is_small));
    }
    let [half, is_alone, is_small] = told(bits)?;
    for (to, number) in halves.iter_mut().zip(&mut ways).zip(0..bands) {
        let (half_to, way) = to;
        *way = Some(if number < light_bands {
            Way::light(is_split.then(|| u8::try_from(number).unwrap_or(0)))
        } else {
            *half_to = half;
            Way::COLOURS
        });
    }
    let has_four = match (is_split, light, (is_alone, is_small)) {
        (false, Some((false, false)), (true, true)) => [true, false],
        (true, Some((false, false)), (false, true)) => [true, true],
        (true, Some((true, false)), (true, true)) => [false, false],
        _ => return Err(Error::Unsupported("blocks of this size")),
    };
    if flags & 8 != 0 {
        let _what = bits.read(3);
        if bits.flag() {
            let _colour = bits.read(24);
        }
    }
    bits.align();
    let _unknown = bits.read(23);
    if bits.flag() {
        let mut left = PARTS;
        while bits.read(16) & 0x8000 != 0 {
            left = left.checked_sub(1).ok_or(Error::Corrupt("a head"))?;
        }
    }
    bits.align();
    Ok(Group { size, is_split, has_four, halves, ways, is_old: false })
}

/// Reads the head of a sample; `None` if it has no picture, and the one before it stays. `before` is the last group there was.
pub(crate) fn head(data: &[u8], before: Option<Group>) -> Result<Option<Head<'_>>, Error> {
    let mut bits = Bits::new(data);
    if data.is_empty() {
        return Err(Error::Truncated);
    }
    if bits.read(5) != BEGIN {
        // (Indeo 4 begins otherwise.)
        return old::head(data, before);
    }
    let kind = match bits.read(3) {
        0 => Kind::Whole,
        1 => Kind::Chain,
        2 => Kind::Side,
        3 => Kind::Loose,
        4 => return Ok(None),
        _ => return Err(Error::Corrupt("a kind of picture")),
    };
    let _number = bits.read(8);
    let group = match (kind, before) {
        (Kind::Whole, _) => group(&mut bits)?,
        (_, Some(own)) if !own.is_old => own,
        _ => return Err(Error::Corrupt("a film that does not begin")),
    };
    let flags = bits.read(8);
    if flags & 1 != 0 {
        let _long = bits.read(24);
    }
    if flags & 0x10 != 0 {
        // (A sum over the picture. Where light is in four bands it is not that of ours: see the README.)
        let _sum = bits.read(16);
    }
    if flags & 0x20 != 0 {
        pass(&mut bits, |_, long| long != 0);
    }
    let named = flags & 0x40 != 0;
    let book = if named { book(&mut bits, &tables::HEADS) } else { usual(&tables::HEADS) };
    let _unknown = bits.read(3);
    bits.align();
    if bits.is_over() {
        return Err(Error::Truncated);
    }
    let rest = data.get(bits.bytes()..).ok_or(Error::Truncated)?;
    let (has_all_steps, has_sizes) = (flags & 8 != 0, flags & 0x80 != 0);
    Ok(Some(Head { kind, group, has_all_steps, has_sizes, book: book?, rest }))
}

/// Reads the head of a band from what is left of a picture, and how long it is, if that is told; `None` if nothing is stored of it.
pub(crate) fn band(
    rest: &[u8],
    has_sizes: bool,
) -> Result<(Option<Own<'_>>, Option<usize>), Error> {
    let mut bits = Bits::new(rest);
    let flags = bits.read(8);
    if rest.is_empty() {
        return Err(Error::Truncated);
    }
    if flags & 1 != 0 {
        return Ok((None, Some(1)));
    }
    let long = has_sizes.then(|| usize::try_from(bits.read(24)).unwrap_or(usize::MAX));
    let mut pairs: &[[u8; 2]] = &[];
    if flags & 0x10 != 0 {
        let count = usize::from(bits.small(8));
        // (All before it was of whole bytes.)
        let from = rest.get(bits.bytes()..).ok_or(Error::Truncated)?;
        pairs = from.as_chunks::<2>().0.get(..count).ok_or(Error::Truncated)?;
        bits.pass(count.saturating_mul(2));
    }
    let table = if flags & 0x40 != 0 { usize::from(bits.small(3)) } else { tables::USUAL };
    let mut symbols = runs(table);
    for &[first, second] in pairs {
        symbols.swap(first.into(), second.into());
    }
    let named = flags & 0x80 != 0;
    let book = if named { book(&mut bits, &tables::BLOCKS) } else { usual(&tables::BLOCKS) }?;
    let sum = bits.flag().then(|| u16::try_from(bits.read(16)).unwrap_or(0));
    let step = bits.small(5);
    bits.align();
    if flags & 0x20 != 0 {
        pass(&mut bits, |bits, _| bits.flag());
        bits.align();
    }
    if bits.is_over() {
        return Err(Error::Truncated);
    }
    let end = long.unwrap_or(rest.len()).min(rest.len());
    let data = rest.get(bits.bytes()..end).ok_or(Error::Corrupt("how long a band is"))?;
    let own = Own {
        as_first: flags & 2 != 0,
        has_steps: flags & 4 != 0,
        steps_as_first: flags & 8 != 0,
        symbols,
        book,
        sum,
        step,
        data,
    };
    Ok((Some(own), long))
}
