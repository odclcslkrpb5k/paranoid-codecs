//! Units one after the other (§5.3): the frames in them, what they leave for each other, and what is shown.

use crate::apart;
use crate::bits::Bits;
use crate::codes::Codes;
use crate::field::{Field, Left, left};
use crate::frame::{Frame, Header};
use crate::inter::{SCALE_BITS, Used};
use crate::predict::Plane;
use crate::refs::{KEPT, Kind, Known, Known8, later};
use crate::sequence::Sequence;
use crate::tile::{Map, Past, Tile, size};
use crate::{
    Choice, Error, Layer, Limits, Picture, SAMPLE_WORK, TILE_WORK, blank, bytes, finish, many,
    show, shown, spend,
};

/// The frames there may be at once: those for others, one to be shown, and the one that is being made.
const HELD: usize = KEPT + 2;
/// Units of work a sample more, in a frame that uses others.
const USED_WORK: u64 = 50;
/// And a tile of such a frame, for the room its blocks are made in.
const USED_TILE_WORK: u64 = 60_000;
/// Units a sample to show a frame that is kept, and for its grain.
const SHOWN_WORK: u64 = 4;
const GRAIN_WORK: u64 = 16;

/// One frame, as it is stored.
struct Stored<'a> {
    sequence: Sequence,
    frame: Frame,
    /// The data of each tile, a row after the other; those not there have none.
    tiles: Vec<&'a [u8]>,
}

/// What a frame is once it is decoded, and all it leaves for others but what its header says.
struct Trail {
    sequence: Sequence,
    frame: Frame,
    planes: [Plane; 3],
    /// Those it begins with that is made of it: one, or none if none is to come.
    codes: Vec<Codes>,
    vectors: Vec<Left>,
    /// Of which part each four samples are.
    segments: Vec<u8>,
    complete: bool,
}

/// `leb128()`: seven bits a byte, the lowest first; and what is after it.
fn length(data: &[u8]) -> Option<(usize, &[u8])> {
    let mut v = 0u64;
    for (i, &byte) in (0u32..8).zip(data) {
        v |= u64::from(byte & 0x7F).wrapping_shl(i.wrapping_mul(7));
        if byte < 0x80 {
            let after = data.get(usize::try_from(i).ok()?.wrapping_add(1)..)?;
            return Some((usize::try_from(v).ok()?, after));
        }
    }
    None
}

/// The units of some data, one after the other, with the layer each is of.
struct Units<'a> {
    rest: &'a [u8],
}

struct Unit<'a> {
    kind: u8,
    /// In time and in space, if it says so.
    layer: Option<(u32, u32)>,
    data: &'a [u8],
}

impl<'a> Iterator for Units<'a> {
    type Item = Unit<'a>;

    fn next(&mut self) -> Option<Unit<'a>> {
        let (&head, mut after) = self.rest.split_first()?;
        self.rest = &[];
        let mut layer = None;
        if head & 4 != 0 {
            let (&own, more) = after.split_first()?;
            layer = Some((u32::from(own.wrapping_shr(5)), u32::from(own.wrapping_shr(3) & 3)));
            after = more;
        }
        let (len, after) = if head & 2 != 0 { length(after)? } else { (after.len(), after) };
        let data = after.get(..len).unwrap_or(after);
        self.rest = after.get(len..).unwrap_or_default();
        Some(Unit { kind: head.wrapping_shr(3) & 15, layer, data })
    }
}

/// Kinds of units.
const SEQUENCE: u8 = 1;
const TIME: u8 = 2;
const HEADER: u8 = 3;
const TILES: u8 = 4;
const FRAME: u8 = 6;
const HEADER_AGAIN: u8 = 7;

impl Unit<'_> {
    /// Whether it is of a layer that is not asked for.
    fn is_left_out(&self, sequence: Option<&Sequence>, choice: Choice) -> bool {
        let Some((time, space)) = self.layer else { return false };
        let point = sequence.and_then(|own| {
            let asked = own.points.get(usize::from(choice.point)).and_then(Option::as_ref);
            asked.or(own.points[0].as_ref())
        });
        let layers = point.map_or(0, |own| own.0);
        !matches!(self.kind, SEQUENCE | TIME)
            && (choice.layer.is_some_and(|last| space > last.into())
                || layers != 0
                    && layers.wrapping_shr(time) & layers.wrapping_shr(space.wrapping_add(8)) & 1
                        == 0)
    }
}

/// How large a frame is, and what is said of all.
type Large = (Sequence, (u32, u32));

