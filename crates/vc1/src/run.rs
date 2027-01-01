//! Pictures of a film in any order: which frames each is made of is known from their headers, before any is decoded.

use crate::bits::{Bits, Units, code, plain};
use crate::frame::{Frame, Other, Others, Shape, full, make};
use crate::header::{ENTRY, FIELD, Kind, Lines, PICTURE, Profile, SEQUENCE, Sequence, Told};
use crate::{
    BLOCK_WORK, BYTE_WORK, Error, FIELDS_WORK, Info, Layer, Limits, Motion, Picture, many, spend,
};
use paranoid_reel::{Film, Plan, Reel, Worth};
use std::sync::atomic::{AtomicBool, Ordering};

/// The most frames of which it is known what they are made of, each of some 100 bytes: 9 hours at 30 a second.
const FRAMES: usize = 1 << 20;
/// The most times that what is said of the film may change, each of some 200 bytes.
const SEQUENCES: usize = 1 << 12;
/// The most bytes that are looked at for what a picture says of itself before its macroblocks: with windows to look through, some 60.
const HEAD: usize = 256;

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
    told: Told,
    /// Which sample it is in, and where in it its data begins, after its start code.
    sample: usize,
    at: usize,
    /// The frame before it, of those that others are made of, and the one after.
    past: Option<Anchor>,
    next: Option<Anchor>,
    /// Something may be missing of what it is made of, as far as headers say; and something may have been lost, so that it would be made of
    /// another picture than it should be.
    doubt: bool,
    lost: bool,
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
        let all = [own.and_then(|own| own.past), own.and_then(|own| own.next)];
        all.into_iter().flatten().map(|own| Some(own.number))
    }

    fn pixels(&self, number: usize) -> Option<u64> {
        let own = self.frames.get(number)?;
        let shape = Shape::of(self.sequence(own)?, &own.told);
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

    /// Whether something was lost before a frame that is there.
    fn is_lost(&self, own: Option<Anchor>) -> bool {
        own.is_some_and(|own| own.doubt || self.frames.get(own.number).is_none_or(|own| own.lost))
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
/// needs and no more. A sample is a picture with the headers before it, as containers have them.
/// Frames stay for later pictures while there is room for them.
#[derive(Debug)]
pub struct Run {
    limits: Limits,
    work: u64,
    sequence: Option<Sequence>,
    /// How the last picture was rounded, of films whose pictures do not say it.
    rounds: bool,
    /// The last two frames that others are made of, the earlier first.
    anchors: [Option<Anchor>; 2],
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

/// What an MP4's box `dvc1` begins with (SMPTE RP 2025): the number of the advanced profile, and how many bytes come before its headers.
const ADVANCED: u8 = 12;
const BOX: usize = 7;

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
            work: 0,
            sequence: None,
            rounds: false,
            anchors: [None; 2],
            latest: None,
            known: Known::default(),
            samples: Vec::new(),
            reel: Reel::default(),
        }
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

    /// Reads headers that the container has apart from all samples, of a film of the advanced profile (`WVC1`): these as they are, or an MP4's box `dvc1`.
    ///
    /// # Errors
    /// As [`Error`] says.
    pub fn setup(&mut self, data: &[u8]) -> Result<(), Error> {
        self.work = 0;
        spend(&mut self.work, self.limits, cost(data))?;
        // (The first four bits of the box are the profile; headers begin with zeros.)
        let is_box = data.first().is_some_and(|own| own.wrapping_shr(4) == ADVANCED);
        let at = if is_box { BOX } else { 0 };
        for unit in (Units { data, at }) {
            self.told(unit.kind, unit.rest)?;
        }
        Ok(())
    }

    /// Reads what a container says of a film of the other two (`WMV3`): four bytes, and how large its pictures are.
    ///
    /// # Errors
    /// As [`Error`] says.
    pub fn setup_simple(&mut self, data: &[u8], size: (u32, u32)) -> Result<(), Error> {
        self.sequence = Some(Sequence::short(data, size)?);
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
        if !matches!(read, Ok(Some(_))) {
            // It may have been one that others are made of.
            for own in self.anchors.iter_mut().flatten() {
                own.doubt = true;
            }
        }
        let frame = read.unwrap_or(None);
        let entry = frame.and_then(|number| self.known.frames.get(number));
        let said = entry.map_or(Said::default(), |own| Said {
            shows: true,
            sound: !own.doubt,
            begins: own.told.kind == Kind::Intra,
        });
        let number = self.samples.len();
        let before = number.checked_sub(1);
        let is_between = entry.is_some_and(|own| !own.told.kind.is_anchor());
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
            SEQUENCE => {
                self.sequence = Some(Sequence::read(&plain(data)?)?);
            }
            ENTRY => {
                let film = self.sequence.as_mut();
                film.ok_or(Error::Corrupt("an entry of no film"))?.enter(&plain(data)?)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Reads the headers of a sample: which frame it is, if there is one.
    fn scan(&mut self, data: &[u8]) -> Result<Option<usize>, Error> {
        if data.is_empty() {
            return Ok(None);
        }
        // (A film of the simple or the main profile has no start codes, and some containers leave out that of the picture.)
        let is_new = self.sequence.is_none_or(|own| own.profile == Profile::Advanced);
        let zeros = data.iter().position(|own| *own != 0).unwrap_or(0);
        if !is_new || code(data, 0).is_none_or(|own| own.saturating_add(2) != zeros) {
            return self.add(data, 0).map(Some);
        }
        for unit in (Units { data, at: 0 }) {
            if unit.kind == PICTURE {
                return self.add(data, unit.at).map(Some);
            }
            self.told(unit.kind, unit.rest)?;
        }
        Ok(None)
    }

    /// One picture more, whose data begins at some place of its sample.
    fn add(&mut self, data: &[u8], at: usize) -> Result<usize, Error> {
        let sequence =
            self.sequence.ok_or(Error::Corrupt("a picture of a film nothing is said of"))?;
        sequence.check(self.limits)?;
        let own = data.get(at..).unwrap_or_default();
        let own = own.get(..HEAD).unwrap_or(own);
        let mut told = if sequence.profile == Profile::Advanced {
            Told::read(&sequence, &mut Bits::new(&plain(own)?), own.len())
        } else {
            Told::read(&sequence, &mut Bits::new(own), own.len())
        }?;
        if told.pair == [Kind::Intra, Kind::Past] && told.lines == Lines::Fields {
            // Its second field may be made of nothing but the first.
            let mut units = Units { data, at }.filter(|own| own.kind == FIELD);
            let rest = units.next().map_or(&[][..], |own| own.rest);
            let rest = plain(rest.get(..HEAD).unwrap_or(rest))?;
            let second = told.of(1).rest(&sequence, &mut Bits::new(&rest));
            if second.is_ok_and(|own| own.only == Some(true)) {
                told.kind = Kind::Intra;
            }
        }
        let known = &mut self.known;
        if known.sequences.last() != Some(&sequence) {
            if known.sequences.len() >= SEQUENCES {
                return Err(Error::Unsupported("so many changes"));
            }
            known.sequences.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            if known.sequences.last().is_some_and(|own| own.size != sequence.size) {
                // Nothing is made of a picture of another size.
                self.anchors = [None; 2];
            }
            known.sequences.push(sequence);
        }
        let [earlier, last] = self.anchors;
        let get = |own: Option<Anchor>| known.frames.get(own?.number).map(|own| own.told);
        let is_both = told.kind == Kind::Both;
        if let Some(last) = get(last)
            && (told.kind == Kind::Same || !told.kind.is_anchor())
        {
            // (These do not say it; and what is as another picture has the contrast that it has.)
            told.is_small = last.is_small;
            if told.kind == Kind::Same {
                told.is_flat = last.is_flat;
            }
        }
        if sequence.profile != Profile::Advanced {
            // (§8.3.7.)
            match told.kind {
                Kind::Intra | Kind::Alone => self.rounds = true,
                Kind::Past => self.rounds = !self.rounds,
                Kind::Both | Kind::Same => {}
            }
            told.rounds = self.rounds;
        }
        let number = known.frames.len();
        if number >= FRAMES {
            return Err(Error::Unsupported("so many frames"));
        }
        known.frames.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let is_apart = told.kind.is_apart();
        let past = if is_both { earlier } else { last.filter(|_| !is_apart) };
        let next = last.filter(|_| is_both);
        let doubt = (!is_apart && known.is_doubted(past)) || (is_both && known.is_doubted(next));
        let is_lost = known.is_lost(past) || known.is_lost(next);
        let head = known.sequences.len().saturating_sub(1);
        known.frames.push(Entry {
            sequence: head,
            told,
            sample: self.samples.len(),
            at,
            past,
            next,
            doubt,
            lost: is_lost,
        });
        if told.kind.is_anchor() {
            self.anchors = [last, Some(Anchor { number, doubt: false })];
        }
        Ok(number)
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
        let motion = Motion {
            is_progressive: entry.told.lines == Lines::Whole,
            top_first: entry.told.top_first,
        };
        Ok(Some(Picture {
            info: sequence.info(),
            motion,
            planes: shown(frame, entry.told.is_flat)?,
            complete: *whole && !entry.lost,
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
        let paid = (&mut self.work, self.limits.max_work);
        let plan = self.reel.plan(&self.known, wanted, paid)?;
        self.reel.begin(&plan);
        for (at, &number) in (0..usize::MAX).zip(&plan.todo) {
            each(plan.todo.len().saturating_sub(at));
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            self.room(number, &plan, worth)?;
            let (frame, whole) = self.frame(number, data, stop)?;
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            // (What is made of a frame that is not whole is not either.)
            let mut uses = self.known.uses(number).flatten();
            let sound = uses.all(|used| self.reel.get(used).is_some_and(|own| own.1));
            self.reel.put(&self.known, number, (frame, whole && sound));
        }
        Ok(())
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
    ) -> Result<(Frame, bool), Error> {
        let missing = Error::Corrupt("a frame that is not there");
        let entry = self.known.frames.get(number).ok_or(missing)?;
        let sequence = self.known.sequence(entry).ok_or(missing)?;
        let data = data(entry.sample);
        spend(&mut self.work, self.limits, cost(data))?;
        let shape = Shape::of(sequence, &entry.told);
        let each = if entry.told.lines == Lines::Whole { BLOCK_WORK } else { FIELDS_WORK };
        spend(&mut self.work, self.limits, blocks(shape).saturating_mul(each))?;
        let get = |own: Option<Anchor>| {
            let number = own?.number;
            let told = &self.known.frames.get(number)?.told;
            Some(Other { frame: &self.reel.get(number)?.0, told })
        };
        let others = Others { past: get(entry.past), next: get(entry.next) };
        make(sequence, &entry.told, (data, entry.at), others, stop)
    }
}

/// The part of a frame that is to be seen, and as it is to be seen if it has half the contrast.
fn shown(frame: &Frame, is_flat: bool) -> Result<[Layer; 3], Error> {
    let layer = |plane: usize| -> Result<Layer, Error> {
        let (across, _) = frame.shape.plane(plane);
        let (width, height) = frame.shape.seen(plane);
        let mut samples = many(0, 0u8)?;
        samples.try_reserve_exact(width.saturating_mul(height)).map_err(|_e| Error::OutOfMemory)?;
        let rows = frame.planes.get(plane).map_or(&[][..], Vec::as_slice).chunks(across.max(1));
        for row in rows.take(height) {
            samples.extend_from_slice(row.get(..width).unwrap_or_default());
        }
        if is_flat {
            for own in &mut samples {
                *own = full(*own);
            }
        }
        Ok(Layer { width, height, samples })
    };
    Ok([layer(0)?, layer(1)?, layer(2)?])
}

#[cfg(test)]
impl Run {
    /// Whether a picture is made as the one is that comes after it, if it is made of that: §7.1.1.15 wants it. And whether the same field
    /// comes first in both: `FFmpeg` takes the motions of its first field for the first, and §10.4.5.6 those of the upper for the upper.
    pub(crate) fn is_alike(&self, picture: usize) -> bool {
        let get = |own: usize| {
            let own = self.known.frames.get(own)?;
            let is_later = own.told.lines == Lines::Fields && !own.told.top_first;
            Some(((own.told.lines, is_later), own.next))
        };
        let next =
            self.known.frames.get(picture).and_then(|own| self.known.frames.get(own.next?.number));
        if let Some(next) = next
            && next.told.kind == Kind::Same
        {
            // (`FFmpeg` goes on to see the picture before as the one before that was to be seen.)
            let past = next.past.and_then(|own| self.known.frames.get(own.number));
            if past.is_some_and(|own| own.told.light != [None; 2]) {
                return false;
            }
        }
        let Some((lines, Some(next))) = get(picture) else { return true };
        get(next.number).is_none_or(|(own, _)| own == lines)
    }

    /// What a picture is made of, and whether it is stored with half the contrast.
    pub(crate) fn contrast(&self, picture: usize) -> (Kind, bool) {
        let own = self.known.frames.get(picture).map(|own| own.told);
        own.map_or((Kind::Same, false), |own| (own.kind, own.is_flat))
    }

    /// The number that says the scale of a picture, and whether it is made of nothing else; if it is more than another again.
    pub(crate) fn scale(&self, picture: usize) -> Option<(bool, u8)> {
        let own = self.known.frames.get(picture)?.told;
        (own.kind != Kind::Same).then_some((own.kind == Kind::Intra, own.scale.index))
    }
}
