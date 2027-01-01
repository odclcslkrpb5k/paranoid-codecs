//! Pictures that are being decoded, and threads that share the work: the same for every codec that reads a picture first and then makes it.
//!
//! Pictures lie in the order in which they are stored. Each is read first, by one thread at a time (or in pieces that do not need each other, one by
//! each thread), and then made, a row by each thread. Both can be
//! left after a row, and be gone on with later: so there is always something to do, and little to wait for when all have to stop. Rows are begun in
//! their order, those of a picture after all of the ones before it: so whatever a row waits for is done, or some thread is at it.
//!
//! Nothing here makes a thread: [`decode`] is given that of its caller, and whatever that has for others.

use crate::{Beside, Error, Film, Plan, Reel, Worth};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

/// How far one has come who reads a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Went {
    /// All is read.
    Ended,
    /// There is more.
    On,
    /// There is more, once the pictures that this one is made of are read as far as this row.
    Waits(u32),
    /// What comes next is in so many pieces, which do not need each other: there is more once all of them are read. See [`Craft::take`].
    Apart(u32),
}

/// How a codec does its work.
pub trait Craft: Film + Sync + Sized {
    /// A picture: whoever makes another of it may look at it while it is made, and has to wait there for what is not done.
    type Frame: Send + Sync;
    /// A picture that is being read, and what it is read from; and what was read of it.
    type Job: Send;
    type Told: Send + Sync;
    /// A piece of what is being read, with all that it takes to read it; `()` if there never are any.
    type Piece: Send;
    /// Memory that can be used again for reading a picture; and that a thread has for making rows.
    type Spare: Send + Default;
    type Makers: Send + Default;
    type Error: Copy + Send;

    const MISSING: Self::Error;
    const STOPPED: Self::Error;
    const WORK_LIMIT: Self::Error;
    const OUT_OF_MEMORY: Self::Error;

    /// Why there is no plan or no room for a picture.
    fn refused(&self, number: usize, own: Error) -> Self::Error;
    /// Which samples a picture is in: two, if each has a field of it. And how much work it is if they have so many bytes together.
    fn samples(&self, number: usize) -> [Option<usize>; 2];
    fn cost(&self, number: usize, bytes: usize) -> u64;
    /// The same where the picture of the number before it is decoded just before, for a codec that gives a picture two numbers: what of it others
    /// need most often, and all of it. The second goes on from what the first had then.
    fn cost_after(&self, number: usize, bytes: usize) -> u64 {
        self.cost(number, bytes)
    }
    /// How many pictures there are to decode, for whoever is told: none if nothing is said of the first of these.
    #[must_use]
    fn count(todo: &[usize]) -> Option<usize> {
        Some(todo.len())
    }

    /// A picture that is still to be made, in the memory of another if that will do.
    ///
    /// # Errors
    /// There is no memory for it.
    fn frame(&self, number: usize, gone: Option<Self::Frame>) -> Result<Self::Frame, Self::Error>;
    /// Whether the memory of one may do for a picture: if not it is there for another.
    fn is_of_use(&self, _number: usize, _gone: &Self::Frame) -> bool {
        true
    }
    /// Gets ready to read one: it is of these samples.
    ///
    /// # Errors
    /// Why it can't be read at all.
    fn begin(
        &self,
        slot: &Slot<Self>,
        data: Data<'_>,
        spare: Self::Spare,
    ) -> Result<Self::Job, Self::Error>;
    /// Reads on, about a row, or until `is_over`.
    ///
    /// # Errors
    /// Why there is no picture. (What is only damaged is no error.)
    fn read(
        &self,
        slot: &Slot<Self>,
        job: &mut Self::Job,
        is_over: &dyn Fn() -> bool,
    ) -> Result<Went, Self::Error>;
    /// Takes a piece out, after [`Went::Apart`], to read it apart from the others.
    #[must_use]
    fn take(_: &mut Self::Job, _: u32) -> Option<Self::Piece> {
        None
    }
    /// Reads on in a piece, about a row, or until `is_over`: whether that is all of it.
    ///
    /// # Errors
    /// As [`Self::read`].
    fn piece(
        &self,
        _: &Slot<Self>,
        _: &mut Self::Piece,
        _: &dyn Fn() -> bool,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }
    /// Puts a piece back, whether all of it is read or not.
    fn give(_: &mut Self::Job, _: u32, _: Self::Piece) {}
    /// Whether a picture is read as far as a row, for others that wait for that.
    fn is_read(frame: &Self::Frame, row: u32) -> bool;
    /// What came of it, once all is read.
    ///
    /// # Errors
    /// As [`Self::read`].
    fn told(&self, slot: &Slot<Self>, job: Self::Job) -> Result<Self::Told, Self::Error>;
    fn rows(told: &Self::Told) -> u32;
    /// Makes a row. That is not left before it is done, as others wait for it.
    ///
    /// # Errors
    /// Why it can't be made. (What others wait for has to be there all the same.)
    fn make(
        &self,
        own: (&Slot<Self>, &Self::Told),
        row: u32,
        makers: &mut Self::Makers,
    ) -> Result<(), Self::Error>;
    /// Says of a picture that is made whether it is whole, if all is that it is made of; and gives back the memory it was read with.
    fn end(frame: &Self::Frame, told: Option<Self::Told>, is_whole: bool) -> Option<Self::Spare>;
    /// What was said then; none if that is still to come.
    fn is_whole(frame: &Self::Frame) -> Option<bool>;
    /// The next number will not go on from this picture, or has done so: what is only there for that can go. See [`Self::cost_after`].
    fn alone(_: &Self::Frame) {}
}

