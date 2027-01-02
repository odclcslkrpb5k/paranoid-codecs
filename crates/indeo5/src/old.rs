//! What Indeo 4 tells before a picture, and before each band of it. All else is as in Indeo 5.

use crate::Error;
use crate::bits::Bits;
use crate::head::{BANDS, Group, Head, Kind, Own, book, usual};
use crate::tables::{self, Way, runs};

/// What each picture begins with, in 18 bits.
pub(crate) const BEGIN: u32 = 0x3_FFF8;
/// How many those are.
const BEGIN_BITS: u32 = 18;
/// The sizes that have a number; the one after them is for one that is told.
const SIZES: [(u32, u32); 7] =
    [(640, 480), (320, 240), (160, 120), (704, 480), (352, 240), (352, 288), (176, 144)];
/// The side of the smallest slice: the next are larger by as much each.
const SLICE: u32 = 32;
/// The number of slices that are as large as the picture.
const ALL: u32 = 15;
/// What is told where something is in one part, and not in four.
const ONE: u32 = 3;

/// In how many bands something is: one, or four that are each in one.
fn is_split(bits: &mut Bits<'_>) -> Result<bool, Error> {
    match bits.read(2) {
        ONE => Ok(false),
        2 if bits.read(8) == 0xFF => Ok(true),
        _ => Err(Error::Unsupported("more bands than six")),
    }
}

/// Reads the head of a sample: as [`crate::head::head`].
pub(crate) fn head(data: &[u8], before: Option<Group>) -> Result<Option<Head<'_>>, Error> {
    let mut bits = Bits::new(data);
    if bits.read(BEGIN_BITS) != BEGIN {
        return Err(Error::Corrupt("a sample without a picture"));
    }
    let number = bits.read(3);
    let kind = match number {
        0 | 1 => Kind::Whole,
        2 => Kind::Side,
        3 => return Err(Error::Unsupported("pictures made of two others")),
        4 => Kind::Loose,
        5 | 6 => return Ok(None),
        _ => return Err(Error::Corrupt("a kind of picture")),
    };
    // (What is to be seen through is told after the colours, and is passed over.)
    let _is_clear = bits.flag();
    if bits.flag() {
        return Err(Error::Corrupt("a head"));
    }
    if bits.flag() {
        let _long = bits.read(24);
    }
    if bits.flag() {
        // (Somebody locked the film. Its pictures are as those of others.)
        let _lock = bits.read(32);
    }
    let own = usize::try_from(bits.read(3)).ok().and_then(|own| SIZES.get(own));
    let size = if let Some(own) = own {
        *own
    } else {
        let height = bits.read(16);
        (bits.read(16), height)
    };
    if size.0 == 0 || size.1 == 0 {
        return Err(Error::Corrupt("a picture without a size"));
    }
    if bits.flag() {
        for side in [size.1, size.0] {
            let own = bits.read(4);
            if own != ALL && own.wrapping_add(1).wrapping_mul(SLICE) < side {
                return Err(Error::Unsupported("pictures in slices"));
            }
        }
    }
    if bits.read(2) != 0 {
        return Err(Error::Unsupported("colours of this size"));
    }
    let is_split = is_split(&mut bits)?;
    if self::is_split(&mut bits)? {
        return Err(Error::Unsupported("more bands than six"));
    }
    if bits.flag() {
        let _number = bits.read(20);
    }
    if bits.flag() {
        let _time = bits.read(8);
    }
    let heads = if bits.flag() { book(&mut bits, &tables::HEADS) } else { usual(&tables::HEADS) }?;
    // (One for all blocks may be named here, and a table too: but each band has its own.)
    if bits.flag() {
        let _blocks = book(&mut bits, &tables::BLOCKS)?;
    }
    if bits.flag() {
        let _table = bits.read(3);
    }
    let (_, has_all_steps) = (bits.flag(), bits.flag());
    let _step = bits.read(5);
    if bits.flag() {
        let _unknown = bits.read(3);
    }
    if bits.flag() {
        // (A sum over the picture as it is to be seen. Those of the bands say more.)
        let _sum = bits.read(16);
    }
    while bits.flag() && !bits.is_over() {
        let _unknown = bits.read(8);
    }
    bits.align();
    if bits.is_over() {
        return Err(Error::Truncated);
    }
    let rest = data.get(bits.bytes()..).ok_or(Error::Truncated)?;
    let before = before.filter(|own| own.is_old && number != 0);
    let (ways, halves) =
        before.map_or(([None; BANDS], [false; BANDS]), |own| (own.ways, own.halves));
    let mut group =
        Group { size, is_split, has_four: [!is_split, false], halves, ways, is_old: true };
    remember(rest, &mut group);
    Ok(Some(Head { kind, group, has_all_steps, has_sizes: true, book: heads, rest }))
}

