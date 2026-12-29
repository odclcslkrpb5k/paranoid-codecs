//! PGS, of discs of high definition. What is said at one time is a set of pieces: how it is put together, the colours, and the pixels, which stay
//! known until a set begins anew. (No standard that anybody can read tells it: this is what programs that read it agree on.)

use std::time::Duration;

use super::{Area, Colours, Event, Limits, MOST, Matrix, Object, clear, count};
use crate::Error;

/// The kinds of pieces: colours, pixels, how a set is put together, and its end. (One more, 0x17, says which parts of the picture will be used.)
const COLOURS: u8 = 0x14;
const PIXELS: u8 = 0x15;
const PUT_TOGETHER: u8 = 0x16;
const END: u8 = 0x80;
/// What a set says of those before it: it needs none, and they are over; or it needs none, and says all again that is known. (0 needs them, and
/// 0xC0 goes on from the film before.)
const STARTS: u8 = 0x80;
const AGAIN: u8 = 0x40;
/// The most lists of colours, and of things with pixels, that are known at a time.
const LISTS: usize = 8;
const THINGS: usize = 64;
/// A colour that is not told: black, and nobody sees it.
const UNTOLD: [u8; 4] = [16, 128, 128, 0];
/// The most lines of a picture that is taken for one of standard definition.
const STANDARD: u32 = 576;

/// Something that can be shown.
#[derive(Debug)]
struct Thing {
    id: u16,
    size: (u32, u32),
    /// Its pixels as the packets have them, and how many bytes are still to come.
    coded: Vec<u8>,
    missing: usize,
    /// Its pixels, once they were needed; empty before.
    pixels: Vec<u8>,
    is_bad: bool,
    /// Which one of all there were it is.
    number: u64,
}

impl Thing {
    /// Makes its pixels, if that was not done. Returns whether it has all.
    fn draw(&mut self, limits: Limits) -> Result<bool, Error> {
        if !self.is_bad && self.pixels.is_empty() {
            clear(&mut self.pixels, count(self.size, limits)?)?;
            self.is_bad = self.missing > 0 || !unfold(&self.coded, self.size.0, &mut self.pixels);
            self.coded = Vec::new();
        }
        Ok(!self.is_bad)
    }
}

/// What a set shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shown {
    id: u16,
    is_forced: bool,
    area: Area,
    number: u64,
}

/// What a set is.
#[derive(Clone, Copy, Debug, Default)]
struct Set {
    list: u8,
    shown: [Option<Shown>; MOST],
}

#[derive(Debug)]
pub(super) struct Sets {
    limits: Limits,
    canvas: (u32, u32),
    /// Brightness, the differences to red and to blue, and how much each hides.
    lists: Vec<(u8, Colours)>,
    things: Vec<Thing>,
    /// How many there were.
    number: u64,
    /// The colours, and what was shown last.
    palette: Colours,
    last: Option<Set>,
}

/// Whether this set needs none before it.
pub(super) fn begins(packet: &[u8]) -> bool {
    matches!(packet, [PUT_TOGETHER, _, _, _, _, _, _, _, _, _, state, ..] if state & 0xC0 != 0)
}

/// The next number of two bytes.
fn two(own: &mut &[u8]) -> Option<u16> {
    let (first, rest) = own.split_first_chunk()?;
    *own = rest;
    Some(u16::from_be_bytes(*first))
}

/// Puts out runs of pixels, in lines so long. Returns whether they are as many as there should be.
fn unfold(own: &[u8], width: u32, to: &mut [u8]) -> bool {
    let Ok(width) = usize::try_from(width) else { return false };
    let mut lines = to.chunks_exact_mut(width.max(1));
    let mut line = lines.next().unwrap_or_default();
    let mut rest = own;
    while let Some((&first, after)) = rest.split_first() {
        rest = after;
        let (long, colour) = if first != 0 {
            (1, first)
        } else {
            let Some((&flags, after)) = rest.split_first() else { return false };
            rest = after;
            let mut long = usize::from(flags & 0x3F);
            if flags & 0x40 != 0 {
                let Some((&low, after)) = rest.split_first() else { return false };
                rest = after;
                long = long.wrapping_shl(8) | usize::from(low);
            }
            let mut colour = 0;
            if flags & 0x80 != 0 {
                let Some((&own, after)) = rest.split_first() else { return false };
                (colour, rest) = (own, after);
            }
            (long, colour)
        };
        if long == 0 {
            // The line ends.
            if !line.is_empty() {
                return false;
            }
            let Some(next) = lines.next() else { return true };
            line = next;
            continue;
        }
        if line.is_empty() {
            // (Where nothing says that one ends, it does when it is full.)
            let Some(next) = lines.next() else { return true };
            line = next;
        }
        let Some((run, after)) = std::mem::take(&mut line).split_at_mut_checked(long) else {
            return false;
        };
        run.fill(colour);
        line = after;
    }
    line.is_empty() && lines.next().is_none()
}