/// How large the picture of the first time is, by the headers of its frames: as the last that is shown.
pub(crate) fn last(data: &[u8], choice: Choice, limits: Limits) -> Result<Large, Error> {
    let mut sequence: Option<Sequence> = None;
    let mut known = Known8::default();
    let (mut found, mut wrong) = (None, None);
    for unit in (Units { rest: data }) {
        if unit.is_left_out(sequence.as_ref(), choice) {
            continue;
        }
        let own = match unit.kind {
            // (As in the decoder, a time in which nothing is shown is passed over.)
            TIME if found.is_some() => break,
            SEQUENCE => {
                follow(unit.data, (&mut sequence, &mut known), found.is_some()).map(|()| None)
            }
            HEADER | FRAME => header(&unit, sequence.as_ref(), &mut known, limits),
            _ => Ok(None),
        };
        match own {
            Ok(own) => found = own.or(found),
            Err(_) if found.is_some() => break,
            Err(why) => wrong = wrong.or(Some(why)),
        }
    }
    found.ok_or(wrong.unwrap_or(Error::Truncated))
}

/// Reads what is said of all, for the probe and the decoder alike. Samples of another format are not of the same picture as
/// what is `shown` of it already, and nothing that is kept is of use for them.
fn follow(
    data: &[u8],
    (sequence, known): (&mut Option<Sequence>, &mut Known8),
    shown: bool,
) -> Result<(), Error> {
    let own = Sequence::read(data)?;
    if sequence.is_some_and(|old| old.format != own.format) {
        if shown {
            return Err(OTHER_FORMAT);
        }
        known.clear();
    }
    *sequence = Some(own);
    Ok(())
}

/// How large the frame is that a header is of, if it is shown; it is kept for those after it.
fn header(
    unit: &Unit<'_>,
    sequence: Option<&Sequence>,
    known: &mut Known8,
    limits: Limits,
) -> Result<Option<Large>, Error> {
    let sequence = sequence.ok_or(NOTHING_SAID)?;
    let layer = unit.layer.unwrap_or_default();
    match Frame::read(&mut Bits::new(unit.data), sequence, layer, known, limits)? {
        Header::Frame(frame) => {
            known.keep(frame.takes, &frame.known(sequence));
            let size = (frame.full_width, frame.size.1);
            Ok(frame.shown.then_some((*sequence, size)))
        }
        Header::Again(which) => {
            let own = known.get(which)?.clone();
            if own.kind == Kind::Key {
                known.keep(0xFF, &own);
            }
            Ok(Some((*sequence, (own.full_width, own.size.1))))
        }
    }
}

/// Why no more of a picture is read where frames of another format follow.
const OTHER_FORMAT: Error = Error::Corrupt("a picture of two formats");
/// Why there is no frame where no sequence (`sequence_header_obu`) came first.
const NOTHING_SAID: Error = Error::Corrupt("a frame before what is said of all");
/// Why there is none where one is asked for that was not read, or is of no more use.
pub(crate) const NOT_THERE: Error = Error::Corrupt("a frame that needs one that is not there");

/// Decodes the pictures of a film, one after the other: each may be made of those before it.
///
/// What is held for those to come is at most eight frames; all of them, and the one being decoded, have to be within
/// [`Limits::max_pixels`] together. [`Limits::max_work`] is for all that it ever does.
pub struct Decoder {
    limits: Limits,
    choice: Choice,
    pub(crate) work: u64,
    pub(crate) threads: usize,
    sequence: Option<Sequence>,
    known: Known8,
    /// The frames that are held, and where each of the eight that others may use is among them.
    held: Vec<Option<Trail>>,
    places: [Option<usize>; KEPT],
}

impl std::fmt::Debug for Decoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut own = f.debug_struct("Decoder");
        own.field("work", &self.work).field("threads", &self.threads).finish_non_exhaustive()
    }
}

