//! Pictures of a film in any order: which frames each is made of is known from their headers, before any is decoded.

use crate::bands::Layout;
use crate::bits::Bits;
use crate::frame::{Frame, Header};
use crate::obu::{
    FRAME, HEADER, NOT_THERE, NOTHING_SAID, SEQUENCE, TILES, TIME, Trail, Units, count_of, follow,
    group, shown_cost,
};
use crate::refs::{KEPT, Kind, Known8};
use crate::sequence::Sequence;
use crate::{Choice, Error, Limits, Picture, apart, bytes, parallel, spend};
use paranoid_reel::crew::{self, Room, Wanted};
use paranoid_reel::{Film, Reel, Worth};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// The most frames whose headers are held, each of some 2 KiB: 18 minutes at 60 a second.
const FRAMES: usize = 1 << 16;

/// A frame, by its header.
pub(crate) struct Entry {
    pub(crate) sequence: Sequence,
    pub(crate) frame: Frame,
    /// Which sample it is in, which unit of that says so, and how long its header is.
    pub(crate) sample: usize,
    pub(crate) unit: usize,
    pub(crate) long: usize,
    /// The first sample that shows it.
    shown: Option<usize>,
    /// What was in each of the eight places when it came.
    pub(crate) places: [Option<usize>; KEPT],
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

/// All frames whose headers were read.
#[derive(Default)]
pub(crate) struct Known {
    pub(crate) frames: Vec<Entry>,
    /// Which layers are read.
    pub(crate) choice: Choice,
    /// How many threads there may be.
    pub(crate) threads: usize,
}

impl Film for Known {
    fn uses(&self, number: usize) -> impl Iterator<Item = Option<usize>> {
        self.frames.get(number).into_iter().flat_map(Entry::uses)
    }

    fn pixels(&self, number: usize) -> Option<u64> {
        self.frames.get(number).map(Entry::pixels)
    }
}

impl Known {
    /// The sample that a frame is there for.
    fn sample(&self, number: usize) -> usize {
        self.frames.get(number).map_or(0, |own| own.shown.unwrap_or(own.sample))
    }
}

impl From<paranoid_reel::Error> for Error {
    fn from(own: paranoid_reel::Error) -> Self {
        match own {
            paranoid_reel::Error::WorkLimit => Self::WorkLimit,
            paranoid_reel::Error::OutOfMemory => Self::OutOfMemory,
            paranoid_reel::Error::Missing => NOT_THERE,
            // (Told with its size where that is known.)
            paranoid_reel::Error::Full => Self::TooLarge { width: 0, height: 0 },
        }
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
    /// How many frames after the one that is wanted may be decoded with it.
    ahead: usize,
    work: u64,
    sequence: Option<Sequence>,
    known: Known8,
    places: [Option<usize>; KEPT],
    /// Places that may hold another frame than they should.
    doubt: [bool; KEPT],
    film: Known,
    samples: Vec<Sample>,
    reel: Reel<Arc<Trail>>,
    /// Those that are not done yet, or were not asked for; and memory for frames to come.
    room: Room<Known>,
}

impl std::fmt::Debug for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut own = f.debug_struct("Run");
        own.field("samples", &self.samples.len()).field("reel", &self.reel);
        own.finish_non_exhaustive()
    }
}

