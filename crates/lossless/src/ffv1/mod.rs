//! FFV1 (RFC 9043): each sample is guessed from those around it, and a coder that learns from sample to sample stores what is left. A [`Run`] reads the first bits of
//! a film's samples, and gives any picture of it, in any order: in films that are made so, the coder goes on from one picture to the next.
//!
//! Numbers in parentheses are sections of RFC 9043.

mod range;
mod rice;
mod setup;
mod slice;

use crate::{Error, Info, Limits, Picture, bytes, crc, finish, many, parallel, size, spend, wide};
use paranoid_reel::{Film, Plan, Reel, Worth};
use range::{Coder, FRESH, Steps};
use rice::Bits;
use setup::{Setup, Store};
use slice::{Memory, Place, Reader, Source};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

/// The most pictures of a film: 9 hours at 30 a second.
const PICTURES: usize = 1 << 20;
/// Units of work for a sample, and more for each of its bits.
const SAMPLE_WORK: u64 = 12;
const BIT_WORK: u64 = 2;
/// For a context of a plane of a slice, whose states are written or copied.
const CONTEXT_WORK: u64 = 8;
/// For a slice, however small.
const SLICE_WORK: u64 = 2_000;

/// What is said of a sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// It shows a picture.
    pub shows: bool,
    /// All that it is made of is there, as far as its first and last bits tell.
    pub sound: bool,
    /// It needs nothing before it: a [`Run`] can begin here.
    pub begins: bool,
}

/// A picture as it is made.
#[derive(Clone, Debug, Default)]
struct Frame {
    planes: Vec<Vec<u16>>,
    /// Of each slice what its contexts have learnt, for the next picture.
    memories: Vec<Vec<Memory>>,
    is_whole: bool,
}

struct Known {
    all: Vec<Entry>,
}

struct Entry {
    said: Said,
    /// The last before it that shows a picture: it goes on from that, if it does not begin anew.
    before: Option<usize>,
    /// Which of the setups it goes by.
    way: usize,
    pixels: u64,
}

impl Film for Known {
    fn uses(&self, number: usize) -> impl Iterator<Item = Option<usize>> {
        let own = self.all.get(number).filter(|own| !own.said.begins);
        own.and_then(|own| own.before).into_iter().map(Some)
    }

    fn pixels(&self, number: usize) -> Option<u64> {
        self.all.get(number).filter(|own| own.said.shows).map(|own| own.pixels)
    }
}

/// A film, or a part of one, whose pictures can be had in any order.
pub struct Run {
    limits: Limits,
    size: (u32, u32),
    /// Whether the film describes itself; if not, its pictures do that begin anew.
    is_described: bool,
    threads: usize,
    work: u64,
    setups: Vec<Setup>,
    known: Known,
    reel: Reel<Frame>,
}

impl std::fmt::Debug for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Run").field("samples", &self.known.all.len()).finish_non_exhaustive()
    }
}

/// What is still to be decoded for a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needs {
    /// Frames whose samples are to be made, the picture's own among them.
    pub frames: usize,
    /// The pixels that they have together.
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

/// A slice that is to be read.
struct Job<'a> {
    /// Its number in the picture: the one of the same number goes on from it in the next.
    number: usize,
    reader: Reader<'a>,
    place: Place,
    planes: Vec<Vec<u16>>,
    is_whole: bool,
    /// What went wrong that has to do with this program and not with the film.
    failed: Option<Error>,
}

/// A slice as it is stored: its bytes, and those with what is at their end.
type Stored<'a> = (&'a [u8], &'a [u8]);

/// The slices of a picture (4.9).
fn cut<'a>(setup: &Setup, data: &'a [u8]) -> Result<Vec<Stored<'a>>, Error> {
    /// What is wrong wherever a length does not fit.
    const UNFIT: Error = Error::Corrupt("slices that do not fit into the picture");
    let room = |_e| Error::OutOfMemory;
    let mut all = Vec::new();
    if setup.version < 3 {
        all.try_reserve_exact(1).map_err(room)?;
        all.push((data, &[][..]));
        return Ok(all);
    }
    // (How long it is, in three bytes; and one that tells of errors that were mended, and the sum.)
    let more = if setup.has_sums { 5usize } else { 0 };
    let most = size(setup.slices.0.saturating_mul(setup.slices.1));
    let mut rest = data;
    while !rest.is_empty() && all.len() < most {
        let end = rest.len().checked_sub(more).ok_or(UNFIT)?;
        let own = rest.get(..end).and_then(<[u8]>::split_last_chunk::<3>);
        let (own, [a, b, c]) = own.ok_or(UNFIT)?;
        let long = size(u32::from_be_bytes([0, *a, *b, *c]));
        let from = own.len().checked_sub(long).ok_or(UNFIT)?;
        all.try_reserve(1).map_err(room)?;
        all.push((own.get(from..).unwrap_or_default(), rest.get(from..).unwrap_or_default()));
        rest = rest.get(..from).unwrap_or_default();
    }
    all.reverse();
    if rest.is_empty() { Ok(all) } else { Err(UNFIT) }
}

