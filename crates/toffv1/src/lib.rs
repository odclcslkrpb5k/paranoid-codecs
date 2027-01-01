#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
//! Writes FFV1 (RFC 9043), version 3: video that loses nothing, as archives keep it. Every picture stands for itself, so that any of them can be shown at once, and each
//! of its slices has a sum that tells damage.
//!
//! An [`Encoder`] is made for a film. [`Encoder::description`] is what the film has to tell of it (`CodecPrivate` in Matroska), and [`Encoder::picture`] makes a sample of
//! a picture. Any reader of FFV1 reads it, `paranoid-lossless` among them.
//!
//! Numbers in parentheses are sections of RFC 9043.

mod crc;
mod parallel;
mod range;
mod setup;
mod slice;

use setup::Setup;
use slice::Place;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

/// Why nothing is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// Memory could not be reserved.
    AllocationFailed,
    /// A side of 0, or of more than 65,535.
    BadSize,
    /// Samples of other bits than 8 to 16; or colours of fewer samples than a 16th across or down.
    BadKind,
    /// More slices than 1,024, or than there are pixels across or down; or so many that FFV1 would lose a line of colours, which can be if a side is odd
    /// and colours have fewer samples.
    BadSlices,
    /// Other planes than the picture should have, or of other sizes, or with samples of more bits.
    BadSamples,
    /// The caller stopped it.
    Stopped,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AllocationFailed => "memory could not be reserved",
            Self::BadSize => "a film cannot have this size",
            Self::BadKind => "FFV1 has no such samples",
            Self::BadSlices => "a picture cannot be cut into so many slices",
            Self::BadSamples => "these are not the samples of such a picture",
            Self::Stopped => "stopped by the caller",
        })
    }
}

impl std::error::Error for Error {}

/// What the planes of a picture are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the format has no others")]
pub enum Colours {
    /// Light alone.
    Grey,
    /// Light and two colours, which have so many times half as many samples across and down.
    Yuv { across: u8, down: u8 },
    /// Red, green and blue.
    Rgb,
}

/// What the pictures of a film are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    /// Bits of a sample, 8 to 16.
    pub depth: u32,
    pub colours: Colours,
    /// After the others there is a plane that says how opaque each pixel is.
    pub has_alpha: bool,
}

impl Info {
    /// How many planes a picture has.
    #[must_use]
    pub fn planes(&self) -> usize {
        let own = if self.colours == Colours::Grey { 1usize } else { 3 };
        own.saturating_add(usize::from(self.has_alpha))
    }

    /// How wide and high a plane is.
    #[must_use]
    pub fn side(&self, plane: usize) -> (usize, usize) {
        let own = Place::whole(self).of(self, plane);
        (own.width, own.height)
    }
}

/// Samples of 8 bits, or of more: those are in the lower bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "there are no others")]
pub enum Samples<'a> {
    Eight(&'a [u8]),
    More(&'a [u16]),
}

/// One plane of a picture, line after line from the top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plane<'a> {
    pub samples: Samples<'a>,
    /// How many samples it is from a line to the next: as many as it is wide, or more.
    pub pitch: usize,
}

/// How a film is to be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Ways {
    /// Into how many slices a picture is cut, across and down. They can be written and read at the same time, and damage in one leaves the others as they are; each
    /// makes the film a little larger. `None`: as many as are worth it for the size of the picture.
    pub slices: Option<(u32, u32)>,
}

/// Writes the pictures of a film.
#[derive(Clone, Debug)]
pub struct Encoder {
    setup: Setup,
    description: Vec<u8>,
    threads: usize,
}

/// A slice that is to be written, and what becomes of it.
#[derive(Debug, Default)]
struct Job {
    number: usize,
    data: Option<Vec<u8>>,
}

impl Encoder {
    /// Of a film of such pictures.
    ///
    /// # Errors
    /// What FFV1 has nothing for, and [`Error::AllocationFailed`].
    pub fn new(info: Info, ways: &Ways) -> Result<Self, Error> {
        let setup = Setup::new(info, ways)?;
        let description = setup.record().ok_or(Error::AllocationFailed)?;
        Ok(Self { setup, description, threads: 1 })
    }

    /// Writes slices of a picture on so many threads, as far as it has so many. What is written is the same.
    #[cfg(feature = "threads")]
    #[must_use]
    pub fn on_threads(self, threads: std::num::NonZeroUsize) -> Self {
        Self { threads: threads.get(), ..self }
    }

    /// What a film has to tell of its pictures' coding, once ("Configuration Record", 4.3): in Matroska as `CodecPrivate`, in MP4 and MOV in `glbl`, and in AVI
    /// after Windows' description.
    #[must_use]
    pub fn description(&self) -> &[u8] {
        &self.description
    }

    /// The sample of a picture. `stop` may be set by another thread: it is heard within a line of each slice.
    ///
    /// # Errors
    /// [`Error::BadSamples`], [`Error::Stopped`] and [`Error::AllocationFailed`].
    pub fn picture(&self, planes: &[Plane<'_>], stop: &AtomicBool) -> Result<Vec<u8>, Error> {
        self.setup.check(planes)?;
        let count = self.setup.count();
        let mut jobs: Vec<Job> = Vec::new();
        jobs.try_reserve_exact(count).map_err(|_e| Error::AllocationFailed)?;
        jobs.extend((0..count).map(|number| Job { number, data: None }));
        let all = Mutex::new(jobs.iter_mut());
        let next = || all.lock().unwrap_or_else(PoisonError::into_inner).next();
        let work = |_own: &mut ()| {
            while let Some(job) = next() {
                job.data = slice::write(&self.setup, job.number, planes, stop);
            }
        };
        let any: &(dyn Fn(&mut ()) + Sync) = &work;
        let threads = self.threads.min(count);
        let mut workers = [(); 64];
        parallel::run(workers.get_mut(..threads).unwrap_or(&mut [(); 64]), any);
        // (Where there was no room for threads, not even this one has begun.)
        work(&mut ());
        if stop.load(Ordering::Relaxed) {
            return Err(Error::Stopped);
        }
        let long = jobs
            .iter()
            .flat_map(|own| &own.data)
            .fold(0, |all: usize, own| all.saturating_add(own.len()));
        let mut to = Vec::new();
        to.try_reserve_exact(long).map_err(|_e| Error::AllocationFailed)?;
        for own in &jobs {
            to.extend_from_slice(own.data.as_ref().ok_or(Error::AllocationFailed)?);
        }
        Ok(to)
    }
}