/// The samples of a picture: see [`Craft::samples`]. (Of one that is not there it is as if nothing was in it.)
pub type Data<'a> = [Option<&'a [u8]>; 2];

/// The samples of a picture, and how much work it is.
fn stored<'d, C: Craft>(
    craft: &C,
    (number, is_after): (usize, bool),
    data: &impl Fn(usize) -> &'d [u8],
) -> (Data<'d>, u64) {
    let own = craft.samples(number).map(|own| own.map(data));
    let bytes = own.iter().flatten().fold(0usize, |sum, own| sum.saturating_add(own.len()));
    let cost = if is_after { craft.cost_after(number, bytes) } else { craft.cost(number, bytes) };
    (own, cost)
}

/// The pictures that one is made of, by their numbers.
type Uses<C> = Vec<(usize, Arc<<C as Craft>::Frame>)>;

/// One that several have. Std ends the program where there is no memory for that: so as much is tried first, and given back. Another thread may
/// take it meanwhile, which makes such an end unlikely, and not impossible.
///
/// # Errors
/// There is no memory for it.
pub fn shared<T>(own: T) -> Result<Arc<T>, Error> {
    let mut trial = Vec::<T>::new();
    // (Itself, and besides it two counts, which are less than any that is shared here.)
    trial.try_reserve_exact(2).map_err(|_e| Error::OutOfMemory)?;
    // Seen from outside, or the compiler may leave out an allocation nothing uses.
    std::hint::black_box(&mut trial);
    drop(trial);
    Ok(Arc::new(own))
}

/// A picture that is being decoded: what threads share of it.
pub struct Slot<C: Craft> {
    pub number: usize,
    pub frame: Arc<C::Frame>,
    /// The pictures that it is made of.
    pub uses: Vec<(usize, Arc<C::Frame>)>,
    /// That of the next number is wanted too: see [`Craft::cost_after`].
    pub is_followed: bool,
    /// What is still to be read, until all is.
    job: Mutex<Option<C::Job>>,
    told: OnceLock<C::Told>,
}

/// One of these, and how far it is.
struct Place<C: Craft> {
    slot: Arc<Slot<C>>,
    /// How much work it is, and how many pixels it has.
    cost: u64,
    pixels: u64,
    /// It is still to be read, and no thread is at that.
    is_free: bool,
    /// It can only be read on once the picture that vectors are taken from is, as far as this row.
    waits: Option<u32>,
    /// The pieces that are still to be read and no thread is at; and how many threads are at others.
    apart: VecDeque<u32>,
    readers: u32,
    /// How many rows it has, once it is read; how many were begun, and how many are done.
    rows: Option<u32>,
    begun: u32,
    done: u32,
    failed: Option<C::Error>,
}