impl Decoder {
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            choice: Choice::default(),
            work: 0,
            threads: 1,
            sequence: None,
            known: Known8::default(),
            held: Vec::new(),
            places: [None; KEPT],
        }
    }

    /// With only some layers of each picture.
    #[must_use]
    pub fn choose(self, choice: Choice) -> Self {
        Self { choice, ..self }
    }

    /// On up to `threads` threads (the `threads` feature), as [`decode_choice_threads`](crate::decode_choice_threads): they
    /// change nothing but time.
    #[cfg(feature = "threads")]
    #[must_use]
    pub fn on_threads(self, threads: std::num::NonZeroUsize) -> Self {
        Self { threads: threads.get(), ..self }
    }

    /// Sets how much more work it may do from now on.
    pub fn allow(&mut self, more: u64) {
        self.limits.max_work = self.work.saturating_add(more);
    }

    /// How much work it has done.
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.work
    }

    /// The picture of the next time, from its units (a sample of a film), if it shows any. Of several layers it is the last.
    /// A time whose data is missing has to be given too, as no data: only so are those made of it known not to be whole.
    ///
    /// # Errors
    /// As [`Error`] says. Those after it can still be read, but may need what was not.
    pub fn picture(&mut self, data: &[u8]) -> Result<Option<Picture>, Error> {
        self.unit(data, false)
    }

    /// [`Self::picture`]; `alone`: nothing after this is asked for, so what is not used in it is not kept.
    pub(crate) fn unit(&mut self, data: &[u8], alone: bool) -> Result<Option<Picture>, Error> {
        spend(&mut self.work, self.limits, bytes(data))?;
        let (mut found, mut more) = (None, None);
        let read = self.read(data, alone, (&mut found, &mut more));
        let picture = match (read, found) {
            (Err(why), _) => Err(why),
            (Ok(()), Some(own)) => self.show(own, more).map(Some),
            (Ok(()), None) => Ok(None),
        };
        if picture.is_err() || more.is_some() || data.is_empty() {
            // (What was to take the place of a frame did not: those made of it from now on are not as they should be.)
            self.held.iter_mut().flatten().for_each(|own| own.complete = false);
        }
        picture
    }

    /// Reads all frames of one time: where the one to be shown is, and why there is no sharper one.
    fn read(
        &mut self,
        data: &[u8],
        alone: bool,
        (found, more): (&mut Option<usize>, &mut Option<Error>),
    ) -> Result<(), Error> {
        let mut units = Units { rest: data };
        let mut now: Option<Stored<'_>> = None;
        while let Some(unit) = units.next() {
            if unit.is_left_out(self.sequence.as_ref(), self.choice) {
                continue;
            }
            let own = match unit.kind {
                // (What comes now is of another time.)
                TIME if found.is_some() || now.is_some() => break,
                SEQUENCE => {
                    let shown = found.is_some() || now.as_ref().is_some_and(|own| own.frame.shown);
                    follow(unit.data, (&mut self.sequence, &mut self.known), shown)
                }
                // (A header that comes while there are tiles to come is the same again.)
                HEADER | FRAME if now.is_none() => self.header(&unit, &mut now, found),
                TILES => match &mut now {
                    Some(stored) => stored.group(unit.data),
                    None => Ok(()),
                },
                _ => Ok(()),
            };
            match own {
                Ok(()) => {}
                // (Tiles before those that are wrong are not lost for them.)
                Err(why) if now.is_some() && why != Error::OutOfMemory => break,
                // (What there is already is better than nothing.)
                Err(why) if found.is_some() && why != Error::OutOfMemory => {
                    // (Of what is said of all nothing is missed in this picture, unless it is of a frame that is not taken.)
                    *more = (unit.kind != SEQUENCE || why == OTHER_FORMAT).then_some(why);
                    break;
                }
                Err(why) => return Err(why),
            }
            if let Some(stored) = now.take_if(|own| own.count() == own.tiles.len()) {
                let last = alone && !is_more(units.rest);
                match self.frame(stored, last, *found) {
                    Ok(own) => *found = self.better(*found, own, more),
                    Err(why) if found.is_some() && why != Error::OutOfMemory => {
                        *more = Some(why);
                        break;
                    }
                    Err(why) => return Err(why),
                }
            }
        }
        if let Some(stored) = now {
            match self.frame(stored, alone, *found) {
                Ok(own) => *found = self.better(*found, own, more),
                Err(why) if found.is_some() && why != Error::OutOfMemory => *more = Some(why),
                Err(why) => return Err(why),
            }
        }
        Ok(())
    }

    /// A frame's header, by itself or with its tiles; or one that says to show another.
    fn header<'a>(
        &mut self,
        unit: &Unit<'a>,
        now: &mut Option<Stored<'a>>,
        found: &mut Option<usize>,
    ) -> Result<(), Error> {
        let sequence = self.sequence.ok_or(NOTHING_SAID)?;
        let mut bits = Bits::new(unit.data);
        let layer = unit.layer.unwrap_or_default();
        let header = Frame::read(&mut bits, &sequence, layer, &mut self.known, self.limits)?;
        // (Some may be of no more use.)
        for (slot, known) in self.places.iter_mut().zip(&self.known.all) {
            if known.is_none() {
                *slot = None;
            }
        }
        match header {
            Header::Again(which) => {
                let trail = self.place(which)?;
                let known = self.known.get(which)?.clone();
                if known.kind == Kind::Key {
                    // It is as if it came only now, and all begins with it (§7.21).
                    self.keep(0xFF, &known, trail);
                }
                *found = Some(trail);
            }
            Header::Frame(frame) => {
                let mut stored = Stored { sequence, frame, tiles: Vec::new() };
                if unit.kind == FRAME {
                    // (What is wrong with its tiles is told once it is there.)
                    let own = stored.group(bits.rest());
                    *now = Some(stored);
                    own?;
                } else {
                    *now = Some(stored);
                }
            }
        }
        Ok(())
    }

    /// Where one of the eight is.
    fn place(&self, which: usize) -> Result<usize, Error> {
        self.places.get(which).copied().flatten().ok_or(NOT_THERE)
    }

    fn trail(&self, which: usize) -> Result<&Trail, Error> {
        self.held.get(self.place(which)?).and_then(Option::as_ref).ok_or(NOT_THERE)
    }

    /// §7.20: `places` has a bit for each of the eight.
    fn keep(&mut self, places: u8, known: &Known, at: usize) {
        self.known.keep(places, known);
        for (slot, i) in self.places.iter_mut().zip(0..u32::MAX) {
            if places.wrapping_shr(i) & 1 == 1 {
                *slot = Some(at);
            }
        }
    }

    /// Lets go of all that is of no more use, and says whether there is room for a frame with the others.
    fn make_room(&mut self, frame: &Frame, found: Option<usize>) -> Result<(), Error> {
        if self.held.is_empty() {
            self.held.try_reserve_exact(HELD).map_err(|_e| Error::OutOfMemory)?;
            self.held.resize_with(HELD, || None);
        }
        for (slot, i) in self.held.iter_mut().zip(0..usize::MAX) {
            if found != Some(i) && !self.places.contains(&Some(i)) {
                *slot = None;
            }
        }
        let pixels =
            |frame: &Frame| u64::from(frame.full_width).saturating_mul(frame.size.1.into());
        let others = self.held.iter().flatten().map(|own| pixels(&own.frame));
        if others.fold(pixels(frame), u64::saturating_add) > self.limits.max_pixels {
            return Err(Error::TooLarge { width: frame.full_width, height: frame.size.1 });
        }
        Ok(())
    }

    /// Of two pictures of the same time the later one, which is sharper; but not one with holes for one that is whole.
    fn better(
        &self,
        found: Option<usize>,
        own: Option<usize>,
        more: &mut Option<Error>,
    ) -> Option<usize> {
        let whole = |which: Option<usize>| {
            let own = which.and_then(|own| self.held.get(own)).and_then(Option::as_ref);
            own.is_some_and(|own| own.complete)
        };
        if own.is_some() && whole(found) && !whole(own) {
            *more = Some(Error::Corrupt("a sharper picture that is not whole"));
            return found;
        }
        own.or(found)
    }

    /// Decodes a frame, and keeps it for others unless it is the `last` that is asked for; says where it is if it is to be shown.
    /// `found`: the one that would be shown now.
    fn frame(
        &mut self,
        stored: Stored<'_>,
        last: bool,
        found: Option<usize>,
    ) -> Result<Option<usize>, Error> {
        let Stored { sequence, frame, tiles } = &stored;
        self.make_room(frame, found)?;
        // (Blocks are read whole, however little of them is in the picture.)
        let side = |v: u32| u64::from(v.div_ceil(8)).saturating_mul(8);
        let pixels = side(frame.full_width).saturating_mul(side(frame.size.1));
        let samples = pixels.saturating_mul(halves(sequence)) / 2;
        let count = u64::try_from(tiles.len()).unwrap_or(u64::MAX);
        let needs = frame.uses.is_some();

        let (each, tile) = if needs {
            (SAMPLE_WORK.wrapping_add(USED_WORK), TILE_WORK.wrapping_add(USED_TILE_WORK))
        } else {
            (SAMPLE_WORK, TILE_WORK)
        };
        let units = samples.saturating_mul(each).saturating_add(count.saturating_mul(tile));
        spend(&mut self.work, self.limits, units)?;

        let (known, is_shown) = (frame.known(sequence), frame.shown);
        let kept = if last { 0 } else { frame.takes };
        let trail = self.made(stored, kept != 0)?;
        let mut free = self.held.iter_mut().zip(0..usize::MAX);
        let Some((slot, at)) = free.find(|(slot, _)| slot.is_none()) else { return Ok(None) };
        *slot = Some(trail);
        self.keep(kept, &known, at);
        Ok(is_shown.then_some(at))
    }

    /// The frame itself; with what others need of it, if it is `kept`.
    fn made(&self, stored: Stored<'_>, kept: bool) -> Result<Trail, Error> {
        let Stored { sequence, frame, tiles } = stored;
        let mut map = Map::new(&frame, &sequence)?;
        let mut planes = blank(sequence.format, &map)?;
        let fours = (map.across, map.down);
        let before = frame.codes_of.map(|which| self.trail(which)).transpose()?;
        let mut codes = match before {
            Some(own) => own.codes.first().ok_or(NOT_THERE)?.clone(),
            None => Codes::new(frame.step),
        };
        codes.restart();
        // (Parts are as before only in a frame that is as large.)
        let segments = match (before, frame.codes_of) {
            (Some(own), Some(which)) if self.known.get(which)?.fours() == fours => {
                &own.segments[..]
            }
            _ => &[],
        };
        let used = self.used(&frame)?;
        let past = self.past(&frame, &sequence, &used, (codes, segments, fours))?;
        let mut whole = tiles.len() == count_of(&frame);
        let read = (&frame, &sequence);
        let read = apart::tiles(read, (&mut map, &mut planes), &tiles, &past, self.threads);
        let mut last_codes = read.codes;
        let mut early = read.whole.into_iter();
        for (number, data) in (0..usize::MAX).zip(&tiles) {
            let early = early.next().flatten();
            if data.is_empty() {
                whole = false;
                continue;
            }
            if let Some(own) = early {
                whole &= own;
                continue;
            }
            let mut tile =
                Tile::new((&frame, &sequence), (&mut map, &mut planes), (data, number), &past)?;
            whole &= tile.decode();
            if frame.codes_last.is_some_and(|own| size(own) == number) {
                last_codes = Some(tile.codes);
            }
        }
        finish(&frame, sequence.format, &map, &mut planes, self.threads)?;
        let whole = whole && used.iter().flatten().all(|own| own.complete);
        let (mut vectors, mut parts) = (Vec::new(), Vec::new());
        let mut codes = Vec::new();
        if kept {
            codes = many(1, last_codes.unwrap_or(past.codes))?;
            if let Some(uses) = &frame.uses {
                vectors = left(&map, uses, &sequence, frame.order)?;
            }
            parts = many(map.cells.len(), 0)?;
            if frame.segments.is_some() && !frame.segments_said {
                parts.iter_mut().zip(segments).for_each(|(slot, own)| *slot = *own);
            } else {
                parts.iter_mut().zip(&map.cells).for_each(|(slot, own)| *slot = own.segment);
            }
        }
        Ok(Trail { sequence, frame, planes, codes, vectors, segments: parts, complete: whole })
    }

    /// The frames that one uses, each by its name. (Its header is refused where one is of a size or a format it cannot use.)
    fn used(&self, frame: &Frame) -> Result<[Option<&Trail>; KEPT], Error> {
        let mut used = [None; KEPT];
        let Some(asked) = &frame.uses else { return Ok(used) };
        for (slot, &which) in used.iter_mut().skip(1).zip(&asked.which) {
            *slot = Some(self.trail(which)?);
        }
        Ok(used)
    }

    /// What a frame has of those before it.
    fn past<'t>(
        &self,
        frame: &Frame,
        sequence: &Sequence,
        used: &[Option<&'t Trail>; KEPT],
        (codes, segments, fours): (Codes, &'t [u8], (u32, u32)),
    ) -> Result<Past<'t>, Error> {
        let mut past = Past {
            codes,
            field: Field::default(),
            frames: [0; KEPT],
            scaled: [false; KEPT],
            segments,
            used: [const { None }; KEPT],
        };
        let Some(asked) = &frame.uses else { return Ok(past) };
        past.frames = asked.orders.map(|own| later(sequence, frame.order, own));
        let slots = past.used.iter_mut().zip(&mut past.scaled);
        for ((slot, scaled), own) in slots.zip(used) {
            let Some(own) = own else { continue };
            let size = (own.frame.full_width, own.frame.size.1);
            let scale = |other: u32, own: u32| {
                let all =
                    i64::from(other).wrapping_shl(SCALE_BITS).wrapping_add(i64::from(own / 2));
                all.checked_div(own.into()).unwrap_or(0)
            };
            let scale = (scale(size.0, frame.size.0), scale(size.1, frame.size.1));
            *scaled = scale != (1 << SCALE_BITS, 1 << SCALE_BITS);
            *slot = Some(Used { planes: &own.planes, size, scale });
        }
        if asked.old_vectors {
            let mut known = [None; KEPT];
            for ((slot, own), &which) in known.iter_mut().zip(used).skip(1).zip(&asked.which) {
                *slot = own
                    .zip(self.known.get(which).ok())
                    .map(|(own, known)| (known, &own.vectors[..]));
            }
            past.field = Field::new(fours, sequence, (frame.order, asked.orders), &known)?;
        }
        Ok(past)
    }

    /// A frame as it is shown.
    fn show(&mut self, at: usize, more: Option<Error>) -> Result<Picture, Error> {
        let slot = self.held.get_mut(at).ok_or(NOT_THERE)?;
        if !self.places.contains(&Some(at)) {
            // (One that is not kept for others is taken as it is.)
            let own = slot.take().ok_or(NOT_THERE)?;
            return picture(&own.frame, &own.sequence, own.planes, (own.complete, more));
        }
        let own = slot.as_ref().ok_or(NOT_THERE)?;
        let pixels = u64::from(own.frame.full_width).saturating_mul(own.frame.size.1.into());
        let samples = pixels.saturating_mul(halves(&own.sequence)) / 2;
        let grain = if own.frame.grain.is_some() { GRAIN_WORK } else { 0 };
        let each = SHOWN_WORK.wrapping_add(grain);
        spend(&mut self.work, self.limits, samples.saturating_mul(each))?;
        let [a, b, c] = &own.planes;
        let planes = [a.copy()?, b.copy()?, c.copy()?];
        picture(&own.frame, &own.sequence, planes, (own.complete, more))
    }
}

