//! Pictures of a film in any order: which frames each is made of is known from their headers, before any is decoded.

use crate::frame::{self, Frame, make, seen};
use crate::head::head;
use crate::{
    BLOCK_WORK, BYTE_WORK, Error, Info, Layer, Limits, PICTURE_WORK, Picture, many, spend,
};
use paranoid_reel::{Film, Plan, Reel, Worth};
use std::sync::atomic::{AtomicBool, Ordering};

/// The most frames of which it is known what they are made of, each of some 100 bytes: 9 hours at 30 a second.
const FRAMES: usize = 1 << 20;
/// The last frame in one of the two places that there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Anchor {
    number: usize,
    /// Another may have come after it, and been lost.
    doubt: bool,
}

/// A frame, by its header.
#[derive(Debug)]
struct Entry {
    size: (u32, u32),
    /// The frame that it is made of: the last in the other place.
    past: Option<Anchor>,
    /// Something was lost of what it is made of.
    doubt: bool,
}

/// What is said of a sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// It shows a picture. If it does not, the last stays.
    pub shows: bool,
    /// All that it is made of is there, and nothing was lost that may have been part of it, as far as headers say.
    pub sound: bool,
    /// Its picture needs nothing before it, nor does any that is shown after it: a [`Run`] can begin here.
    pub begins: bool,
}

/// What is still to be decoded for a picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Needs {
    /// How many frames: none if it is held.
    pub frames: usize,
    /// How many pixels they have together, of which the time they take is made more than of anything else.
    pub pixels: u64,
}

/// How many pixels a frame has as it is held: whole blocks.
fn held(size: (u32, u32)) -> u64 {
    let (width, height) = frame::held(size, 0);
    u64::try_from(width.saturating_mul(height)).unwrap_or(u64::MAX)
}

/// What headers said of the frames, one for each sample: `None` of one that could not be read.
#[derive(Debug, Default)]
struct Known {
    frames: Vec<Option<Entry>>,
}

impl Film for Known {
    fn uses(&self, number: usize) -> impl Iterator<Item = Option<usize>> {
        self.get(number).and_then(|own| own.past).into_iter().map(|own| Some(own.number))
    }

    fn pixels(&self, number: usize) -> Option<u64> {
        self.get(number).map(|own| held(own.size))
    }
}

impl Known {
    fn get(&self, number: usize) -> Option<&Entry> {
        self.frames.get(number)?.as_ref()
    }
}

fn cost(data: &[u8]) -> u64 {
    u64::try_from(data.len()).unwrap_or(u64::MAX).saturating_mul(BYTE_WORK)
}

/// A film, or a part of one, whose pictures can be had in any order.
///
/// [`Run::push`] reads the headers of a sample, which takes some microseconds, and [`Run::picture`] decodes what its picture
/// needs and no more. A sample is a picture. Frames stay for later pictures while there is room for them.
#[derive(Debug)]
pub struct Run {
    limits: Limits,
    work: u64,
    /// The last frames in both places.
    anchors: [Option<Anchor>; 2],
    known: Known,
    reel: Reel<(Frame, bool)>,
}

impl From<paranoid_reel::Error> for Error {
    fn from(own: paranoid_reel::Error) -> Self {
        match own {
            paranoid_reel::Error::WorkLimit => Self::WorkLimit,
            paranoid_reel::Error::OutOfMemory => Self::OutOfMemory,
            paranoid_reel::Error::Missing => Self::Corrupt("a frame that is not there"),
            // (Told with its size where that is known.)
            paranoid_reel::Error::Full => Self::TooLarge { width: 0, height: 0 },
        }
    }
}

