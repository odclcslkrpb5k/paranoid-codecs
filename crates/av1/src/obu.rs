//! Units one after the other (§5.3): the frames in them, what they leave for each other, and what is shown.

use crate::apart;
use crate::bits::Bits;
use crate::codes::Codes;
use crate::field::{self, Field, Left};
use crate::frame::{Frame, Header};
use crate::inter::{SCALE_BITS, Used};
use crate::predict::Plane;
use crate::refs::{KEPT, Kind, Known, Known8, later};
use crate::seen::Seen;
use crate::sequence::Sequence;
use crate::tile::{Map, Past, Tile, size};
use crate::{
    Choice, Error, Layer, Limits, Picture, SAMPLE_WORK, TILE_WORK, blank, bytes, finish, many,
    show, shown, spend,
};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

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
pub(crate) struct Trail {
    sequence: Sequence,
    /// What its header says that is of use to others, or to show it.
    known: Known,
    pub(crate) planes: Seen,
    /// Once all of it is read.
    left: OnceLock<Leaves>,
    /// Once it is made: all of it was there, and all that it is made of.
    pub(crate) is_whole: OnceLock<bool>,
}

/// What the reading of a frame leaves for others.
#[derive(Default)]
pub(crate) struct Leaves {
    /// Those it begins with that is made of it: one, or none if none is to come.
    codes: Vec<Codes>,
    vectors: Vec<Left>,
    /// Of which part each four samples are.
    segments: Vec<u8>,
}

/// What a frame takes from those before it, but for their samples.
pub(crate) struct Before {
    pub(crate) codes: Codes,
    field: Field,
    /// As in [`Past`].
    frames: [i32; KEPT],
    scaled: [bool; KEPT],
    scales: [(i64, i64); KEPT],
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
pub(crate) struct Units<'a> {
    pub(crate) rest: &'a [u8],
}

pub(crate) struct Unit<'a> {
    pub(crate) kind: u8,
    /// In time and in space, if it says so.
    pub(crate) layer: Option<(u32, u32)>,
    pub(crate) data: &'a [u8],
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
pub(crate) const SEQUENCE: u8 = 1;
pub(crate) const TIME: u8 = 2;
pub(crate) const HEADER: u8 = 3;
pub(crate) const TILES: u8 = 4;
pub(crate) const FRAME: u8 = 6;
const HEADER_AGAIN: u8 = 7;

