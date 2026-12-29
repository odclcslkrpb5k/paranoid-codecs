//! Pictures of a film in any order: which frames each is made of is known from their headers, before any is decoded.

use crate::frame::{Frame, Made, Others, make};
use crate::head::{Head, Kind, Pieces, Setup, blocks};
use crate::{
    BLOCK_WORK, BYTE_WORK, Error, Info, Layer, Limits, PICTURE_WORK, Picture, many, spend,
};
use paranoid_reel::{Film, Plan, Reel, Worth};
use std::sync::atomic::{AtomicBool, Ordering};

/// The most frames of which it is known what they are made of, each of some 100 bytes: 9 hours at 30 a second.
const FRAMES: usize = 1 << 20;
/// An earlier frame that others are made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Anchor {
    number: usize,
    /// Another may have come after it, and been lost.
    doubt: bool,
}

/// A frame, by its header.
#[derive(Debug)]
struct Entry {
    head: Head,
    /// The frame before it, of those that others are made of, and the one after.
    past: Option<Anchor>,
    next: Option<Anchor>,
    /// How far it is from each of both, of 16384 between them.
    apart: [i32; 2],
    /// Something was lost of what it is made of.
    doubt: bool,
}

/// What is said of a sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// It shows a picture. If it does not, the last stays.
    pub shows: bool,
    /// All that it is made of is there, and nothing was lost that may have been part of it, as far as headers say. Where a film is
    /// entered at some picture, others that come after it but are shown before it may be made of what was not read: they are not
    /// sound.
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

/// What headers said of the frames, one for each sample: `None` of one that could not be read.
#[derive(Debug, Default)]
struct Known {
    frames: Vec<Option<Entry>>,
}

impl Film for Known {
    fn uses(&self, number: usize) -> impl Iterator<Item = Option<usize>> {
        let own = self.get(number);
        let all = [own.and_then(|own| own.past), own.and_then(|own| own.next)];
        all.into_iter().flatten().map(|own| Some(own.number))
    }

    fn pixels(&self, number: usize) -> Option<u64> {
        Some(many_blocks(&self.get(number)?.head).saturating_mul(16 * 16))
    }
}

impl Known {
    fn get(&self, number: usize) -> Option<&Entry> {
        self.frames.get(number)?.as_ref()
    }

    /// Whether something was lost before a frame, or it is not there.
    fn is_doubted(&self, own: Option<Anchor>) -> bool {
        own.is_none_or(|own| own.doubt || self.get(own.number).is_none_or(|own| own.doubt))
    }
}

fn many_blocks(head: &Head) -> u64 {
    let (across, down) = blocks(head.size);
    u64::try_from(across.saturating_mul(down)).unwrap_or(u64::MAX)
}

fn cost(data: &[u8]) -> u64 {
    u64::try_from(data.len()).unwrap_or(u64::MAX).saturating_mul(BYTE_WORK)
}

/// A film, or a part of one, whose pictures can be had in any order.
///
/// [`Run::push`] reads the headers of a sample, which takes some microseconds, and [`Run::picture`] decodes what its picture
/// needs and no more. A sample is a picture: its pieces, with a byte and eight for each before them that say where they begin, as Matroska
/// has it and `paranoid-film` gives it. Frames stay for later pictures while there is room for them.
#[derive(Debug)]
pub struct Run {
    limits: Limits,
    setup: Setup,
    work: u64,
    /// The size of the last picture, which one that says none has too.
    size: (u32, u32),
    /// The last two frames that others are made of, the earlier first.
    anchors: [Option<Anchor>; 2],
    /// The last sample that shows a picture others are made of.
    latest: Option<usize>,
    known: Known,
    /// As which of all samples each is to be seen, if that is known.
    places: Vec<Option<usize>>,
    reel: Reel<(Frame, bool)>,
}

