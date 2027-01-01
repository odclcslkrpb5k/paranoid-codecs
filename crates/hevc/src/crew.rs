//! How pictures are read and made, for the threads of `paranoid-reel` that share the work.

use crate::Error;
use crate::frame::Frame;
use crate::picture::{By, Others, Reading, Spare, Told};
use crate::rows::Makers;
use crate::run::{Known, MISSING, of_reel};
use crate::wave::Piece;
use paranoid_reel::crew::{Craft, Data, Slot, Went};

/// What is read of a picture, and what it is read from.
pub(crate) struct Job {
    reading: Reading,
    /// Its sample, and how much of that was taken.
    data: Vec<u8>,
    at: usize,
}

impl Craft for Known {
    type Frame = Frame;
    type Job = Job;
    type Told = Told;
    type Piece = Piece;
    type Spare = Spare;
    type Makers = Makers;
    type Error = Error;

    const MISSING: Error = MISSING;
    const STOPPED: Error = Error::Stopped;
    const WORK_LIMIT: Error = Error::WorkLimit;
    const OUT_OF_MEMORY: Error = Error::OutOfMemory;

    fn refused(&self, number: usize, own: paranoid_reel::Error) -> Error {
        match (own, self.sequence(number)) {
            (paranoid_reel::Error::Full, Some(own)) => {
                Error::TooLarge { width: own.size.0, height: own.size.1 }
            }
            _ => of_reel(own),
        }
    }

    fn samples(&self, number: usize) -> [Option<usize>; 2] {
        [Some(self.sample(number)), None]
    }

    fn cost(&self, number: usize, bytes: usize) -> u64 {
        Self::cost(self, number, bytes)
    }

    fn frame(&self, number: usize, gone: Option<Frame>) -> Result<Frame, Error> {
        let entry = self.pictures.get(number).ok_or(MISSING)?;
        Frame::new(self.sequence(number).ok_or(MISSING)?, entry.turn.1, gone)
    }

    fn begin(&self, slot: &Slot<Self>, data: Data<'_>, spare: Spare) -> Result<Job, Error> {
        let data = data[0].unwrap_or_default();
        let mut own = Vec::new();
        own.try_reserve_exact(data.len()).map_err(|_e| Error::OutOfMemory)?;
        own.extend_from_slice(data);
        let reading = Reading::new(&self.by(slot).ok_or(MISSING)?, spare, self.threads)?;
        Ok(Job { reading, data: own, at: 0 })
    }

    fn read(
        &self,
        slot: &Slot<Self>,
        job: &mut Job,
        is_over: &dyn Fn() -> bool,
    ) -> Result<Went, Error> {
        let sample = (&job.data[..], &mut job.at, self.long);
        job.reading.go_on(&self.by(slot).ok_or(MISSING)?, sample, is_over)
    }

    fn take(job: &mut Job, which: u32) -> Option<Piece> {
        job.reading.piece(which)?.take()
    }

    fn piece(
        &self,
        slot: &Slot<Self>,
        piece: &mut Piece,
        is_over: &dyn Fn() -> bool,
    ) -> Result<bool, Error> {
        piece.go_on(&self.by(slot).ok_or(MISSING)?, is_over)
    }

    fn give(job: &mut Job, which: u32, own: Piece) {
        if let Some(to) = job.reading.piece(which) {
            *to = Some(own);
        }
    }

    fn is_read(frame: &Frame, row: u32) -> bool {
        frame.old.has(row)
    }

    fn told(&self, slot: &Slot<Self>, job: Job) -> Result<Told, Error> {
        job.reading.end(&self.by(slot).ok_or(MISSING)?)
    }

    fn rows(told: &Told) -> u32 {
        told.rows()
    }

    fn make(
        &self,
        (slot, told): (&Slot<Self>, &Told),
        row: u32,
        makers: &mut Makers,
    ) -> Result<(), Error> {
        told.make(&self.by(slot).ok_or(MISSING)?, &slot.frame, row, makers)
    }

    fn end(frame: &Frame, told: Option<Told>, is_whole: bool) -> Option<Spare> {
        let is_whole = is_whole && told.as_ref().is_some_and(|own| own.is_whole);
        let _it_is_empty = frame.is_whole.set(is_whole);
        told.map(Told::spare)
    }

    fn is_whole(frame: &Frame) -> Option<bool> {
        frame.is_whole.get().copied()
    }
}

impl Known {
    /// By what a picture is read.
    fn by<'a>(&'a self, slot: &'a Slot<Self>) -> Option<By<'a>> {
        let entry = self.pictures.get(slot.number)?;
        let (sequence, settings) = self.sets(entry)?;
        let others = Others { listed: &entry.listed, order: entry.turn.1, uses: &slot.uses };
        let old = &slot.frame.old;
        Some(By { sequence, settings, number: entry.named, others: Some(others), old })
    }
}
