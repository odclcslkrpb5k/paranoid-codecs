//! Pictures of a film in any order: each is made of the one before it, back to one that is made of nothing else.

use super::Version;
use super::frame::{Frame, Shape, make};
use super::head::{Film as Setup, begin};
use crate::bits::Bits;
use crate::{
    BLOCK_WORK, BYTE_WORK, Error, Info, Layer, Limits, Motion, Needs, Picture, Said, many, spend,
};
use paranoid_reel::{Film, Plan, Reel, Worth};
use std::sync::atomic::{AtomicBool, Ordering};

/// The most frames of which it is known what they are made of, each of some 40 bytes: 9 hours at 30 a second.
const FRAMES: usize = 1 << 20;

/// A frame, by its header.
#[derive(Clone, Copy, Debug)]
struct Entry {
    is_alone: bool,
    /// Which sample it is in.
    sample: usize,
    /// The frame before it, if it is made of that.
    past: Option<usize>,
    /// Something is missing of what it is made of, or may be.
    doubt: bool,
}

/// What headers said of the frames, all of which have as many pixels.
#[derive(Debug, Default)]
struct Known {
    frames: Vec<Entry>,
    pixels: u64,
}

impl Film for Known {
    fn uses(&self, number: usize) -> impl Iterator<Item = Option<usize>> {
        self.frames.get(number).and_then(|own| own.past).into_iter().map(Some)
    }

    fn pixels(&self, number: usize) -> Option<u64> {
        self.frames.get(number).map(|_| self.pixels)
    }
}

impl Known {
    /// Which sample a frame is in.
    fn sample(&self, number: usize) -> usize {
        self.frames.get(number).map_or(0, |own| own.sample)
    }
}

fn cost(data: &[u8]) -> u64 {
    u64::try_from(data.len()).unwrap_or(u64::MAX).saturating_mul(BYTE_WORK)
}

/// A film, or a part of one, whose pictures can be had in any order: what [`crate::Run`] is for VC-1.
///
/// [`Run::push`] reads the header of a sample, and [`Run::picture`] decodes what its picture needs and no more. All pictures are shown as they come.
#[derive(Debug)]
pub struct Run {
    version: Version,
    setup: Setup,
    size: (u32, u32),
    limits: Limits,
    work: u64,
    /// The last frame, and whether something may have been lost since.
    last: Option<usize>,
    doubt: bool,
    known: Known,
    /// Which frame each sample shows.
    samples: Vec<Option<usize>>,
    reel: Reel<(Frame, bool)>,
}

