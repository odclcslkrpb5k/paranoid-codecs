//! How frames of a film are read and made, for the threads of `paranoid-reel` that share the work.
//!
//! Each frame has two numbers there: that of what it leaves once it is read, and that of its samples. The first is read, column of tiles by column;
//! the second is then made of what was read, a row of squares by each thread. What it is made of may still be made then: whoever needs samples of
//! it waits for them.

use crate::edges::Strengths;
use crate::frame::{Frame, Leaves, Planes, Shown};
use crate::make::Whole;
use crate::read::{Drawn, Job, Left, Piece, Source, Spare};
use crate::rows::{self, Border, Kept};
use crate::run::{Entry, Known, MISSING, left_of, samples_of};
use crate::{BYTE_WORK, Error, FRAME_WORK, READ_WORK, SAMPLE_WORK};
use paranoid_reel::crew::{Craft, Data, Slot, Went};
use std::sync::PoisonError;

/// What rows hand on to each other.
enum Borders {
    Narrow(Vec<Border<u8>>),
    Wide(Vec<Border<u16>>),
}

/// What samples of a frame are made from, and with.
struct Making {
    drawn: Drawn,
    borders: Borders,
    strengths: Strengths,
    /// It was read as it should be, and all is there that it is made of.
    is_all: bool,
}

/// What came of a frame, or of its samples.
pub(crate) struct Told {
    /// None if it was only read.
    making: Option<Making>,
    rooms: Rooms,
}

/// Memory for reading another, and for making it.
#[derive(Default)]
pub(crate) struct Rooms {
    spare: Spare,
    borders: Option<Borders>,
}

/// What is read of a frame. For its samples nothing is, if what was read before is there still.
pub(crate) struct Work {
    /// (None once it is known that there is nothing to read.)
    job: Option<Job>,
    drawn: Option<Drawn>,
    borders: Option<Borders>,
}

/// What a thread has to make rows.
#[derive(Default)]
pub(crate) struct Makers {
    narrow: Kept<u8>,
    wide: Kept<u16>,
}

/// Whether a number is that of a frame's samples.
fn is_samples(number: usize) -> bool {
    number & 1 == 1
}

/// What others of a slot have, by their numbers.
fn used(slot: &Slot<Known>, number: usize) -> Option<&Frame> {
    slot.uses.iter().find(|own| own.0 == number).map(|own| &*own.1)
}

fn leaves(slot: &Slot<Known>, frame: Option<usize>) -> Option<&Leaves> {
    match used(slot, left_of(frame?))? {
        Frame::Leaves(own) => Some(own),
        Frame::Shown(_) => None,
    }
}

fn left(slot: &Slot<Known>, frame: Option<usize>) -> Option<&Left> {
    leaves(slot, frame)?.left.get()
}

fn shown(slot: &Slot<Known>, frame: Option<usize>) -> Option<&Shown> {
    match used(slot, samples_of(frame?))? {
        Frame::Shown(own) => Some(own),
        Frame::Leaves(_) => None,
    }
}

impl Entry {
    /// What it is read with.
    fn source<'a>(&'a self, slot: &'a Slot<Known>) -> Source<'a> {
        Source {
            head: &self.head,
            shape: self.shape(),
            probs: left(slot, self.probs).and_then(|own| own.probs.as_ref()),
            old: left(slot, self.old).map(|own| &own.old),
            parts: left(slot, self.parts).and_then(|own| own.parts.as_ref()),
            is_first: self.is_first,
            keep: slot.is_followed || is_samples(slot.number),
        }
    }

    /// Whether all is as it should be that it is read with.
    fn is_read_well(&self, slot: &Slot<Known>) -> bool {
        let used = [self.probs, self.old, self.parts];
        used.iter().all(|own| own.is_none() || left(slot, *own).is_some_and(|own| own.is_whole))
    }
}

impl Craft for Known {
    type Frame = Frame;
    type Job = Work;
    type Told = Told;
    type Piece = Piece;
    type Spare = Rooms;
    type Makers = Makers;
    type Error = Error;

    const MISSING: Error = MISSING;
    const STOPPED: Error = Error::Stopped;
    const WORK_LIMIT: Error = Error::WorkLimit;
    const OUT_OF_MEMORY: Error = Error::OutOfMemory;