/// The head of a slice (4.6): where it is, and which tables each kind of plane has.
fn head(setup: &Setup, coder: &mut Coder<'_>) -> Option<(Place, [usize; 3])> {
    let Info { width, height, .. } = setup.info;
    if setup.version < 3 {
        let place = Place { x: 0, y: 0, width: size(width), height: size(height) };
        return Some((place, [0; 3]));
    }
    let mut states = FRESH;
    let mut read = || coder.count(&mut states, &setup.steps);
    let (x, y) = (read()?, read()?);
    let (wide, high) = (read()?.checked_add(1)?, read()?.checked_add(1)?);
    let mut sets = [0; 3];
    for to in sets.iter_mut().take(setup.kinds()) {
        *to = size(read()?);
    }
    // (Of what order its lines are, and how wide a pixel is, films tell in other places.)
    for _ in 0..3 {
        let _own = read()?;
    }
    let part = |from: u32, count: u32, all: u32, side: u32| {
        let end = from.checked_add(count).filter(|own| *own <= all)?;
        let place = |own: u32| {
            let own = u64::from(own).saturating_mul(side.into()).checked_div(all.into())?;
            usize::try_from(own).ok()
        };
        let (from, end) = (place(from)?, place(end)?);
        Some((from, end.checked_sub(from)?))
    };
    let (x, width) = part(x, wide, setup.slices.0, width)?;
    let (y, height) = part(y, high, setup.slices.1, height)?;
    Some((Place { x, y, width, height }, sets))
}

impl Run {
    /// Of a film with pictures of this size, by its description if it has one ("Configuration Record", 4.3: what follows Windows' description in `strf`, `glbl` in
    /// MP4, `CodecPrivate` in Matroska).
    ///
    /// # Errors
    /// What is wrong with the description, or not known here; [`Error::TooLarge`] and [`Error::OutOfMemory`].
    pub fn new(
        limits: Limits,
        size: (u32, u32),
        description: Option<&[u8]>,
    ) -> Result<Self, Error> {
        let mut setups = Vec::new();
        setups.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        if let Some(own) = description {
            let work = bytes(own.len());
            spend(&mut 0, limits, work)?;
            let setup = Setup::of_film(own, size, limits)?;
            memory(&setup, limits)?;
            setups.push(setup);
        }
        Ok(Self {
            limits,
            size,
            is_described: description.is_some(),
            threads: 1,
            work: 0,
            setups,
            known: Known { all: Vec::new() },
            reel: Reel::default(),
        })
    }

