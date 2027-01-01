//! DVB subtitles (ETSI EN 300 743): a page is made of regions, which are drawn into and stay until a page begins anew. Each region has its own
//! colours.

use std::time::Duration;

use super::{Area, Colours, Event, Limits, MOST, Matrix, Object, clear, colour, count};
use crate::Error;

/// What each segment begins with (7.2.0.1).
const SYNC: u8 = 0x0F;
/// Before the first segment of a packet of a broadcast (EN 300 743, table 5: subtitles, of the only kind there is), and after the last.
const HEAD: [u8; 2] = [0x20, 0];
const LAST: u8 = 0xFF;
/// The kinds of segments that are read (table 7).
const PAGE: u8 = 0x10;
const REGION: u8 = 0x11;
const COLOURS: u8 = 0x12;
const THING: u8 = 0x13;
const DISPLAY: u8 = 0x14;
/// Kinds that are not needed: how far away things are in films of three dimensions, other colours for screens that can show more, and the end.
const OTHERS: [u8; 3] = [0x15, 0x16, 0x80];
/// The whole picture, where nothing says how large it is (7.2.1).
const USUAL: (u32, u32) = (720, 576);
/// The most regions that are known at a time, and lists of colours: 256 have a number, and no page has a tenth of that.
const KNOWN: usize = 64;
/// How often all pixels that are allowed may be written in one packet. More makes no sense: it would be the same ones again and again.
const AGAIN: u64 = 4;

/// How many bits the number of a pixel has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Depth {
    Two,
    #[default]
    Four,
    Eight,
}

/// Colours for each depth.
type Lists = [Colours; 3];

#[derive(Debug)]
struct Region {
    id: u8,
    size: (u32, u32),
    depth: Depth,
    /// Which lists of colours it goes by.
    family: u8,
    pixels: Vec<u8>,
    /// What is drawn into it when it comes, and where.
    things: Vec<(u16, u32, u32)>,
    /// Another one whenever its pixels are.
    number: u64,
}

/// A region on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shown {
    id: u8,
    area: Area,
    number: u64,
}

#[derive(Debug)]
pub(super) struct Dvb {
    limits: Limits,
    /// Whose segments are read, if there are those of others among them: the page's own number, and that of what several share.
    pages: Option<[u16; 2]>,
    canvas: (u32, u32),
    /// Where on it the page begins.
    corner: (u32, u32),
    regions: Vec<Region>,
    families: Vec<(u8, Lists)>,

    /// The page: its regions, by their numbers, and where they are; and for how many seconds it is shown at the most.
    page: [Option<(u8, u32, u32)>; MOST],
    seconds: u8,
    last: Option<[Option<Shown>; MOST]>,
    /// How many changes there were, and how many pixels this packet may still write.
    number: u64,
    left: u64,
}

fn place(own: u32) -> usize {
    usize::try_from(own).unwrap_or(usize::MAX)
}

fn wide(own: usize) -> u64 {
    u64::try_from(own).unwrap_or(u64::MAX)
}

/// The next number of two bytes.
fn two(own: &mut &[u8]) -> Option<u16> {
    let (first, rest) = own.split_first_chunk()?;
    *own = rest;
    Some(u16::from_be_bytes(*first))
}

/// Goes from segment to segment: the kind of each, the number of its page, and its data. `None` where there is something else.
struct Segments<'a>(&'a [u8]);