/// A picture of a frame's planes: with its grain, and cut to its size.
fn picture(
    frame: &Frame,
    sequence: &Sequence,
    mut planes: [Plane; 3],
    (complete, more): (bool, Option<Error>),
) -> Result<Picture, Error> {
    show(frame, sequence, &mut planes)?;
    let format = sequence.format;
    let (width, height) = (frame.full_width, frame.size.1);
    let mut layers = Vec::new();
    layers.try_reserve_exact(3).map_err(|_e| Error::OutOfMemory)?;
    for (number, plane) in (0..if format.grey { 1 } else { 3 }).zip(planes) {
        let (wide, high) = shown((width, height), format, number);
        layers.push(Layer { width: wide, height: high, samples: plane.cut(wide, high) });
    }
    Ok(Picture { width, height, format, planes: layers, complete, more })
}

/// How many samples there are, in halves of as many as there are pixels.
fn halves(sequence: &Sequence) -> u64 {
    match (sequence.format.grey, sequence.format.halved) {
        (true, _) => 2u64,
        (_, (true, true)) => 3,
        (_, (true, false)) => 4,
        _ => 6,
    }
}

/// Whether there is a frame more of the same time.
fn is_more(rest: &[u8]) -> bool {
    let kinds = Units { rest }.map(|own| own.kind).take_while(|kind| *kind != TIME);
    kinds.into_iter().any(|kind| matches!(kind, HEADER | FRAME | HEADER_AGAIN))
}