impl<C: Craft> Place<C> {
    /// `data` is what it is read from; `spare` is memory for it.
    fn new(
        craft: &C,
        (number, is_followed): (usize, bool),
        (data, cost, pixels): (Data<'_>, u64, u64),
        (frame, uses): (C::Frame, Uses<C>),
        spare: C::Spare,
    ) -> Result<Self, C::Error> {
        let frame = shared(frame).map_err(|_e| C::OUT_OF_MEMORY)?;
        let (job, told) = (Mutex::new(None), OnceLock::new());
        let mut slot = Slot { number, frame, uses, is_followed, job, told };
        slot.job = Mutex::new(Some(craft.begin(&slot, data, spare)?));
        Ok(Self {
            slot: shared(slot).map_err(|_e| C::OUT_OF_MEMORY)?,
            cost,
            pixels,
            is_free: true,
            waits: None,
            apart: VecDeque::new(),
            readers: 0,
            rows: None,
            begun: 0,
            done: 0,
            failed: None,
        })
    }

    fn is_done(&self) -> bool {
        self.rows == Some(self.done)
    }

    /// The picture and the memory that it was made with, once it is done; `is_whole` if all is there that it is made of.
    fn end(self, is_whole: bool) -> (Arc<C::Frame>, Option<C::Spare>) {
        let frame = Arc::clone(&self.slot.frame);
        let told = Arc::into_inner(self.slot).and_then(|own| own.told.into_inner());
        let spare = C::end(&frame, told, is_whole);
        (frame, spare)
    }

    /// Whether it can be read on now.
    fn can_read(&self) -> bool {
        if !self.apart.is_empty() {
            return true;
        }
        // (Which of them it waits for is not kept: each is before it, and will be read as far.)
        let mut uses = self.slot.uses.iter();
        self.is_free && self.waits.is_none_or(|row| uses.all(|own| C::is_read(&own.1, row)))
    }
}

/// What a thread does next.
enum Task<C: Craft> {
    Read(Arc<Slot<C>>),
    Piece(Arc<Slot<C>>, u32),
    Row(Arc<Slot<C>>, u32),
}

/// What came of it.
enum Came<E> {
    Read(Option<u32>),
    /// It is in so many pieces.
    Apart(u32),
    /// One of them, and whether that is all of it.
    Piece(u32, bool),
    Told(u32),
    Row,
    Failed(E),
}

impl<C: Craft> std::fmt::Debug for Slot<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Slot").field("number", &self.number).finish_non_exhaustive()
    }
}

/// Pictures that are being decoded, by their numbers, and how many threads are at them and how many have nothing to do.
pub struct Board<C: Craft> {
    places: VecDeque<Place<C>>,
    busy: usize,
    idle: usize,
}

impl<C: Craft> Default for Board<C> {
    fn default() -> Self {
        Self { places: VecDeque::new(), busy: 0, idle: 0 }
    }
}

impl<C: Craft> std::fmt::Debug for Board<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Board").field("places", &self.places.len()).finish_non_exhaustive()
    }
}

impl<C: Craft> Board<C> {
    /// The most useful thing to do. `ready` pictures should be read before their turn comes to be made.
    fn next(&mut self, ready: usize) -> Option<Task<C>> {
        let (mut read, mut row, mut count) = (None, None, 0usize);
        let mut is_first = true;
        for (at, own) in (0..usize::MAX).zip(&self.places) {
            if own.failed.is_some() {
                break;
            }
            let is_read = own.rows.is_some();
            if own.rows.is_some_and(|rows| own.begun >= rows) {
                continue;
            }
            if is_first && is_read {
                row = Some(at);
            }
            if read.is_none() && own.can_read() {
                read = Some((at, is_first));
            } else if is_read || !own.is_free {
                count = count.saturating_add(1);
            }
            is_first = false;
        }
        // (One that others wait for is read before all; one ahead of its time only as long as there are few.)
        let read = read.filter(|own| own.1 || row.is_none() || count < ready);
        let own = self.places.get_mut(read.map(|own| own.0).or(row)?)?;
        let slot = Arc::clone(&own.slot);
        self.busy = self.busy.saturating_add(1);
        if read.is_some() {
            if let Some(which) = own.apart.pop_front() {
                own.readers = own.readers.saturating_add(1);
                return Some(Task::Piece(slot, which));
            }
            (own.waits, own.is_free) = (None, false);
            return Some(Task::Read(slot));
        }
        own.begun = own.begun.saturating_add(1);
        Some(Task::Row(slot, own.begun.saturating_sub(1)))
    }

