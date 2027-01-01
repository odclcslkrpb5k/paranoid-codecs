//! How frames are read and made, for the threads of `paranoid-reel` that share the work.

use crate::frame::{Frame, Shape, Way};
use crate::header::Lines;
use crate::picture::{By, Piece, Reading, Spare, Told};
use crate::rows::Makers;
use crate::run::{Known, MISSING};
use crate::{BLOCK_WORK, BYTE_WORK, Error};
use paranoid_reel::crew::{Craft, Data, Slot, Went};

/// What is read of a frame, and what it is read from.
pub(crate) struct Job {
    reading: Reading,
    /// Its samples: of two only if each has a field.
    data: [Vec<u8>; 2],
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
            (paranoid_reel::Error::Full, Some(own)) => Error::TooLarge {
                width: own.across.saturating_mul(16),
                height: own.down.saturating_mul(16),
            },
            _ => own.into(),
        }
    }

    fn samples(&self, number: usize) -> [Option<usize>; 2] {
        let parts = self.frames.get(number).map(|own| &own.parts);
        let [one, other] = [0usize, 1]
            .map(|which| parts.and_then(|own| own.get(which)?.as_ref()).map(|own| own.sample));
        [one, other.filter(|_| one != other)]
    }

    fn cost(&self, number: usize, bytes: usize) -> u64 {
        let count = |own: usize| u64::try_from(own).unwrap_or(u64::MAX);
        let shape = self.sequence(number).map(Shape::of);
        let blocks = shape.map_or(0, |own| own.across.saturating_mul(own.down));
        // (Of two fields in one sample each is looked for in all of it.)
        let parts = self.frames.get(number).map_or(0, |own| own.parts.iter().flatten().count());
        let samples = self.samples(number).iter().flatten().count();
        let times = if parts > samples { 2 } else { 1 };
        let bytes = count(bytes).saturating_mul(BYTE_WORK).saturating_mul(times);
        count(blocks).saturating_mul(BLOCK_WORK).saturating_add(bytes)
    }

    fn frame(&self, number: usize, gone: Option<Frame>) -> Result<Frame, Error> {
        let sequence = self.sequence(number).ok_or(MISSING)?;
        let part = self.frames.get(number).and_then(|own| own.parts[0].as_ref());
        let way = match part.ok_or(MISSING)?.now.lines {
            Lines::All if sequence.is_mixed => Way::Pairs,
            Lines::All => Way::Whole,
            Lines::Upper | Lines::Lower => Way::Fields,
        };
        Frame::new(Shape::of(sequence), way, gone)
    }

    fn begin(&self, slot: &Slot<Self>, data: Data<'_>, spare: Spare) -> Result<Job, Error> {
        let mut own = [Vec::new(), Vec::new()];
        for (own, data) in own.iter_mut().zip(data) {
            let data = data.unwrap_or_default();
            own.try_reserve_exact(data.len()).map_err(|_e| Error::OutOfMemory)?;
            own.extend_from_slice(data);
        }
        let by = self.by(slot, [&[]; 2]).ok_or(MISSING)?;
        let reading = Reading::new(&by, spare, self.threads)?;
        Ok(Job { reading, data: own })
    }

    fn read(
        &self,
        slot: &Slot<Self>,
        job: &mut Job,
        is_over: &dyn Fn() -> bool,
    ) -> Result<Went, Error> {
        let Job { reading, data } = job;
        let data = data.each_ref().map(Vec::as_slice);
        reading.go_on(&self.by(slot, data).ok_or(MISSING)?, is_over)
    }

    fn take(job: &mut Job, which: u32) -> Option<Piece> {
        job.reading.piece(which)?.take()
    }

    fn piece(
        &self,
        slot: &Slot<Self>,
        piece: &mut Piece,
        _: &dyn Fn() -> bool,
    ) -> Result<bool, Error> {
        piece.go_on(&self.by(slot, [&[]; 2]).ok_or(MISSING)?)
    }

    fn give(job: &mut Job, which: u32, own: Piece) {
        if let Some(to) = job.reading.piece(which) {
            *to = Some(own);
        }
    }

    fn is_read(frame: &Frame, _: u32) -> bool {
        frame.motion.get().is_some()
    }

    fn told(&self, slot: &Slot<Self>, job: Job) -> Result<Told, Error> {
        job.reading.end(&self.by(slot, [&[]; 2]).ok_or(MISSING)?)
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
        told.make(&self.by(slot, [&[]; 2]).ok_or(MISSING)?, row, makers)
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
    /// By what a frame is read, and made. Its samples are only needed to read it.
    fn by<'a>(&'a self, slot: &'a Slot<Self>, data: [&'a [u8]; 2]) -> Option<By<'a>> {
        let [first, second] = &self.frames.get(slot.number)?.parts;
        let [one, other] = data;
        let is_same =
            |own: &crate::run::Part| Some(own.sample) == first.as_ref().map(|own| own.sample);
        let parts = [
            first.as_ref().and_then(|own| self.stored(own, one)),
            second
                .as_ref()
                .and_then(|own| self.stored(own, if is_same(own) { one } else { other })),
        ];
        Some(By { parts, number: slot.number, frame: &slot.frame, uses: &slot.uses })
    }
}