/// How far a picture is from the one before it and from the one after, of 16384 between both, by their times.
fn apart(own: u32, [past, next]: [u32; 2]) -> [i32; 2] {
    // (Times begin anew after 8192.)
    let since = |a: u32, b: u32| a.wrapping_sub(b) & 0x1FFF;
    let all = since(next, past);
    [since(own, past), since(next, own)].map(|own| {
        // (Of two that are seen at once, in the middle.)
        let of_all = own.wrapping_shl(14).checked_div(all).unwrap_or(0x2000);
        i32::try_from(of_all).unwrap_or(0x2000)
    })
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
    /// `setup` is what a `RealMedia` file has of a film's pictures, from its length and `VIDO` on: the private part of a track in Matroska too.
    /// [`Limits::max_pixels`] is for all frames that are held; [`Limits::max_work`] for each sample and each picture.
    ///
    /// # Errors
    /// [`Error::Truncated`] or [`Error::Unsupported`] if it is not of such a film.
    pub fn new(limits: Limits, setup: &[u8]) -> Result<Self, Error> {
        let setup = Setup::read(setup)?;
        Ok(Self {
            limits,
            setup,
            work: 0,
            size: setup.size,
            anchors: [None; 2],
            latest: None,
            known: Known::default(),
            places: Vec::new(),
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
        self.places.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    /// Reads the headers of the next sample, and says what it is. One whose data is missing has to be given too, as no data.
    ///
    /// # Errors
    /// As [`Error`] says. The sample counts all the same, and those after it can still be read; but for [`Error::OutOfMemory`],
    /// after which [`Run::len`] says whether it does.
    pub fn push(&mut self, data: &[u8]) -> Result<Said, Error> {
        self.work = 0;
        self.places.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.known.frames.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let number = self.places.len();
        let paid = spend(&mut self.work, self.limits, cost(data));
        let read = paid.and_then(|()| self.scan(data));
        let Ok(entry) = read else {
            // It may have been one that others are made of.
            for own in self.anchors.iter_mut().flatten() {
                own.doubt = true;
            }
            self.known.frames.push(None);
            self.places.push(None);
            return read.map(|_| Said::default());
        };
        let said = Said {
            shows: true,
            sound: !entry.doubt,
            begins: entry.head.kind == Kind::Alone && !entry.doubt,
        };
        let before = number.checked_sub(1);
        let is_between = entry.head.kind == Kind::Between;
        if !is_between {
            // The last of these is seen after all that are between the two.
            if let Some(own) = self.latest.and_then(|own| self.places.get_mut(own)) {
                *own = before;
            }
            self.latest = Some(number);
            let [_, last] = self.anchors;
            self.anchors = [last, Some(Anchor { number, doubt: false })];
        }
        self.known.frames.push(Some(entry));
        self.places.push(before.filter(|_| is_between));
        Ok(said)
    }

    /// Which of all samples a picture is shown as, if films tell no times but those of their samples, as AVI does: pictures that are
    /// between two others are stored after both. `None` if it is not known yet, as no later picture was read that others are made of:
    /// at the end of a film it is the last.
    #[must_use]
    pub fn place(&self, sample: usize) -> Option<usize> {
        *self.places.get(sample)?
    }

    /// Reads the head of a sample, and finds what its picture is made of.
    fn scan(&mut self, data: &[u8]) -> Result<Entry, Error> {
        if self.known.frames.len() >= FRAMES {
            return Err(Error::Unsupported("so many frames"));
        }
        let first = Pieces::new(data).and_then(|own| own.get(0, own.len()));
        let (head, _) = self.setup.piece(first.ok_or(Error::Truncated)?, self.size)?;
        if head.first > 0 {
            return Err(Error::Corrupt("a picture without its beginning"));
        }
        let (width, height) = head.size;
        let pixels = u64::from(width).saturating_mul(height.into());
        if width.max(height) > self.limits.max_side || pixels > self.limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        if head.size != self.size {
            // Nothing is made of a picture of another size.
            self.size = head.size;
            self.anchors = [None; 2];
        }
        let [earlier, last] = self.anchors;
        let (past, next) = match head.kind {
            Kind::Alone => (None, None),
            Kind::Forward => (last, None),
            Kind::Between => (earlier, last),
        };
        let time = |own: Option<Anchor>| {
            own.and_then(|own| self.known.get(own.number)).map_or(head.time, |own| own.head.time)
        };
        let doubt = match head.kind {
            Kind::Alone => false,
            Kind::Forward => self.known.is_doubted(past),
            Kind::Between => self.known.is_doubted(past) || self.known.is_doubted(next),
        };
        Ok(Entry { head, past, next, apart: apart(head.time, [time(past), time(next)]), doubt })
    }

    /// What is said of the picture of a sample, if it shows any.
    #[must_use]
    pub fn info(&self, sample: usize) -> Option<Info> {
        Some(self.said(&self.known.get(sample)?.head))
    }

    fn said(&self, head: &Head) -> Info {
        let ((width, height), (wide, high)) = (head.size, self.setup.size);
        // (Pictures of all sizes are to be seen as large as the film.)
        let pixel = (head.size != self.setup.size && wide > 0 && high > 0)
            .then(|| (wide.saturating_mul(height), high.saturating_mul(width)));
        Info { width, height, pixel }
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

    /// The last two that others are made of: all that a sample after the last one can be made of.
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
            let next = (worth(self.places.len()), self.kept());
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
            info: self.said(&entry.head),
            planes: shown(frame, entry.head.size)?,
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
        let next = (worth(self.places.len()), self.kept());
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
            let (frame, made) = self.frame(number, data, stop)?;
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            // (What is made of a frame that is not whole is not either.)
            let mut uses = self.known.uses(number).flatten();
            let sound = uses.all(|used| self.reel.get(used).is_some_and(|own| own.1));
            let whole = made.whole && !made.lacks && sound;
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
                let size = self.known.get(number).map_or((0, 0), |own| own.head.size);
                Error::TooLarge { width: size.0, height: size.1 }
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
    ) -> Result<(Frame, Made), Error> {
        let missing = Error::Corrupt("a frame that is not there");
        let entry = self.known.get(number).ok_or(missing)?;
        let data = data(number);
        spend(&mut self.work, self.limits, cost(data))?;
        let blocks = many_blocks(&entry.head).saturating_mul(BLOCK_WORK);
        spend(&mut self.work, self.limits, blocks.saturating_add(PICTURE_WORK))?;
        let get = |own: Option<Anchor>| Some(&self.reel.get(own?.number)?.0);
        let others = Others { past: get(entry.past), next: get(entry.next), apart: entry.apart };
        make(&self.setup, &entry.head, data, others, stop)
    }
}

/// The part of a frame that is to be seen.
fn shown(frame: &Frame, all: (u32, u32)) -> Result<[Layer; 3], Error> {
    let layer = |plane: usize| -> Result<Layer, Error> {
        let (across, _) = frame.plane(plane);
        let size = |own: u32| {
            let own = usize::try_from(own).unwrap_or(0);
            if plane > 0 { own.div_ceil(2) } else { own }
        };
        let (width, height) = (size(all.0), size(all.1));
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