/// How many tiles a frame has.
pub(crate) fn count_of(frame: &Frame) -> usize {
    let side = |all: &[u32]| all.len().saturating_sub(1);
    side(&frame.columns).saturating_mul(side(&frame.rows))
}

impl<'a> Stored<'a> {
    /// How many tiles there are to be.
    fn count(&self) -> usize {
        count_of(&self.frame)
    }

    /// `tile_group_obu` (§5.11.1): some tiles, each but the last with its length before it.
    fn group(&mut self, data: &'a [u8]) -> Result<(), Error> {
        let mut bits = Bits::new(data);
        let count = self.count();
        let (mut first, mut last) = (0, count.saturating_sub(1));
        if count > 1 && bits.flag()? {
            let number = |bits: &mut Bits<'_>| {
                Ok::<_, Error>(usize::try_from(bits.number(self.frame.tile_bits)?).unwrap_or(0))
            };
            (first, last) = (number(&mut bits)?, number(&mut bits)?);
        }
        if first < self.tiles.len() || last < first || last >= count {
            return Err(Error::Corrupt("tiles in no order"));
        }
        let mut rest = if count > 1 { bits.rest() } else { data };
        self.tiles.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        self.tiles.resize(first, &[]);
        for which in first..=last {
            let mut len = rest.len();
            if which < last {
                let (own, after) =
                    rest.split_at_checked(self.frame.length_bytes.into()).unwrap_or_default();
                let long =
                    own.iter().rev().fold(0usize, |v, &byte| v.wrapping_shl(8) | usize::from(byte));
                len = long.saturating_add(usize::from(!own.is_empty()));
                rest = after;
            }
            let (own, after) = rest.split_at_checked(len).unwrap_or((rest, &[]));
            self.tiles.push(own);
            rest = after;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Decoder, FRAME, HEADER, SEQUENCE, Stored, TIME, Units, last};
    use crate::bits::tests::written;
    use crate::frame::tests::{KEY, of_tiles, read, sequence};
    use crate::sequence::tests::PLAIN;
    use crate::{Choice, Error, Limits};

