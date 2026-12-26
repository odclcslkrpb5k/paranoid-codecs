//! Pictures of a film in any order: which frames each is made of is known from their headers, before any is decoded.

use crate::bits::Bits;
use crate::frame::{Frame, Header};
use crate::obu::{
    FRAME, HEADER, NOT_THERE, NOTHING_SAID, SEQUENCE, TILES, TIME, Trail, Units, cost, count_of,
    follow, group, make, stopped,
};
use crate::refs::{KEPT, Kind, Known8};
use crate::sequence::Sequence;
use crate::{Choice, Error, Limits, Picture, bytes, many, spend};
use std::sync::atomic::AtomicBool;

/// The most frames whose headers are held, each of some 2 KiB: 18 minutes at 60 a second.
const FRAMES: usize = 1 << 16;
/// The most frames that are held decoded, however small they are, as each is looked for among all.
const HELD: usize = 512;
/// Work for each frame that is needed, as it is looked for among all that are held (at most [`HELD`], a nanosecond each).
const LOOK_WORK: u64 = 512;

/// A frame, by its header.
struct Entry {
    sequence: Sequence,
    frame: Frame,
    /// Which sample it is in, which unit of that says so, and how long its header is.
    sample: usize,
    unit: usize,
    long: usize,
    /// What was in each of the eight places when it came.
    places: [Option<usize>; KEPT],
    /// Whether something was lost before it, so that it may be made of what it should not.
    doubt: bool,
}

impl Entry {
    /// The frames it is made of, by their numbers: `None` for each that is not there.
    fn uses(&self) -> impl Iterator<Item = Option<usize>> + '_ {
        let used = self.frame.uses.iter().flat_map(|own| own.which);
        used.chain(self.frame.codes_of).map(|which| self.places.get(which).copied().flatten())
    }

    fn pixels(&self) -> u64 {
        u64::from(self.frame.full_width).saturating_mul(self.frame.size.1.into())
    }
}

/// What is said of a sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// It shows a picture.
    pub shows: bool,
    /// All that it is made of is there, and nothing was lost that may have been part of it, as far as headers say. Where a film is
    /// entered at some picture, others that come after it but are shown before it may be made of what was not read: they are not
    /// sound.
    pub sound: bool,
    /// Nothing from here on needs anything before it: a [`Run`] can begin here.
    pub begins: bool,
}

/// What is still to be decoded for a picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Needs {
    /// How many frames: none if it is held.
    pub frames: usize,
    /// How many pixels they have together, of which the time they take is made more than of anything else.
    pub pixels: u64,
}

struct Sample {
    said: Said,
    shown: Option<usize>,
}

/// A film, or a part of one that needs nothing before it, whose pictures can be had in any order.
///
/// [`Run::push`] reads the headers of a sample (the units of one time), which takes some microseconds, and [`Run::picture`]
/// decodes what a picture needs and no more. Frames stay for later pictures while there is room for them: so the next picture
/// is as quick as from a [`Decoder`](crate::Decoder), one before it mostly quicker, and one asked for again is there. Of
/// several layers of a picture the last is shown.
pub struct Run {
    limits: Limits,
    choice: Choice,
    threads: usize,
    work: u64,
    sequence: Option<Sequence>,
    known: Known8,
    places: [Option<usize>; KEPT],
    /// Places that may hold another frame than they should.
    doubt: [bool; KEPT],
    frames: Vec<Entry>,
    samples: Vec<Sample>,
    /// Frames that are decoded: the number of each, when it was last of use, and itself.
    held: Vec<(usize, u64, Trail)>,
    turn: u64,
}

impl std::fmt::Debug for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut own = f.debug_struct("Run");
        own.field("samples", &self.samples.len()).field("held", &self.held.len());
        own.finish_non_exhaustive()
    }
}