    /// How many pixels all have together.
    #[must_use]
    pub fn pixels(&self) -> u64 {
        self.places.iter().fold(0, |sum, own| sum.saturating_add(own.pixels))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    /// None stays.
    pub fn clear(&mut self) {
        self.places = VecDeque::new();
    }

    /// Only those stay that `is_wanted` says, and of these only such as can be done: none that failed, or that is made of what never will be there.
    pub fn keep(&mut self, is_wanted: impl Fn(usize) -> bool) {
        // (Each is made only of some before it.)
        let mut from = 0usize;
        while let Some(own) = self.places.get(from) {
            let is_there = |used: &(usize, Arc<C::Frame>)| {
                C::is_whole(&used.1).is_some()
                    || self
                        .places
                        .iter()
                        .take(from)
                        .any(|own| Arc::ptr_eq(&own.slot.frame, &used.1))
            };
            let number = own.slot.number;
            if own.failed.is_none() && is_wanted(number) && own.slot.uses.iter().all(is_there) {
                from = from.saturating_add(1);
            } else {
                let _gone = self.places.remove(from);
            }
        }
    }

    /// Puts one in its place among the others.
    fn put(&mut self, own: Place<C>) -> Result<(), C::Error> {
        self.places.try_reserve(1).map_err(|_e| C::OUT_OF_MEMORY)?;
        // (They are in order: it changes places with the first that comes after it, that one with the next, and so on.)
        let mut own = own;
        for other in &mut self.places {
            if other.slot.number > own.slot.number {
                std::mem::swap(other, &mut own);
            }
        }
        self.places.push_back(own);
        Ok(())
    }

    /// The first of all, if it is that one and is done.
    ///
    /// # Errors
    /// Why it never will be.
    fn take(&mut self, number: usize) -> Result<Option<Place<C>>, C::Error> {
        let Some(own) = self.places.front().filter(|own| own.slot.number == number) else {
            return Ok(None);
        };
        if let Some(why) = own.failed {
            return Err(why);
        }
        Ok(if own.is_done() { self.places.pop_front() } else { None })
    }

    fn tell(&mut self, number: usize, came: &Came<C::Error>) {
        self.busy = self.busy.saturating_sub(1);
        let Some(own) = self.places.iter_mut().find(|own| own.slot.number == number) else {
            return;
        };
        match *came {
            Came::Read(row) => {
                own.waits = row;
                own.is_free = true;
            }
            Came::Apart(count) => {
                if own.apart.try_reserve(usize::try_from(count).unwrap_or(usize::MAX)).is_ok() {
                    // (One by one: std's `extend` would add up how many there are to come, and check that.)
                    (0..count).for_each(|which| own.apart.push_back(which));
                    own.is_free = count == 0;
                } else {
                    own.failed = Some(C::OUT_OF_MEMORY);
                }
            }
            Came::Piece(which, is_all) => {
                own.readers = own.readers.saturating_sub(1);
                if !is_all {
                    back(&mut own.apart, which);
                }
                own.is_free = own.apart.is_empty() && own.readers == 0;
            }
            Came::Told(rows) => own.rows = Some(rows),
            Came::Row => own.done = own.done.saturating_add(1),
            Came::Failed(why) => own.failed = own.failed.or(Some(why)),
        }
    }
}

/// Puts a piece back where it belongs among those that wait: the first of them is read first, as one may wait for what those before it have.
fn back(all: &mut VecDeque<u32>, mut piece: u32) {
    // (It takes the place of the first that comes after it, that the next one's, and so on. No sort: std's may end the program.)
    for own in all.iter_mut() {
        if piece < *own {
            std::mem::swap(own, &mut piece);
        }
    }
    // (There is room, as it was among them.)
    all.push_back(piece);
}

/// Threads at the pictures of a board.
struct Crew<'a, C: Craft> {
    craft: &'a C,
    /// So many pictures should be read before their turn comes to be made.
    ready: usize,
    board: Mutex<Board<C>>,
    news: Condvar,
    /// All leave what they are at as soon as they can: because someone else says so, or as all is there that was wanted.
    stop: &'a AtomicBool,
    is_over: AtomicBool,
}

