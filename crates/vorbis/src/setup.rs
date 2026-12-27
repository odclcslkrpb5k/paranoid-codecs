//! What the head of a stream says: how large its blocks are, and with what they are read (4.2).

use crate::bits::{Bits, length};
use crate::book::Book;
use crate::curve::Curve;
use crate::fine::Fine;
use crate::{Error, room};

/// What a packet of a head begins with, after its number.
const NAME: &[u8] = b"vorbis";
/// All values of all books together, at the most: 16 MB. (Real ones have some ten thousand.)
const VALUES: usize = 1 << 22;

/// Which channel is a sum of two, and which one how they differ (`magnitude`, `angle`).
pub(crate) type Pair = (usize, usize);

/// How the channels of a block are read (`mapping`).
#[derive(Clone, Debug)]
pub(crate) struct Way {
    pub(crate) pairs: Vec<Pair>,
    /// Which part each channel is of.
    pub(crate) parts: Vec<u8>,
    /// Which curve and which lines each part has.
    pub(crate) with: Vec<(u8, u8)>,
}

/// A kind of block (`mode`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mode {
    pub(crate) is_long: bool,
    pub(crate) way: u8,
}

#[derive(Clone, Debug)]
pub(crate) struct Setup {
    pub(crate) rate: u32,
    pub(crate) channels: usize,
    /// Lines of short and of long blocks: half of what a block is said to have.
    pub(crate) sizes: [usize; 2],
    pub(crate) books: Vec<Book>,
    pub(crate) curves: Vec<Curve>,
    pub(crate) fines: Vec<Fine>,
    pub(crate) ways: Vec<Way>,
    pub(crate) modes: Vec<Mode>,
}

/// A list of as many as are said to be.
fn all<T>(count: usize, mut each: impl FnMut() -> Result<T, Error>) -> Result<Vec<T>, Error> {
    let mut own = Vec::new();
    room(&mut own, count)?;
    for _ in 0..count {
        own.push(each()?);
    }
    Ok(own)
}

/// What a packet of a head has after its number and name.
fn part(own: &[u8], number: u8) -> Result<&[u8], Error> {
    let own = own.strip_prefix(&[number]).ok_or(Error::Unknown)?;
    own.strip_prefix(NAME).ok_or(Error::Unknown)
}

impl Way {
    fn read(bits: &mut Bits<'_>, own: &Setup) -> Result<Self, Error> {
        let channels = own.channels;
        if bits.get(16) != 0 {
            return Err(Error::Unknown);
        }
        let parts = if bits.flag() { bits.place(4).wrapping_add(1) } else { 1 };
        let pairs = if bits.flag() { bits.place(8).wrapping_add(1) } else { 0 };
        let long = length(channels.saturating_sub(1));
        let pairs = all(pairs, || {
            let own = (bits.place(long), bits.place(long));
            let is_known = own.0 != own.1 && own.0.max(own.1) < channels;
            if is_known { Ok(own) } else { Err(Error::Unknown) }
        })?;
        if bits.get(2) != 0 {
            return Err(Error::Unknown);
        }
        let which = all(channels, || {
            let own = if parts > 1 { bits.get(4) } else { 0 };
            let own = u8::try_from(own).unwrap_or(0);
            if usize::from(own) < parts { Ok(own) } else { Err(Error::Unknown) }
        })?;
        let with = all(parts, || {
            bits.get(8);
            let (curve, fine) = (bits.place(8), bits.place(8));
            if curve >= own.curves.len() || fine >= own.fines.len() {
                return Err(Error::Unknown);
            }
            u8::try_from(curve).ok().zip(u8::try_from(fine).ok()).ok_or(Error::Unknown)
        })?;
        Ok(Self { pairs, parts: which, with })
    }
}

