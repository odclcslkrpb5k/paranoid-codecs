//! Pictures of a film in any order: which frames each is made of is known from their headers, before any is decoded.

use crate::bools::Bools;
use crate::frame::{Frame, Planes, side};
use crate::header::{Header, KEPT, Sets, State, Way};
use crate::make::{Whole, make};
use crate::squares::{self, Squares};
use crate::{
    BYTE_WORK, Error, FRAME_WORK, Layer, Limits, Picture, READ_WORK, SAMPLE_WORK, bytes, spend,
};
use paranoid_reel::{Film, Plan, Reel, Worth};
use std::sync::atomic::{AtomicBool, Ordering};

/// The most frames whose headers are held, each of some 300 bytes: 4 hours and a half at 60 a second.
const FRAMES: usize = 1 << 20;
/// What a frame says of which part each square is of, is counted as so many times fewer pixels: a byte for 256 of them, which have 384; and it takes some work.
const MAP_PIXELS: u64 = 64;

/// What is said of a sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// It shows a picture.
    pub shows: bool,
    /// All that it is made of is there, and nothing was lost that may have been part of it, as far as headers say.
    pub sound: bool,
    /// Its picture needs nothing before it, nor does any after it: a [`Run`] can begin here.
    pub begins: bool,
}

/// A frame by its header.
#[derive(Debug)]
struct Entry {
    head: Header,
    /// Where the changes of probabilities are that it is read with.
    way: Way,
    /// Which sample it is.
    sample: usize,
    /// The frames that it is made of.
    uses: [Option<usize>; KEPT],
    /// The one that says which part each square is of: itself, or one before it. None, if all are of the first.
    parts: Option<usize>,
    /// Something was lost before it, so that it may be made of what it should not.
    doubt: bool,
}

/// All frames whose headers were read. Each is two of the film's: which part each of its squares is of (an even number), and its samples.
#[derive(Default)]
struct Known {
    frames: Vec<Entry>,
}

/// The number of which part each square of a frame is of, and that of its samples.
fn map_of(frame: usize) -> usize {
    frame.saturating_mul(2)
}

/// See [`map_of`].
fn samples_of(frame: usize) -> usize {
    frame.saturating_mul(2).saturating_add(1)
}

impl Film for Known {
    fn uses(&self, number: usize) -> impl Iterator<Item = Option<usize>> {
        let own = self.frames.get(number / 2).filter(|_| number & 1 == 1);
        let parts = own.and_then(|own| own.parts);
        let made = own.into_iter().flat_map(|own| own.uses).flatten();
        parts.into_iter().map(|own| Some(map_of(own))).chain(made.map(|own| Some(samples_of(own))))
    }

    fn pixels(&self, number: usize) -> Option<u64> {
        let all = self.frames.get(number / 2).map(|own| own.head.pixels())?;
        Some(if number & 1 == 1 { all } else { (all / MAP_PIXELS).max(1) })
    }
}

impl Known {
    fn sample(&self, number: usize) -> usize {
        self.frames.get(number / 2).map_or(usize::MAX, |own| own.sample)
    }

    fn entry(&self, number: usize) -> Result<&Entry, Error> {
        self.frames.get(number / 2).ok_or(MISSING)
    }
}

/// What is held of a frame.
enum Item {
    Parts(Parts),
    Frame(Frame),
}

/// Which part each square of a frame is of.
struct Parts {
    all: Vec<u8>,
    is_whole: bool,
}

/// A film, or a part of one, whose pictures can be had in any order.
pub struct Run {
    limits: Limits,
    work: u64,
    state: State,
    sets: Sets,
    /// Room for the changes that a header has.
    changes: Vec<(u16, u8)>,
    /// Which frame is in each of the three places, and whether it may not be the right one.
    places: [Option<usize>; KEPT],
    doubt: [bool; KEPT],
    /// Which frame last said what part each square is of; none, if all are of the first.
    parts: Option<usize>,
    /// Something was lost, so that this and the probabilities may not be right.
    lost: bool,
    known: Known,
    reel: Reel<Item>,
    samples: Vec<(Said, Option<usize>)>,
}

impl std::fmt::Debug for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Run").field("samples", &self.samples.len()).finish_non_exhaustive()
    }
}

/// What is still to be decoded for a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needs {
    /// Frames whose samples are to be made, the picture's own among them.
    pub frames: usize,
    /// The pixels that they have together, in whole squares of 16 by 16; and a 64th of those of each frame of which is read what part each square is of.
    pub pixels: u64,
}

/// A frame that was planned for is not there: of no film that is read as it should be.
const MISSING: Error = Error::Corrupt("a frame that is not there");