impl<'a> Iterator for Segments<'a> {
    type Item = Option<(u8, u16, &'a [u8])>;

    fn next(&mut self) -> Option<Self::Item> {
        // (What is told at one time can lie in several packets.)
        while let Some(rest) = self.0.strip_prefix(&HEAD).or_else(|| self.0.strip_prefix(&[LAST])) {
            self.0 = rest;
        }
        let own = std::mem::take(&mut self.0);
        if own.is_empty() {
            return None;
        }
        let read = || {
            let (&[SYNC, kind, high, low, long, short], rest) = own.split_first_chunk()? else {
                return None;
            };
            let long = usize::from(u16::from_be_bytes([long, short]));
            let (data, rest) = rest.split_at_checked(long)?;
            Some((rest, (kind, u16::from_be_bytes([high, low]), data)))
        };
        Some(read().map(|(rest, own)| {
            self.0 = rest;
            own
        }))
    }
}

/// The colours that are there before any is told (clause 10). Their parts are red, green and blue already.
fn plain() -> Lists {
    let mut lists = [[[0; 4]; 256]; 3];
    let bit = |own: u8, which: u32, part: u8| if own >> which & 1 == 1 { part } else { 0 };
    let part = |own: u8, low: u32, small: u8, large: u8, more: u8| {
        // (Red is in the lowest bit of three, and blue in the highest.)
        [0, 1, 2].map(|colour: u32| {
            let high = low.wrapping_add(4).wrapping_add(colour);
            let own = bit(own, low.wrapping_add(colour), small).wrapping_add(bit(own, high, large));
            own.wrapping_add(more)
        })
    };
    let [of_two, of_four, of_eight] = &mut lists;
    for (to, light) in of_two.iter_mut().skip(1).zip([255, 0, 127]) {
        *to = [light, light, light, 255];
    }
    for (own, to) in (0..16u8).zip(of_four).skip(1) {
        let light = if own < 8 { 255 } else { 127 };
        let [red, green, blue] = part(own, 0, light, 0, 0);
        *to = [red, green, blue, 255];
    }
    for (own, to) in (0..=u8::MAX).zip(of_eight).skip(1) {
        let ([red, green, blue], alpha) = match (own & 0x80 != 0, own & 8 != 0) {
            (false, false) if own < 8 => (part(own, 0, 255, 0, 0), 63),
            (false, false) => (part(own, 0, 85, 170, 0), 255),
            (false, true) => (part(own, 0, 85, 170, 0), 127),
            (true, false) => (part(own, 0, 43, 85, 127), 255),
            (true, true) => (part(own, 0, 43, 85, 0), 255),
        };
        *to = [red, green, blue, alpha];
    }
    lists
}

/// Bits of a line's pixels, the first of a byte first.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    /// So many, eight at the most.
    fn next(&mut self, count: usize) -> Option<u8> {
        let from = self.at / 8;
        let two =
            [*self.data.get(from)?, self.data.get(from.wrapping_add(1)).copied().unwrap_or(0)];
        let end = self.at.checked_add(count)?;
        if end > self.data.len().saturating_mul(8) {
            return None;
        }
        let skip = u32::try_from(self.at % 8).ok()?;
        let own = u16::from_be_bytes(two).wrapping_shl(skip);
        self.at = end;
        u8::try_from(own.wrapping_shr(16u32.wrapping_sub(u32::try_from(count).ok()?))).ok()
    }

    /// On to where a byte begins.
    fn align(&mut self) {
        self.at = self.at.saturating_add(7) & !7;
    }

    /// The next pixels of the same number, coded for such a depth (7.2.5.2): how many, and which. None of them if they end here; `None` if the data
    /// does.
    fn run(&mut self, depth: Depth) -> Option<(u16, u8)> {
        let count = match depth {
            Depth::Two => 2,
            Depth::Four => 4,
            Depth::Eight => 8,
        };
        let own = self.next(count)?;
        if own != 0 {
            return Some((1, own));
        }
        // How many bits say how long it is, and what is added to that; or how long it is, of number 0.
        let (bits, more) = match depth {
            Depth::Eight => {
                let own = self.next(8)?;
                let long = u16::from(own & 0x7F);
                return Some((long, if own & 0x80 == 0 { 0 } else { self.next(8)? }));
            }
            Depth::Two if self.next(1)? == 1 => (3, 3),
            Depth::Two if self.next(1)? == 1 => return Some((1, 0)),
            Depth::Two => match self.next(2)? {
                0 => return Some((0, 0)),
                1 => return Some((2, 0)),
                2 => (4, 12),
                _ => (8, 29),
            },
            Depth::Four if self.next(1)? == 0 => {
                let long = u16::from(self.next(3)?);
                return Some((if long == 0 { 0 } else { long.saturating_add(2) }, 0));
            }
            Depth::Four if self.next(1)? == 0 => (2, 4),
            Depth::Four => match self.next(2)? {
                0 => return Some((1, 0)),
                1 => return Some((2, 0)),
                2 => (4, 9),
                _ => (8, 25),
            },
        };
        let long = u16::from(self.next(bits)?).saturating_add(more);
        Some((long, self.next(count)?))
    }
}