impl Run {
    /// [`Limits::max_pixels`] is for all frames that are held; [`Limits::max_work`] for each sample and each picture.
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            ahead: 0,
            work: 0,
            sequence: None,
            known: Known8::default(),
            places: [None; KEPT],
            doubt: [false; KEPT],
            film: Known::default(),
            samples: Vec::new(),
            reel: Reel::default(),
            room: Room::default(),
        }
    }

    /// With only some layers of each picture.
    #[must_use]
    pub fn choose(mut self, choice: Choice) -> Self {
        self.film.choice = choice;
        self
    }

    /// On up to `threads` threads (the `threads` feature): they change nothing but time.
    #[cfg(feature = "threads")]
    #[must_use]
    pub fn on_threads(mut self, threads: std::num::NonZeroUsize) -> Self {
        self.film.threads = threads.get();
        self
    }

    /// [`Self::on_threads`], from the next call on: it may be another number for each. (More than a processor has cores can be worth it for a picture
    /// that is waited for, and not for what is played.)
    #[cfg(feature = "threads")]
    pub fn set_threads(&mut self, threads: std::num::NonZeroUsize) {
        self.film.threads = threads.get();
    }

    /// When a picture is asked for, up to so many frames after it (as they are stored) may be decoded with it, by threads that would have
    /// nothing to do; what is not done of them when that picture is there is left as it is, and gone on with at the next call. That is for one who
    /// wants the next pictures soon: a frame can only be read by one thread. The data of samples up to so many frames later is asked for
    /// then; for one that is not there it may be empty, if that sample is never asked for with other data. They count for
    /// [`Limits::max_pixels`], but no frame that is needed has to go for them.
    pub fn read_ahead(&mut self, frames: usize) {
        self.ahead = frames;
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
        own.said.sound =
            own.shown.and_then(|at| self.film.frames.get(at)).is_some_and(|own| !own.doubt);
        if let Some(entry) = own.shown.and_then(|at| self.film.frames.get_mut(at)) {
            entry.shown = entry.shown.or(Some(self.samples.len()));
        }
        let said = own.said;
        self.samples.push(own);
        // (What there is already is better than nothing.)
        if said.shows { Ok(said) } else { read.map(|()| said) }
    }

    fn scan(&mut self, data: &[u8], own: &mut Sample) -> Result<(), Error> {
        // The frame whose tiles are not all there yet, and those that are.
        let mut now: Option<(usize, Vec<&[u8]>)> = None;
        for (unit, at) in (Units { rest: data }).zip(0..usize::MAX) {
            if unit.is_left_out(self.sequence.as_ref(), self.film.choice) {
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
                    let entry = self.film.frames.get(number).ok_or(NOT_THERE)?;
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
                        let entry = self.film.frames.get(*number).ok_or(NOT_THERE)?;
                        group(&entry.frame, tiles, unit.data)?;
                    }
                }
                _ => {}
            }
            let is_whole = |number: usize, tiles: &[&[u8]]| {
                self.film.frames.get(number).is_none_or(|own| count_of(&own.frame) == tiles.len())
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
        let number = self.film.frames.len();
        if number >= FRAMES {
            return Err(Error::Unsupported("so many frames with none that begins anew"));
        }
        self.film.frames.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.known.keep(frame.takes, &frame.known(sequence));
        let takes = frame.takes;
        let places = self.places;
        let mut own = Entry {
            sequence: *sequence,
            frame,
            sample,
            unit,
            long,
            shown: None,
            places,
            doubt: false,
        };
        let used = own.uses().map(|used| self.film.frames.get(used?));
        // (Its header could not be read if one of them were not there.)
        let mut doubt = used.into_iter().flatten().any(|own| own.doubt);
        let asked = own.frame.uses.iter().flat_map(|own| own.which).chain(own.frame.codes_of);
        doubt |= asked.into_iter().any(|which| self.doubt.get(which).copied().unwrap_or(true));
        own.doubt = doubt;
        self.film.frames.push(own);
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
        self.show(sample, &data, stop, None::<fn(usize) -> u64>, &|_| {})
    }

    /// [`Self::picture`], where the caller knows better what to keep. `worth` is asked for the number of each sample there is: of frames
    /// that this picture does not need, those go first that are worth least, and of these those that were of no use for longest. A
    /// frame that is held counts as much as the most that is worth of its own sample and of those that would have to be decoded
    /// from it: so a player says how near a sample is to what comes next, and need not know what it is made of.
    /// It is asked for the number after the last sample too: what the next may be made of, which is not known yet, counts as much as that.
    ///
    /// While a film plays on, each sample to come should be worth more than any that was shown, however near: else a frame that nothing was made of for long
    /// may go just before it is needed again, and all since then is decoded once more for one picture.
    ///
    /// # Errors
    /// As [`Self::picture`].
    pub fn picture_by<'d>(
        &mut self,
        sample: usize,
        data: impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
        worth: impl Fn(usize) -> u64,
    ) -> Result<Option<Picture>, Error> {
        self.show(sample, &data, stop, Some(worth), &|_| {})
    }

    /// [`Self::picture_by`], which tells of each frame just before it is made: how many there are still to make for the picture, itself
    /// among them. So a player can show how far it is, or set `stop` after some of them: that one is not made then, and those before it
    /// stay. (When and how often `data` is asked for a sample says nothing of that. If a frame turns out to need more than was
    /// said, or there is no room but without all that is held, it begins again with another number.)
    ///
    /// # Errors
    /// As [`Self::picture`].
    pub fn picture_told<'d>(
        &mut self,
        sample: usize,
        data: impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
        worth: impl Fn(usize) -> u64,
        each: impl Fn(usize),
    ) -> Result<Option<Picture>, Error> {
        self.show(sample, &data, stop, Some(worth), &each)
    }

    /// What is in the eight places: all that a sample after the last one can be made of.
    fn kept(&self) -> impl Iterator<Item = usize> + '_ {
        self.places.into_iter().flatten()
    }

    fn show<'d>(
        &mut self,
        sample: usize,
        data: &impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
        worth: Option<impl Fn(usize) -> u64>,
        each: &impl Fn(usize),
    ) -> Result<Option<Picture>, Error> {
        self.work = 0;
        let Some(wanted) = self.samples.get(sample).and_then(|own| own.shown) else {
            return Ok(None);
        };
        let mut ranks = Worth::default();
        if let Some(worth) = worth {
            let mut work = self.work;
            let paid = (&mut work, self.limits.max_work);
            let own = |own| worth(self.film.sample(own));
            let next = (worth(self.samples.len()), self.kept());
            ranks = self.reel.worth(&self.film, (self.film.frames.len(), own), next, paid)?;
            self.work = work;
        }
        // (Showing it is paid for before, as others may still work ahead while it is made ready.)
        let entry = self.film.frames.get(wanted).ok_or(NOT_THERE)?;
        let cost = shown_cost(entry.pixels(), &entry.sequence, entry.frame.grain.is_some());
        spend(&mut self.work, self.limits, cost)?;
        let mut own = self.decode(wanted, data, stop, (&ranks, each));
        // With those begun ahead of their time, or frames of earlier pictures, there may be more that are needed than there is room for; without,
        // there are never more than eight, and the one that is made.
        if matches!(own, Err(Error::TooLarge { .. })) && !self.room.board.is_empty() {
            self.room.board.clear();
            own = self.decode(wanted, data, stop, (&ranks, each));
        }
        if matches!(own, Err(Error::TooLarge { .. })) && !self.reel.is_empty() {
            self.room.board.clear();
            self.reel.clear();
            own = self.decode(wanted, data, stop, (&ranks, each));
        }
        own.map(Some)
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
        let plan = self.reel.plan(&self.film, wanted, (&mut 0, self.limits.max_work))?;
        Ok(Some(Needs { frames: plan.todo.len(), pixels: plan.pixels(&self.film) }))
    }

    /// How many pixels the frames have together that are held.
    #[must_use]
    pub fn held(&self) -> u64 {
        self.reel.pixels().saturating_add(self.room.board.pixels())
    }

    /// Lets go of what was of no use for longest, until no more than so many pixels are held: for one who has several runs, and
    /// room for all of them together. What is let go of is decoded again when it is needed.
    pub fn let_go(&mut self, pixels: u64) {
        self.drop_spare(pixels);
        self.reel.let_go(pixels.saturating_sub(self.room.board.pixels()), &Worth::default());
    }

    /// The same, but what is worth least goes first, as [`Self::picture_by`] has it.
    pub fn let_go_by(&mut self, pixels: u64, worth: impl Fn(usize) -> u64) {
        let own = |own| worth(self.film.sample(own));
        let next = (worth(self.samples.len()), self.kept());
        let paid = (&mut 0, self.limits.max_work);
        // (Without memory for that, by their last use.)
        let ranks = self.reel.worth(&self.film, (self.film.frames.len(), own), next, paid);
        self.drop_spare(pixels);
        let pixels = pixels.saturating_sub(self.room.board.pixels());
        self.reel.let_go(pixels, &ranks.unwrap_or_default());
    }

    /// Memory that is there for frames to come; and what was begun ahead of its time, if more is held than so many pixels.
    fn drop_spare(&mut self, pixels: u64) {
        if self.held() > pixels {
            self.room.board.clear();
        }
        self.room.clear();
    }

    /// Changes [`Limits::max_pixels`] for all that comes. Nothing is let go of until a picture is made: see [`Self::let_go`].
    pub fn set_max_pixels(&mut self, pixels: u64) {
        self.limits.max_pixels = pixels;
    }

    /// Decodes a frame, and before it all that is needed for it and is not held; its picture is made ready while others may still work ahead.
    fn decode<'d>(
        &mut self,
        wanted: usize,
        data: &impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
        (worth, each): (&Worth, &impl Fn(usize)),
    ) -> Result<Picture, Error> {
        let entry = self.film.frames.get(wanted).ok_or(NOT_THERE)?;
        let asked = Wanted {
            number: wanted,
            ahead: self.ahead,
            threads: apart::worth(&entry.frame, self.film.threads).max(1),
            rows: Layout::of(&entry.frame, &entry.sequence).count(),
            max_work: self.limits.max_work,
            max_pixels: self.limits.max_pixels,
            worth,
            stop,
        };
        let held = (&mut self.reel, &mut self.room, &mut self.work);
        let then = |own: &Arc<Trail>| {
            let mut picture = own.shown(None)?;
            picture.complete &= !entry.doubt;
            Ok(picture)
        };
        crew::decode(&self.film, held, asked, (data, each), then, |others, one, own| {
            parallel::beside(others, one, own);
        })
    }
}