impl Unit<'_> {
    /// Whether it is of a layer that is not asked for.
    pub(crate) fn is_left_out(&self, sequence: Option<&Sequence>, choice: Choice) -> bool {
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
pub(crate) fn follow(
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
pub(crate) const NOTHING_SAID: Error = Error::Corrupt("a frame before what is said of all");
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
            self.held.iter_mut().flatten().for_each(|own| own.is_whole = OnceLock::from(false));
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
                match self.frame(&stored, last, *found) {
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
            match self.frame(&stored, alone, *found) {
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
        let pixels = |wide: u32, high: u32| u64::from(wide).saturating_mul(high.into());
        let others = self.held.iter().flatten().map(Trail::pixels);
        if others.fold(pixels(frame.full_width, frame.size.1), u64::saturating_add)
            > self.limits.max_pixels
        {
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
            own.is_some_and(Trail::is_whole)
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
        stored: &Stored<'_>,
        last: bool,
        found: Option<usize>,
    ) -> Result<Option<usize>, Error> {
        let Stored { sequence, frame, tiles } = stored;
        self.make_room(frame, found)?;
        spend(&mut self.work, self.limits, cost(frame, sequence, tiles.len()))?;

        let (known, is_shown) = (frame.known(sequence), frame.shown);
        let kept = if last { 0 } else { frame.takes };
        let refs = self.refs();
        let own = (sequence, frame, &tiles[..]);
        let trail = make(own, &refs, kept != 0, (self.threads, None))?;
        let mut free = self.held.iter_mut().zip(0..usize::MAX);
        let Some((slot, at)) = free.find(|(slot, _)| slot.is_none()) else { return Ok(None) };
        *slot = Some(trail);
        self.keep(kept, &known, at);
        Ok(is_shown.then_some(at))
    }

    /// What is in each of the eight places.
    fn refs(&self) -> Refs<'_> {
        self.places.map(|own| self.held.get(own?).and_then(Option::as_ref))
    }

    /// A frame as it is shown.
    fn show(&mut self, at: usize, more: Option<Error>) -> Result<Picture, Error> {
        let slot = self.held.get_mut(at).ok_or(NOT_THERE)?;
        if !self.places.contains(&Some(at)) {
            // (One that is not kept for others is taken as it is.)
            let own = slot.take().ok_or(NOT_THERE)?;
            let is_whole = own.is_whole();
            let (known, sequence) = (own.known, own.sequence);
            let planes = own.planes.into_planes().ok_or(NOT_THERE)?;
            return picture(&known, &sequence, planes, (is_whole, more));
        }
        let own = slot.as_ref().ok_or(NOT_THERE)?;
        own.picture((&mut self.work, self.limits), more)
    }
}

impl Trail {
    /// One that is still to be read and made.
    pub(crate) fn new((frame, sequence): (&Frame, &Sequence), planes: Seen) -> Self {
        Self {
            sequence: *sequence,
            known: frame.known(sequence),
            planes,
            left: OnceLock::new(),
            is_whole: OnceLock::new(),
        }
    }

    /// It is read: this is left for others.
    pub(crate) fn leave(&self, left: Leaves) {
        // (Once for each.)
        let _it_is_empty = self.left.set(left);
    }

    pub(crate) fn is_read(&self) -> bool {
        self.left.get().is_some()
    }

    /// Its planes, if they are whole, and what it left.
    pub(crate) fn parts(self) -> Option<([Plane; 3], Leaves)> {
        Some((self.planes.into_planes()?, self.left.into_inner()?))
    }

    pub(crate) fn pixels(&self) -> u64 {
        u64::from(self.known.full_width).saturating_mul(self.known.size.1.into())
    }

    /// As it is shown, while it stays for others.
    pub(crate) fn picture(
        &self,
        (work, limits): (&mut u64, Limits),
        more: Option<Error>,
    ) -> Result<Picture, Error> {
        spend(work, limits, self.shown_cost())?;
        self.shown(more)
    }

    /// How much work it is to show it.
    fn shown_cost(&self) -> u64 {
        shown_cost(self.pixels(), &self.sequence, self.known.grain.is_some())
    }

    pub(crate) fn shown(&self, more: Option<Error>) -> Result<Picture, Error> {
        let format = self.sequence.format;
        let one = |number: usize| {
            let size = shown((self.known.full_width, self.known.size.1), format, number);
            if number > 0 && format.grey { Ok(Plane::NONE) } else { self.planes.copy(number, size) }
        };
        let planes = [one(0)?, one(1)?, one(2)?];
        picture(&self.known, &self.sequence, planes, (self.is_whole(), more))
    }

    pub(crate) fn is_whole(&self) -> bool {
        self.is_whole.get() == Some(&true)
    }

    fn left(&self) -> Result<&Leaves, Error> {
        self.left.get().ok_or(NOT_THERE)
    }
}

/// How much work it is to show so many pixels, with grain or without.
pub(crate) fn shown_cost(pixels: u64, sequence: &Sequence, has_grain: bool) -> u64 {
    let samples = pixels.saturating_mul(halves(sequence)) / 2;
    let grain = if has_grain { GRAIN_WORK } else { 0 };
    samples.saturating_mul(SHOWN_WORK.wrapping_add(grain))
}

/// What is in each of the eight places that others may use.
pub(crate) type Refs<'t> = [Option<&'t Trail>; KEPT];
/// What says that what is made is wanted no more.
pub(crate) type Stop<'t> = Option<&'t AtomicBool>;

pub(crate) fn stopped(stop: Stop<'_>) -> bool {
    stop.is_some_and(|own| own.load(Ordering::Relaxed))
}

fn of<'t>(refs: &Refs<'t>, which: usize) -> Result<&'t Trail, Error> {
    refs.get(which).copied().flatten().ok_or(NOT_THERE)
}

/// How much work a frame is.
pub(crate) fn cost(frame: &Frame, sequence: &Sequence, tiles: usize) -> u64 {
    // (Blocks are read whole, however little of them is in the picture.)
    let side = |v: u32| u64::from(v.div_ceil(8)).saturating_mul(8);
    let pixels = side(frame.full_width).saturating_mul(side(frame.size.1));
    let samples = pixels.saturating_mul(halves(sequence)) / 2;
    let count = u64::try_from(tiles).unwrap_or(u64::MAX);
    let (each, tile) = if frame.uses.is_some() {
        (SAMPLE_WORK.wrapping_add(USED_WORK), TILE_WORK.wrapping_add(USED_TILE_WORK))
    } else {
        (SAMPLE_WORK, TILE_WORK)
    };
    samples.saturating_mul(each).saturating_add(count.saturating_mul(tile))
}