impl Run {
    /// [`Limits::max_pixels`] is for all frames that are held; [`Limits::max_work`] for each sample and each picture.
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self { limits, work: 0, anchors: [None; 2], known: Known::default(), reel: Reel::default() }
    }

    /// How much work the last sample or picture was.
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.work
    }

    /// How many samples there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.known.frames.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.known.frames.is_empty()
    }

    /// Reads the headers of the next sample, and says what it is. One whose data is missing has to be given too, as no data.
    ///
    /// # Errors
    /// As [`Error`] says. The sample counts all the same, and those after it can still be read; but for [`Error::OutOfMemory`],
    /// after which [`Run::len`] says whether it does.
    pub fn push(&mut self, data: &[u8]) -> Result<Said, Error> {
        self.work = 0;
        self.known.frames.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let paid = spend(&mut self.work, self.limits, cost(data));
        let read = paid.and_then(|()| self.scan(data));
        let Ok(own) = read else {
            // It may have been one that others are made of.
            for own in self.anchors.iter_mut().flatten() {
                own.doubt = true;
            }
            self.known.frames.push(None);
            return read.map(|_| Said::default());
        };
        let Some((place, entry)) = own else {
            // (The picture before it stays.)
            self.known.frames.push(None);
            return Ok(Said { shows: false, sound: true, begins: false });
        };
        let own = Some(Anchor { number: self.known.frames.len(), doubt: false });
        let (sound, begins) = (!entry.doubt, entry.past.is_none());
        if begins {
            self.anchors = [own; 2];
        } else if let Some(to) = self.anchors.get_mut(place) {
            *to = own;
        }
        self.known.frames.push(Some(entry));
        Ok(Said { shows: true, sound, begins })
    }

    /// Reads the head of a sample, and finds which place it is kept in and what its picture is made of; `None` if it has none.
    fn scan(&mut self, data: &[u8]) -> Result<Option<(usize, Entry)>, Error> {
        if self.known.frames.len() >= FRAMES {
            return Err(Error::Unsupported("so many frames"));
        }
        let Some(head) = head(data)? else { return Ok(None) };
        let (width, height) = head.size;
        let pixels = u64::from(width).saturating_mul(height.into());
        if width.max(height) > self.limits.max_side || pixels > self.limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        if head.is_alone {
            return Ok(Some((head.place, Entry { size: head.size, past: None, doubt: false })));
        }
        let [first, second] = self.anchors;
        let past = if head.place == 0 { second } else { first };
        let past = past.ok_or(Error::Corrupt("a film that does not begin"))?;
        let before = self.known.get(past.number).ok_or(Error::Corrupt("no frame before it"))?;
        if before.size != head.size {
            return Err(Error::Corrupt("a picture of another size than the one before it"));
        }
        let doubt = past.doubt || before.doubt;
        Ok(Some((head.place, Entry { size: head.size, past: Some(past), doubt })))
    }

    /// What is said of the picture of a sample, if it shows any.
    #[must_use]
    pub fn info(&self, sample: usize) -> Option<Info> {
        let (width, height) = self.known.get(sample)?.size;
        Some(Info { width, height })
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

    /// [`Self::picture_by`], which tells of each frame just before it is made: how many there are still to make for the picture, itself
    /// among them. So a player can show how far it is, or set `stop` after some of them: that one is not made then, and those before it
    /// stay. (When and how often `data` is asked for a sample says nothing of that. If a frame turns out to need more than was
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

    /// The last in both places: all that a sample after the last one can be made of.
    fn kept(&self) -> impl Iterator<Item = usize> + '_ {
        self.anchors.iter().flatten().map(|own| own.number)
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
        let wanted = sample;
        if self.known.get(wanted).is_none() {
            return Ok(None);
        }
        let mut ranks = Worth::default();
        if let Some(worth) = worth {
            let mut work = self.work;
            let paid = (&mut work, self.limits.max_work);
            let next = (worth(self.known.frames.len()), self.kept());
            ranks = self.reel.worth(&self.known, (self.known.frames.len(), &worth), next, paid)?;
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
        let entry = self.known.get(wanted).ok_or(missing)?;
        let (frame, whole) = self.reel.get(wanted).ok_or(missing)?;
        Ok(Some(Picture {
            info: Info { width: entry.size.0, height: entry.size.1 },
            planes: shown(frame, entry.size)?,
            complete: *whole && !entry.doubt,
        }))
    }

    /// What is still to be decoded for the picture of a sample, if it shows any, as long as nothing that is held is let go of.
    /// Nothing is decoded, and no data is asked for: so a player can look for a picture that is quickly there.
    ///
    /// # Errors
    /// [`Error::WorkLimit`] and [`Error::OutOfMemory`]: it takes a little work for each frame before it, a few bytes too.
    pub fn needs(&self, sample: usize) -> Result<Option<Needs>, Error> {
        let wanted = sample;
        if self.known.get(wanted).is_none() {
            return Ok(None);
        }
        let plan = self.reel.plan(&self.known, wanted, (&mut 0, self.limits.max_work))?;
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
        let next = (worth(self.known.frames.len()), self.kept());
        let paid = (&mut 0, self.limits.max_work);
        // (Without memory for that, by their last use.)
        let ranks = self.reel.worth(&self.known, (self.known.frames.len(), &worth), next, paid);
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
            let sound = uses.all(|used| self.reel.get(used).is_some_and(|own| own.1));
            let whole = is_whole && sound;
            self.reel.put(&self.known, number, (frame, whole));
        }
        Ok(())
    }

    fn room(&mut self, number: usize, plan: &Plan, worth: &Worth) -> Result<(), Error> {
        let most = self.limits.max_pixels;
        let own = self.reel.make_room(&self.known, (number, plan), most, worth);
        // (The memory of the one that goes is not used again here.)
        own.map(|_gone| ()).map_err(|own| match own {
            paranoid_reel::Error::Full => {
                let (width, height) = self.known.get(number).map_or((0, 0), |own| own.size);
                Error::TooLarge { width, height }
            }
            paranoid_reel::Error::WorkLimit
            | paranoid_reel::Error::OutOfMemory
            | paranoid_reel::Error::Missing => own.into(),
        })
    }

    /// Decodes a frame of which all it is made of is held.
    fn frame<'d>(
        &mut self,
        number: usize,
        data: &impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
    ) -> Result<(Frame, bool), Error> {
        let missing = Error::Corrupt("a frame that is not there");
        let entry = self.known.get(number).ok_or(missing)?;
        let data = data(number);
        spend(&mut self.work, self.limits, cost(data))?;
        // (A cell or a code is for a block at least: so all is charged by blocks and bytes.)
        for plane in 0..3 {
            let (width, height) = frame::held(entry.size, plane);
            let all = u64::try_from(width.saturating_mul(height)).unwrap_or(u64::MAX);
            let blocks = all.wrapping_shr(4);
            spend(&mut self.work, self.limits, blocks.saturating_mul(BLOCK_WORK))?;
        }
        spend(&mut self.work, self.limits, PICTURE_WORK)?;
        let past = entry.past.and_then(|own| Some(&self.reel.get(own.number)?.0));
        // (It had one when it was given.)
        let head = head(data)?.ok_or(missing)?;
        if head.size != entry.size {
            return Err(missing);
        }
        make(&head, past, stop)
    }
}

/// The part of a frame that is to be seen.
fn shown(frame: &Frame, size: (u32, u32)) -> Result<[Layer; 3], Error> {
    let layer = |number: usize| -> Result<Layer, Error> {
        let plane = frame.planes.get(number).ok_or(Error::Corrupt("a plane that is not there"))?;
        let (width, height) = seen(size, number);
        let mut samples = many(0, 0u8)?;
        samples.try_reserve_exact(width.saturating_mul(height)).map_err(|_e| Error::OutOfMemory)?;
        for row in plane.samples.chunks(plane.width.max(1)).take(height) {
            // (They were halves.)
            samples.extend(row.iter().take(width).map(|own| own.wrapping_shl(1)));
        }
        Ok(Layer { width, height, samples })
    };
    Ok([layer(0)?, layer(1)?, layer(2)?])
}