impl Run {
    /// Pictures do not say how large they are: the container does. [`Limits::max_pixels`] is for all frames that are held; [`Limits::max_work`] for
    /// each sample and each picture. `setup` is what the container has besides (after a `BITMAPINFOHEADER`): four bytes for version 8, and for the others
    /// it does not matter.
    ///
    /// # Errors
    /// As [`Error`] says: one that is too large, or has no pixels, or no setup where that is needed.
    pub fn new(
        version: Version,
        size: (u32, u32),
        setup: &[u8],
        limits: Limits,
    ) -> Result<Self, Error> {
        let (width, height) = size;
        let shape = Shape::of(size);
        let pixels = u64::try_from(shape.all()).unwrap_or(u64::MAX).saturating_mul(16 * 16);
        if pixels == 0 {
            return Err(Error::Corrupt("a film without pixels"));
        }
        if width.max(height) > limits.max_side || pixels > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        let setup = if version == Version::Eight {
            Setup::read(setup, shape.down)?
        } else {
            Setup::default()
        };
        Ok(Self {
            version,
            setup,
            size,
            limits,
            work: 0,
            last: None,
            doubt: false,
            known: Known { frames: Vec::new(), pixels },
            samples: Vec::new(),
            reel: Reel::default(),
        })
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

    /// Reads the header of the next sample, and says what it is. One whose data is missing has to be given too, as no data.
    ///
    /// # Errors
    /// As [`Error`] says. The sample counts all the same, and those after it can still be read; but for [`Error::OutOfMemory`],
    /// after which [`Run::len`] says whether it does.
    pub fn push(&mut self, data: &[u8]) -> Result<Said, Error> {
        self.work = 0;
        self.samples.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let read = if data.is_empty() { Ok(None) } else { self.add(data).map(Some) };
        if !matches!(read, Ok(Some(_))) {
            // It may have been one that others are made of.
            self.doubt = true;
        }
        let frame = read.unwrap_or(None);
        let entry = frame.and_then(|number| self.known.frames.get(number));
        let said = entry.map_or(Said::default(), |own| Said {
            shows: true,
            sound: !own.doubt,
            begins: own.is_alone,
        });
        self.samples.push(frame);
        read.map(|_| said)
    }

    /// One picture more.
    fn add(&mut self, data: &[u8]) -> Result<usize, Error> {
        let (is_alone, _) = begin(self.version, &self.setup, &mut Bits::new(data))?;
        let number = self.known.frames.len();
        if number >= FRAMES {
            return Err(Error::Unsupported("so many frames"));
        }
        self.known.frames.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let past = self.last.filter(|_| !is_alone);
        let is_doubted =
            past.and_then(|own| self.known.frames.get(own)).is_none_or(|own| own.doubt);
        let doubt = !is_alone && (self.doubt || is_doubted);
        self.known.frames.push(Entry { is_alone, sample: self.samples.len(), past, doubt });
        (self.last, self.doubt) = (Some(number), false);
        Ok(number)
    }

    /// What is said of the picture of a sample, if it shows any.
    #[must_use]
    pub fn info(&self, sample: usize) -> Option<Info> {
        (*self.samples.get(sample)?)?;
        Some(self.told())
    }

    fn told(&self) -> Info {
        let (width, height) = self.size;
        Info { width, height, pixel: None, rate: None, colour: None, is_progressive: true }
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

    /// [`Self::picture`], where the caller knows better what to keep: see [`crate::Run::picture_by`].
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

    /// [`Self::picture_by`], which tells of each frame just before it is made: see [`crate::Run::picture_told`].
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
        let Some(wanted) = self.samples.get(sample).copied().flatten() else {
            return Ok(None);
        };
        let mut ranks = Worth::default();
        if let Some(worth) = worth {
            let mut work = self.work;
            let paid = (&mut work, self.limits.max_work);
            let own = |own| worth(self.known.sample(own));
            let next = (worth(self.samples.len()), self.last.into_iter());
            ranks = self.reel.worth(&self.known, (self.known.frames.len(), own), next, paid)?;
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
        let missing = Error::Corrupt("a frame that is not there");
        let entry = self.known.frames.get(wanted).ok_or(missing)?;
        let (frame, is_whole) = self.reel.get(wanted).ok_or(missing)?;
        Ok(Some(Picture {
            info: self.told(),
            motion: Motion { is_progressive: true, top_first: true },
            planes: shown(frame, self.size)?,
            complete: *is_whole && !entry.doubt,
        }))
    }

    /// What is still to be decoded for the picture of a sample, if it shows any, as long as nothing that is held is let go of.
    ///
    /// # Errors
    /// [`Error::WorkLimit`] and [`Error::OutOfMemory`]: it takes a little work for each frame before it, a few bytes too.
    pub fn needs(&self, sample: usize) -> Result<Option<Needs>, Error> {
        let Some(wanted) = self.samples.get(sample).copied().flatten() else {
            return Ok(None);
        };
        let plan = self.reel.plan(&self.known, wanted, (&mut 0, self.limits.max_work))?;
        Ok(Some(Needs { frames: plan.todo.len(), pixels: plan.pixels(&self.known) }))
    }

    /// How many pixels the frames have together that are held.
    #[must_use]
    pub fn held(&self) -> u64 {
        self.reel.pixels()
    }

    /// Lets go of what was of no use for longest, until no more than so many pixels are held.
    pub fn let_go(&mut self, pixels: u64) {
        self.reel.let_go(pixels, &Worth::default());
    }

    /// The same, but what is worth least goes first, as [`Self::picture_by`] has it.
    pub fn let_go_by(&mut self, pixels: u64, worth: impl Fn(usize) -> u64) {
        let own = |own| worth(self.known.sample(own));
        let next = (worth(self.samples.len()), self.last.into_iter());
        let paid = (&mut 0, self.limits.max_work);
        // (Without memory for that, by their last use.)
        let ranks = self.reel.worth(&self.known, (self.known.frames.len(), own), next, paid);
        self.reel.let_go(pixels, &ranks.unwrap_or_default());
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
        let plan = self.reel.plan(&self.known, wanted, paid)?;
        self.reel.begin(&plan);
        for (at, &number) in (0..usize::MAX).zip(&plan.todo) {
            each(plan.todo.len().saturating_sub(at));
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            self.room(number, &plan, worth)?;
            let (frame, is_whole) = self.frame(number, data, stop)?;
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            // (What is made of a frame that is not whole is not either.)
            let mut uses = self.known.uses(number).flatten();
            let is_sound = uses.all(|used| self.reel.get(used).is_some_and(|own| own.1));
            self.reel.put(&self.known, number, (frame, is_whole && is_sound));
        }
        Ok(())
    }

    fn room(&mut self, number: usize, plan: &Plan, worth: &Worth) -> Result<(), Error> {
        let own = self.reel.make_room(&self.known, (number, plan), self.limits.max_pixels, worth);
        own.map(|_gone| ()).map_err(|own| {
            let (width, height) = self.size;
            let own = own.into();
            if matches!(own, Error::TooLarge { .. }) {
                Error::TooLarge { width, height }
            } else {
                own
            }
        })
    }

    /// Decodes a frame of which all it is made of is held.
    fn frame<'d>(
        &mut self,
        number: usize,
        data: &impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
    ) -> Result<(Frame, bool), Error> {
        let entry = self.known.frames.get(number);
        let entry = entry.ok_or(Error::Corrupt("a frame that is not there"))?;
        let data = data(entry.sample);
        spend(&mut self.work, self.limits, cost(data))?;
        let shape = Shape::of(self.size);
        let blocks = u64::try_from(shape.all()).unwrap_or(u64::MAX);
        spend(&mut self.work, self.limits, blocks.saturating_mul(BLOCK_WORK))?;
        let past = entry.past.and_then(|own| self.reel.get(own)).map(|own| &own.0);
        make((self.version, &self.setup), self.size, data, past, stop)
    }
}

/// The part of a frame that is to be seen.
fn shown(frame: &Frame, (width, height): (u32, u32)) -> Result<[Layer; 3], Error> {
    let layer = |plane: usize| -> Result<Layer, Error> {
        let (across, _) = frame.shape.plane(plane);
        let long = |own: u32| {
            let own = if plane == 0 { own } else { own.div_ceil(2) };
            usize::try_from(own).unwrap_or(0)
        };
        let (width, height) = (long(width), long(height));
        let mut samples = many(0, 0u8)?;
        samples.try_reserve_exact(width.saturating_mul(height)).map_err(|_e| Error::OutOfMemory)?;
        let rows = frame.planes.get(plane).map_or(&[][..], Vec::as_slice).chunks(across.max(1));
        for row in rows.take(height) {
            samples.extend_from_slice(row.get(..width).unwrap_or_default());
        }
        Ok(Layer { width, height, samples })
    };
    Ok([layer(0)?, layer(1)?, layer(2)?])
}