impl Setup {
    /// Of the first and the third packet. (The one between them has words only.)
    pub(crate) fn read(first: &[u8], third: &[u8]) -> Result<Self, Error> {
        let mut own = Self::first(part(first, 1)?)?;
        let mut bits = Bits::new(part(third, 5)?);
        let bits = &mut bits;
        let mut left = VALUES;
        own.books = all(bits.place(8).wrapping_add(1), || Book::read(bits, &mut left))?;
        // (Something that was to come, and never did.)
        for _ in 0..=bits.get(6) {
            if bits.get(16) != 0 {
                return Err(Error::Unknown);
            }
        }
        let count = bits.place(6).wrapping_add(1);
        own.curves = all(count, || Curve::read(bits, &own.books, own.sizes))?;
        own.fines = all(bits.place(6).wrapping_add(1), || Fine::read(bits, &own.books))?;
        own.ways = all(bits.place(6).wrapping_add(1), || Way::read(bits, &own))?;
        own.modes = all(bits.place(6).wrapping_add(1), || {
            let is_long = bits.flag();
            let is_known = bits.get(16) == 0 && bits.get(16) == 0;
            let way = u8::try_from(bits.get(8)).unwrap_or(0);
            if is_known && usize::from(way) < own.ways.len() {
                Ok(Mode { is_long, way })
            } else {
                Err(Error::Unknown)
            }
        })?;
        if bits.flag() && !bits.is_over() { Ok(own) } else { Err(Error::Unknown) }
    }

    /// The lines of a block, whether it is a long one, and how it is read (4.3.1). `None` if it is not one of sound.
    pub(crate) fn block(&self, bits: &mut Bits<'_>) -> Option<(usize, bool, &Way)> {
        if bits.flag() {
            return None;
        }
        let which = bits.place(length(self.modes.len().saturating_sub(1)));
        let mode = self.modes.get(which)?;
        // (Whether those next to it are long ones too: they say so themselves.)
        bits.get(if mode.is_long { 2 } else { 0 });
        let [short, long] = self.sizes;
        let way = self.ways.get(usize::from(mode.way))?;
        (!bits.is_over()).then_some((if mode.is_long { long } else { short }, mode.is_long, way))
    }

    fn first(own: &[u8]) -> Result<Self, Error> {
        let mut bits = Bits::new(own);
        let version = bits.get(32);
        let (channels, rate) = (bits.place(8), bits.get(32));
        // (How many bits a second there are, at the most and so on: nothing hangs on it.)
        for _ in 0..3 {
            bits.get(32);
        }
        let (short, long) = (bits.get(4), bits.get(4));
        let is_known = version == 0
            && channels > 0
            && rate > 0
            && 6 <= short
            && short <= long
            && long <= 13
            && bits.flag()
            && !bits.is_over();
        if !is_known {
            return Err(Error::Unknown);
        }
        let half = |own: u32| 1usize.wrapping_shl(own.wrapping_sub(1));
        Ok(Self {
            rate,
            channels,
            sizes: [half(short), half(long)],
            books: Vec::new(),
            curves: Vec::new(),
            fines: Vec::new(),
            ways: Vec::new(),
            modes: Vec::new(),
        })
    }
}

/// The three packets of a head that are stored as one: as Matroska and MP4 have them, with how long the first two are before them; or with
/// the length of each before it, as some programs hand them on.
pub(crate) fn packets(own: &[u8]) -> Option<[&[u8]; 3]> {
    if let Some(rest) = own.strip_prefix(&[2]) {
        let mut rest = rest;
        let mut longs = [0usize; 2];
        for long in &mut longs {
            loop {
                let (own, after) = rest.split_first()?;
                rest = after;
                *long = long.checked_add(usize::from(*own))?;
                if *own < u8::MAX {
                    break;
                }
            }
        }
        let (one, rest) = rest.split_at_checked(longs[0])?;
        let (two, three) = rest.split_at_checked(longs[1])?;
        return Some([one, two, three]);
    }
    let mut rest = own;
    let mut all: [&[u8]; 3] = [&[]; 3];
    for to in &mut all {
        let (long, after) = rest.split_first_chunk::<2>()?;
        let (own, after) = after.split_at_checked(u16::from_be_bytes(*long).into())?;
        (*to, rest) = (own, after);
    }
    Some(all)
}