    /// A unit that says how long it is.
    fn unit(kind: u8, data: &[u8]) -> Vec<u8> {
        [&[kind << 3 | 2, u8::try_from(data.len()).unwrap()], data].concat()
    }

    #[test]
    fn units_say_which_layer_they_are_of() {
        // (After a layer's five bits come three that say nothing.)
        for (own, layer) in [(0b1010_1111, (5, 1)), (0b0101_0000, (2, 2)), (0b0001_1010, (0, 3))] {
            let data = [FRAME << 3 | 4 | 2, own, 1, 7, FRAME << 3, 8, 9];
            let all: Vec<_> = Units { rest: &data }.map(|own| (own.layer, own.data)).collect();
            assert_eq!(all, [(Some(layer), &[7][..]), (None, &[8, 9])]);
        }
    }

    #[test]
    fn units_of_layers_not_asked_for_are_left_out() {
        let mut sequence = sequence();
        // Times 0 and 1 and layers 0 and 2 in space; time 0 and layer 0; and all there is.
        sequence.points[0] = Some((0b0101_0000_0011, false));
        sequence.points[1] = Some((0b0001_0000_0001, false));
        sequence.points[2] = Some((0, false));
        let is_in = |kind: u8, layer: Option<(u8, u8)>, point: u8, last: Option<u8>| {
            let own = layer.map_or(0, |(time, space)| time << 5 | space << 3);
            let data = [kind << 3 | if layer.is_some() { 4 } else { 0 }, own];
            let unit = Units { rest: &data }.next().unwrap();
            !unit.is_left_out(Some(&sequence), Choice { point, layer: last })
        };
        for (layer, point, last, wanted) in [
            ((0, 0), 0, None, true),
            ((1, 2), 0, None, true),
            ((2, 0), 0, None, false),
            ((0, 1), 0, None, false),
            ((0, 0), 1, None, true),
            ((1, 0), 1, None, false),
            ((0, 2), 1, None, false),
            ((7, 3), 2, None, true),
            // (There is no such point: it is the first.)
            ((1, 2), 9, None, true),
            ((0, 1), 9, None, false),
            ((0, 2), 0, Some(2), true),
            ((0, 2), 0, Some(1), false),
            ((0, 2), 2, Some(1), false),
            ((0, 1), 2, Some(1), true),
        ] {
            assert_eq!(
                is_in(FRAME, Some(layer), point, last),
                wanted,
                "{layer:?} {point} {last:?}"
            );
            // What is said of all, and where a time begins, is of all layers.
            assert!(
                is_in(SEQUENCE, Some(layer), point, last) && is_in(TIME, Some(layer), point, last)
            );
            assert!(is_in(FRAME, None, point, last));
        }
    }