    /// Reads slices of a picture on so many threads, as far as it has so many.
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
        self.known.all.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.known.all.is_empty()
    }

    /// Reads the beginning of the next sample and how it is cut, and says what it is.
    ///
    /// # Errors
    /// Why it cannot be read. [`Run::len`] says whether the sample counts all the same.
    pub fn push(&mut self, data: &[u8]) -> Result<Said, Error> {
        self.work = 0;
        if self.known.all.len() >= PICTURES {
            return Err(Error::Unsupported("films of so many pictures"));
        }
        self.known.all.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let read = self.look(data);
        let before = match self.known.all.last() {
            Some(own) if !own.said.shows => own.before,
            _ => self.known.all.len().checked_sub(1),
        };
        let last = before.and_then(|own| self.known.all.get(own));
        let mut own = Entry { said: Said::default(), before, way: 0, pixels: 0 };
        if let Ok((begins, way, is_cut)) = read
            && !data.is_empty()
        {
            let is_sound = begins || last.is_some_and(|own| own.said.sound);
            // (Without one before it that it can go on from, it shows nothing.)
            let way = way.filter(|_| begins).or(last.map(|own| own.way));
            if let Some((way, setup)) = way.and_then(|way| Some((way, self.setups.get(way)?))) {
                own.said = Said { shows: true, sound: is_cut && is_sound, begins };
                own.way = way;
                own.pixels = room(setup);
            }
        }
        let said = own.said;
        self.known.all.push(own);
        read.map(|_| said)
    }

    /// Whether a sample begins anew, which setup it goes by if it is known, and whether its slices fit.
    fn look(&mut self, data: &[u8]) -> Result<(bool, Option<usize>, bool), Error> {
        spend(&mut self.work, self.limits, SLICE_WORK)?;

        let mut coder = Coder::new(data);
        let begins = coder.bit(&mut 128, &Steps::usual());
        let mut way = None;
        if self.is_described {
            way = Some(0);
        } else if begins {
            spend(&mut self.work, self.limits, bytes(data.len().min(4096)))?;
            let setup = Setup::read(&mut coder, self.size, false, self.limits)?;
            memory(&setup, self.limits)?;
            way = self.setups.iter().position(|own| *own == setup);
            if way.is_none() {
                self.setups.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
                way = Some(self.setups.len());
                self.setups.push(setup);
            }
        }
        let is_cut = match way.and_then(|way| self.setups.get(way)) {
            Some(setup) => match cut(setup, data) {
                Err(Error::OutOfMemory) => return Err(Error::OutOfMemory),
                own => own.is_ok_and(|own| !own.is_empty()),
            },
            None => true,
        };
        Ok((begins, way, is_cut))
    }

    /// What was said of a sample.
    #[must_use]
    pub fn said(&self, sample: usize) -> Said {
        self.known.all.get(sample).map_or(Said::default(), |own| own.said)
    }

    /// What the picture of a sample is, if it shows any.
    #[must_use]
    pub fn info(&self, sample: usize) -> Option<Info> {
        let own = self.known.all.get(sample).filter(|own| own.said.shows)?;
        Some(self.setups.get(own.way)?.info)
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

    fn show<'d>(
        &mut self,
        sample: usize,
        data: &impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
        worth: Option<impl Fn(usize) -> u64>,
        each: &impl Fn(usize),
    ) -> Result<Option<Picture>, Error> {
        self.work = 0;
        let Some(info) = self.info(sample) else { return Ok(None) };
        let mut ranks = Worth::default();
        if let Some(worth) = worth {
            let paid = (&mut self.work, self.limits.max_work);
            let count = self.known.all.len();
            let next = (worth(count), count.checked_sub(1));
            ranks = self.reel.worth(&self.known, (count, worth), next, paid).map_err(of_reel)?;
        }
        self.decode(sample, data, stop, (&ranks, each))?;
        let Some(own) = self.reel.get(sample) else { return Err(MISSING) };
        let planes = own.planes.iter().map(Vec::as_slice);
        finish(info, planes, false, (own.is_whole, self.work), None).map(Some)
    }

    /// What is still to be decoded for the picture of a sample, if it shows any, as long as nothing that is held is let go of.
    /// Nothing is decoded, and no data is asked for: so a player can look for a picture that is quickly there.
    ///
    /// # Errors
    /// [`Error::WorkLimit`] and [`Error::OutOfMemory`]: it takes a little work for each frame before it, a few bytes too.
    pub fn needs(&self, sample: usize) -> Result<Option<Needs>, Error> {
        let Some(wanted) = self.known.all.get(sample).map(|_| sample) else { return Ok(None) };
        let paid = (&mut 0, self.limits.max_work);
        let plan = self.reel.plan(&self.known, wanted, paid).map_err(of_reel)?;
        Ok(Some(Needs { frames: plan.todo.len(), pixels: plan.pixels(&self.known) }))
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
        let paid = (&mut 0, self.limits.max_work);
        let count = self.known.all.len();
        let next = (worth(count), count.checked_sub(1));
        // (Without memory for that, by their last use.)
        let ranks = self.reel.worth(&self.known, (count, worth), next, paid);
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

    /// Decodes a picture, and before it all that is needed for it and is not held.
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
        let mut left = plan.todo.len();
        for &number in &plan.todo {
            each(left);
            left = left.saturating_sub(1);
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            let own = data(number);
            let way = self.known.all.get(number).map_or(0, |own| own.way);
            let cost = self.setups.get(way).map_or(0, |setup| cost(setup, own));
            spend(&mut self.work, self.limits, cost)?;
            let frame = self.make(number, own, spare.take().unwrap_or_default(), stop)?;
            spare = self.room(number, &plan, worth)?;
            self.reel.put(&self.known, number, frame);
        }
        Ok(())
    }

    /// Makes a picture. Of what is damaged there is as much as could be read, and the rest is 0.
    fn make(
        &self,
        number: usize,
        data: &[u8],
        spare: Frame,
        stop: &AtomicBool,
    ) -> Result<Frame, Error> {
        let known = self.known.all.get(number).ok_or(MISSING)?;
        let setup = self.setups.get(known.way).ok_or(MISSING)?;
        let before = if known.said.begins {
            None
        } else {
            Some(known.before.and_then(|own| self.reel.get(own)).ok_or(MISSING)?)
        };
        let mut own = Frame { is_whole: before.is_none_or(|own| own.is_whole), ..Frame::default() };
        let mut old = spare.planes;
        own.planes.try_reserve_exact(setup.info.planes()).map_err(|_e| Error::OutOfMemory)?;
        for plane in 0..setup.info.planes() {
            let (width, height) = setup.info.side(plane);
            let mut to = old.pop().unwrap_or_default();
            to.clear();
            let count = width.saturating_mul(height);
            to.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
            to.resize(count, 0);
            own.planes.push(to);
        }
        let slices = match cut(setup, data) {
            Err(Error::OutOfMemory) => return Err(Error::OutOfMemory),
            own => own.unwrap_or_default(),
        };
        let keeps = !setup.is_alone;
        if keeps {
            own.memories.try_reserve_exact(slices.len()).map_err(|_e| Error::OutOfMemory)?;
            own.memories.resize_with(slices.len(), Vec::new);
        }
        let mut jobs = Vec::new();
        jobs.try_reserve_exact(slices.len()).map_err(|_e| Error::OutOfMemory)?;
        // (No slice is over another. So all of the picture is there when they have as many pixels as it.)
        let mut left = size(setup.info.width).saturating_mul(size(setup.info.height));
        for (at, (data, whole)) in (0..usize::MAX).zip(slices) {
            let memories = before.and_then(|own| own.memories.get(at)).map(Vec::as_slice);
            let is_sound = !setup.has_sums || crc::sum(whole) == 0;
            own.is_whole &= is_sound;
            let job = begin(setup, (at, data), (before.is_some(), memories.unwrap_or_default()))?;
            let area = |own: &Job<'_>| own.place.width.saturating_mul(own.place.height);
            let Some((job, less)) = job.and_then(|own| {
                let less = left.checked_sub(area(&own))?;
                let is_free = !jobs.iter().any(|other: &Job<'_>| own.place.is_over(other.place));
                is_free.then_some((own, less))
            }) else {
                own.is_whole = false;
                continue;
            };
            left = less;
            jobs.push(job);
        }
        own.is_whole &= left == 0;
        self.read(&mut jobs, stop)?;
        for job in jobs {
            if let Some(failed) = job.failed {
                return Err(failed);
            }
            own.is_whole &= job.is_whole;
            for (at, (to, from)) in (0..usize::MAX).zip(own.planes.iter_mut().zip(&job.planes)) {
                let place = job.place.of(setup, at);
                let wide = setup.info.side(at).0;
                let rows = to.chunks_exact_mut(wide.max(1)).skip(place.y);
                for (to, from) in rows.zip(from.chunks_exact(place.width.max(1))) {
                    let to = to.iter_mut().skip(place.x);
                    to.zip(from).for_each(|(to, from)| *to = *from);
                }
            }
            // (There is none where nothing goes on.)
            if let Some(to) = own.memories.get_mut(job.number) {
                *to = job.reader.memories;
            }
        }
        Ok(own)
    }

    /// Reads slices, on as many threads as were asked for.
    fn read(&self, jobs: &mut [Job<'_>], stop: &AtomicBool) -> Result<(), Error> {
        let count = self.threads.min(jobs.len()).max(1);
        // (Each thread takes the next that nobody has: so none waits long for another.)
        let next = Mutex::new(jobs.iter_mut());
        let one = |_own: &mut ()| {
            loop {
                let own = next.lock().unwrap_or_else(PoisonError::into_inner).next();
                let Some(Job { reader, place, planes, is_whole, failed, .. }) = own else { return };
                match reader.read(*place, planes, stop) {
                    Ok(own) => *is_whole = own,
                    Err(own) => *failed = Some(own),
                }
            }
        };
        let mut threads = many(count, ())?;
        parallel::run(&mut threads, one);
        // (Where there was no room for threads, not even this one has begun.)
        one(&mut ());
        Ok(())
    }

    /// Makes room for a picture: memory that is there for another, if any is.
    fn room(&mut self, number: usize, plan: &Plan, worth: &Worth) -> Result<Option<Frame>, Error> {
        let most = self.limits.max_pixels;
        match self.reel.make_room(&self.known, (number, plan), most, worth) {
            Err(paranoid_reel::Error::Full) => {
                let (width, height) = self.size;
                Err(Error::TooLarge { width, height })
            }
            own => own.map_err(of_reel),
        }
    }
}

/// Makes a slice ready to be read. None, if its head is damaged, or does not fit to that of the picture before.
fn begin<'a>(
    setup: &'a Setup,
    (number, data): (usize, &'a [u8]),
    (goes_on, before): (bool, &[Memory]),
) -> Result<Option<Job<'a>>, Error> {
    let mut coder = Coder::new(data);
    if number == 0 {
        // (What was read of the picture already comes before it.)
        let begins = coder.bit(&mut 128, &Steps::usual());
        if begins && setup.version < 3 {
            let limits = Limits { max_side: u32::MAX, max_pixels: u64::MAX, max_work: u64::MAX };
            let _known =
                Setup::read(&mut coder, (setup.info.width, setup.info.height), false, limits)?;
        }
    }
    let Some((place, sets)) = head(setup, &mut coder) else { return Ok(None) };
    let mut memories = Vec::new();
    memories.try_reserve_exact(setup.kinds()).map_err(|_e| Error::OutOfMemory)?;
    for (kind, set) in (0..usize::MAX).zip(sets).take(setup.kinds()) {
        let mut own = Memory::default();
        if goes_on {
            let Some(from) = before.get(kind).filter(|own| own.is_for(set)) else {
                return Ok(None);
            };
            own.copy(from)?;
        } else if set < setup.sets.len() {
            own.fresh(setup, set)?;
        } else {
            return Ok(None);
        }
        memories.push(own);
    }
    let source = if setup.store == Store::Range {
        Source::Range(coder)
    } else {
        if setup.version >= 3 {
            // (It says that the numbers end here: 3.8.1.1.1.)
            let _end = coder.bit(&mut 129, &setup.steps);
        }
        let from = coder.read().saturating_sub(1);
        Source::Rice(Bits::new(data.get(from..).unwrap_or_default()))
    };
    let mut planes = Vec::new();
    planes.try_reserve_exact(setup.info.planes()).map_err(|_e| Error::OutOfMemory)?;
    for plane in 0..setup.info.planes() {
        let own = place.of(setup, plane);
        planes.push(many(own.width.saturating_mul(own.height), 0)?);
    }
    let reader = Reader::new(source, setup, memories);
    Ok(Some(Job { number, reader, place, planes, is_whole: false, failed: None }))
}

