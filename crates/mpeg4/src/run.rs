//! Pictures of a film in any order: which frames each is made of is known from their headers, before any is decoded.

use crate::bits::{Bits, Units};
use crate::frame::{Frame, Made, Other, Others, Shape, make};
use crate::header::{GROUP, Head, Kind, LAYERS, OBJECT, PICTURE, Sequence, Told, colour};
use crate::real::{Clock as RealClock, Setup};
use crate::{
    BLOCK_WORK, BYTE_WORK, Colour, Error, Info, Layer, Limits, Motion, Picture, REAL_WORK,
    TURNED_WORK, many, spend,
};
use paranoid_reel::{Film, Plan, Reel, Worth};
use std::sync::atomic::{AtomicBool, Ordering};

/// The most frames of which it is known what they are made of, each of some 100 bytes: 9 hours at 30 a second.
const FRAMES: usize = 1 << 20;
/// The most times that what is said of the film may change, each of some 200 bytes.
const SEQUENCES: usize = 1 << 12;
/// The most pictures that wait for a sample to be shown with: those that come in one with another. (Between two others there are hardly ever
/// more, and the film says that it has them so.)
const WAITING: usize = 4;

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
    /// Which of those there are.
    sequence: usize,
    head: Head,
    /// Which sample it is in, and where in it its data begins, after its first header.
    sample: usize,
    at: usize,
    /// The frame before it, of those that others are made of, and the one after.
    past: Option<Anchor>,
    next: Option<Anchor>,
    /// It is said that nothing is made of the one before, though there is one.
    spares: bool,
    /// Something was lost of what it is made of.
    doubt: bool,
}

/// What is said of a sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// It shows a picture. If it does not, the last stays: some encoders say of a picture only that it is as the one before.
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

/// What headers said of the frames.
#[derive(Debug, Default)]
struct Known {
    sequences: Vec<Sequence>,
    frames: Vec<Entry>,
}

impl Film for Known {
    fn uses(&self, number: usize) -> impl Iterator<Item = Option<usize>> {
        let own = self.frames.get(number);
        let past = own.and_then(|own| own.past.filter(|_| !own.spares));
        let all = [past, own.and_then(|own| own.next)];
        all.into_iter().flatten().map(|own| Some(own.number))
    }

    fn pixels(&self, number: usize) -> Option<u64> {
        let shape = Shape::of(self.sequence(self.frames.get(number)?)?);
        Some(blocks(shape).saturating_mul(16 * 16))
    }
}

impl Known {
    fn sequence(&self, entry: &Entry) -> Option<&Sequence> {
        self.sequences.get(entry.sequence)
    }

    /// Which sample a frame is in.
    fn sample(&self, number: usize) -> usize {
        self.frames.get(number).map_or(0, |own| own.sample)
    }

    /// Whether something was lost before a frame, or it is not there.
    fn is_doubted(&self, own: Option<Anchor>) -> bool {
        own.is_none_or(|own| own.doubt || self.frames.get(own.number).is_none_or(|own| own.doubt))
    }
}

fn blocks(shape: Shape) -> u64 {
    u64::try_from(shape.across.saturating_mul(shape.down)).unwrap_or(u64::MAX)
}

fn cost(data: &[u8]) -> u64 {
    u64::try_from(data.len()).unwrap_or(u64::MAX).saturating_mul(BYTE_WORK)
}