/// A frame of these tiles, some of which may be empty, and of those before it; with what others need of it, if it is `kept`.
pub(crate) fn make(
    (sequence, frame, tiles): (&Sequence, &Frame, &[&[u8]]),
    refs: &Refs<'_>,
    kept: bool,
    (threads, stop): (usize, Stop<'_>),
) -> Result<Trail, Error> {
    let mut map = Map::new(frame, sequence, None)?;
    let mut planes = blank(sequence.format, &map)?;
    let used = used(refs, frame)?;
    let before = before((frame, sequence), refs)?;
    let segments = segments(frame, sequence, refs)?;
    let past = past(&before, &used, segments, stop);
    let mut whole = tiles.len() == count_of(frame);
    let read = (frame, sequence);
    let read = apart::tiles(read, (&mut map, &mut planes), tiles, &past, threads)?;
    let mut last_codes = read.codes;
    let mut early = read.whole.into_iter();
    for (number, data) in (0..usize::MAX).zip(tiles) {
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
            Tile::new((frame, sequence), (&mut map, &mut planes), (data, number), &past)?;
        whole &= tile.decode();
        if tile.is_short {
            return Err(Error::OutOfMemory);
        }
        if frame.codes_last.is_some_and(|own| size(own) == number) {
            last_codes = Some(tile.codes);
        }
    }
    if stopped(stop) {
        return Err(Error::Stopped);
    }
    if !read.is_made {
        finish(frame, sequence.format, &map, &mut planes)?;
    }
    // (Of one that is still being made nothing is known yet: whoever began both says it then.)
    let is_damaged = |own: &&Trail| own.is_whole.get() == Some(&false);
    let whole = whole && !used.iter().flatten().any(is_damaged);
    let mut left = Leaves::default();
    if kept {
        left = leaves((frame, sequence), &map, (last_codes, &before), segments)?;
    }
    Ok(Trail {
        sequence: *sequence,
        known: frame.known(sequence),
        planes: Seen::whole(planes)?,
        left: OnceLock::from(left),
        is_whole: OnceLock::from(whole),
    })
}

/// What a frame leaves once it is read: `codes` are those after the tile that it says, if that was read.
pub(crate) fn leaves(
    (frame, sequence): (&Frame, &Sequence),
    map: &Map,
    (codes, before): (Option<Codes>, &Before),
    segments: &[u8],
) -> Result<Leaves, Error> {
    let mut left = Leaves::default();
    left.codes.try_reserve_exact(1).map_err(|_e| Error::OutOfMemory)?;
    left.codes.push(codes.unwrap_or_else(|| before.codes.clone()));
    if let Some(uses) = &frame.uses {
        left.vectors = field::left(map, uses, sequence, frame.order)?;
    }
    left.segments = many(map.cells.len(), 0)?;
    let slots = left.segments.iter_mut();
    if frame.segments.is_some() && !frame.segments_said {
        slots.zip(segments).for_each(|(slot, own)| *slot = *own);
    } else {
        slots.zip(&map.cells).for_each(|(slot, own)| *slot = own.segment);
    }
    Ok(left)
}

/// Of which part each four samples were in the frame that one goes by. (Parts are as before only in a frame that is as large.)
pub(crate) fn segments<'t>(
    frame: &Frame,
    sequence: &Sequence,
    refs: &Refs<'t>,
) -> Result<&'t [u8], Error> {
    let Some(which) = frame.codes_of else { return Ok(&[]) };
    let own = of(refs, which)?;
    let is_as_large = own.known.fours() == frame.known(sequence).fours();
    Ok(if is_as_large { &own.left()?.segments } else { &[] })
}

/// The frames that one uses, each by its name. (Its header is refused where one is of a size or a format it cannot use.)
pub(crate) fn used<'t>(refs: &Refs<'t>, frame: &Frame) -> Result<Refs<'t>, Error> {
    let mut used = [None; KEPT];
    let Some(asked) = &frame.uses else { return Ok(used) };
    for (slot, &which) in used.iter_mut().skip(1).zip(&asked.which) {
        *slot = Some(of(refs, which)?);
    }
    Ok(used)
}

