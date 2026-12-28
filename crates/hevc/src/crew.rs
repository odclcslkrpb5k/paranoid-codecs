//! Pictures that are being decoded, and threads that share the work.
//!
//! Pictures lie in the order in which they are stored. Each is read first, by one thread at a time, and then made, a row of the largest squares by
//! each thread. Both can be left after a row, and be gone on with later: so there is always something to do, and little to wait for when all have to
//! stop. Rows are begun in their order, those of a picture after all of the ones before it: so whatever a row waits for is done, or some
//! thread is at it.

use crate::frame::Frame;
use crate::picture::{By, Others, Reading, Spare, Told};
use crate::rows::Makers;
use crate::run::{Known, MISSING};
use crate::tree::Went;
use crate::{Error, shared};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

/// A picture that is being decoded: what threads share of it.
pub(crate) struct Slot {
    pub(crate) number: usize,
    pub(crate) frame: Arc<Frame>,
    /// The pictures that it is made of.
    pub(crate) uses: Vec<(usize, Arc<Frame>)>,
    /// What is still to be read, until all is.
    job: Mutex<Option<Job>>,
    told: OnceLock<Told>,
}

/// What is read of it, and what it is read from.
struct Job {
    reading: Reading,
    /// Its sample, and how much of that was taken.
    data: Vec<u8>,
    at: usize,
}

/// One of these, and how far it is.
pub(crate) struct Place {
    slot: Arc<Slot>,
    /// How much work it is, and how many pixels it has.
    pub(crate) cost: u64,
    pub(crate) pixels: u64,
    /// It is still to be read, and no thread is at that.
    is_free: bool,
    /// It can only be read on once the picture that vectors are taken from is, as far as this row.
    waits: Option<u32>,
    /// How many rows it has, once it is read; how many were begun, and how many are done.
    rows: Option<u32>,
    begun: u32,
    done: u32,
    pub(crate) failed: Option<Error>,
}

impl Place {
    /// `data` is the picture's sample; `spare` is memory for it.
    pub(crate) fn new(
        known: &Known,
        number: usize,
        (data, cost, pixels): (&[u8], u64, u64),
        (frame, uses): (Frame, Vec<(usize, Arc<Frame>)>),
        spare: Spare,
    ) -> Result<Self, Error> {
        let mut own = Vec::new();
        own.try_reserve_exact(data.len()).map_err(|_e| Error::OutOfMemory)?;
        own.extend_from_slice(data);
        let told = OnceLock::new();
        let mut slot = Slot { number, frame: shared(frame)?, uses, job: Mutex::new(None), told };
        let reading = Reading::new(&known.by(&slot).ok_or(MISSING)?, spare)?;
        slot.job = Mutex::new(Some(Job { reading, data: own, at: 0 }));
        Ok(Self {
            slot: shared(slot)?,
            cost,
            pixels,
            is_free: true,
            waits: None,
            rows: None,
            begun: 0,
            done: 0,
            failed: None,
        })
    }

    pub(crate) fn slot(&self) -> &Slot {
        &self.slot
    }

    pub(crate) fn is_done(&self) -> bool {
        self.rows == Some(self.done)
    }

    /// The picture and the memory that it was made with, once it is done; `is_whole` if all is there that it is made of.
    pub(crate) fn end(self, is_whole: bool) -> (Arc<Frame>, Option<Spare>) {
        let frame = Arc::clone(&self.slot.frame);
        let told = Arc::into_inner(self.slot).and_then(|own| own.told.into_inner());
        let is_whole = is_whole && told.as_ref().is_some_and(|own| own.is_whole);
        let _it_is_empty = frame.is_whole.set(is_whole);
        (frame, told.map(Told::spare))
    }

    /// Whether it can be read on now.
    fn can_read(&self) -> bool {
        // (Which of them it waits for is not kept: each is before it, and will be read as far.)
        let mut uses = self.slot.uses.iter();
        self.is_free && self.waits.is_none_or(|row| uses.all(|own| own.1.old.has(row)))
    }
}

/// What a thread does next.
enum Task {
    Read(Arc<Slot>),
    Row(Arc<Slot>, u32),
}

/// What came of it.
enum Came {
    Read(Went),
    Told(u32),
    Row,
    Failed(Error),
}

/// Pictures that are being decoded, by their numbers, and how many threads are at them and how many have nothing to do.
#[derive(Default)]
pub(crate) struct Board {
    pub(crate) places: VecDeque<Place>,
    busy: usize,
    idle: usize,
}

