//! Pictures of a film in any order: which frames each is made of is known from their headers, before any is decoded.

use crate::frame::{Frame, Planes, Shape};
use crate::header::{Header, KEPT, SETS, State, USED};
use crate::make::Whole;
use crate::read::{Drawn, Left, Source, read};
use crate::{
    BYTE_WORK, Error, FRAME_WORK, Layer, Limits, Picture, READ_WORK, SAMPLE_WORK, Samples, bytes,
    header, rows, spend,
};
use paranoid_reel::{Film, Plan, Reel, Worth};
use std::sync::atomic::{AtomicBool, Ordering};

/// The most frames whose headers are held, each of some 500 bytes: 4 hours and a half at 60 a second.
const FRAMES: usize = 1 << 20;
/// What a frame leaves besides its samples is counted as so many times fewer pixels: about 14 bytes for each 64 of them, which have 96.
const LEFT_PIXELS: u64 = 8;
/// How the last byte of a sample with several frames begins, and what these three bits are (Annex B).
const SEVERAL: u8 = 0b110;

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
    /// Which sample it is in, and where in that.
    sample: usize,
    from: usize,
    to: usize,
    /// The first sample that shows it.
    shown: Option<usize>,
    /// The frames that it is made of.
    uses: [Option<usize>; USED],
    /// Those that left what it is read with: probabilities, vectors, and which part each block is of.
    probs: Option<usize>,
    old: Option<usize>,
    parts: Option<usize>,
    /// The one before it was made of no others, and all began with it.
    is_first: bool,
    /// Something was lost before it, so that it may be made of what it should not.
    doubt: bool,
}

/// All frames whose headers were read. Each is two of the film's: what it leaves once it is read (an even number), and its samples.
#[derive(Default)]
struct Known {
    frames: Vec<Entry>,
}

/// The number of what a frame leaves once it is read, and that of its samples.
fn left_of(frame: usize) -> usize {
    frame.saturating_mul(2)
}

/// See [`left_of`].
fn samples_of(frame: usize) -> usize {
    frame.saturating_mul(2).saturating_add(1)
}

impl Film for Known {
    fn uses(&self, number: usize) -> impl Iterator<Item = Option<usize>> {
        let own = self.frames.get(number / 2);
        let read = own.into_iter().flat_map(|own| [own.probs, own.old, own.parts]).flatten();
        let made = own.filter(|_| number & 1 == 1).into_iter().flat_map(|own| own.uses).flatten();
        read.map(|own| Some(left_of(own))).chain(made.map(|own| Some(samples_of(own))))
    }

    fn pixels(&self, number: usize) -> Option<u64> {
        let all = self.frames.get(number / 2).map(Entry::pixels)?;
        Some(if number & 1 == 1 { all } else { (all / LEFT_PIXELS).max(1) })
    }
}

impl Entry {
    fn shape(&self) -> Shape {
        Shape { format: self.head.format, size: (self.head.width, self.head.height) }
    }

    fn pixels(&self) -> u64 {
        self.shape().pixels()
    }

    fn data<'d>(&self, sample: &'d [u8]) -> &'d [u8] {
        let own = sample.get(self.from..).unwrap_or_default();
        own.get(..self.to.saturating_sub(self.from)).unwrap_or(own)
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
#[expect(clippy::large_enum_variant, reason = "a `Box` ends the program where there is no memory")]
enum Item {
    Left(Left),
    Frame(Frame),
}