impl Region {
    /// Draws every other line of something, from this place on. A pixel of number 1 leaves what is there, if `has_holes`. Takes what it writes from
    /// `left`. Returns whether all of it makes sense.
    fn draw(
        &mut self,
        data: &[u8],
        (from, mut y): (u32, u32),
        has_holes: bool,
        left: &mut u64,
    ) -> Result<bool, Error> {
        // Numbers of fewer bits stand for these (10.4 to 10.6).
        let mut two_to_four = [0, 7, 8, 15];
        let mut two_to_eight = [0, 0x77, 0x88, 0xFF];
        let mut four_to_eight: [u8; 16] = [
            0, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE,
            0xFF,
        ];
        let mut bits = Bits { data, at: 0 };
        let mut x = from;
        let mut is_right = true;
        while let Some(kind) = bits.next(8) {
            *left = left.checked_sub(1).ok_or(Error::TooLarge)?;
            let depth = match kind {
                0x10 => Depth::Two,
                0x11 => Depth::Four,
                0x12 => Depth::Eight,
                0x20..=0x22 => {
                    let (table, count): (&mut [u8], _) = match kind {
                        0x20 => (&mut two_to_four, 4),
                        0x21 => (&mut two_to_eight, 8),
                        _ => (&mut four_to_eight, 8),
                    };
                    for to in table {
                        let Some(own) = bits.next(count) else { return Ok(false) };
                        *to = own;
                    }
                    continue;
                }
                0xF0 => {
                    (x, y) = (from, y.saturating_add(2));
                    continue;
                }
                _ => return Ok(false),
            };
            let (width, height) = self.size;
            let start = place(y).saturating_mul(place(width));
            // (A line below the last is not there: it is when an object of an odd height has the same lines twice.)
            let mut line = self.pixels.get_mut(start..).filter(|_| y < height).unwrap_or_default();
            line = line.get_mut(..place(width)).unwrap_or_default();
            loop {
                let Some((long, own)) = bits.run(depth) else { return Ok(false) };
                if long == 0 {
                    break;
                }
                *left = left.checked_sub(u64::from(long)).ok_or(Error::TooLarge)?;
                let which = usize::from(own);
                let own = match (depth, self.depth) {
                    (Depth::Two, Depth::Four) => two_to_four.get(which).copied(),
                    (Depth::Two, Depth::Eight) => two_to_eight.get(which).copied(),
                    (Depth::Four, Depth::Eight) => four_to_eight.get(which).copied(),
                    (Depth::Four | Depth::Eight, Depth::Two) | (Depth::Eight, Depth::Four) => None,
                    (Depth::Two, Depth::Two)
                    | (Depth::Four, Depth::Four)
                    | (Depth::Eight, Depth::Eight) => Some(own),
                };
                let Some(own) = own else { return Ok(false) };
                let end = x.saturating_add(long.into());
                is_right &= end <= width;
                let to = line.get_mut(place(x)..place(end.min(width))).unwrap_or_default();
                if own != 1 || !has_holes {
                    to.fill(own);
                }
                x = end;
            }
            bits.align();
        }
        Ok(is_right)
    }
}