/// A film, or a part of one, whose pictures can be had in any order.
///
/// [`Run::push`] reads the headers of a sample, which takes some microseconds, and [`Run::picture`] decodes what its picture
/// needs and no more. A sample is a picture with the headers before it, as containers have them. AVI files of `DivX` films have two in
/// one, and later one that is as good as empty: the second counts as that of the later sample, whose data is then not asked for but
/// that of the earlier.
/// Frames stay for later pictures while there is room for them.
#[derive(Debug)]
pub struct Run {
    limits: Limits,
    is_flash: bool,
    /// What a `RealMedia` file says of its pictures, and the time of the last.
    real: Option<(Setup, RealClock)>,
    work: u64,
    sequence: Option<Sequence>,
    colour: Option<Colour>,
    clock: Clock,
    /// Pictures of earlier samples that are still to be shown, the first first.
    waiting: [Option<usize>; WAITING],
    /// The last two frames that others are made of, the earlier first.
    anchors: [Option<Anchor>; 2],
    /// Pictures between the last two of these are said to need the later only.
    is_closed: bool,
    /// The last sample that shows a picture others are made of.
    latest: Option<usize>,
    known: Known,
    samples: Vec<Sample>,
    reel: Reel<(Frame, bool)>,
}

/// A sample: which frame it shows, and as which of all samples that picture is to be seen, if that is known.
#[derive(Clone, Copy, Debug, Default)]
struct Sample {
    frame: Option<usize>,
    place: Option<usize>,
}

/// The time of pictures (§6.3.5), in moments.
#[derive(Clone, Copy, Debug, Default)]
struct Clock {
    /// Whole seconds up to the last two pictures that others are made of.
    seconds: u64,
    before: u64,
    /// When the last of them is, and how long that is after the one before it.
    last: i64,
    apart: i64,
    /// How long a picture is shown, as the first between two others says it.
    each: i64,
}

/// Divided to the nearest.
fn nearest(own: i64, by: i64) -> i64 {
    own.wrapping_add(by.wrapping_shr(1)).checked_div(by).unwrap_or(0)
}

