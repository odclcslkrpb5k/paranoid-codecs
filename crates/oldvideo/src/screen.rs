//! Flash Screen Video, both versions (SWF File Format Specification 19, chapter 14): squares of a screen that changed, each a stream of zlib.
//!
//! The second version may send some lines of a square alone, the others of which are as in the last key picture; and its streams may go on from what that picture's
//! stream had for the same square.

use crate::input::Input;
use crate::paper::{Paper, Sheet};
use crate::setup::Setup;
use crate::{Error, OPAQUE, many, size};
use paranoid_inflate::{Decoded, Options, zlib_parts};

/// Colours that are told by a number of 7 bits, 0xRRGGBB (appendix C).
#[rustfmt::skip]
const COLOURS: [u32; 128] = [
    0x00_0000, 0x33_3333, 0x66_6666, 0x99_9999, 0xCC_CCCC, 0xFF_FFFF, 0x33_0000, 0x66_0000,
    0x99_0000, 0xCC_0000, 0xFF_0000, 0x00_3300, 0x00_6600, 0x00_9900, 0x00_CC00, 0x00_FF00,
    0x00_0033, 0x00_0066, 0x00_0099, 0x00_00CC, 0x00_00FF, 0x33_3300, 0x66_6600, 0x99_9900,
    0xCC_CC00, 0xFF_FF00, 0x00_3333, 0x00_6666, 0x00_9999, 0x00_CCCC, 0x00_FFFF, 0x33_0033,
    0x66_0066, 0x99_0099, 0xCC_00CC, 0xFF_00FF, 0xFF_FF33, 0xFF_FF66, 0xFF_FF99, 0xFF_FFCC,
    0xFF_33FF, 0xFF_66FF, 0xFF_99FF, 0xFF_CCFF, 0x33_FFFF, 0x66_FFFF, 0x99_FFFF, 0xCC_FFFF,
    0xCC_CC33, 0xCC_CC66, 0xCC_CC99, 0xCC_CCFF, 0xCC_33CC, 0xCC_66CC, 0xCC_99CC, 0xCC_FFCC,
    0x33_CCCC, 0x66_CCCC, 0x99_CCCC, 0xFF_CCCC, 0x99_9933, 0x99_9966, 0x99_99CC, 0x99_99FF,
    0x99_3399, 0x99_6699, 0x99_CC99, 0x99_FF99, 0x33_9999, 0x66_9999, 0xCC_9999, 0xFF_9999,
    0x66_6633, 0x66_6699, 0x66_66CC, 0x66_66FF, 0x66_3366, 0x66_9966, 0x66_CC66, 0x66_FF66,
    0x33_6666, 0x99_6666, 0xCC_6666, 0xFF_6666, 0x33_3366, 0x33_3399, 0x33_33CC, 0x33_33FF,
    0x33_6633, 0x33_9933, 0x33_CC33, 0x33_FF33, 0x66_3333, 0x99_3333, 0xCC_3333, 0xFF_3333,
    0x00_3366, 0x33_6600, 0x66_0033, 0x00_6633, 0x33_0066, 0x66_3300, 0x33_6699, 0x66_9933,
    0x99_3366, 0x33_9966, 0x66_3399, 0x99_6633, 0x66_99CC, 0x99_CC66, 0xCC_6699, 0x66_CC99,
    0x99_66CC, 0xCC_9966, 0x99_CCFF, 0xCC_FF99, 0xFF_99CC, 0x99_FFCC, 0xCC_99FF, 0xFF_CC99,
    0x11_1111, 0x22_2222, 0x44_4444, 0x55_5555, 0xAA_AAAA, 0xBB_BBBB, 0xDD_DDDD, 0xEE_EEEE,
];
/// The most bytes that a stored block of a deflate stream has.
const STORED: usize = 0xFFFF;
/// How many of those a square of 256 by 256 pixels takes, of three bytes each.
const STORES: usize = 4;

/// What a sample begins with: how its squares lie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Grid {
    /// The sides of a square, 16 to 256.
    wide: usize,
    high: usize,
    width: usize,
    height: usize,
}

/// The sizes of a picture and the squares of it that a sample sends.
struct Squares<'a> {
    input: Input<'a>,
    grid: Grid,
    is_second: bool,
    /// The place of the next one, from the lower left corner.
    x: usize,
    y: usize,
}

/// A square that is sent, or some lines of it.
struct Sent<'a> {
    x: usize,
    /// From the lower edge of the picture up.
    y: usize,
    width: usize,
    height: usize,
    /// The first line that is sent, and how many; if not all are.
    part: Option<(usize, usize)>,
    /// Colours are of 15 bits or one of [`COLOURS`].
    is_short: bool,
    /// The stream goes on from that of the last key picture.
    goes_on: bool,
    data: &'a [u8],
}

