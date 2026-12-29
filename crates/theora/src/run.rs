//! Pictures of a film in any order: which frames each is made of is known from their headers, before any is decoded.

use crate::bits::Bits;
use crate::frame::Frame;
use crate::layout::Layout;
use crate::make::{Whole, make};
use crate::read::{ALONE, Front, GOLDEN, Read};
use crate::setup::{Head, Setup, packets};
use crate::{
    BYTE_WORK, Error, FRAME_WORK, Layer, Limits, MISSING, Picture, SAMPLE_WORK, bytes, size, spend,
};
use paranoid_reel::{Film, Plan, Reel, Worth};
use std::sync::atomic::{AtomicBool, Ordering};

/// The most frames that are known, each of some 60 bytes: 4 hours and a half at 60 a second.
const FRAMES: usize = 1 << 20;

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

/// A frame by its first bits.
#[derive(Debug)]
struct Entry {
    /// Which sample it is.
    sample: usize,
    /// The frame before, and the last one that began anew: none, if it does so itself.
    uses: Option<[Option<usize>; 2]>,
    /// Something was lost before it, so that it may be made of what it should not.
    doubt: bool,
}

/// All frames that are known. Pixels are those of each.
struct Known {
    frames: Vec<Entry>,
    pixels: u64,
}

impl Film for Known {
    fn uses(&self, number: usize) -> impl Iterator<Item = Option<usize>> {
        let own = self.frames.get(number).and_then(|own| own.uses).unwrap_or_default();
        own.into_iter().flatten().map(Some)
    }

    fn pixels(&self, number: usize) -> Option<u64> {
        self.frames.get(number).map(|_| self.pixels)
    }
}

impl Known {
    fn sample(&self, number: usize) -> usize {
        self.frames.get(number).map_or(usize::MAX, |own| own.sample)
    }
}

/// A film, or a part of one, whose pictures can be had in any order.
pub struct Run {
    limits: Limits,
    work: u64,
    setup: Setup,
    layout: Layout,
    /// The last frame, and the last one that began anew; and whether something was lost since then that they may be made of.
    places: [Option<usize>; 2],
    doubt: bool,
    known: Known,
    reel: Reel<Frame>,
    samples: Vec<(Said, Option<usize>)>,
    /// Room for what is read of a frame.
    read: Read,
}

impl std::fmt::Debug for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Run").field("samples", &self.samples.len()).finish_non_exhaustive()
    }
}

/// What is still to be decoded for a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needs {
    /// Frames, the picture's own among them.
    pub frames: usize,
    /// The pixels that they have together, in whole squares of 16 by 16.
    pub pixels: u64,
}

/// (Not by `From`: with a second kind of error that may become this one, each `?` in a closure would have to say which it means.)
fn of_reel(own: paranoid_reel::Error) -> Error {
    match own {
        paranoid_reel::Error::WorkLimit => Error::WorkLimit,
        paranoid_reel::Error::OutOfMemory => Error::OutOfMemory,
        paranoid_reel::Error::Missing => MISSING,
        paranoid_reel::Error::Full => Error::TooLarge { width: 0, height: 0 },
    }
}

impl Run {
    /// A film with this head: its first three packets as one, as Matroska and `paranoid-film` have them.
    ///
    /// # Errors
    /// As [`Error`] says, if that is not what it was, or a frame is larger than the limits allow.
    pub fn new(head: &[u8], limits: Limits) -> Result<Self, Error> {
        let [first, _, third] = packets(head).ok_or(Error::Truncated)?;
        Self::of(first, third, limits)
    }

    /// The same with its first and its third packet, as in Ogg. (The second one has what is said about the film, and nothing for the decoder.)
    ///
    /// # Errors
    /// As [`Self::new`].
    pub fn of(first: &[u8], third: &[u8], limits: Limits) -> Result<Self, Error> {
        let setup = Setup::read(first, third, limits)?;
        Ok(Self {
            limits,
            work: 0,
            layout: Layout::new(&setup.head)?,
            places: [None; 2],
            // (Nothing is there that the first could be made of.)
            doubt: true,
            known: Known { frames: Vec::new(), pixels: setup.head.pixels() },
            reel: Reel::default(),
            samples: Vec::new(),
            read: Read::default(),
            setup,
        })
    }