impl Clock {
    /// Goes on to a picture, and writes down how far it is from those that it is made of.
    fn tick(&mut self, told: &mut Told, second: u32) {
        let moment = |seconds: u64| {
            let all = seconds.saturating_mul(second.into()).saturating_add(told.moment.into());
            i64::try_from(all).unwrap_or(i64::MAX)
        };
        if told.kind != Kind::Both {
            self.before = self.seconds;
            self.seconds = self.seconds.saturating_add(told.seconds.into());
            let now = moment(self.seconds);
            self.apart = now.saturating_sub(self.last);
            self.last = now;
            return;
        }
        let Some(head) = &mut told.head else { return };
        let now = moment(self.before.saturating_add(told.seconds.into()));
        let first = self.last.saturating_sub(self.apart);
        let since = now.saturating_sub(first);
        // (What cannot be is as if it were in the middle.)
        let kept = |since: i64, all: i64| {
            let own = i32::try_from(since).ok().zip(i32::try_from(all).ok());
            own.filter(|own| own.0 > 0 && own.1 > own.0)
        };
        if let Some((since, all)) = kept(since, self.apart) {
            head.times = [since, all];
        }
        if self.each <= 0 {
            self.each = since.max(1);
        }
        let of = |own: i64| nearest(own, self.each).saturating_sub(nearest(first, self.each));
        let (since, all) = (of(now).saturating_mul(2), of(self.last).saturating_mul(2));
        head.fields = kept(since, all).map_or([2, 4], |own| [own.0, own.1]);
    }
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
        Self {
            limits,
            is_flash: false,
            real: None,
            work: 0,
            sequence: None,
            colour: None,
            clock: Clock::default(),
            waiting: [None; WAITING],
            anchors: [None; 2],
            is_closed: false,
            latest: None,
            known: Known::default(),
            samples: Vec::new(),
            reel: Reel::default(),
        }
    }

    /// Of a Flash film whose codec is called `FLV1`: Sorenson's H.263. (That has to be said, as it begins like that of telephones.)
    #[must_use]
    pub fn flash(limits: Limits) -> Self {
        Self { is_flash: true, ..Self::new(limits) }
    }

    /// Of a `RealMedia` film whose codec is called `RV10` or `RV20`. `setup` is what the container has of its pictures, from its length and `VIDO` on:
    /// the private part of a track in Matroska too. A sample is the pieces of a picture, with a byte and eight for each before them that say where
    /// they begin, as Matroska has it and `paranoid-film` gives it.
    ///
    /// # Errors
    /// [`Error::Corrupt`] or [`Error::Unsupported`] if it is not of such a film.
    pub fn real(limits: Limits, setup: &[u8]) -> Result<Self, Error> {
        let setup = Setup::read(setup)?;
        Ok(Self { real: Some((setup, RealClock::default())), ..Self::new(limits) })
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

    /// Reads headers that the container has apart from all samples.
    ///
    /// # Errors
    /// As [`Error`] says.
    pub fn setup(&mut self, data: &[u8]) -> Result<(), Error> {
        self.work = 0;
        spend(&mut self.work, self.limits, cost(data))?;
        for unit in (Units { data, at: 0 }) {
            self.told(unit.kind, unit.rest)?;
        }
        Ok(())
    }

    /// Reads the headers of the next sample, and says what it is. One whose data is missing has to be given too, as no data.
    ///
    /// # Errors
    /// As [`Error`] says. The sample counts all the same, and those after it can still be read; but for [`Error::OutOfMemory`],
    /// after which [`Run::len`] says whether it does.
    pub fn push(&mut self, data: &[u8]) -> Result<Said, Error> {
        self.work = 0;
        self.samples.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let paid = spend(&mut self.work, self.limits, cost(data));
        let read = paid.and_then(|()| self.scan(data));
        if read != Ok(true) {
            // It may have been one that others are made of.
            for own in self.anchors.iter_mut().flatten() {
                own.doubt = true;
            }
        }
        // (The first of those that wait, and all others one place further on.)
        let frame =
            self.waiting.iter_mut().rev().fold(None, |next, own| std::mem::replace(own, next));
        let entry = frame.and_then(|number| self.known.frames.get(number));
        let said = entry.map_or(Said::default(), |own| Said {
            shows: true,
            sound: !own.doubt,
            begins: own.is_apart(),
        });
        let number = self.samples.len();
        let before = number.checked_sub(1);
        let is_between = entry.is_some_and(|own| own.head.kind == Kind::Both);
        if entry.is_some() && !is_between {
            // The last of these is seen after all that are between the two.
            if let Some(own) = self.latest.and_then(|own| self.samples.get_mut(own)) {
                own.place = before;
            }
            self.latest = Some(number);
        }
        self.samples.push(Sample { frame, place: before.filter(|_| is_between) });
        read.map(|_| said)
    }

    /// Which of all samples a picture is shown as, if films tell no times but those of their samples, as AVI does: pictures that are
    /// between two others are stored after both. `None` if it is not known yet, as no later picture was read that others are made of:
    /// at the end of a film it is the last.
    #[must_use]
    pub fn place(&self, sample: usize) -> Option<usize> {
        self.samples.get(sample)?.place
    }

    /// Reads what is not a picture.
    fn told(&mut self, kind: u8, data: &[u8]) -> Result<(), Error> {
        match kind {
            OBJECT => self.colour = colour(data),
            GROUP => {
                // (Hours, minutes and seconds; and whether pictures before its first are made of nothing earlier.)
                let mut bits = Bits::new(data);
                let hours = u64::from(bits.read(5));
                let minutes = u64::from(bits.read(6));
                bits.skip(1);
                let seconds = u64::from(bits.read(6));
                let all = hours.saturating_mul(60).saturating_add(minutes);
                self.clock.seconds = all.saturating_mul(60).saturating_add(seconds);
                self.clock.before = self.clock.seconds;
                self.is_closed = bits.flag();
            }
            kind if LAYERS.contains(&kind) => {
                self.sequence = Some(Sequence::read(data, self.colour)?);
                self.clock.each = 0;
            }
            _ => {}
        }
        Ok(())
    }

    /// Reads the headers of a sample: whether all its pictures could be read, and there was one at least, or it said that there is none.
    fn scan(&mut self, data: &[u8]) -> Result<bool, Error> {
        if let Some((setup, clock)) = &mut self.real {
            let (told, film) = setup.told(data, clock)?;
            self.sequence = Some(film);
            self.add(told, 0)?;
            return Ok(true);
        }
        if self.is_flash {
            let (told, film) = Told::flash(data)?;
            self.sequence = Some(film);
            self.add(told, 0)?;
            return Ok(true);
        }
        if let [0, 0, 0x80..=0x83, ..] = data
            && self.sequence.is_none_or(|own| own.is_short)
        {
            let (told, film) = Told::short(data)?;
            self.sequence = Some(film);
            self.add(told, 0)?;
            return Ok(true);
        }
        let mut is_there = false;
        for unit in (Units { data, at: 0 }) {
            if unit.kind != PICTURE {
                self.told(unit.kind, unit.rest)?;
                continue;
            }
            let film = self.sequence.as_mut();
            let film = film.ok_or(Error::Corrupt("a picture of a film nothing is said of"))?;
            film.mend(unit.rest);
            let film = *film;
            let mut told = Told::read(unit.rest, &film)?;
            self.clock.tick(&mut told, film.second);
            self.add(told, unit.at)?;
            is_there = true;
        }
        Ok(is_there)
    }

    /// One picture more.
    fn add(&mut self, told: Told, at: usize) -> Result<(), Error> {
        let sequence = self.sequence.ok_or(Error::Truncated)?;
        sequence.check(self.limits)?;
        let Some(head) = told.head else { return Ok(()) };
        let known = &mut self.known;
        if known.sequences.last() != Some(&sequence) {
            if known.sequences.len() >= SEQUENCES {
                return Err(Error::Unsupported("so many changes"));
            }
            known.sequences.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            let other =
                known.sequences.last().is_some_and(|own| Shape::of(own) != Shape::of(&sequence));
            if other {
                // Nothing is made of a picture of another size.
                self.anchors = [None; 2];
            }
            known.sequences.push(sequence);
        }
        let number = known.frames.len();
        if number >= FRAMES {
            return Err(Error::Unsupported("so many frames"));
        }
        known.frames.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let [earlier, last] = self.anchors;
        let is_apart = head.kind == Kind::Intra;
        let is_both = head.kind == Kind::Both;
        let mut own = Entry {
            sequence: known.sequences.len().saturating_sub(1),
            head,
            sample: self.samples.len(),
            at,
            past: if is_both { earlier } else { last.filter(|_| !is_apart) },
            next: last.filter(|_| is_both),
            spares: if is_both { self.is_closed } else { is_apart },
            doubt: false,
        };
        own.doubt =
            (!own.spares && known.is_doubted(own.past)) || (is_both && known.is_doubted(own.next));
        known.frames.push(own);
        if !is_both && !head.is_spare {
            self.anchors = [last, Some(Anchor { number, doubt: false })];
            // (It is only said of those right after the first of a group.)
            self.is_closed &= is_apart;
        }
        if let Some(to) = self.waiting.iter_mut().find(|own| own.is_none()) {
            *to = Some(number);
        }
        Ok(())
    }

    /// What is said of the picture of a sample, if it shows any.
    #[must_use]
    pub fn info(&self, sample: usize) -> Option<Info> {
        let number = self.samples.get(sample)?.frame?;
        Some(self.known.sequence(self.known.frames.get(number)?)?.info())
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
        let Some(wanted) = self.samples.get(sample).and_then(|own| own.frame) else {
            return Ok(None);
        };
        let mut ranks = Worth::default();
        if let Some(worth) = worth {
            let mut work = self.work;
            let paid = (&mut work, self.limits.max_work);
            let own = |own| worth(self.known.sample(own));
            let next = (worth(self.samples.len()), self.kept());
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
        let sequence = self.known.sequence(entry).ok_or(missing)?;
        let (frame, whole) = self.reel.get(wanted).ok_or(missing)?;
        let motion =
            Motion { is_progressive: !entry.head.has_fields, top_first: entry.head.top_first };
        Ok(Some(Picture {
            info: sequence.info(),
            motion,
            planes: shown(frame, sequence)?,
            complete: *whole && !entry.doubt,
        }))
    }

    /// What is still to be decoded for the picture of a sample, if it shows any, as long as nothing that is held is let go of.
    /// Nothing is decoded, and no data is asked for: so a player can look for a picture that is quickly there.
    ///
    /// # Errors
    /// [`Error::WorkLimit`] and [`Error::OutOfMemory`]: it takes a little work for each frame before it, a few bytes too.
    pub fn needs(&self, sample: usize) -> Result<Option<Needs>, Error> {
        let Some(wanted) = self.samples.get(sample).and_then(|own| own.frame) else {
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
        // (Each time round a frame is found to need another after all: once for each.)
        loop {
            let paid = (&mut self.work, self.limits.max_work);
            let plan = self.reel.plan(&self.known, wanted, paid)?;
            self.reel.begin(&plan);
            let mut again = false;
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
                let entry = self.known.frames.get_mut(number);
                if let Some(own) =
                    entry.filter(|own| made.lacks && own.spares && own.past.is_some())
                {
                    // It was said that it needs no earlier frame; and it does: which may be another than it should be.
                    own.spares = false;
                    let past = own.past;
                    let doubt = self.known.is_doubted(past);
                    if let Some(own) = self.known.frames.get_mut(number) {
                        own.doubt |= doubt;
                    }
                    again = true;
                    break;
                }
                // (What is made of a frame that is not whole is not either.)
                let mut uses = self.known.uses(number).flatten();
                let sound = uses.all(|used| self.reel.get(used).is_some_and(|own| own.1));
                let whole = made.whole && !made.lacks && sound;
                self.reel.put(&self.known, number, (frame, whole));
            }
            if !again {
                return Ok(());
            }
        }
    }

    fn room(&mut self, number: usize, plan: &Plan, worth: &Worth) -> Result<(), Error> {
        let most = self.limits.max_pixels;
        let own = self.reel.make_room(&self.known, (number, plan), most, worth);
        // (The memory of the one that goes is not used again here.)
        own.map(|_gone| ()).map_err(|own| match own {
            paranoid_reel::Error::Full => {
                let entry = self.known.frames.get(number);
                let size =
                    entry.and_then(|own| self.known.sequence(own)).map_or((0, 0), |own| own.size);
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
        let entry = self.known.frames.get(number).ok_or(missing)?;
        let sequence = self.known.sequence(entry).ok_or(missing)?;
        let data = data(entry.sample);
        spend(&mut self.work, self.limits, cost(data))?;
        // (Turning a picture is a sum for each sample of its own.)
        let times = if entry.head.kind == Kind::Warped { TURNED_WORK } else { BLOCK_WORK };
        let times = if self.real.is_some() { REAL_WORK } else { times };
        spend(&mut self.work, self.limits, blocks(Shape::of(sequence)).saturating_mul(times))?;
        let data = data.get(entry.at..).unwrap_or_default();
        let get = |own: Option<Anchor>| {
            let number = own?.number;
            let kind = self.known.frames.get(number)?.head.kind;
            Some(Other { frame: &self.reel.get(number)?.0, kind })
        };
        let others =
            Others { past: get(entry.past.filter(|_| !entry.spares)), next: get(entry.next) };
        make(sequence, &entry.head, data, others, stop)
    }
}

impl Entry {
    /// It is made of nothing else.
    fn is_apart(&self) -> bool {
        self.head.kind == Kind::Intra && !self.doubt
    }
}

/// The part of a frame that is to be seen.
fn shown(frame: &Frame, sequence: &Sequence) -> Result<[Layer; 3], Error> {
    let layer = |plane: usize| -> Result<Layer, Error> {
        let (across, _) = frame.shape.plane(plane);
        let size = |own: u32| {
            let own = usize::try_from(own).unwrap_or(0);
            if plane > 0 { own.div_ceil(2) } else { own }
        };
        let (width, height) = (size(sequence.size.0), size(sequence.size.1));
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