impl<C: Craft> Crew<'_, C> {
    fn lock(&self) -> MutexGuard<'_, Board<C>> {
        self.board.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_over(&self) -> bool {
        self.is_over.load(Ordering::Relaxed) || self.stop.load(Ordering::Relaxed)
    }

    /// Whoever waits is told that there may be something to do, or that all is over.
    fn call(&self, board: MutexGuard<'_, Board<C>>) {
        let is_any = board.idle > 0;
        drop(board);
        if is_any {
            self.news.notify_all();
        }
    }

    fn end(&self) {
        // (With the lock: so that none looks before, and waits after.)
        let board = self.lock();
        self.is_over.store(true, Ordering::Relaxed);
        self.call(board);
    }

    /// Works until all is over.
    fn work(&self, makers: &mut C::Makers) {
        while self.one(makers, None) {}
    }

    /// Does the next thing, or waits until something is done: whether there may be more. The one who leads wants the
    /// picture of a number, and does not wait where no other is at anything, as then nothing will come: there is more if that picture is done by
    /// now, or will never be.
    fn one(&self, makers: &mut C::Makers, leads: Option<usize>) -> bool {
        let mut board = self.lock();
        if self.is_over() {
            return false;
        }
        let Some(task) = board.next(self.ready) else {
            if let Some(number) = leads.filter(|_| board.busy == 0) {
                return board.places.front().is_some_and(|own| {
                    own.slot.number == number && (own.is_done() || own.failed.is_some())
                });
            }
            board.idle = board.idle.saturating_add(1);
            let mut board = self.news.wait(board).unwrap_or_else(PoisonError::into_inner);
            board.idle = board.idle.saturating_sub(1);
            return true;
        };
        // (There may be something for others too.)
        self.call(board);
        let (number, came) = match task {
            Task::Read(slot) => (slot.number, self.read(&slot)),
            Task::Piece(slot, which) => (slot.number, self.piece(&slot, which)),
            Task::Row(slot, row) => (slot.number, self.row(&slot, row, makers)),
        };
        let mut board = self.lock();
        board.tell(number, &came);
        self.call(board);
        true
    }

    fn read(&self, slot: &Slot<C>) -> Came<C::Error> {
        let mut place = slot.job.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(job) = &mut *place else { return Came::Failed(C::MISSING) };
        match self.craft.read(slot, job, &|| self.is_over()) {
            Ok(Went::Ended) => {}
            Ok(Went::On) => return Came::Read(None),
            Ok(Went::Waits(row)) => return Came::Read(Some(row)),
            Ok(Went::Apart(count)) => return Came::Apart(count),
            Err(why) => return Came::Failed(why),
        }
        let Some(job) = place.take() else { return Came::Failed(C::MISSING) };
        match self.craft.told(slot, job) {
            Ok(told) => {
                let rows = C::rows(&told);
                let _it_is_empty = slot.told.set(told);
                Came::Told(rows)
            }
            Err(why) => Came::Failed(why),
        }
    }

    fn piece(&self, slot: &Slot<C>, which: u32) -> Came<C::Error> {
        // (The picture is only held to take the piece and to put it back: others are at theirs.)
        let lock = || slot.job.lock().unwrap_or_else(PoisonError::into_inner);
        let own = lock().as_mut().and_then(|job| C::take(job, which));
        let Some(mut own) = own else { return Came::Failed(C::MISSING) };
        let came = self.craft.piece(slot, &mut own, &|| self.is_over());
        if let Some(job) = &mut *lock() {
            C::give(job, which, own);
        }
        came.map_or_else(Came::Failed, |is_all| Came::Piece(which, is_all))
    }

    fn row(&self, slot: &Slot<C>, row: u32, makers: &mut C::Makers) -> Came<C::Error> {
        let Some(told) = slot.told.get() else { return Came::Failed(C::MISSING) };
        self.craft.make((slot, told), row, makers).map_or_else(Came::Failed, |()| Came::Row)
    }
}

/// What is kept from one picture that is wanted to the next: those that were begun ahead, and memory.
pub struct Room<C: Craft> {
    pub board: Board<C>,
    /// (Two, as pictures of two kinds may take turns.)
    gone: [Option<C::Frame>; 2],
    spares: Vec<C::Spare>,
    makers: Vec<C::Makers>,
}

impl<C: Craft> Room<C> {
    /// Gives all memory back that is there for pictures to come.
    pub fn clear(&mut self) {
        (self.gone, self.spares, self.makers) = ([None, None], Vec::new(), Vec::new());
    }

    /// Memory for a picture, if there is any.
    fn take(&mut self, craft: &C, number: usize) -> Option<C::Frame> {
        let mut gone = self.gone.iter_mut();
        let is_of_use = |own: &C::Frame| craft.is_of_use(number, own);
        gone.find(|own| own.as_ref().is_some_and(is_of_use))?.take()
    }
}