    /// What the film says of itself.
    #[must_use]
    pub fn head(&self) -> &Head {
        &self.setup.head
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

    /// Reads the first bits of the next sample, and says what it is. One of no bytes shows the frame before again. For one that is missing
    /// there is [`Self::lost`].
    ///
    /// # Errors
    /// As [`Error`] says. The sample counts all the same, and those after it can still be read; but for [`Error::OutOfMemory`],
    /// after which [`Run::len`] says whether it does.
    pub fn push(&mut self, data: &[u8]) -> Result<Said, Error> {
        self.work = 0;
        self.samples.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let own = spend(&mut self.work, self.limits, bytes(data)).and_then(|()| self.one(data));
        let (said, shown) = if let Ok(number) = own {
            let own = self.known.frames.get(number);
            let begins = own.is_some_and(|own| own.uses.is_none()) && !data.is_empty();
            let sound = own.is_some_and(|own| !own.doubt) && !self.doubt;
            (Said { shows: true, sound, begins }, Some(number))
        } else {
            self.doubt = true;
            (Said::default(), None)
        };
        self.samples.push((said, shown));
        own.map(|_| said)
    }

    /// The next sample is not there. It counts, and shows nothing; and what is made of it is not said to be sound.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`], and then it does not count.
    pub fn lost(&mut self) -> Result<(), Error> {
        self.samples.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.doubt = true;
        self.samples.push((Said::default(), None));
        Ok(())
    }

    /// The frame that a sample shows: its number.
    fn one(&mut self, data: &[u8]) -> Result<usize, Error> {
        if data.is_empty() {
            return self.places[0].ok_or(Error::Corrupt("nothing to show again"));
        }
        let front = Front::read(&mut Bits::new(data))?;
        if !front.is_key && self.places[0].is_none() {
            return Err(Error::Corrupt("a frame made of one that is not there"));
        }
        let number = self.known.frames.len();
        if number >= FRAMES {
            return Err(Error::Unsupported("films of so many frames"));
        }
        self.known.frames.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.doubt &= !front.is_key;
        self.known.frames.push(Entry {
            sample: self.samples.len(),
            uses: (!front.is_key).then_some(self.places),
            doubt: self.doubt,
        });
        self.places = [Some(number), if front.is_key { Some(number) } else { self.places[1] }];
        Ok(number)
    }

    /// What was said of a sample.
    #[must_use]
    pub fn said(&self, sample: usize) -> Said {
        self.samples.get(sample).map_or(Said::default(), |own| own.0)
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

    /// All that a sample after the last one can be made of.
    fn kept(&self) -> impl Iterator<Item = usize> + '_ {
        self.places.into_iter().flatten()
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
        let Some(wanted) = self.samples.get(sample).and_then(|own| own.1) else { return Ok(None) };
        let mut ranks = Worth::default();
        if let Some(worth) = worth {
            let mut work = self.work;
            let paid = (&mut work, self.limits.max_work);
            let own = |own| worth(self.known.sample(own));
            let next = (worth(self.samples.len()), self.kept());
            let count = self.known.frames.len();
            ranks = self.reel.worth(&self.known, (count, own), next, paid).map_err(of_reel)?;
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
        let own = self.reel.get(wanted).ok_or(MISSING)?;
        let mut own = shown(own, self.head())?;
        // (A sample that shows a frame again is not sound if something was lost between.)
        own.complete &= self.said(sample).sound;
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
        let plan = self.reel.plan(&self.known, wanted, paid).map_err(of_reel)?;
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
        let own = |own| worth(self.known.sample(own));
        let next = (worth(self.samples.len()), self.kept());
        let paid = (&mut 0, self.limits.max_work);
        let count = self.known.frames.len();
        // (Without memory for that, by their last use.)
        let ranks = self.reel.worth(&self.known, (count, own), next, paid);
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
        for (left, &number) in (1..=plan.todo.len()).rev().zip(&plan.todo) {
            each(left);
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            let spare = self.room(number, &plan, worth)?;
            let sample = data(self.known.sample(number));
            let long = u64::try_from(sample.len()).unwrap_or(u64::MAX);
            let cost = self.known.pixels.saturating_mul(SAMPLE_WORK);
            let cost =
                cost.saturating_add(long.saturating_mul(BYTE_WORK)).saturating_add(FRAME_WORK);
            spend(&mut self.work, self.limits, cost)?;
            let own = self.make(number, sample, spare, stop);
            if own.is_err() {
                // (Some of what was read may still be there.)
                self.read = Read::default();
            }
            self.reel.put(&self.known, number, own?);
        }
        Ok(())
    }

    /// Makes room for a frame: memory that is there for another, if any is.
    fn room(&mut self, number: usize, plan: &Plan, worth: &Worth) -> Result<Option<Frame>, Error> {
        let most = self.limits.max_pixels;
        let Head { width, height, .. } = self.setup.head;
        self.reel.make_room(&self.known, (number, plan), most, worth).map_err(|own| {
            if own == paranoid_reel::Error::Full {
                Error::TooLarge { width, height }
            } else {
                of_reel(own)
            }
        })
    }

    /// Reads a frame and makes its samples; all it is made of is held.
    fn make(
        &mut self,
        number: usize,
        sample: &[u8],
        spare: Option<Frame>,
        stop: &AtomicBool,
    ) -> Result<Frame, Error> {
        self.read.read(sample, &self.setup, &self.layout)?;
        let uses = self.known.frames.get(number).ok_or(MISSING)?.uses.unwrap_or_default();
        let [before, golden] = uses.map(|own| self.reel.get(own?));
        let mut own = match spare {
            Some(own) => own,
            None => Frame::new(&self.layout)?,
        };
        let (setup, planes) = (&self.setup, &self.layout.planes);
        // (What stays as it was is of the frame before.)
        let is_whole = |own: Option<&Frame>| own.is_some_and(|own| own.is_whole);
        let mut all = self.read.sources.iter();
        let is_of_golden = self.read.sources.contains(&GOLDEN);
        own.is_whole = self.read.is_whole
            && (is_whole(before) || all.all(|own| [ALONE, GOLDEN].contains(own)))
            && (is_whole(golden) || !is_of_golden);
        make(&mut own, &mut self.read, &Whole { setup, planes, before, golden, stop })?;
        Ok(own)
    }
}

/// What a frame shows.
fn shown(own: &Frame, head: &Head) -> Result<Picture, Error> {
    let mut planes = Vec::new();
    planes.try_reserve_exact(3).map_err(|_e| Error::OutOfMemory)?;
    for (number, all) in own.planes.iter().enumerate() {
        // (Of colours all that belongs to a sample that is shown, 4.4.4.)
        let part = |from: u32, long: u32, is_half: bool| {
            let end = from.saturating_add(long);
            let (from, end) =
                if number > 0 && is_half { (from / 2, end.div_ceil(2)) } else { (from, end) };
            (size(from), size(end.saturating_sub(from)))
        };
        let (left, wide) = part(head.offset.0, head.width, head.halves.0);
        let (under, high) = part(head.offset.1, head.height, head.halves.1);
        let mut samples = Vec::new();
        samples.try_reserve_exact(wide.saturating_mul(high)).map_err(|_e| Error::OutOfMemory)?;
        for row in (0..high).rev() {
            let from = under.wrapping_add(row).wrapping_mul(all.wide).wrapping_add(left);
            let row = all.samples.get(from..from.wrapping_add(wide));
            samples.extend_from_slice(row.unwrap_or_default());
        }
        planes.push(Layer { width: wide, height: high, samples });
    }
    Ok(Picture { width: head.width, height: head.height, planes, complete: own.is_whole })
}