    #[test]
    fn tiles_come_in_order() {
        let stored = |tiles: &str| {
            let (own, _) = read(&of_tiles(tiles), &sequence(), &mut <_>::default()).unwrap();
            Stored { sequence: sequence(), frame: own, tiles: Vec::new() }
        };
        // Which tiles there are, in five bits; and then each but the last after how long it is, less one.
        let (one, two) = ([0b1000_1000, 1, 10, 11, 20], [0b1101_1000, 0, 30, 40, 41]);
        let mut four = stored("1 10 1 2:0 2:0");
        assert_eq!(four.count(), 4);
        four.group(&one).unwrap();
        assert_eq!(four.tiles, [&[10, 11][..], &[20]]);
        assert!(matches!(four.group(&one), Err(Error::Corrupt(_))));
        four.group(&two).unwrap();
        assert_eq!(four.tiles, [&[10, 11][..], &[20], &[30], &[40, 41]]);
        // Those that are left out are not there; all at once need not say which they are.
        let mut four = stored("1 10 1 2:0 2:0");
        four.group(&two).unwrap();
        assert_eq!(four.tiles, [&[][..], &[], &[30], &[40, 41]]);
        let mut four = stored("1 10 1 2:0 2:0");
        four.group(&[0, 0, 1, 0, 2, 0, 3, 4, 5]).unwrap();
        assert_eq!(four.tiles, [&[1][..], &[2], &[3], &[4, 5]]);
        // The last before the first, and one there is none of.
        assert!(stored("1 10 1 2:0 2:0").group(&[0b1100_1000, 0, 1, 2]).is_err());
        let mut three = stored("1 11 0 2:0 2:0");
        assert_eq!(three.count(), 3);
        assert!(three.group(&[0b1101_1000, 0, 1, 2]).is_err());
        three.group(&[0b1011_0000, 0, 1, 2]).unwrap();
        assert_eq!(three.tiles, [&[][..], &[1], &[2]]);
    }