impl<C: Craft> Default for Room<C> {
    fn default() -> Self {
        Self { board: Board::default(), gone: [None, None], spares: Vec::new(), makers: Vec::new() }
    }
}

impl<C: Craft> std::fmt::Debug for Room<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Room").field("board", &self.board).finish_non_exhaustive()
    }
}

/// What is wanted, and what it may cost.
#[derive(Clone, Copy, Debug)]
pub struct Wanted<'a> {
    pub number: usize,
    /// So many pictures after it may be begun, by threads that have nothing else to do.
    pub ahead: usize,
    /// That many threads at the most, with that of the caller; and how many rows a picture has.
    pub threads: usize,
    pub rows: usize,
    pub max_work: u64,
    pub max_pixels: u64,
    pub worth: &'a Worth,
    /// It is wanted no more.
    pub stop: &'a AtomicBool,
}

/// Decodes a picture, and before it all that is needed for it and is not held; `then` is what is done with it, while others may still work ahead.
/// `beside` does its last argument on this thread, and beside that the second for each of the first on a thread of its own, or not at all.
///
/// # Errors
/// Why there is no such picture.
pub fn decode<'d, C: Craft, R>(
    craft: &C,
    (reel, room, paid): (&mut Reel<Arc<C::Frame>>, &mut Room<C>, &mut u64),
    wanted: Wanted<'_>,
    (data, each): (&impl Fn(usize) -> &'d [u8], &impl Fn(usize)),
    then: impl FnOnce(&Arc<C::Frame>) -> Result<R, C::Error>,
    beside: impl FnOnce(&mut [C::Makers], &(dyn Fn(&mut C::Makers) + Sync), &mut dyn FnMut()),
) -> Result<R, C::Error> {
    let Wanted { number, ahead, .. } = wanted;
    let plan = reel.plan(craft, number, (&mut *paid, wanted.max_work));
    let plan = plan.map_err(|own| craft.refused(number, own))?;
    reel.begin(&plan);
    // (Pictures are not shown in the order in which they are stored: those that were begun for one that is stored later than this one are wanted
    // soon.)
    let last = number.saturating_add(ahead);
    let kept = number..=last.saturating_add(ahead);
    room.board.keep(|own| plan.todo.contains(&own) || kept.contains(&own));
    if plan.todo.is_empty() {
        // (Without anything to decode no thread is needed.)
        return then(reel.get(number).ok_or(C::MISSING)?);
    }
    let most = plan.todo.len().saturating_add(ahead).saturating_mul(wanted.rows);
    let threads = wanted.threads.min(most).max(1);
    let mut makers = std::mem::take(&mut room.makers);
    makers.try_reserve(threads).map_err(|_e| C::OUT_OF_MEMORY)?;
    makers.resize_with(threads, C::Makers::default);
    let crew = Crew {
        craft,
        ready: threads.div_ceil(READERS).saturating_add(1),
        board: Mutex::new(std::mem::take(&mut room.board)),
        news: Condvar::new(),
        stop: wanted.stop,
        is_over: AtomicBool::new(false),
    };
    let mut lead = Lead {
        crew: &crew,
        reel,
        room: &mut *room,
        paid,
        most: (wanted.max_work, wanted.max_pixels),
        plan: &plan,
        turn: 0,
        is_paid: false,
        opened: 0,
        last,
        window: threads,
        worth: wanted.worth,
    };
    let mut came = Err(C::MISSING);
    let mut then = Some(then);
    if let Some((first, others)) = makers.split_first_mut() {
        beside(others, &|makers| crew.work(makers), &mut || {
            came = lead.go(first, data, each).and_then(|()| {
                let own = lead.reel.get(number).ok_or(C::MISSING)?;
                then.take().ok_or(C::MISSING)?(own)
            });
            crew.end();
            lead.leave();
        });
    }
    room.board = crew.board.into_inner().unwrap_or_else(PoisonError::into_inner);
    room.makers = makers;
    came
}

/// So many threads make what one reads, about.
const READERS: usize = 4;

/// The thread that decides which pictures are begun, and which are held.
struct Lead<'a, 'b, C: Craft> {
    crew: &'a Crew<'a, C>,
    reel: &'b mut Reel<Arc<C::Frame>>,
    room: &'b mut Room<C>,
    /// What was paid, and what may be; and how many pixels may be held.
    paid: &'b mut u64,
    most: (u64, u64),
    plan: &'a Plan,
    /// Which picture of the plan is the next to be done, and whether its work is counted.
    turn: usize,
    is_paid: bool,
    /// How many of the plan were begun.
    opened: usize,
    /// The last picture that may be begun.
    last: usize,
    /// So many may be begun and not done.
    window: usize,
    worth: &'a Worth,
}