/// A film, or a part of one, whose pictures can be had in any order.
pub struct Run {
    limits: Limits,
    work: u64,
    state: State,
    /// Which frame is in each of the eight places, and whether it may not be the right one.
    places: [Option<usize>; KEPT],
    doubt: [bool; KEPT],
    /// Which frame left each set of probabilities, and which last said what part each block is of; none, if they are as at the beginning.
    sets: [Option<usize>; SETS],
    parts: Option<usize>,
    /// Something was lost, so that these may not be right.
    lost: bool,
    last: Option<usize>,
    known: Known,
    reel: Reel<Item>,
    threads: usize,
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
    /// The pixels that they have together; and an eighth of those of each frame that is only read.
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

/// Where the frames of a sample are in it (Annex B).
fn frames(data: &[u8]) -> impl Iterator<Item = (usize, usize)> {
    let mut sizes = [data.len(), 0, 0, 0, 0, 0, 0, 0];
    let last = data.last().copied().unwrap_or(0);
    if last.wrapping_shr(5) == SEVERAL {
        let count = usize::from(last & 7).saturating_add(1);
        let long = usize::from(last.wrapping_shr(3) & 3).saturating_add(1);
        let index = count.saturating_mul(long).saturating_add(2);
        let own = data.len().checked_sub(index).and_then(|from| data.get(from..));
        if let Some((first, all)) = own.and_then(<[u8]>::split_first)
            && *first == last
        {
            sizes = [0; 8];
            for (to, own) in sizes.iter_mut().zip(all.chunks_exact(long)).take(count) {
                *to = own.iter().rev().fold(0, |all, own| all << 8 | usize::from(*own));
            }
        }
    }
    let mut at = 0usize;
    sizes.into_iter().filter_map(move |size| {
        let from = at;
        at = at.saturating_add(size);
        (size > 0).then_some((from, at))
    })
}

impl Run {
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            work: 0,
            state: State::default(),
            places: [None; KEPT],
            doubt: [false; KEPT],
            sets: [None; SETS],
            parts: None,
            lost: false,
            last: None,
            known: Known::default(),
            reel: Reel::default(),
            threads: 1,
            samples: Vec::new(),
        }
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
    /// As [`Error`] says. The sample counts all the same, and those after it can still be read; but for [`Error::OutOfMemory`],
    /// after which [`Run::len`] says whether it does.
    pub fn push(&mut self, data: &[u8]) -> Result<Said, Error> {
        self.work = 0;
        self.samples.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let mut shown = None;
        let mut begins = false;
        let mut read = spend(&mut self.work, self.limits, bytes(data));
        if read.is_ok() {
            for (from, to) in frames(data) {
                read = self.one(data, (from, to), &mut shown, &mut begins);
                if read.is_err() {
                    break;
                }
            }
        }
        if read.is_err() || data.is_empty() {
            // (What was to take the place of a frame may not have.)
            self.doubt = [true; KEPT];
            self.lost = true;
        }
        let entry = shown.and_then(|at| self.known.frames.get_mut(at));
        let mut said = Said { shows: shown.is_some(), sound: false, begins };
        if let Some(entry) = entry {
            entry.shown = entry.shown.or(Some(self.samples.len()));
            said.sound = !entry.doubt;
        }
        self.samples.push((said, shown));
        // (What there is already is better than nothing.)
        if said.shows { Ok(said) } else { read.map(|()| said) }
    }