    fn refused(&self, number: usize, own: paranoid_reel::Error) -> Error {
        match (own, self.entry(number)) {
            (paranoid_reel::Error::Full, Ok(own)) => {
                let (width, height) = own.shape().size;
                Error::TooLarge { width, height }
            }
            _ => own.into(),
        }
    }

    fn samples(&self, number: usize) -> [Option<usize>; 2] {
        [self.entry(number).ok().map(|own| own.sample), None]
    }

    /// (Of samples it is counted that they are read again, unless they come just after that.)
    fn cost(&self, number: usize, _: usize) -> u64 {
        let Ok(own) = self.entry(number) else { return 0 };
        let long = u64::try_from(own.to.saturating_sub(own.from)).unwrap_or(u64::MAX);
        let read = own.pixels().saturating_mul(READ_WORK).saturating_add(FRAME_WORK);
        let read = read.saturating_add(long.saturating_mul(BYTE_WORK));
        if is_samples(number) { read.saturating_add(self.cost_after(number, 0)) } else { read }
    }

    fn cost_after(&self, number: usize, bytes: usize) -> u64 {
        if !is_samples(number) {
            return self.cost(number, bytes);
        }
        self.entry(number).map_or(0, |own| own.pixels().saturating_mul(SAMPLE_WORK))
    }

    /// (Only of those whose samples are made anything is said.)
    fn count(todo: &[usize]) -> Option<usize> {
        let is_first = todo.first().is_some_and(|own| is_samples(*own));
        is_first.then(|| crate::run::still(todo))
    }

    fn frame(&self, number: usize, gone: Option<Frame>) -> Result<Frame, Error> {
        if !is_samples(number) {
            return Ok(Frame::Leaves(Leaves::default()));
        }
        let shape = self.entry(number)?.shape();
        let planes = match gone {
            Some(Frame::Shown(own)) => Some(own.planes),
            _ => None,
        };
        let planes = Planes::new(&shape, planes)?;
        Ok(Frame::Shown(Shown { shape, planes, is_whole: std::sync::OnceLock::new() }))
    }

    fn is_of_use(&self, number: usize, gone: &Frame) -> bool {
        is_samples(number) == matches!(gone, Frame::Shown(_))
    }

    fn begin(&self, slot: &Slot<Self>, data: Data<'_>, rooms: Rooms) -> Result<Work, Error> {
        let entry = self.entry(slot.number)?;
        let job = Job::new(entry.data(data[0].unwrap_or_default()), rooms.spare)?;
        Ok(Work { job: Some(job), drawn: None, borders: rooms.borders })
    }

    fn read(
        &self,
        slot: &Slot<Self>,
        work: &mut Work,
        _: &dyn Fn() -> bool,
    ) -> Result<Went, Error> {
        if !slot.uses.iter().all(|own| Self::is_read(&own.1, 0)) {
            return Ok(Went::Waits(0));
        }
        let entry = self.entry(slot.number)?;
        let job = work.job.as_mut().ok_or(MISSING)?;
        if is_samples(slot.number) && !job.is_begun() {
            let own = leaves(slot, Some(slot.number / 2)).ok_or(MISSING)?;
            work.drawn = own.drawn.lock().unwrap_or_else(PoisonError::into_inner).take();
            if work.drawn.is_some() {
                return Ok(Went::Ended);
            }
        }
        job.read(&entry.source(slot))
    }

    fn take(work: &mut Work, which: u32) -> Option<Piece> {
        work.job.as_mut()?.take(which)
    }

    fn piece(
        &self,
        slot: &Slot<Self>,
        own: &mut Piece,
        is_over: &dyn Fn() -> bool,
    ) -> Result<bool, Error> {
        own.read(&self.entry(slot.number)?.source(slot), is_over)
    }

    fn give(work: &mut Work, which: u32, own: Piece) {
        if let Some(job) = &mut work.job {
            job.give(which, own);
        }
    }

    fn is_read(frame: &Frame, _: u32) -> bool {
        match frame {
            Frame::Leaves(own) => own.left.get().is_some(),
            Frame::Shown(_) => true,
        }
    }