impl Run {
    /// [`Limits::max_pixels`] is for all frames that are held; [`Limits::max_work`] for each sample and each picture.
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            choice: Choice::default(),
            threads: 1,
            work: 0,
            sequence: None,
            known: Known8::default(),
            places: [None; KEPT],
            doubt: [false; KEPT],
            frames: Vec::new(),
            samples: Vec::new(),
            held: Vec::new(),
            turn: 0,
        }
    }

    /// With only some layers of each picture.
    #[must_use]
    pub fn choose(self, choice: Choice) -> Self {
        Self { choice, ..self }
    }

    /// On up to `threads` threads (the `threads` feature): they change nothing but time.
    #[cfg(feature = "threads")]
    #[must_use]
    pub fn on_threads(self, threads: std::num::NonZeroUsize) -> Self {
        Self { threads: threads.get(), ..self }
    }

    /// How much work the last sample or picture was.
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.work
    }

    /// How many samples there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Reads the headers of the next sample, and says what it is. One whose data is missing has to be given too, as no data.
    ///
    /// # Errors
    /// As [`Error`] says. The sample counts all the same, and those after it can still be read; but for
    /// [`Error::OutOfMemory`], after which [`Run::len`] says whether it does.
    pub fn push(&mut self, data: &[u8]) -> Result<Said, Error> {
        self.work = 0;
        self.samples.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let mut own = Sample { said: Said::default(), shown: None };
        let paid = spend(&mut self.work, self.limits, bytes(data));
        let read = paid.and_then(|()| self.scan(data, &mut own));
        if read.is_err() || data.is_empty() {
            // (What was to take the place of a frame may not have.)
            self.doubt = [true; KEPT];
        }
        own.said.shows = own.shown.is_some();
        own.said.sound = own.shown.and_then(|at| self.frames.get(at)).is_some_and(|own| !own.doubt);
        let said = own.said;
        self.samples.push(own);
        // (What there is already is better than nothing.)
        if said.shows { Ok(said) } else { read.map(|()| said) }
    }

    fn scan(&mut self, data: &[u8], own: &mut Sample) -> Result<(), Error> {
        // The frame whose tiles are not all there yet, and those that are.
        let mut now: Option<(usize, Vec<&[u8]>)> = None;
        for (unit, at) in (Units { rest: data }).zip(0..usize::MAX) {
            if unit.is_left_out(self.sequence.as_ref(), self.choice) {
                continue;
            }
            match unit.kind {
                TIME if own.shown.is_some() || now.is_some() => break,
                SEQUENCE => {
                    let shown = own.shown.is_some();
                    follow(unit.data, (&mut self.sequence, &mut self.known), shown)?;
                }
                HEADER | FRAME if now.is_none() => {
                    let sequence = self.sequence.ok_or(NOTHING_SAID)?;
                    let mut bits = Bits::new(unit.data);
                    let layer = unit.layer.unwrap_or_default();
                    let header =
                        Frame::read(&mut bits, &sequence, layer, &mut self.known, self.limits)?;
                    for (slot, known) in self.places.iter_mut().zip(&self.known.all) {
                        if known.is_none() {
                            *slot = None;
                        }
                    }
                    let frame = match header {
                        Header::Again(which) => {
                            self.again(which, own)?;
                            continue;
                        }
                        Header::Frame(frame) => frame,
                    };
                    let long = unit.data.len().saturating_sub(bits.rest().len());
                    let place = (self.samples.len(), at, long);
                    let number = self.add(&sequence, frame, place)?;
                    let entry = self.frames.get(number).ok_or(NOT_THERE)?;
                    if entry.frame.shown {
                        own.said.begins |= entry.frame.kind == Kind::Key && own.shown.is_none();
                        own.shown = Some(number);
                    }
                    let mut tiles = Vec::new();
                    if unit.kind == FRAME {
                        group(&entry.frame, &mut tiles, bits.rest())?;
                    }
                    now = Some((number, tiles));
                }
                TILES => {
                    if let Some((number, tiles)) = &mut now {
                        let entry = self.frames.get(*number).ok_or(NOT_THERE)?;
                        group(&entry.frame, tiles, unit.data)?;
                    }
                }
                _ => {}
            }
            let is_whole = |number: usize, tiles: &[&[u8]]| {
                self.frames.get(number).is_none_or(|own| count_of(&own.frame) == tiles.len())
            };
            now.take_if(|(number, tiles)| is_whole(*number, tiles));
        }
        Ok(())
    }

    /// A header that says to show one of the eight.
    fn again(&mut self, which: usize, own: &mut Sample) -> Result<(), Error> {
        let at = self.places.get(which).copied().flatten().ok_or(NOT_THERE)?;
        let known = self.known.get(which)?.clone();
        if known.kind == Kind::Key {
            // It is as if it came only now, and all begins with it (§7.21).
            self.known.keep(0xFF, &known);
            self.places = [Some(at); KEPT];
            self.doubt = [self.doubt.get(which).copied().unwrap_or(true); KEPT];
        }
        own.shown = Some(at);
        Ok(())
    }

    /// One frame more: its number.
    fn add(
        &mut self,
        sequence: &Sequence,
        frame: Frame,
        (sample, unit, long): (usize, usize, usize),
    ) -> Result<usize, Error> {
        let number = self.frames.len();
        if number >= FRAMES {
            return Err(Error::Unsupported("so many frames with none that begins anew"));
        }
        self.frames.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.known.keep(frame.takes, &frame.known(sequence));
        let takes = frame.takes;
        let places = self.places;
        let mut own =
            Entry { sequence: *sequence, frame, sample, unit, long, places, doubt: false };
        let used = own.uses().map(|used| self.frames.get(used?));
        // (Its header could not be read if one of them were not there.)
        let mut doubt = used.into_iter().flatten().any(|own| own.doubt);
        let asked = own.frame.uses.iter().flat_map(|own| own.which).chain(own.frame.codes_of);
        doubt |= asked.into_iter().any(|which| self.doubt.get(which).copied().unwrap_or(true));
        own.doubt = doubt;
        self.frames.push(own);
        let slots = self.places.iter_mut().zip(&mut self.doubt).zip(0..u32::MAX);
        for ((slot, lost), i) in slots {
            if takes.wrapping_shr(i) & 1 == 1 {
                (*slot, *lost) = (Some(number), false);
            }
        }
        Ok(number)
    }

    /// The picture of a sample, if it shows any. `data` gives a sample, as it was given to [`Self::push`].
    ///
    /// # Errors
    /// As [`Error`] says; [`Error::Stopped`] soon after `stop` is set, by any thread. What was decoded until then stays, so that
    /// asking again goes on from there.
    pub fn picture<'d>(
        &mut self,
        sample: usize,
        data: impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
    ) -> Result<Option<Picture>, Error> {
        self.work = 0;
        let Some(wanted) = self.samples.get(sample).and_then(|own| own.shown) else {
            return Ok(None);
        };
        self.turn = self.turn.saturating_add(1);
        match self.decode(wanted, &data, stop) {
            // With frames of earlier pictures there may be more that are needed than there is room for; without, there are
            // never more than eight, and the one that is made.
            Err(Error::TooLarge { .. }) if !self.held.is_empty() => {
                self.held.clear();
                self.decode(wanted, &data, stop)?;
            }
            own => own?,
        }
        let doubt = self.frames.get(wanted).is_none_or(|own| own.doubt);
        let own = held(&self.held, wanted).ok_or(NOT_THERE)?;
        let mut picture = own.picture((&mut self.work, self.limits), None)?;
        picture.complete &= !doubt;
        Ok(Some(picture))
    }

    /// What is still to be decoded for the picture of a sample, if it shows any, as long as nothing that is held is let go of.
    /// Nothing is decoded, and no data is asked for: so a player can look for a picture that is quickly there.
    ///
    /// # Errors
    /// [`Error::WorkLimit`] and [`Error::OutOfMemory`]: it takes a little work for each frame before it, a few bytes too.
    pub fn needs(&self, sample: usize) -> Result<Option<Needs>, Error> {
        let Some(wanted) = self.samples.get(sample).and_then(|own| own.shown) else {
            return Ok(None);
        };
        let (todo, _) = self.needed(wanted, &mut 0)?;
        let each = todo.iter().filter_map(|&number| self.frames.get(number)).map(Entry::pixels);
        Ok(Some(Needs { frames: todo.len(), pixels: each.fold(0, u64::saturating_add) }))
    }

    /// How many pixels the frames have together that are held.
    #[must_use]
    pub fn held(&self) -> u64 {
        self.held.iter().fold(0, |sum, own| sum.saturating_add(own.2.pixels()))
    }

    /// Lets go of what was of no use for longest, until no more than so many pixels are held: for one who has several runs, and
    /// room for all of them together. What is let go of is decoded again when it is needed.
    pub fn let_go(&mut self, pixels: u64) {
        while self.held() > pixels {
            let oldest = (0..usize::MAX).zip(&self.held).min_by_key(|(_, own)| (own.1, own.0));
            let Some((at, _)) = oldest else { return };
            self.held.swap_remove(at);
        }
    }

    /// Decodes a frame, and before it all that is needed for it and is not held.
    fn decode<'d>(
        &mut self,
        wanted: usize,
        data: &impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
    ) -> Result<(), Error> {
        let mut spent = self.work;
        let (todo, last) = self.needed(wanted, &mut spent)?;
        self.work = spent;
        // (All that are held and of use for it: those let go of are others, as long as there are.)
        let is_used = |number: usize| last.get(number).is_some_and(|own| *own != 0);
        for own in self.held.iter_mut().filter(|own| is_used(own.0)) {
            own.1 = self.turn;
        }
        for number in todo {
            if stopped(Some(stop)) {
                return Err(Error::Stopped);
            }
            self.make_room(number, &last)?;
            let own = self.frame(number, data, stop)?;
            self.held.push((number, self.turn, own));
        }
        Ok(())
    }

    /// Frames that are to be decoded for one, in their order; and for each frame, the last of those that needs it.
    fn needed(&self, wanted: usize, work: &mut u64) -> Result<(Vec<usize>, Vec<usize>), Error> {
        // (A unit for each frame before it, for its place in this list.)
        spend(work, self.limits, u64::try_from(wanted).unwrap_or(u64::MAX))?;
        let mut last: Vec<usize> = many(wanted.saturating_add(1), 0)?;
        let mut todo = Vec::new();
        if let Some(slot) = last.last_mut() {
            *slot = usize::MAX;
        }
        // (Each is only made of some before it: so all that need it are seen before it is.)
        for number in (0..=wanted).rev() {
            if last.get(number).is_none_or(|own| *own == 0) {
                continue;
            }
            spend(work, self.limits, LOOK_WORK)?;
            if held(&self.held, number).is_some() {
                continue;
            }
            let entry = self.frames.get(number).ok_or(NOT_THERE)?;
            for used in entry.uses() {
                let slot = used.and_then(|used| last.get_mut(used)).ok_or(NOT_THERE)?;
                *slot = (*slot).max(number);
            }
            todo.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            todo.push(number);
        }
        todo.reverse();
        Ok((todo, last))
    }

    /// Lets go of frames until there is room for one more: of those that neither it nor one after it needs, the one that was of
    /// no use for longest.
    fn make_room(&mut self, number: usize, last: &[usize]) -> Result<(), Error> {
        let entry = self.frames.get(number).ok_or(NOT_THERE)?;
        let (width, height) = (entry.frame.full_width, entry.frame.size.1);
        let own = entry.pixels();
        self.held.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        loop {
            let all = self.held.iter().fold(own, |sum, own| sum.saturating_add(own.2.pixels()));
            if all <= self.limits.max_pixels && self.held.len() < HELD {
                return Ok(());
            }
            let is_needed = |which: usize| last.get(which).is_some_and(|own| *own >= number);
            let spare = (0..usize::MAX).zip(&self.held).filter(|(_, own)| !is_needed(own.0));
            let Some((at, _)) = spare.min_by_key(|(_, own)| (own.1, own.0)) else {
                return Err(Error::TooLarge { width, height });
            };
            self.held.swap_remove(at);
        }
    }

    /// Decodes a frame of which all it is made of is held.
    fn frame<'d>(
        &mut self,
        number: usize,
        data: &impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
    ) -> Result<Trail, Error> {
        let entry = self.frames.get(number).ok_or(NOT_THERE)?;
        let (frame, sequence) = (&entry.frame, &entry.sequence);
        let mut tiles = Vec::new();
        let units = Units { rest: data(entry.sample) }.skip(entry.unit);
        for (unit, is_first) in units.zip(std::iter::once(true).chain(std::iter::repeat(false))) {
            if !is_first && unit.is_left_out(Some(sequence), self.choice) {
                continue;
            }
            let own = match unit.kind {
                FRAME if is_first => {
                    group(frame, &mut tiles, unit.data.get(entry.long..).unwrap_or_default())
                }
                TILES => group(frame, &mut tiles, unit.data),
                TIME => break,
                _ => Ok(()),
            };
            // (Tiles before those that are wrong are not lost for them.)
            if own.is_err() || tiles.len() == count_of(frame) {
                break;
            }
        }
        spend(&mut self.work, self.limits, cost(frame, sequence, tiles.len()))?;
        let refs = entry.places.map(|own| held(&self.held, own?));
        make((sequence, frame, &tiles), &refs, frame.takes != 0, (self.threads, Some(stop)))
    }
}

fn held(all: &[(usize, u64, Trail)], number: usize) -> Option<&Trail> {
    all.iter().find(|own| own.0 == number).map(|own| &own.2)
}