    /// Reads the header of one frame of a sample.
    fn one(
        &mut self,
        data: &[u8],
        (from, to): (usize, usize),
        shown: &mut Option<usize>,
        begins: &mut bool,
    ) -> Result<(), Error> {
        let own = data.get(from..).unwrap_or_default();
        let own = own.get(..to.saturating_sub(from)).unwrap_or(own);
        let head = match self.state.read(own, self.limits)? {
            header::Said::Again(which) => {
                let own = self.places.get(which).copied().flatten().ok_or(MISSING)?;
                *shown = Some(own);
                return Ok(());
            }
            header::Said::Frame(head) => head,
        };
        let number = self.known.frames.len();
        if number >= FRAMES {
            return Err(Error::Unsupported("films of so many frames"));
        }
        self.known.frames.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let before = self.last.and_then(|own| self.known.frames.get(own));
        let is_same = before.is_some_and(|own| own.shape().size == (head.width, head.height));
        if head.intra || head.sound || !is_same {
            self.parts = None;
        }
        if head.key || head.sound {
            self.lost = false;
        }
        for (set, i) in self.sets.iter_mut().zip(0u32..) {
            if head.fresh.wrapping_shr(i) & 1 == 1 {
                *set = None;
            }
        }
        let place = |which: usize| self.places.get(which).copied().flatten();
        let uses = if head.intra { [None; USED] } else { head.uses.map(place) };
        let of_places = !head.intra
            && head.uses.iter().any(|own| self.doubt.get(*own).copied().unwrap_or(true));
        let has_segments = head.segments.is_some();
        let entry = Entry {
            sample: self.samples.len(),
            from,
            to,
            shown: None,
            uses,
            probs: self.sets.get(head.set).copied().flatten(),
            old: self.last.filter(|_| head.old_vectors),
            parts: self.parts.filter(|_| has_segments),
            is_first: before.is_some_and(|own| own.head.key),
            doubt: self.lost || of_places,
            head,
        };
        let doubt = [entry.uses, [entry.probs, entry.old, entry.parts]];
        let doubt = doubt.as_flattened().iter().flatten();
        let mut doubt = doubt.filter_map(|own| self.known.frames.get(*own));
        let doubt = entry.doubt || doubt.any(|own| own.doubt);
        let head = &entry.head;
        for ((slot, lost), i) in self.places.iter_mut().zip(&mut self.doubt).zip(0u32..) {
            if head.takes.wrapping_shr(i) & 1 == 1 {
                (*slot, *lost) = (Some(number), false);
            }
        }
        if let Some(set) = self.sets.get_mut(head.set).filter(|_| head.keeps) {
            *set = Some(number);
        }
        if has_segments && head.told.is_some() {
            self.parts = Some(number);
        }
        self.last = Some(number);
        if head.shown {
            *begins |= head.key && shown.is_none();
            *shown = Some(number);
        }
        self.known.frames.push(Entry { doubt, ..entry });
        Ok(())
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
        let Some(frame) = self.samples.get(sample).and_then(|own| own.1) else { return Ok(None) };
        let wanted = samples_of(frame);
        let mut ranks = Worth::default();
        if let Some(worth) = worth {
            let paid = (&mut self.work, self.limits.max_work);
            let own = |own| worth(self.known.sample(own));
            let count = self.known.frames.len().saturating_mul(2);
            ranks = self.reel.worth(&self.known, (count, own), paid).map_err(of_reel)?;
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
        let mut own = shown(own, entry.head.render)?;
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
        let paid = (&mut 0, self.limits.max_work);
        let count = self.known.frames.len().saturating_mul(2);
        // (Without memory for that, by their last use.)
        let ranks = self.reel.worth(&self.known, (count, own), paid);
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
        let mut ready: Option<(usize, bool, Drawn)> = None;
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
            if own.is_none() {
                let entry = self.known.entry(number)?;
                let long = u64::try_from(entry.data(sample).len()).unwrap_or(u64::MAX);
                let cost = entry.pixels().saturating_mul(READ_WORK);
                let cost =
                    cost.saturating_add(long.saturating_mul(BYTE_WORK)).saturating_add(FRAME_WORK);
                spend(&mut self.work, self.limits, cost)?;
            }
            if !makes {
                let keep = rest.get(1) == Some(&samples_of(number / 2));
                let (left, drawn) = self.read(number / 2, sample, keep, stop)?;
                ready = keep.then_some((number / 2, left.is_whole, drawn));
                self.reel.put(&self.known, number, Item::Left(left));
                continue;
            }
            let cost = self.known.entry(number)?.pixels().saturating_mul(SAMPLE_WORK);
            spend(&mut self.work, self.limits, cost)?;
            let (is_whole, drawn) = if let Some((_, is_whole, drawn)) = own {
                (is_whole, drawn)
            } else {
                let (left, drawn) = self.read(number / 2, sample, true, stop)?;
                (left.is_whole, drawn)
            };
            let own = self.make(number / 2, (is_whole, &drawn), spare.take(), stop)?;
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
                let (width, height) = self.known.entry(number)?.shape().size;
                Err(Error::TooLarge { width, height })
            }
            Err(own) => Err(of_reel(own)),
        }
    }

    fn left(&self, frame: Option<usize>) -> Option<&Left> {
        match self.reel.get(left_of(frame?)) {
            Some(Item::Left(own)) => Some(own),
            _ => None,
        }
    }

    fn read(
        &self,
        frame: usize,
        sample: &[u8],
        keep: bool,
        stop: &AtomicBool,
    ) -> Result<(Left, Drawn), Error> {
        let entry = self.known.frames.get(frame).ok_or(MISSING)?;
        let used = [entry.probs, entry.old, entry.parts];
        let [probs, old, parts] = used.map(|own| self.left(own));
        let own = Source {
            data: entry.data(sample),
            head: &entry.head,
            shape: entry.shape(),
            probs: probs.and_then(|own| own.probs.as_ref()),
            old: old.map(|own| &own.old),
            parts: parts.and_then(|own| own.parts.as_ref()),
            is_first: entry.is_first,
            keep,
            threads: self.threads,
            stop,
        };
        let mut own = read(&own)?;
        // (What is read with something that is not whole is not either.)
        for (used, left) in used.iter().zip([probs, old, parts]) {
            own.0.is_whole &= used.is_none() || left.is_some_and(|own| own.is_whole);
        }
        Ok(own)
    }

    /// Makes the samples of a frame that was read, of which all it is made of is held.
    fn make(
        &self,
        frame: usize,
        (is_read, drawn): (bool, &Drawn),
        spare: Option<Frame>,
        stop: &AtomicBool,
    ) -> Result<Frame, Error> {
        let entry = self.known.frames.get(frame).ok_or(MISSING)?;
        let shape = entry.shape();
        let frames = entry.uses.map(|own| match self.reel.get(samples_of(own?)) {
            Some(Item::Frame(own)) => Some(own),
            _ => None,
        });
        let is_there = frames.iter().all(Option::is_some) || entry.head.intra;
        let whole = Whole {
            head: &entry.head,
            shape,
            cells: &drawn.cells,
            columns: &drawn.columns,
            frames,
            is_all: is_read && is_there,
            stop,
        };
        let mut planes = match spare.filter(|own| own.shape.is_like(&shape)) {
            Some(own) => own.planes,
            None => Planes::new(&shape)?,
        };
        match &mut planes {
            Planes::Narrow(own) => rows::make(own, &whole, self.threads)?,
            Planes::Wide(own) => rows::make(own, &whole, self.threads)?,
        }
        let used = frames.iter().flatten().all(|own| own.is_whole);
        Ok(Frame { shape, planes, is_whole: is_read && is_there && used })
    }
}

/// How many frames there are whose samples are still to be made.
fn still(todo: &[usize]) -> usize {
    todo.iter().fold(0, |sum: usize, own| sum.saturating_add(own & 1))
}

/// What a frame shows.
fn shown(own: &Frame, render: (u32, u32)) -> Result<Picture, Error> {
    fn copy<T: Copy>(own: &[T]) -> Result<Vec<T>, Error> {
        let mut all = Vec::new();
        all.try_reserve_exact(own.len()).map_err(|_e| Error::OutOfMemory)?;
        all.extend_from_slice(own);
        Ok(all)
    }
    let shape = own.shape;
    let mut planes = Vec::new();
    planes.try_reserve_exact(3).map_err(|_e| Error::OutOfMemory)?;
    for number in 0..3 {
        let (width, height) = shape.plane(number);
        let samples = match &own.planes {
            Planes::Narrow(all) => Samples::Narrow(copy(all.get(number).ok_or(MISSING)?)?),
            Planes::Wide(all) => Samples::Wide(copy(all.get(number).ok_or(MISSING)?)?),
        };
        planes.push(Layer { width, height, samples });
    }
    let (width, height) = shape.size;
    let complete = own.is_whole;
    Ok(Picture { width, height, render, format: shape.format, planes, complete })
}