/// Goes from band to band, as far as it is told how long they are, for what later pictures may not tell again.
fn remember(rest: &[u8], group: &mut Group) {
    let mut left = Some(rest);
    for number in 0..group.bands() {
        let Some(Ok((_, long, told))) = left.map(|own| band(own, group, number)) else { return };
        if let Some(told) = told {
            for (to, at) in group.ways.iter_mut().zip(0..BANDS) {
                if at == number {
                    *to = told.way.or(*to);
                }
            }
            for (to, at) in group.halves.iter_mut().zip(0..BANDS) {
                if at == number {
                    *to = told.has_halves;
                }
            }
        }
        left = left.and_then(|own| own.get(long?..));
    }
}

/// What the head of a band tells of all its blocks.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Told {
    has_halves: bool,
    /// `None` if it is as in the picture before.
    way: Option<Way>,
}

/// What is stored of a band, how long it is, and what its head tells for later pictures too.
type Read<'a> = (Option<Own<'a>>, Option<usize>, Option<Told>);

/// Reads the head of a band: as [`crate::head::band`], and with what it tells for later pictures too.
pub(crate) fn band<'a>(rest: &'a [u8], group: &Group, number: usize) -> Result<Read<'a>, Error> {
    let mut bits = Bits::new(rest);
    let light = group.bands().saturating_sub(2);
    let place =
        if number < light { (0, number) } else { (number.wrapping_sub(light).wrapping_add(1), 0) };
    if (usize::from(bits.small(2)), usize::from(bits.small(4))) != place {
        return Err(Error::Corrupt("the head of a band"));
    }
    if bits.flag() {
        return if bits.is_over() { Err(Error::Truncated) } else { Ok((None, Some(1), None)) };
    }
    if bits.flag() {
        let _long = bits.read(16);
    }
    let has_halves = match bits.read(2) {
        0 => false,
        1 => true,
        _ => return Err(Error::Unsupported("motions of this kind")),
    };
    let sum = bits.flag().then(|| u16::try_from(bits.read(16)).unwrap_or(0));
    let size = bits.read(2);
    let (as_first, steps_as_first) = (bits.flag(), bits.flag());
    let step = bits.small(5);
    let way = if bits.flag() {
        None
    } else {
        let (turn, order) = (bits.small(5), bits.small(4));
        Some(Way::old(turn, order, bits.small(5))?)
    };
    let is_small = number >= light;
    // (Of four blocks with one head, of one each, and of small ones.)
    if size != if is_small { 2 } else { u32::from(group.is_split) }
        || way.is_some_and(|own| own.is_small != is_small)
    {
        return Err(Error::Unsupported("blocks of this size"));
    }
    let named = bits.flag();
    let book = if named { book(&mut bits, &tables::BLOCKS) } else { usual(&tables::BLOCKS) }?;
    let table = if bits.flag() { usize::from(bits.small(3)) } else { tables::USUAL };
    let mut symbols = runs(table);
    for _ in 0..if bits.flag() { bits.small(8) } else { 0 } {
        symbols.swap(bits.small(8).into(), bits.small(8).into());
    }
    bits.align();
    if bits.is_over() {
        return Err(Error::Truncated);
    }
    let from = bits.bytes();
    let data = rest.get(from..).ok_or(Error::Truncated)?;
    // (What is stored of the blocks begins with how long it is, or that there is none.)
    let (is_empty, has_long) = (bits.flag(), bits.flag());
    let long = if is_empty {
        Some(1)
    } else if has_long {
        let own = bits.read(8);
        usize::try_from(if own == 0xFF { bits.read(24) } else { own }).ok()
    } else {
        None
    };
    let long = long.map(|own| own.saturating_add(from));
    let own = Own { as_first, has_steps: true, steps_as_first, symbols, book, sum, step, data };
    Ok((Some(own), long, Some(Told { has_halves, way })))
}