impl Board {
    /// The most useful thing to do. `ready` pictures should be read before their turn comes to be made.
    fn next(&mut self, ready: usize) -> Option<Task> {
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
            (own.waits, own.is_free) = (None, false);
            return Some(Task::Read(slot));
        }
        own.begun = own.begun.saturating_add(1);
        Some(Task::Row(slot, own.begun.saturating_sub(1)))
    }

    /// How many pixels all have together.
    pub(crate) fn pixels(&self) -> u64 {
        self.places.iter().fold(0, |sum, own| sum.saturating_add(own.pixels))
    }

    /// Only those stay that `is_wanted` says, and of these only such as can be done: none that failed, or that is made of what never will be there.
    pub(crate) fn keep(&mut self, is_wanted: impl Fn(usize) -> bool) {
        // (Each is made only of some before it.)
        let mut from = 0usize;
        while let Some(own) = self.places.get(from) {
            let is_there = |used: &(usize, Arc<Frame>)| {
                used.1.is_whole.get().is_some()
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
    pub(crate) fn put(&mut self, own: Place) -> Result<(), Error> {
        self.places.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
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
    pub(crate) fn take(&mut self, number: usize) -> Result<Option<Place>, Error> {
        let Some(own) = self.places.front().filter(|own| own.slot.number == number) else {
            return Ok(None);
        };
        if let Some(why) = own.failed {
            return Err(why);
        }
        Ok(if own.is_done() { self.places.pop_front() } else { None })
    }

    fn tell(&mut self, number: usize, came: &Came) {
        self.busy = self.busy.saturating_sub(1);
        let Some(own) = self.places.iter_mut().find(|own| own.slot.number == number) else {
            return;
        };
        match *came {
            Came::Read(went) => {
                own.waits = if let Went::Waits(row) = went { Some(row) } else { None };
                own.is_free = true;
            }
            Came::Told(rows) => own.rows = Some(rows),
            Came::Row => own.done = own.done.saturating_add(1),
            Came::Failed(why) => own.failed = own.failed.or(Some(why)),
        }
    }
}

/// Threads at the pictures of a board.
pub(crate) struct Crew<'a> {
    pub(crate) known: &'a Known,
    /// Units have their length before them, in so many bytes; or start codes, if none.
    pub(crate) long: usize,
    /// So many pictures should be read before their turn comes to be made.
    pub(crate) ready: usize,
    pub(crate) board: Mutex<Board>,
    pub(crate) news: Condvar,
    /// All leave what they are at as soon as they can: because someone else says so, or as all is there that was wanted.
    pub(crate) stop: &'a AtomicBool,
    pub(crate) is_over: AtomicBool,
}

impl Crew<'_> {
    pub(crate) fn lock(&self) -> MutexGuard<'_, Board> {
        self.board.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_over(&self) -> bool {
        self.is_over.load(Ordering::Relaxed) || self.stop.load(Ordering::Relaxed)
    }

    /// Whoever waits is told that there may be something to do, or that all is over.
    pub(crate) fn call(&self, board: MutexGuard<'_, Board>) {
        let is_any = board.idle > 0;
        drop(board);
        if is_any {
            self.news.notify_all();
        }
    }

    pub(crate) fn end(&self) {
        // (With the lock: so that none looks before, and waits after.)
        let board = self.lock();
        self.is_over.store(true, Ordering::Relaxed);
        self.call(board);
    }

    /// Works until all is over.
    pub(crate) fn work(&self, makers: &mut Makers) {
        while self.one(makers, None) {}
    }

    /// Does the next thing, or waits until something is done: whether there may be more. The one who leads wants the
    /// picture of a number, and does not wait where no other is at anything, as then nothing will come: there is more if that picture is done by
    /// now, or will never be.
    pub(crate) fn one(&self, makers: &mut Makers, leads: Option<usize>) -> bool {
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
            Task::Row(slot, row) => (slot.number, self.row(&slot, row, makers)),
        };
        let mut board = self.lock();
        board.tell(number, &came);
        self.call(board);
        true
    }

    fn read(&self, slot: &Slot) -> Came {
        let Some(by) = self.known.by(slot) else { return Came::Failed(MISSING) };
        let mut place = slot.job.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(job) = &mut *place else { return Came::Failed(MISSING) };
        let sample = (&job.data[..], &mut job.at, self.long);
        match job.reading.go_on(&by, sample, &|| self.is_over()) {
            Ok(Went::Ended) => {}
            Ok(went) => return Came::Read(went),
            Err(why) => return Came::Failed(why),
        }
        let told = match place.take().map(|job| job.reading.end(&by)) {
            Some(Ok(own)) => own,
            Some(Err(why)) => return Came::Failed(why),
            None => return Came::Failed(MISSING),
        };
        let rows = told.rows();
        let _it_is_empty = slot.told.set(told);
        Came::Told(rows)
    }

    fn row(&self, slot: &Slot, row: u32, makers: &mut Makers) -> Came {
        let (Some(by), Some(told)) = (self.known.by(slot), slot.told.get()) else {
            return Came::Failed(MISSING);
        };
        told.make(&by, &slot.frame, row, makers).map_or_else(Came::Failed, |()| Came::Row)
    }
}

impl Known {
    /// By what a picture is read.
    fn by<'a>(&'a self, slot: &'a Slot) -> Option<By<'a>> {
        let entry = self.pictures.get(slot.number)?;
        let (sequence, settings) = self.sets(entry)?;
        let others = Others { listed: &entry.listed, order: entry.turn.1, uses: &slot.uses };
        let old = &slot.frame.old;
        Some(By { sequence, settings, number: entry.named, others: Some(others), old })
    }
}