    #[test]
    fn all_begins_with_a_frame_that_needs_none_where_it_is_shown_again() {
        // One that is not shown, kept in the first place only; it is shown; and one of the same size as that in the last.
        let hidden = "0 2:0 0 1 0 0 1 8:1 8:79 8:49 0 0 1 0 0 8:0 0 0 0 0 0 0";
        let after = "0 2:1 1 0 0 1 3:7 8:0 3:7 3:7 3:7 3:7 3:7 3:7 3:7 1 0 1 0 0 1 0 0 8:0 0 0 0 0 0 0 0 0000000";
        let size = |units: &[(u8, &str)]| {
            let all = units.iter().flat_map(|&(kind, text)| unit(kind, &written(text)));
            let own = last(&all.collect::<Vec<_>>(), Choice::default(), Limits::default());
            own.map(|own| own.1)
        };
        assert_eq!(size(&[(SEQUENCE, PLAIN), (HEADER, KEY)]), Ok((150, 100)));
        let shown = [(SEQUENCE, PLAIN), (HEADER, hidden), (HEADER, "1 3:0")];
        assert_eq!(size(&shown), Ok((80, 50)));
        assert_eq!(
            size(&[(SEQUENCE, PLAIN), (HEADER, hidden), (HEADER, after)]),
            Err(super::NOT_THERE)
        );
        // Of a frame of other colours nothing is left when all are to be grey.
        let grey = format!("{} 0 1 0 0 0", PLAIN.strip_suffix(" 0 0 0 0 2:0 0 0").unwrap());
        assert_eq!(
            size(&[(SEQUENCE, PLAIN), (HEADER, hidden), (SEQUENCE, &grey), (HEADER, "1 3:0")]),
            Err(super::NOT_THERE)
        );
        // (That it is read is told by what comes after it: it takes the place of none, and one more of it is refused.)
        let mut sequence_known = (sequence(), crate::refs::Known8::default());
        for text in [hidden, "1 3:0"] {
            let data = unit(HEADER, &written(text));
            let own = Units { rest: &data }.next().unwrap();
            super::header(&own, Some(&sequence_known.0), &mut sequence_known.1, Limits::default())
                .unwrap();
        }
        assert!(
            sequence_known
                .1
                .all
                .iter()
                .all(|own| own.as_ref().is_some_and(|own| own.size == (80, 50)))
        );
    }

    #[test]
    fn a_first_block_that_is_a_copy_is_refused() {
        // There is nothing before it that it could be of. No encoder makes one, so what is in the tile is of chance.
        let screen = PLAIN.replace("0 00 000 0 0", "0 01 00 000 0 0");
        assert_ne!(screen, PLAIN);
        let sequence = unit(SEQUENCE, &written(&screen));
        // (Its 26 bits, without what `written` puts after them.)
        let mut header = written("0 2:0 1 0 0 0 1 0 1 0 0 8:0 0 0 0 0 0 0");
        header.truncate(4);
        let mut refused = 0;
        for first in 0..=255u8 {
            let tile: Vec<u8> = (0..60u8).map(|i| first.wrapping_add(i.wrapping_mul(91))).collect();
            let data = [&sequence[..], &unit(FRAME, &[&header[..], &tile].concat())].concat();
            let own = crate::decode(&data, Limits::default()).unwrap();
            let grey = own.planes.iter().all(|own| own.samples.iter().all(|&v| v == 128));
            refused += u32::from(grey && !own.complete);
        }
        // One in 14 blocks is a copy, as the odds are at first: 18 of 256.
        assert_eq!(refused, 18);
    }

    #[test]
    fn parts_are_as_before_only_in_a_frame_as_large() {
        // (What is in the tiles is of no matter here.)
        let first = unit(FRAME, &written(KEY));
        for (width, height, part) in [(150, 100, 3), (145, 97, 3), (150, 96, 0), (144, 100, 0)] {
            let text = format!(
                "0 2:1 1 0 0 1 3:0 8:1 3:0 3:0 3:0 3:0 3:0 3:0 3:0 0000000 8:{} 8:{} 0
                 0 1 0 0 1 0 0 8:0 0 0 0 0 1 0 0 0 0 0000000",
                width - 1,
                height - 1
            );
            let second = unit(FRAME, &written(&text));
            let mut decoder = Decoder::new(Limits::default());
            let data = [unit(SEQUENCE, &written(PLAIN)), first.clone()].concat();
            assert!(decoder.picture(&data).unwrap().is_some());
            let before = decoder.held.iter_mut().flatten();
            before.for_each(|own| own.segments.fill(3));
            let found = decoder.picture(&second).unwrap().unwrap();
            assert_eq!((found.width, found.height), (width, height));
            let own = decoder.trail(0).unwrap();
            assert!(!own.segments.is_empty() && own.segments.iter().all(|&own| own == part));
        }
    }
}