/// Red, green and blue of brightness and two differences, as they are for picture tubes: with 16 to 235 for black to white.
fn colour([y, red, blue, alpha]: [u8; 4], matrix: Matrix) -> [u8; 4] {
    /// 1 in the numbers below.
    const ONE: i32 = 1 << 16;
    /// 255 / 219, for brightness.
    const Y: i32 = 76_309;
    /// How much of the difference to red there is in red and in green, and of that to blue in green and in blue (BT.601-7 and BT.709-6, 3.3: from the
    /// parts that red and blue have in brightness), each times 255 / 224.
    const BT601: [i32; 4] = [104_597, 53_279, 25_675, 132_201];
    /// The same of BT.709.
    const BT709: [i32; 4] = [117_489, 34_925, 13_975, 138_438];
    let by = if matrix == Matrix::Bt601 { BT601 } else { BT709 };
    let light = i32::from(y).wrapping_sub(16).wrapping_mul(Y).wrapping_add(ONE.wrapping_div(2));
    let part = |own: u8, by: i32| i32::from(own).wrapping_sub(128).wrapping_mul(by);
    let of = |own: i32| {
        let own = light.wrapping_add(own).wrapping_shr(16).clamp(0, 255);
        u8::try_from(own).unwrap_or(0)
    };
    let green = part(red, by[1]).wrapping_add(part(blue, by[2])).wrapping_neg();
    [of(part(red, by[0])), of(green), of(part(blue, by[3])), alpha]
}

impl Sets {
    pub(super) fn new(limits: Limits) -> Self {
        Self {
            limits,
            canvas: (0, 0),
            lists: Vec::new(),
            things: Vec::new(),
            number: 0,
            palette: [[0; 4]; 256],
            last: None,
        }
    }

    pub(super) fn reset(&mut self) {
        self.lists.clear();
        self.things.clear();
        self.last = None;
    }