/// (Not by `From`: with a second kind of error that may become this one, each `?` in a closure would have to say which it means.)
fn of_reel(own: paranoid_reel::Error) -> Error {
    match own {
        paranoid_reel::Error::WorkLimit => Error::WorkLimit,
        paranoid_reel::Error::OutOfMemory => Error::OutOfMemory,
        paranoid_reel::Error::Missing => MISSING,
        paranoid_reel::Error::Full => Error::TooLarge { width: 0, height: 0 },
    }
}

impl Run {
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            work: 0,
            state: State::default(),
            sets: Sets::default(),
            changes: Vec::new(),
            places: [None; KEPT],
            doubt: [false; KEPT],
            parts: None,
            lost: false,
            known: Known::default(),
            reel: Reel::default(),
            samples: Vec::new(),
        }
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
    /// As [`Error`] says. The sample counts all the same, and those after it can still be read; but for [`Error::OutOfMemory`],
    /// after which [`Run::len`] says whether it does.
    pub fn push(&mut self, data: &[u8]) -> Result<Said, Error> {
        self.work = 0;
        self.samples.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let mut read = spend(&mut self.work, self.limits, bytes(data));
        let mut said = Said::default();
        let mut shown = None;
        if read.is_ok() && !data.is_empty() {
            match self.one(data) {
                Ok(number) => {
                    let own = self.known.frames.get(number);
                    if let Some(own) = own.filter(|own| own.head.shown) {
                        said = Said { shows: true, sound: !own.doubt, begins: own.head.key };
                        shown = Some(number);
                    }
                }
                Err(own) => read = Err(own),
            }
        }
        if read.is_err() || data.is_empty() {
            // (What was to take the place of a frame may not have.)
            self.doubt = [true; KEPT];
            self.lost = true;
        }
        self.samples.push((said, shown));
        read.map(|()| said)
    }

    /// Reads the header of a frame; its number.
    fn one(&mut self, data: &[u8]) -> Result<usize, Error> {
        let number = self.known.frames.len();
        if number >= FRAMES {
            return Err(Error::Unsupported("films of so many frames"));
        }
        self.known.frames.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let (head, moves, way) =
            self.state.read(data, self.limits, &mut self.sets, &mut self.changes)?;
        if head.key {
            (self.lost, self.parts) = (false, None);
        }
        if head.segments.is_some_and(|own| own.told.is_some()) {
            self.parts = Some(number);
        }
        let doubt = self.lost || (!head.key && self.doubt.contains(&true));
        let entry = Entry {
            way,
            sample: self.samples.len(),
            uses: if head.key { [None; KEPT] } else { self.places },
            parts: self.parts.filter(|_| head.segments.is_some()),
            doubt,
            head,
        };
        let (places, doubts) = (self.places, self.doubt);
        let slots = self.places.iter_mut().zip(&mut self.doubt).zip(moves);
        for (((slot, lost), from), takes) in slots.zip(entry.head.takes) {
            if takes {
                (*slot, *lost) = (Some(number), false);
            } else {
                *slot = places.get(from).copied().flatten();
                *lost = doubts.get(from).copied().unwrap_or(true);
            }
        }
        self.known.frames.push(entry);
        Ok(number)
    }

    /// What was said of a sample.
    #[must_use]
    pub fn said(&self, sample: usize) -> Said {
        self.samples.get(sample).map_or(Said::default(), |own| own.0)
    }

    /// The header of the frame that a sample shows, if it shows any.
    #[must_use]
    pub fn header(&self, sample: usize) -> Option<&Header> {
        let number = self.samples.get(sample)?.1?;
        self.known.frames.get(number).map(|own| &own.head)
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

    /// [`Self::picture_by`], which tells of each frame just before its samples are made: how many there are still to make for the picture,
    /// itself among them. So a player can show how far it is, or set `stop` after some of them: that one is not made then, and those before
    /// it stay. (When and how often `data` is asked for a sample says nothing of that. If a frame turns out to need more than was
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

    /// What is in the three places, and what the next is read with: all that a sample after the last one can be made of.
    fn kept(&self) -> impl Iterator<Item = usize> + '_ {
        let last = self.known.frames.len().checked_sub(1).map(map_of);
        self.places.into_iter().flatten().map(samples_of).chain(last)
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
        let Some(frame) = self.samples.get(sample).and_then(|own| own.1) else { return Ok(None) };
        let wanted = samples_of(frame);
        let mut ranks = Worth::default();
        if let Some(worth) = worth {
            let mut work = self.work;
            let paid = (&mut work, self.limits.max_work);
            let own = |own| worth(self.known.sample(own));
            let next = (worth(self.samples.len()), self.kept());
            let count = self.known.frames.len().saturating_mul(2);
            ranks = self.reel.worth(&self.known, (count, own), next, paid).map_err(of_reel)?;
            self.work = work;
        }
        match self.decode(wanted, data, stop, (&ranks, each)) {
            // With frames of earlier pictures there may be more that are needed than there is room for.
            Err(Error::TooLarge { .. }) if !self.reel.is_empty() => {
                self.reel.clear();
                self.decode(wanted, data, stop, (&ranks, each))?;
            }
            own => own?,
        }
        let entry = self.known.entry(wanted)?;
        let Some(Item::Frame(own)) = self.reel.get(wanted) else { return Err(MISSING) };
        let mut own = shown(own, &entry.head)?;
        own.complete &= !entry.doubt;
        Ok(Some(own))
    }

    /// What is still to be decoded for the picture of a sample, if it shows any, as long as nothing that is held is let go of.
    /// Nothing is decoded, and no data is asked for: so a player can look for a picture that is quickly there.
    ///
    /// # Errors
    /// [`Error::WorkLimit`] and [`Error::OutOfMemory`]: it takes a little work for each frame before it, a few bytes too.
    pub fn needs(&self, sample: usize) -> Result<Option<Needs>, Error> {
        let Some(wanted) = self.samples.get(sample).and_then(|own| own.1) else { return Ok(None) };
        let paid = (&mut 0, self.limits.max_work);
        let plan = self.reel.plan(&self.known, samples_of(wanted), paid).map_err(of_reel)?;
        let frames = still(&plan.todo);
        Ok(Some(Needs { frames, pixels: plan.pixels(&self.known) }))
    }

    /// How many pixels the frames have together that are held.
    #[must_use]
    pub fn held(&self) -> u64 {
        self.reel.pixels()
    }

    /// Lets go of what was of no use for longest, until no more than so many pixels are held: for one who has several runs, and
    /// room for all of them together. What is let go of is decoded again when it is needed.
    pub fn let_go(&mut self, pixels: u64) {
        self.reel.let_go(pixels, &Worth::default());
    }

    /// The same, but what is worth least goes first, as [`Self::picture_by`] has it.
    pub fn let_go_by(&mut self, pixels: u64, worth: impl Fn(usize) -> u64) {
        let own = |own| worth(self.known.sample(own));
        let next = (worth(self.samples.len()), self.kept());
        let paid = (&mut 0, self.limits.max_work);
        let count = self.known.frames.len().saturating_mul(2);
        // (Without memory for that, by their last use.)
        let ranks = self.reel.worth(&self.known, (count, own), next, paid);
        self.reel.let_go(pixels, &ranks.unwrap_or_default());
    }

    /// How much work each call may take from now on ([`Limits::max_work`]).
    pub fn set_max_work(&mut self, work: u64) {
        self.limits.max_work = work;
    }

    /// Changes [`Limits::max_pixels`] for all that comes. Nothing is let go of until a picture is made: see [`Self::let_go`].
    pub fn set_max_pixels(&mut self, pixels: u64) {
        self.limits.max_pixels = pixels;
    }

    /// Decodes a frame, and before it all that is needed for it and is not held.
    fn decode<'d>(
        &mut self,
        wanted: usize,
        data: &impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
        (worth, each): (&Worth, &impl Fn(usize)),
    ) -> Result<(), Error> {
        let paid = (&mut self.work, self.limits.max_work);
        let plan = self.reel.plan(&self.known, wanted, paid).map_err(of_reel)?;
        self.reel.begin(&plan);
        let mut spare = None;
        // What was read of the frame whose samples are made next.
        let mut ready: Option<(usize, Squares)> = None;
        for (at, &number) in plan.todo.iter().enumerate() {
            let makes = number & 1 == 1;
            let rest = plan.todo.get(at..).unwrap_or_default();
            if makes {
                each(still(rest));
            }
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            spare = self.room(number, &plan, worth)?.or(spare);
            let sample = data(self.known.sample(number));
            let own = ready.take().filter(|own| own.0 == number / 2);
            let pixels = self.known.entry(number)?.head.pixels();
            if own.is_none() {
                let long = u64::try_from(sample.len()).unwrap_or(u64::MAX);
                let cost = pixels.saturating_mul(READ_WORK);
                let cost =
                    cost.saturating_add(long.saturating_mul(BYTE_WORK)).saturating_add(FRAME_WORK);
                spend(&mut self.work, self.limits, cost)?;
            }
            if !makes {
                let own = self.read(number, sample)?;
                let item = Parts { all: squares::parts(&own)?, is_whole: own.is_whole };
                ready = (rest.get(1) == Some(&samples_of(number / 2))).then_some((number / 2, own));
                self.reel.put(&self.known, number, Item::Parts(item));
                continue;
            }
            spend(&mut self.work, self.limits, pixels.saturating_mul(SAMPLE_WORK))?;
            let own = match own {
                Some((_, own)) => own,
                None => self.read(number, sample)?,
            };
            let own = self.make(number, (sample, &own), spare.take(), stop)?;
            self.reel.put(&self.known, number, Item::Frame(own));
        }
        Ok(())
    }

    /// Makes room for a frame, or for what one leaves: memory that is there for another, if any is.
    fn room(&mut self, number: usize, plan: &Plan, worth: &Worth) -> Result<Option<Frame>, Error> {
        let most = self.limits.max_pixels;
        let own = self.reel.make_room(&self.known, (number, plan), most, worth);
        match own {
            Ok(Some(Item::Frame(own))) => Ok(Some(own)),
            Ok(_) => Ok(None),
            Err(paranoid_reel::Error::Full) => {
                let Header { width, height, .. } = self.known.entry(number)?.head;
                Err(Error::TooLarge { width, height })
            }
            Err(own) => Err(of_reel(own)),
        }
    }

    /// Which part each square of a frame is of, if one before it says that.
    fn parts(&self, number: usize) -> Result<Option<&Parts>, Error> {
        let own = self.known.entry(number)?.parts.filter(|own| *own != number / 2);
        Ok(match own.and_then(|own| self.reel.get(map_of(own))) {
            Some(Item::Parts(own)) => Some(own),
            _ => None,
        })
    }

    /// Reads how the squares of a frame are made.
    fn read(&self, number: usize, sample: &[u8]) -> Result<Squares, Error> {
        let entry = self.known.entry(number)?;
        let (from, to) = entry.head.first;
        let own = sample.get(..to).unwrap_or(sample).get(from..).unwrap_or_default();
        let bits = Bools::back(own, entry.head.place);
        let parts = self.parts(number)?.map(|own| own.all.as_slice());
        squares::read(&entry.head, &self.sets.get(entry.way), bits, parts)
    }

    /// Makes the samples of a frame that was read, of which all it is made of is held.
    fn make(
        &self,
        number: usize,
        (sample, squares): (&[u8], &Squares),
        spare: Option<Frame>,
        stop: &AtomicBool,
    ) -> Result<Frame, Error> {
        let entry = self.known.entry(number)?;
        let frames = entry.uses.map(|own| match self.reel.get(samples_of(own?)) {
            // (One of another size is of no film that is read as it should be.)
            Some(Item::Frame(own)) if own.planes.squares == entry.head.squares() => Some(own),
            _ => None,
        });
        let whole = Whole {
            head: &entry.head,
            set: &self.sets.get(entry.way),
            squares,
            data: sample.get(entry.head.first.1..).unwrap_or_default(),
            frames,
            stop,
        };
        let mut planes = match spare.filter(|own| own.planes.squares == entry.head.squares()) {
            Some(own) => own.planes,
            None => Planes::new(entry.head.squares())?,
        };
        let mut is_whole = make(&mut planes, &whole)?;
        is_whole &= self.parts(number)?.is_none_or(|own| own.is_whole);
        // (Of which of them it is made its squares say.)
        for (which, own) in (1u8..).zip(frames) {
            is_whole &= own.is_some_and(|own| own.is_whole)
                || squares.all.iter().all(|own| own.which != which);
        }
        Ok(Frame { planes, is_whole })
    }
}

/// How many frames there are whose samples are still to be made.
fn still(todo: &[usize]) -> usize {
    todo.iter().fold(0, |sum: usize, own| sum.saturating_add(own & 1))
}

/// What a frame shows.
fn shown(own: &Frame, head: &Header) -> Result<Picture, Error> {
    let (width, height) = (head.width, head.height);
    let mut planes = Vec::new();
    planes.try_reserve_exact(3).map_err(|_e| Error::OutOfMemory)?;
    for (number, all) in own.planes.all.iter().enumerate() {
        let part = |own: u32| crate::size(if number > 0 { own.div_ceil(2) } else { own });
        let (wide, high) = (part(width), part(height));
        let mut samples = Vec::new();
        samples.try_reserve_exact(wide.saturating_mul(high)).map_err(|_e| Error::OutOfMemory)?;
        // (Its last squares may go on where nothing is shown.)
        for row in all.chunks(own.planes.squares.0.wrapping_mul(side(number)).max(1)).take(high) {
            samples.extend_from_slice(row.get(..wide).unwrap_or(row));
        }
        planes.push(Layer { width: wide, height: high, samples });
    }
    Ok(Picture { width, height, planes, complete: own.is_whole })
}