impl Dvb {
    /// The setup is empty, or the numbers of the page and of what several share.
    pub(super) fn new(setup: &[u8], limits: Limits) -> Self {
        let pages = setup.first_chunk().map(|&[a, b, c, d]| [[a, b], [c, d]]);
        Self {
            limits,
            pages: pages.map(|own| own.map(u16::from_be_bytes)),
            canvas: USUAL,
            corner: (0, 0),
            regions: Vec::new(),
            families: Vec::new(),

            page: [None; MOST],
            seconds: 0,
            last: None,
            number: 0,
            left: 0,
        }
    }

    pub(super) fn reset(&mut self) {
        self.regions.clear();
        self.families.clear();
        self.page = [None; MOST];
        (self.canvas, self.corner, self.seconds) = (USUAL, (0, 0), 0);
        self.last = None;
    }

    fn is_own(&self, page: u16) -> bool {
        self.pages.is_none_or(|own| own.contains(&page))
    }

    /// Whether a page begins anew with this packet, or all of it is told again.
    pub(super) fn begins(&self, packet: &[u8]) -> bool {
        Segments(packet).map_while(|own| own).any(|(kind, page, data)| {
            kind == PAGE && self.is_own(page) && data.get(1).is_some_and(|own| own & 0x0C != 0)
        })
    }