    fn told(&self, slot: &Slot<Self>, work: Work) -> Result<Told, Error> {
        let entry = self.entry(slot.number)?;
        let Work { job, drawn, borders } = work;
        let job = job.ok_or(MISSING)?;
        if let Frame::Leaves(to) = &*slot.frame {
            let (own, _, drawn, mut spare) = job.end(&entry.source(slot), true)?;
            let mut own = own.ok_or(MISSING)?;
            // (What is read with something that is not whole is not either.)
            own.is_whole &= entry.is_read_well(slot);
            if slot.is_followed {
                *to.drawn.lock().unwrap_or_else(PoisonError::into_inner) = Some(drawn);
            } else {
                spare.take(drawn);
            }
            let _it_is_empty = to.left.set(own);
            return Ok(Told { making: None, rooms: Rooms { spare, borders } });
        }
        let (drawn, spare) = if let Some(own) = drawn {
            (own, job.unused())
        } else {
            let (_, _, own, spare) = job.end(&entry.source(slot), false)?;
            (own, spare)
        };
        let shape = entry.shape();
        let borders = match borders {
            Some(Borders::Narrow(own)) if shape.format.depth == 8 => {
                Borders::Narrow(Border::all(&shape, Some(own))?)
            }
            Some(Borders::Wide(own)) if shape.format.depth > 8 => {
                Borders::Wide(Border::all(&shape, Some(own))?)
            }
            _ if shape.format.depth > 8 => Borders::Wide(Border::all(&shape, None)?),
            _ => Borders::Narrow(Border::all(&shape, None)?),
        };
        let is_there = entry.uses.iter().all(|own| shown(slot, *own).is_some());
        let is_read = left(slot, Some(slot.number / 2)).is_some_and(|own| own.is_whole);
        let is_all = is_read && (is_there || entry.head.intra);
        let strengths = Strengths::new(entry.head.sharpness, shape.format.depth);
        let making = Some(Making { drawn, borders, strengths, is_all });
        Ok(Told { making, rooms: Rooms { spare, borders: None } })
    }

    fn rows(told: &Told) -> u32 {
        let rows = |own: usize| u32::try_from(own).unwrap_or(0);
        told.making.as_ref().map_or(0, |own| match &own.borders {
            Borders::Narrow(own) => rows(own.len()),
            Borders::Wide(own) => rows(own.len()),
        })
    }

    fn make(
        &self,
        (slot, told): (&Slot<Self>, &Told),
        row: u32,
        makers: &mut Makers,
    ) -> Result<(), Error> {
        let entry = self.entry(slot.number)?;
        let Making { drawn, borders, strengths, is_all } = told.making.as_ref().ok_or(MISSING)?;
        let Frame::Shown(own) = &*slot.frame else { return Err(MISSING) };
        let whole = Whole {
            head: &entry.head,
            shape: own.shape,
            cells: &drawn.cells,
            columns: &drawn.columns,
            frames: entry.uses.map(|own| shown(slot, own)),
            is_all: *is_all,
        };
        let by = (&whole, strengths);
        match (&own.planes, borders) {
            (Planes::Narrow(own), Borders::Narrow(borders)) => {
                rows::make(by, row, (own, borders), &mut makers.narrow)
            }
            (Planes::Wide(own), Borders::Wide(borders)) => {
                rows::make(by, row, (own, borders), &mut makers.wide)
            }
            _ => Err(MISSING),
        }
    }

    fn end(frame: &Frame, told: Option<Told>, is_whole: bool) -> Option<Rooms> {
        let own = told.as_ref().and_then(|own| own.making.as_ref()).is_some_and(|own| own.is_all);
        let _it_is_empty = match frame {
            Frame::Leaves(own) => {
                let is_read = own.left.get().is_some_and(|own| own.is_whole);
                own.is_whole.set(is_whole && is_read)
            }
            Frame::Shown(to) => to.is_whole.set(is_whole && own),
        };
        let Told { making, mut rooms } = told?;
        if let Some(own) = making {
            rooms.spare.take(own.drawn);
            rooms.borders = Some(own.borders);
        }
        Some(rooms)
    }

    fn is_whole(frame: &Frame) -> Option<bool> {
        match frame {
            Frame::Leaves(own) => own.is_whole.get().copied(),
            Frame::Shown(own) => own.is_whole.get().copied(),
        }
    }

    fn alone(frame: &Frame) {
        if let Frame::Leaves(own) = frame {
            drop(own.drawn.lock().unwrap_or_else(PoisonError::into_inner).take());
        }
    }
}