/// What a frame takes from those before it, which all have to be read.
pub(crate) fn before(
    (frame, sequence): (&Frame, &Sequence),
    refs: &Refs<'_>,
) -> Result<Before, Error> {
    let used = used(refs, frame)?;
    let mut codes = match frame.codes_of {
        Some(which) => of(refs, which)?.left()?.codes.first().ok_or(NOT_THERE)?.clone(),
        None => Codes::new(frame.step),
    };
    codes.restart();
    let mut before = Before {
        codes,
        field: Field::default(),
        frames: [0; KEPT],
        scaled: [false; KEPT],
        scales: [(0, 0); KEPT],
    };
    let Some(asked) = &frame.uses else { return Ok(before) };
    before.frames = asked.orders.map(|own| later(sequence, frame.order, own));
    let slots = before.scales.iter_mut().zip(&mut before.scaled);
    for ((slot, scaled), own) in slots.zip(&used) {
        let Some(own) = own else { continue };
        let scale = |other: u32, own: u32| {
            let all = i64::from(other).wrapping_shl(SCALE_BITS).wrapping_add(i64::from(own / 2));
            all.checked_div(own.into()).unwrap_or(0)
        };
        *slot = (scale(own.known.full_width, frame.size.0), scale(own.known.size.1, frame.size.1));
        *scaled = *slot != (1 << SCALE_BITS, 1 << SCALE_BITS);
    }
    if asked.old_vectors {
        let mut known = [None; KEPT];
        for (slot, own) in known.iter_mut().zip(&used).skip(1) {
            if let Some(own) = own {
                *slot = Some((&own.known, &own.left()?.vectors[..]));
            }
        }
        let fours = frame.known(sequence).fours();
        before.field = Field::new(fours, sequence, (frame.order, asked.orders), &known)?;
    }
    Ok(before)
}

/// The same, and the frames themselves.
pub(crate) fn past<'t>(
    before: &'t Before,
    used: &Refs<'t>,
    segments: &'t [u8],
    stop: Stop<'t>,
) -> Past<'t> {
    let mut past = Past {
        codes: &before.codes,
        field: &before.field,
        frames: before.frames,
        scaled: before.scaled,
        segments,
        used: [const { None }; KEPT],
        stop,
    };
    for ((slot, own), scale) in past.used.iter_mut().zip(used).zip(before.scales) {
        let own = own.map(|own| (&own.planes, (own.known.full_width, own.known.size.1)));
        *slot = own.map(|(planes, size)| Used { planes, size, scale });
    }
    past
}

/// A picture of a frame's planes: with its grain, and cut to its size.
fn picture(
    frame: &Known,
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

    fn group(&mut self, data: &'a [u8]) -> Result<(), Error> {
        group(&self.frame, &mut self.tiles, data)
    }
}

/// `tile_group_obu` (§5.11.1): some tiles more of a frame, each but the last with its length before it.
pub(crate) fn group<'a>(
    frame: &Frame,
    tiles: &mut Vec<&'a [u8]>,
    data: &'a [u8],
) -> Result<(), Error> {
    let mut bits = Bits::new(data);
    let count = count_of(frame);
    let (mut first, mut last) = (0, count.saturating_sub(1));
    if count > 1 && bits.flag()? {
        let number = |bits: &mut Bits<'_>| {
            Ok::<_, Error>(usize::try_from(bits.number(frame.tile_bits)?).unwrap_or(0))
        };
        (first, last) = (number(&mut bits)?, number(&mut bits)?);
    }
    if first < tiles.len() || last < first || last >= count {
        return Err(Error::Corrupt("tiles in no order"));
    }
    let mut rest = if count > 1 { bits.rest() } else { data };
    tiles.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    tiles.resize(first, &[]);
    for which in first..=last {
        let mut len = rest.len();
        if which < last {
            let (own, after) = rest.split_at_checked(frame.length_bytes.into()).unwrap_or_default();
            let long =
                own.iter().rev().fold(0usize, |v, &byte| v.wrapping_shl(8) | usize::from(byte));
            len = long.saturating_add(usize::from(!own.is_empty()));
            rest = after;
        }
        let (own, after) = rest.split_at_checked(len).unwrap_or((rest, &[]));
        tiles.push(own);
        rest = after;
    }
    Ok(())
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
            before.for_each(|own| own.left.get_mut().unwrap().segments.fill(3));
            let found = decoder.picture(&second).unwrap().unwrap();
            assert_eq!((found.width, found.height), (width, height));
            let own = super::of(&decoder.refs(), 0).unwrap();
            let own = &own.left().unwrap().segments;
            assert!(!own.is_empty() && own.iter().all(|&own| own == part));
        }
    }
}