    pub(super) fn packet(&mut self, own: &[u8]) -> Result<Event<'_>, Error> {
        let last = self.last.take();
        self.left = wide(self.limits.pixels).saturating_mul(AGAIN);
        if self.begins(own) {
            self.reset();
        }
        let mut is_damaged = false;
        for own in Segments(own) {
            let Some((kind, page, data)) = own else {
                is_damaged = true;
                break;
            };
            if !self.is_own(page) {
                continue;
            }
            let is_read = match kind {
                PAGE => self.page(data),
                REGION => self.region(data)?.is_some(),
                COLOURS => self.colours(data)?.is_some(),
                THING => self.thing(data)?,
                DISPLAY => self.display(data)?.is_some(),
                _ => OTHERS.contains(&kind),
            };
            is_damaged |= !is_read;
        }
        let mut shown = [None; MOST];
        for (to, own) in shown.iter_mut().zip(self.page) {
            let Some((id, x, y)) = own else { continue };
            let region = self.regions.iter().find(|own| own.id == id);
            *to = region.and_then(|region| {
                let (width, height) = region.size;
                let (x, y) = (x.saturating_add(self.corner.0), y.saturating_add(self.corner.1));
                let area = Area { x, y, left: 0, above: 0, width, height };
                let area = area.within(region.size, self.canvas)?;
                Some(Shown { id, area, number: region.number })
            });
            is_damaged |= to.is_none();
        }
        self.last = Some(shown);
        let objects = shown.map(|own| -> Option<Object<'_>> {
            let own = own?;
            let region = self.regions.iter().find(|region| region.id == own.id)?;
            let lists = self.families.iter().find(|(id, _)| *id == region.family);
            let (_, [of_two, of_four, of_eight]) = lists?;
            let palette = match region.depth {
                Depth::Two => of_two,
                Depth::Four => of_four,
                Depth::Eight => of_eight,
            };
            own.area.of(&region.pixels, region.size.0, palette, false)
        });
        Ok(Event {
            canvas: self.canvas,
            matrix: Matrix::Bt601,
            objects,
            from: Duration::ZERO,
            until: (self.seconds > 0).then(|| Duration::from_secs(self.seconds.into())),
            is_same: last == Some(shown),
            is_damaged,
        })
    }

    /// The whole picture, and which part of it the page is for (7.2.1).
    fn display(&mut self, own: &[u8]) -> Result<Option<()>, Error> {
        let Some((flags, mut rest)) = own.split_first() else { return Ok(None) };
        let (Some(width), Some(height)) = (two(&mut rest), two(&mut rest)) else { return Ok(None) };
        let canvas = (u32::from(width).saturating_add(1), u32::from(height).saturating_add(1));
        if canvas.0.max(canvas.1) > self.limits.side {
            return Err(Error::TooLarge);
        }
        (self.canvas, self.corner) = (canvas, (0, 0));
        if flags & 8 != 0 {
            let mut next = || two(&mut rest).map(u32::from);
            let (Some(x), Some(_), Some(y)) = (next(), next(), next()) else { return Ok(None) };
            self.corner = (x, y);
        }
        Ok(Some(()))
    }

    /// Which regions are shown, and where (7.2.2). Returns whether that can be.
    fn page(&mut self, own: &[u8]) -> bool {
        let Some((&[seconds, _], rest)) = own.split_first_chunk() else { return false };
        self.seconds = seconds;
        self.page = [None; MOST];
        let (all, more) = rest.as_chunks::<6>();
        for (to, &[id, _, a, b, c, d]) in self.page.iter_mut().zip(all) {
            let [x, y] = [[a, b], [c, d]].map(|own| u16::from_be_bytes(own).into());
            *to = Some((id, x, y));
        }
        more.is_empty() && all.len() <= MOST
    }

    /// A region: how large it is, and what is drawn into it (7.2.3).
    fn region(&mut self, own: &[u8]) -> Result<Option<()>, Error> {
        let Some((&[id, flags], mut rest)) = own.split_first_chunk() else { return Ok(None) };
        let size = two(&mut rest).zip(two(&mut rest));
        let Some((width, height)) = size else { return Ok(None) };
        let size = (u32::from(width), u32::from(height));
        let Some((&[depth, family, eight, less], mut rest)) = rest.split_first_chunk() else {
            return Ok(None);
        };

        // The number that it is filled with, too.
        let (depth, fill) = match depth.wrapping_shr(2) & 7 {
            1 => (Depth::Two, less.wrapping_shr(2) & 3),
            2 => (Depth::Four, less.wrapping_shr(4)),
            3 => (Depth::Eight, eight),
            _ => return Ok(None),
        };
        // (So that its colours are there, whether they are told or not.)
        if self.family(family)?.is_none() {
            return Ok(None);
        }
        let count = count(size, self.limits)?;
        let held = |own: &Region| if own.id == id { 0 } else { own.pixels.len() };
        let all = self.regions.iter().map(held).fold(count, usize::saturating_add);
        if all > self.limits.memory {
            return Err(Error::TooLarge);
        }
        let which = self.regions.iter().position(|own| own.id == id);
        let which = which.unwrap_or(self.regions.len());
        if which == self.regions.len() {
            if which >= KNOWN {
                return Ok(None);
            }
            self.regions.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            self.regions.push(Region {
                id,
                size: (0, 0),
                depth,
                family,
                pixels: Vec::new(),
                things: Vec::new(),
                number: 0,
            });
        }
        let Some(region) = self.regions.get_mut(which) else { return Ok(None) };
        let is_new = (region.size, region.depth) != (size, depth);
        if is_new || flags & 8 != 0 {
            self.left = self.left.checked_sub(wide(count)).ok_or(Error::TooLarge)?;
            self.number = self.number.wrapping_add(1);
            region.number = self.number;
            if is_new {
                (region.size, region.depth) = ((0, 0), depth);
                clear(&mut region.pixels, count)?;
                region.size = size;
            }
            if flags & 8 != 0 {
                region.pixels.fill(fill);
            }
        }
        region.family = family;
        region.things.clear();
        while let (Some(id), Some(x), Some(y)) = (two(&mut rest), two(&mut rest), two(&mut rest)) {
            if matches!(x.wrapping_shr(14), 1 | 2) {
                // (Letters have two colours.)
                rest = rest.get(2..).unwrap_or_default();
            }
            region.things.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            region.things.push((id, u32::from(x & 0xFFF), u32::from(y & 0xFFF)));
        }

        Ok((count > 0 && rest.is_empty()).then_some(()))
    }

    /// Lists of colours, by their number: if there are none yet, those that are there before any is told. `None` if there would be too many.
    fn family(&mut self, id: u8) -> Result<Option<&mut Lists>, Error> {
        if self.families.iter().all(|own| own.0 != id) {
            if self.families.len() >= KNOWN {
                return Ok(None);
            }
            self.families.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            self.families.push((id, plain()));
        }
        Ok(self.families.iter_mut().find(|own| own.0 == id).map(|(_, own)| own))
    }

    /// Colours, of one or more depths (7.2.4). The others stay as they were.
    fn colours(&mut self, own: &[u8]) -> Result<Option<()>, Error> {
        let Some((&[id, _], mut rest)) = own.split_first_chunk() else { return Ok(None) };
        let Some(lists) = self.family(id)? else { return Ok(None) };

        while let Some((&[which, flags, a, b], after)) = rest.split_first_chunk() {
            rest = after;
            // Brightness, the differences to red and to blue, and how much is seen of what is below.
            let mut own = [a, b, 0, 0];
            if flags & 1 == 0 {
                let of = u16::from_be_bytes([a, b]).to_be_bytes();
                let red = of[0].wrapping_shl(6) | of[1].wrapping_shr(2) & 0x30;
                own = [a & 0xFC, red, of[1].wrapping_shl(2) & 0xF0, b.wrapping_shl(6)];
            } else {
                let Some((&[blue, through], after)) = rest.split_first_chunk() else {
                    return Ok(None);
                };
                (own[2], own[3], rest) = (blue, through, after);
            }
            // (No brightness at all is what nobody sees.)
            let own = if own[0] == 0 {
                [0; 4]
            } else {
                own[3] = !own[3];
                colour(own, Matrix::Bt601)
            };
            for (list, (bit, most)) in lists.iter_mut().zip([(0x80, 4), (0x40, 16), (0x20, 256)]) {
                let to = list.iter_mut().take(most).nth(usize::from(which));
                if let Some(to) = to.filter(|_| flags & bit != 0) {
                    *to = own;
                }
            }
        }
        Ok(rest.is_empty().then_some(()))
    }

    /// Something that is drawn into all regions that have it, and not kept (7.2.5). Returns whether that could be done.
    fn thing(&mut self, own: &[u8]) -> Result<bool, Error> {
        let mut rest = own;
        let Some(id) = two(&mut rest) else { return Ok(false) };
        let Some((&flags, mut rest)) = rest.split_first() else { return Ok(false) };

        // (Letters by their numbers, in a list that no standard has; and pixels as PNG has them, which no broadcast is known to use.)
        if flags & 0x0C != 0 {
            return Ok(false);
        }
        let sizes = two(&mut rest).zip(two(&mut rest));
        let Some((top, bottom)) = sizes else { return Ok(false) };
        let Some((top, rest)) = rest.split_at_checked(top.into()) else { return Ok(false) };
        let Some(bottom) = rest.get(..usize::from(bottom)) else { return Ok(false) };
        let bottom = if bottom.is_empty() { top } else { bottom };
        let mut is_right = true;
        for region in &mut self.regions {
            self.left = self.left.checked_sub(wide(region.things.len())).ok_or(Error::TooLarge)?;
            let things = std::mem::take(&mut region.things);
            for (_, x, y) in things.iter().filter(|own| own.0 == id) {
                self.number = self.number.wrapping_add(1);
                region.number = self.number;
                for (half, y) in [(top, *y), (bottom, y.saturating_add(1))] {
                    is_right &= region.draw(half, (*x, y), flags & 2 != 0, &mut self.left)?;
                }
            }
            region.things = things;
        }
        Ok(is_right)
    }
}