    pub(super) fn packet(&mut self, own: &[u8]) -> Result<Event<'_>, Error> {
        let last = self.last.take();
        let mut set = None;
        let mut is_damaged = false;
        let mut rest = own;
        while let Some((&[kind, high, low], after)) = rest.split_first_chunk() {
            let long = usize::from(u16::from_be_bytes([high, low]));
            let Some((piece, after)) = after.split_at_checked(long) else {
                is_damaged = true;
                break;
            };
            rest = after;
            let is_read = match kind {
                PUT_TOGETHER if set.is_none() => {
                    let read = self.set(piece)?;
                    is_damaged |= read.is_some_and(|own| own.1);
                    set = read.map(|own| own.0);
                    set.is_some()
                }
                // (Two sets in one: the first is over before anybody sees it. None does that.)
                PUT_TOGETHER => false,
                COLOURS => self.colours(piece)?.is_some(),
                PIXELS => self.pixels(piece)?.is_some(),
                END => break,
                _ => true,
            };
            is_damaged |= !is_read;
        }
        is_damaged |= set.is_none();
        let mut set = set.unwrap_or_default();
        let matrix = if self.canvas.1 > STANDARD { Matrix::Bt709 } else { Matrix::Bt601 };
        if let Some((_, colours)) = self.lists.iter().find(|own| own.0 == set.list) {
            for (to, own) in self.palette.iter_mut().zip(colours) {
                *to = colour(*own, matrix);
            }
        } else if set.shown.iter().any(Option::is_some) {
            (set.shown, is_damaged) = ([None; MOST], true);
        }
        for shown in &mut set.shown {
            let Some(own) = shown else { continue };
            let thing = self.things.iter_mut().find(|thing| thing.id == own.id);
            let mut area = None;
            if let Some(thing) = thing
                && thing.draw(self.limits)?
            {
                own.number = thing.number;
                area = own.area.within(thing.size, self.canvas);
            }
            is_damaged |= area.is_none();
            *shown = area.map(|area| Shown { area, ..*own });
        }
        let is_same = last.is_some_and(|last| last.shown == set.shown);
        self.last = Some(set);
        let things = &self.things;
        let objects = set.shown.map(|own| -> Option<Object<'_>> {
            let own = own?;
            let thing = things.iter().find(|thing| thing.id == own.id)?;
            own.area.of(&thing.pixels, thing.size.0, own.is_forced)
        });
        Ok(Event {
            canvas: self.canvas,
            palette: &self.palette,
            matrix,
            objects,
            from: Duration::ZERO,
            until: None,
            is_same,
            is_damaged,
        })
    }

    /// How a set is put together, and whether it shows more than can be.
    fn set(&mut self, mut own: &[u8]) -> Result<Option<(Set, bool)>, Error> {
        let (Some(width), Some(height)) = (two(&mut own), two(&mut own)) else { return Ok(None) };
        // (How many pictures a second, the number of the set, whether only colours are other ones, which colours, and how many are shown.)
        let Some((&[_, _, _, state, _, list, shown], rest)) = own.split_first_chunk() else {
            return Ok(None);
        };
        let canvas = (u32::from(width), u32::from(height));
        if canvas.0.max(canvas.1) > self.limits.side {
            return Err(Error::TooLarge);
        }
        self.canvas = canvas;
        if matches!(state & 0xC0, STARTS | AGAIN) {
            self.lists.clear();
            self.things.clear();
        }
        let mut rest = rest;
        let mut set = Set { list, ..Set::default() };
        for to in set.shown.iter_mut().take(shown.into()) {
            let Some(own) = shown_of(&mut rest) else { return Ok(Some((set, true))) };
            *to = Some(own);
        }
        Ok(Some((set, usize::from(shown) > MOST)))
    }

    /// Colours: those that are not told stay as they were.
    fn colours(&mut self, own: &[u8]) -> Result<Option<()>, Error> {
        let Some((&[id, _], rest)) = own.split_first_chunk() else { return Ok(None) };
        if self.lists.iter().all(|own| own.0 != id) {
            if self.lists.len() >= LISTS {
                return Ok(None);
            }
            self.lists.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            self.lists.push((id, [UNTOLD; 256]));
        }
        let Some((_, list)) = self.lists.iter_mut().find(|own| own.0 == id) else {
            return Ok(None);
        };
        for &[which, ref own @ ..] in rest.as_chunks::<5>().0 {
            if let Some(to) = list.get_mut(usize::from(which)) {
                *to = *own;
            }
        }
        Ok(Some(()))
    }

    /// The pixels of something, or some of them.
    fn pixels(&mut self, mut own: &[u8]) -> Result<Option<()>, Error> {
        let Some(id) = two(&mut own) else { return Ok(None) };
        let Some((&[_, parts], mut rest)) = own.split_first_chunk() else { return Ok(None) };
        let held = |own: &Thing| own.coded.len().saturating_add(own.pixels.len());
        let all = self.things.iter().map(held).fold(rest.len(), usize::saturating_add);
        if all > self.limits.memory {
            return Err(Error::TooLarge);
        }
        if parts & 0x80 != 0 {
            let Some((&[a, b, c], after)) = rest.split_first_chunk() else { return Ok(None) };
            rest = after;
            let (Some(width), Some(height)) = (two(&mut rest), two(&mut rest)) else {
                return Ok(None);
            };
            // (Its length has the four bytes of its size too.)
            let missing = usize::try_from(u32::from_be_bytes([0, a, b, c])).unwrap_or(usize::MAX);
            let missing = missing.saturating_sub(4);
            self.number = self.number.wrapping_add(1);
            let new = Thing {
                id,
                size: (width.into(), height.into()),
                coded: Vec::new(),
                missing,
                pixels: Vec::new(),
                is_bad: width == 0 || height == 0,
                number: self.number,
            };
            if let Some(own) = self.things.iter_mut().find(|own| own.id == id) {
                *own = new;
            } else if self.things.len() < THINGS {
                self.things.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
                self.things.push(new);
            } else {
                return Ok(None);
            }
        }
        let Some(thing) = self.things.iter_mut().find(|own| own.id == id) else { return Ok(None) };
        let few = rest.get(..thing.missing).unwrap_or(rest);
        thing.missing = thing.missing.saturating_sub(few.len());
        thing.coded.try_reserve(few.len()).map_err(|_unavailable| Error::OutOfMemory)?;
        thing.coded.extend_from_slice(few);
        Ok(Some(()))
    }
}

/// What is shown, and where, and which part of it if not all is.
fn shown_of(rest: &mut &[u8]) -> Option<Shown> {
    let id = two(rest)?;
    let (&[_, flags], after) = rest.split_first_chunk()?;
    *rest = after;
    let mut next = || two(rest).map(u32::from);
    let (x, y) = (next()?, next()?);
    let mut area = Area { x, y, left: 0, above: 0, width: u32::MAX, height: u32::MAX };
    if flags & 0x80 != 0 {
        (area.left, area.above, area.width, area.height) = (next()?, next()?, next()?, next()?);
    }
    Some(Shown { id, is_forced: flags & 0x40 != 0, area, number: 0 })
}