/// Two numbers that are stored in two bytes each: 4 bits of the side of a square, and 12 of the picture's.
fn sides(data: &[u8]) -> Option<Grid> {
    let [a, b, c, d] = *data.first_chunk()?;
    let long = |own: u8| usize::from(own >> 4).saturating_add(1).saturating_mul(16);
    let all = |high: u8, low: u8| usize::from(u16::from_be_bytes([high & 15, low]));
    Some(Grid { wide: long(a), high: long(c), width: all(a, b), height: all(c, d) })
}

/// The size of the pictures of a film, by one of its samples.
pub(crate) fn sides_of(data: &[u8]) -> Option<(u32, u32)> {
    let own = sides(data)?;
    Some((u32::try_from(own.width).ok()?, u32::try_from(own.height).ok()?))
}

impl<'a> Squares<'a> {
    /// None, if a sample is not of pictures of this size, or has parts that no film is known to have.
    fn new(data: &'a [u8], setup: &Setup, is_second: bool) -> Option<Self> {
        let grid = sides(data)
            .filter(|own| (own.width, own.height) == (size(setup.width), size(setup.height)))?;
        let mut input = Input(data.get(4..)?);
        // (Colours of its own, and a second set of squares.)
        if is_second && input.byte()? & 3 > 0 {
            return None;
        }
        Some(Self { input, grid, is_second, x: 0, y: 0 })
    }

    fn is_end(&self) -> bool {
        self.y >= self.grid.height
    }

    /// The next one: None if it is as it was before.
    fn next(&mut self) -> Result<Option<Sent<'a>>, Cut> {
        let Grid { wide, high, width, height } = self.grid;
        let (x, y) = (self.x, self.y);
        self.x = x.saturating_add(wide);
        if self.x >= width {
            (self.x, self.y) = (0, y.saturating_add(high));
        }
        let mut own = Sent {
            x,
            y,
            width: wide.min(width.saturating_sub(x)),
            height: high.min(height.saturating_sub(y)),
            part: None,
            is_short: false,
            goes_on: false,
            data: &[],
        };
        let long = usize::from(u16::from_be_bytes(self.input.some::<2>().ok_or(Cut)?));
        let mut data = Input(self.input.take(long).ok_or(Cut)?);
        if long == 0 {
            return Ok(None);
        }
        if self.is_second {
            let form = data.byte().ok_or(Cut)?;
            own.is_short = match form >> 3 & 3 {
                0 => false,
                2 => true,
                _ => return Err(Cut),
            };
            if form & 4 > 0 {
                let [first, count] = data.some::<2>().ok_or(Cut)?.map(usize::from);
                if first.saturating_add(count) > own.height {
                    return Err(Cut);
                }
                own.part = Some((first, count));
            }
            // (Of a stream that goes on from another square's there is no film, nor is it said which of its pictures is meant.)
            if form & 2 > 0 {
                return Err(Cut);
            }
            own.goes_on = form & 1 > 0;
        }
        own.data = data.0;
        Ok(Some(own))
    }
}

/// A sample ends too early, or says what cannot be.
struct Cut;

/// What a sample says of itself without its pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Look {
    /// All squares are there, or said to be as before.
    pub(crate) is_whole: bool,
    /// All are sent, and none needs another picture.
    pub(crate) is_alone: bool,
    /// Some need the last key picture.
    pub(crate) leans: bool,
}

/// Goes from square to square, and unpacks none.
pub(crate) fn look(data: &[u8], setup: &Setup, is_second: bool) -> Look {
    let mut own = Look { is_whole: false, is_alone: true, leans: false };
    let Some(mut all) = Squares::new(data, setup, is_second) else { return Look::default() };
    while !all.is_end() {
        let Ok(next) = all.next() else { return Look { is_alone: false, ..own } };
        let leans = next.as_ref().is_some_and(|own| own.part.is_some() || own.goes_on);
        own.leans |= leans;
        own.is_alone &= next.is_some() && !leans;
    }
    own.is_whole = true;
    own
}

/// The last key picture, and the sample that it is of.
pub(crate) type Key<'a> = (&'a Sheet, &'a [u8]);