impl<C: Craft> Lead<'_, '_, C> {
    /// Until all of the plan is done.
    fn go<'d>(
        &mut self,
        makers: &mut C::Makers,
        data: &impl Fn(usize) -> &'d [u8],
        each: &impl Fn(usize),
    ) -> Result<(), C::Error> {
        while !self.turns(data, each)? {
            while self.open(data)? {}
            if !self.crew.one(makers, self.plan.todo.get(self.turn).copied()) {
                let is_stopped = self.crew.stop.load(Ordering::Relaxed);
                return Err(if is_stopped { C::STOPPED } else { C::MISSING });
            }
        }
        Ok(())
    }

    /// What the next would have gone on from is not kept for longer than this call: that may never be asked for.
    fn leave(&self) {
        let last = self.turn.checked_sub(1).and_then(|own| self.plan.todo.get(own));
        if let Some(own) = last.and_then(|own| self.reel.get(*own)) {
            C::alone(own);
        }
    }

    /// Holds all pictures of the plan that are done, in their order: whether that is all of them.
    fn turns<'d>(
        &mut self,
        data: &impl Fn(usize) -> &'d [u8],
        each: &impl Fn(usize),
    ) -> Result<bool, C::Error> {
        let craft = self.crew.craft;
        while let Some(&number) = self.plan.todo.get(self.turn) {
            if !self.is_paid {
                let rest = self.plan.todo.get(self.turn..).unwrap_or_default();
                if let Some(count) = C::count(rest) {
                    each(count);
                }
                if self.crew.stop.load(Ordering::Relaxed) {
                    return Err(C::STOPPED);
                }
                // (Each is paid for in its turn, whenever it is decoded and by how many threads: so that the same is refused for all.)
                let paid = stored(craft, (number, self.is_after(self.turn)), data).1;
                let paid = self.paid.saturating_add(paid);
                if paid > self.most.0 {
                    return Err(C::WORK_LIMIT);
                }
                *self.paid = paid;
                self.is_paid = true;
            }
            let Some(own) = self.crew.lock().take(number)? else { return Ok(false) };
            // (What is made of a frame that is not whole is not either.)
            let uses = &own.slot.uses;
            let is_whole = craft.uses(number).eq(uses.iter().map(|own| Some(own.0)))
                && uses.iter().all(|own| C::is_whole(&own.1) == Some(true));
            let (frame, spare) = own.end(is_whole);
            if let Some(before) = number.checked_sub(1).and_then(|own| self.reel.get(own)) {
                C::alone(before);
            }
            if self.plan.todo.get(self.turn.saturating_add(1)) != Some(&number.saturating_add(1)) {
                C::alone(&frame);
            }
            self.reel.put(craft, number, frame);
            if let Some(spare) = spare.filter(|_| self.room.spares.try_reserve(1).is_ok()) {
                self.room.spares.push(spare);
            }
            self.turn = self.turn.saturating_add(1);
            self.is_paid = false;
        }
        Ok(true)
    }

    /// Whether one of the plan comes just after that of the number before it.
    fn is_after(&self, at: usize) -> bool {
        let number = |at: usize| self.plan.todo.get(at).copied();
        let before = at.checked_sub(1).and_then(number);
        before.is_some_and(|own| number(at) == own.checked_add(1))
    }

    /// Begins with one more picture, if there is one, and time and room for it: whether there may be another.
    fn open<'d>(&mut self, data: &impl Fn(usize) -> &'d [u8]) -> Result<bool, C::Error> {
        let Some(&front) = self.plan.todo.get(self.turn) else { return Ok(false) };
        let craft = self.crew.craft;
        // (Those that were begun at an earlier call may be done before it is asked whether they are.)
        self.opened = self.opened.max(self.turn);
        let board = self.crew.lock();
        let is_open = |own: usize| board.places.iter().any(|place| place.slot.number == own);
        if self.plan.todo.get(self.opened).is_some_and(|own| is_open(*own)) {
            self.opened = self.opened.saturating_add(1);
            return Ok(true);
        }
        if !is_open(front) {
            // (It is not refused for want of what it does not need itself.)
            drop(board);
            let samples = stored(craft, (front, self.is_after(self.turn)), data);
            let own = self.begin(front, samples, false)?;
            self.opened = self.opened.saturating_add(1);
            return own.ok_or(C::MISSING).map(|()| true);
        }
        let mut under_way = board.places.iter().filter(|own| !own.is_done());
        if under_way.nth(self.window.saturating_sub(1)).is_some() {
            return Ok(false);
        }
        let next = self.plan.todo.get(self.opened).copied();
        let after = self.plan.todo.last().map_or(0, |own| own.saturating_add(1));
        let is_ahead = next.is_none();
        let had = |own: usize| self.reel.get(own).is_some() || is_open(own);
        let mut others = after..=self.last;
        let next = next.or_else(|| {
            // (One can only be begun once all is that it is made of.)
            others.find(|own| !had(*own) && craft.uses(*own).flatten().all(had))
        });
        let Some(number) = next.filter(|own| craft.pixels(*own).is_some()) else {
            return Ok(false);
        };
        let is_after = !is_ahead && self.is_after(self.opened);
        let (samples, cost) = stored(craft, (number, is_after), data);
        // (Of those that are begun ahead of their time nothing is said where they are not there; and what is not paid for has to be such that
        // it can be.)
        let costs = board.places.iter().filter(|own| own.slot.number != front);
        let all = costs.fold(cost, |sum, own| sum.saturating_add(own.cost));
        let is_dear = self.paid.saturating_add(all) > self.most.0;
        drop(board);
        let is_missing = samples.iter().flatten().any(|own| own.is_empty());
        if is_ahead && is_missing || is_dear {
            return Ok(false);
        }
        // (Whatever is wrong with it is said in its turn.)
        let is_begun = matches!(self.begin(number, (samples, cost), is_ahead), Ok(Some(())));
        if is_begun && !is_ahead {
            self.opened = self.opened.saturating_add(1);
        }
        Ok(is_begun)
    }

    /// Begins with a picture.
    fn begin(
        &mut self,
        number: usize,
        (samples, cost): (Data<'_>, u64),
        is_ahead: bool,
    ) -> Result<Option<()>, C::Error> {
        let craft = self.crew.craft;
        let Some(pixels) = craft.pixels(number) else { return Ok(None) };
        let board = self.crew.lock();
        let mut uses = Vec::new();
        for used in craft.uses(number).flatten() {
            let place = || board.places.iter().find(|own| own.slot.number == used);
            let own = self.reel.get(used).or_else(|| place().map(|own| &own.slot.frame));
            if let Some(own) = own {
                uses.try_reserve(1).map_err(|_e| C::OUT_OF_MEMORY)?;
                uses.push((used, Arc::clone(own)));
            }
        }
        let beside = Beside { frames: board.places.len(), pixels: board.pixels() };
        let worth = self.worth;
        let is_kept = |own: usize| {
            let mut places = board.places.iter();
            craft.uses(number).flatten().any(|used| used == own)
                || places.any(|place| place.slot.uses.iter().any(|used| used.0 == own))
                || is_ahead && worth.of(own) > worth.of(number)
        };
        let gone = self.reel.make_room_beside(
            craft,
            (number, self.plan),
            self.most.1,
            worth,
            (beside, &is_kept),
        );
        drop(board);
        let gone = gone.map_err(|own| craft.refused(number, own))?;
        if let Some(gone) = gone.and_then(Arc::into_inner) {
            self.room.gone = [Some(gone), self.room.gone[0].take()];
        }
        let frame = craft.frame(number, self.room.take(craft, number))?;
        let spare = self.room.spares.pop().unwrap_or_default();
        let next = number.saturating_add(1);
        let is_followed = if is_ahead { next <= self.last } else { self.plan.todo.contains(&next) };
        let own = (number, is_followed);
        let own = Place::new(craft, own, (samples, cost, pixels), (frame, uses), spare)?;
        let mut board = self.crew.lock();
        board.put(own)?;
        self.crew.call(board);
        Ok(Some(()))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_piece_is_put_back_in_its_place() {
        for which in 0..6 {
            let mut all: std::collections::VecDeque<u32> =
                (0..6).filter(|own| *own != which).collect();
            super::back(&mut all, which);
            assert_eq!(all, [0, 1, 2, 3, 4, 5]);
        }
    }
}