/// How many contexts all slices of a picture have.
fn contexts(setup: &Setup) -> u64 {
    let slices = u64::from(setup.slices.0).saturating_mul(setup.slices.1.into());
    let most = setup.sets.iter().map(|own| own.contexts).max().unwrap_or(0);
    slices.saturating_mul(wide(setup.kinds())).saturating_mul(wide(most))
}

/// The memory that a picture takes, in pixels of four bytes: its samples, and what its contexts know.
fn room(setup: &Setup) -> u64 {
    let known = if setup.is_alone { 0 } else { contexts(setup).saturating_mul(8) };
    known.saturating_add(setup.info.samples().div_ceil(2))
}

/// Whether two pictures can be held: one, and the one before it.
fn memory(setup: &Setup, limits: Limits) -> Result<(), Error> {
    let Info { width, height, .. } = setup.info;
    if contexts(setup).saturating_mul(8) > limits.max_pixels || room(setup) > limits.max_pixels {
        return Err(Error::TooLarge { width, height });
    }
    Ok(())
}

/// How much work a picture is.
fn cost(setup: &Setup, data: &[u8]) -> u64 {
    let each = u64::from(setup.info.depth).saturating_mul(BIT_WORK).saturating_add(SAMPLE_WORK);
    let slices = u64::from(setup.slices.0).saturating_mul(setup.slices.1.into());
    let samples = setup.info.samples().saturating_mul(each);
    let known = contexts(setup).saturating_mul(CONTEXT_WORK);
    let more = slices.saturating_mul(SLICE_WORK).saturating_add(bytes(data.len()));
    samples.saturating_add(known).saturating_add(more)
}