/// Draws what a sample sends over the picture before. False, if something was wrong or missing.
pub(crate) fn draw(
    data: &[u8],
    (setup, is_second): (&Setup, bool),
    (sheet, key): (&mut Sheet, Option<Key<'_>>),
    (work, max_work): (&mut u64, u64),
) -> Result<bool, Error> {
    let Some(mut all) = Squares::new(data, setup, is_second) else { return Ok(false) };
    let grid = all.grid;
    // (Its squares are gone through beside those of this sample, if they lie as these do.)
    let mut before = key.and_then(|key| Squares::new(key.1, setup, is_second));
    before = before.filter(|own| own.grid == grid);
    let mut line = many(grid.wide, 0u32)?;
    let mut is_whole = true;
    while !all.is_end() {
        let old = before.as_mut().and_then(|own| own.next().ok()).flatten();
        let Ok(next) = all.next() else { return Ok(false) };
        let Some(own) = next else { continue };
        let (from, count) = own.part.unwrap_or((0, own.height));
        let bottom = grid.height.saturating_sub(own.y);
        if own.part.is_some() {
            let Some((key, _)) = key else {
                is_whole = false;
                continue;
            };
            for up in 1..=own.height {
                let y = bottom.saturating_sub(up);
                let from = key.line(y).get(own.x..).unwrap_or_default();
                sheet.put(own.x, y, from.get(..own.width).unwrap_or_default());
            }
        }
        if own.data.is_empty() {
            continue;
        }
        let long = count.saturating_mul(own.width).saturating_mul(3);
        let mut begins = 0;
        let pixels = if own.goes_on {
            let Some(old) = old else {
                is_whole = false;
                continue;
            };
            let most = grid.wide.saturating_mul(grid.high).saturating_mul(3);
            let first = unpacked(&[old.data], most, (work, max_work))?.data;
            begins = first.len();
            after(&first, own.data, long, (work, max_work))?
        } else {
            unpacked(&[own.data], long, (work, max_work))?
        };
        is_whole &= pixels.problem.is_none();
        let mut data = Input(pixels.data.get(begins..).unwrap_or_default());
        let mut is_there = true;
        for up in from..from.saturating_add(count) {
            let y = bottom.saturating_sub(up.saturating_add(1));
            let line = line.get_mut(..own.width).unwrap_or_default();
            for to in line.iter_mut() {
                let colour = if own.is_short { short(&mut data) } else { whole(&mut data) };
                let Some(colour) = colour else {
                    is_there = false;
                    break;
                };
                *to = colour.wrapping_shl(8) | u32::from(OPAQUE);
            }
            if !is_there {
                is_whole = false;
                break;
            }
            sheet.put(own.x, y, line);
        }
    }
    Ok(is_whole)
}

/// What a stream has in it, up to `limit` bytes. (Damage is told in it. What is no fault of the film is an error.)
fn unpacked(
    parts: &[&[u8]],
    limit: usize,
    (work, max_work): (&mut u64, u64),
) -> Result<Decoded, Error> {
    let max_work = max_work.saturating_sub(*work);
    let options = Options { limit, max_work, reserve: 0, verify: true, accept_raw: false };
    let own = zlib_parts(parts, options, work);
    match own.problem {
        Some(paranoid_inflate::Error::WorkLimit) => Err(Error::WorkLimit),
        Some(paranoid_inflate::Error::AllocationFailed) => Err(Error::OutOfMemory),
        _ => Ok(own),
    }
}

/// The same of a stream that goes on from another one, of which `first` was in it: that is put before it as blocks that are stored as they are.
fn after(first: &[u8], data: &[u8], limit: usize, paid: (&mut u64, u64)) -> Result<Decoded, Error> {
    /// How a stream of zlib begins.
    const HEAD: [u8; 2] = [0x78, 1];
    let mut heads = [[0; 5]; STORES];
    let mut parts = [&[][..]; STORES * 2 + 2];
    let mut pieces = first.chunks(STORED);
    let mut to = parts.iter_mut();
    if let Some(to) = to.next() {
        *to = &HEAD;
    }
    for head in &mut heads {
        let Some(own) = pieces.next() else { break };
        let long = u16::try_from(own.len()).unwrap_or(u16::MAX);
        let ([a, b], [c, d]) = (long.to_le_bytes(), (!long).to_le_bytes());
        *head = [0, a, b, c, d];
        if let (Some(head_to), Some(own_to)) = (to.next(), to.next()) {
            (*head_to, *own_to) = (head, own);
        }
    }
    if let Some(to) = to.next() {
        *to = data;
    }
    unpacked(&parts, first.len().saturating_add(limit), paid)
}

fn whole(data: &mut Input<'_>) -> Option<u32> {
    let [b, g, r] = data.some::<3>()?;
    Some(u32::from_be_bytes([0, r, g, b]))
}

/// One byte says which colour it is; or with its highest bit two have 5 bits each of red, green and blue.
fn short(data: &mut Input<'_>) -> Option<u32> {
    let first = data.byte()?;
    if let Some(own) = COLOURS.get(usize::from(first)) {
        return Some(*own);
    }
    let own = u16::from_be_bytes([first, data.byte()?]);
    let part = |own: u16| {
        let own = own.to_le_bytes()[0] & 31;
        own << 3 | own >> 2
    };
    Some(u32::from_be_bytes([0, part(own >> 10), part(own >> 5), part(own)]))
}
