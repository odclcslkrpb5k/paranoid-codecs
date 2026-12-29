//! Pictures of a film in any order: which frames each is made of is known from their headers, before any is decoded.

use crate::bits::{Bits, Units};
use crate::frame::{Frame, Made, Others, Part, Shape, Ways, make};
use crate::header::{
    EXTENSION, GROUP, Head, Kind, Lines, OF_DISPLAY, OF_LAYERS, OF_PICTURE, OF_SEQUENCE,
    OF_WEIGHTS, PICTURE, SEQUENCE, SLICES, Sequence, Weights, reload,
};
use crate::{BLOCK_WORK, BYTE_WORK, Error, Info, Layer, Limits, Picture, many, spend};
use paranoid_reel::{Film, Plan, Reel, Worth};
use std::sync::atomic::{AtomicBool, Ordering};

/// The most frames of which it is known what they are made of, each of some 100 bytes: 9 hours at 30 a second.
const FRAMES: usize = 1 << 20;
/// The most times that what is said of the film may change, each of some 100 bytes.
const SEQUENCES: usize = 1 << 12;
/// The most different weights, each of 256 bytes: 16 MiB.
const WEIGHTS: usize = 1 << 16;
/// Among how many of the last weights the same are looked for: some films go from one to another and back.
const LAST_WEIGHTS: usize = 16;

/// An earlier frame that others are made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Anchor {
    number: usize,
    /// Another may have come after it, and been lost.
    doubt: bool,
}

/// The headers of a frame or of its two fields, each with the number of its weights.
type Heads = [Option<(Head, usize)>; 2];

/// A frame, by its header.
#[derive(Debug)]
struct Entry {
    /// Which of those there are.
    sequence: usize,
    /// One, or two fields.
    heads: Heads,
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
    /// It shows a picture.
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
    weights: Vec<Weights>,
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

    /// The number of some weights.
    fn weigh(&mut self, own: &Weights) -> Result<usize, Error> {
        let last = (0..usize::MAX).zip(&self.weights).rev().take(LAST_WEIGHTS);
        if let Some((number, _)) = last.into_iter().find(|(_, old)| *old == own) {
            return Ok(number);
        }
        let number = self.weights.len();
        if number >= WEIGHTS {
            return Err(Error::Unsupported("so many changes"));
        }
        self.weights.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.weights.push(*own);
        Ok(number)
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
/// needs and no more. A sample is one frame, or the two fields of one, with the headers before it, as containers have them.
/// Frames stay for later pictures while there is room for them.
#[derive(Debug)]
pub struct Run {
    limits: Limits,
    threads: usize,
    work: u64,
    sequence: Option<Sequence>,
    weights: Weights,
    /// The last two frames that others are made of, the earlier first.
    anchors: [Option<Anchor>; 2],
    /// Pictures between the last two of these are said to need the later only.
    is_closed: bool,
    known: Known,
    samples: Vec<(Said, Option<usize>)>,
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
        Self {
            limits,
            threads: 1,
            work: 0,
            sequence: None,
            weights: [[0; 64]; 4],
            anchors: [None; 2],
            is_closed: false,
            known: Known::default(),
            samples: Vec::new(),
            reel: Reel::default(),
        }
    }

    /// On up to `threads` threads (the `threads` feature): they change nothing but time.
    #[cfg(feature = "threads")]
    #[must_use]
    pub fn on_threads(self, threads: std::num::NonZeroUsize) -> Self {
        Self { threads: threads.get(), ..self }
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
        self.scan(data).map(|_| ())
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
        let read = paid.and_then(|()| self.scan(data)).and_then(|own| match own {
            Some((heads, at)) => self.add(heads, at).map(Some),
            None => Ok(None),
        });
        let number = read.unwrap_or(None);
        let entry = number.and_then(|number| self.known.frames.get(number));
        if entry.is_none() {
            // It may have been one that others are made of.
            for own in self.anchors.iter_mut().flatten() {
                own.doubt = true;
            }
        }
        let said = entry.map_or(Said::default(), |own| Said {
            shows: true,
            sound: !own.doubt,
            begins: own.is_apart(),
        });
        self.samples.push((said, number));
        read.map(|_| said)
    }

    /// Reads headers up to the data of a picture: what it says of itself, and where its data begins.
    fn scan(&mut self, data: &[u8]) -> Result<Option<(Heads, usize)>, Error> {
        let mut heads: Heads = [None, None];
        let mut begins = 0;
        let mut own: Option<Head> = None;
        for unit in (Units { data, at: 0 }) {
            match unit.kind {
                SEQUENCE => {
                    let (own, weights) = Sequence::read(unit.rest)?;
                    self.sequence = Some(own);
                    self.weights = weights;
                }
                GROUP => {
                    // (After the time of its first picture.)
                    let mut bits = Bits::new(unit.rest);
                    bits.skip(25);
                    self.is_closed = bits.flag();
                }
                EXTENSION => self.extend(unit.rest, &mut own)?,
                PICTURE => {
                    let head = Head::read(unit.rest)?;
                    // (Of two fields, where the first begins.)
                    if heads.iter().all(Option::is_none) {
                        begins = unit.at;
                    }
                    if heads.iter().flatten().count() > 1 {
                        break;
                    }
                    own = Some(head);
                }
                kind if SLICES.contains(&kind) => {
                    let Some(head) = own.take() else { continue };
                    let weights = self.known.weigh(&self.weights)?;
                    let [first, second] = &mut heads;
                    match first {
                        None => *first = Some((head, weights)),
                        // A field, whose other one it is.
                        Some((first, _))
                            if first.lines != head.lines && head.lines != Lines::All =>
                        {
                            *second = Some((head, weights));
                        }
                        Some(_) => break,
                    }
                    if second.is_some() || first.is_some_and(|own| own.0.lines == Lines::All) {
                        break;
                    }
                }
                _ => {}
            }
        }
        Ok(heads.iter().any(Option::is_some).then_some((heads, begins)))
    }

    fn extend(&mut self, data: &[u8], head: &mut Option<Head>) -> Result<(), Error> {
        let mut bits = Bits::new(data);
        let what = bits.read(4);
        let Some(sequence) = &mut self.sequence else { return Ok(()) };
        match (what, head) {
            (OF_SEQUENCE, _) => sequence.extend(bits),
            (OF_DISPLAY, _) => {
                sequence.show(bits);
                Ok(())
            }
            (OF_WEIGHTS, _) => {
                reload(bits, &mut self.weights);
                Ok(())
            }
            (OF_LAYERS, _) => Err(Error::Unsupported("a film in layers")),
            (OF_PICTURE, Some(head)) => head.extend(bits),
            _ => Ok(()),
        }
    }

    /// One frame more: its number.
    fn add(&mut self, heads: Heads, at: usize) -> Result<usize, Error> {
        let sequence =
            self.sequence.ok_or(Error::Corrupt("a picture of a film nothing is said of"))?;
        sequence.check(self.limits)?;
        let [first, second] = heads;
        let (first, _) = first.ok_or(Error::Truncated)?;
        if first.lines != Lines::All && sequence.is_progressive {
            return Err(Error::Corrupt("a field of a film that has none"));
        }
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
        let is_apart = matches!(first.kind, Kind::Intra | Kind::Rough);
        let is_both = first.kind == Kind::Both;
        let kinds = |kind: Kind| second.is_some_and(|own| own.0.kind == kind);
        let mut own = Entry {
            sequence: known.sequences.len().saturating_sub(1),
            heads,
            sample: self.samples.len(),
            at,
            past: if is_both {
                earlier
            } else {
                last.filter(|_| !is_apart || kinds(Kind::Forward))
            },
            next: last.filter(|_| is_both),
            // (After a field made of nothing else, the other is to be made of that one only: §7.6.3.5.)
            spares: if is_both { self.is_closed } else { is_apart },
            doubt: false,
        };
        own.doubt =
            (!own.spares && known.is_doubted(own.past)) || (is_both && known.is_doubted(own.next));
        known.frames.push(own);
        if !is_both {
            self.anchors = [last, Some(Anchor { number, doubt: false })];
            // (It is only said of those right after the first of a group.)
            self.is_closed &= is_apart;
        }
        Ok(number)
    }

    /// What is said of the picture of a sample, if it shows any.
    #[must_use]
    pub fn info(&self, sample: usize) -> Option<Info> {
        let number = self.samples.get(sample)?.1?;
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
        let Some(wanted) = self.samples.get(sample).and_then(|own| own.1) else {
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
        let [first, _] = &entry.heads;
        let mut motion = first.as_ref().ok_or(missing)?.0.motion;
        if let Some(lines) = first.as_ref().and_then(|own| own.0.lines.first()) {
            // (Of two fields the one that comes first is shown first.)
            motion.top_first = lines == 0;
            motion.is_progressive = false;
            motion.repeats = false;
        }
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
        let Some(wanted) = self.samples.get(sample).and_then(|own| own.1) else {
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
            for (at, &number) in plan.todo.iter().enumerate() {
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
        spend(&mut self.work, self.limits, blocks(Shape::of(sequence)).saturating_mul(BLOCK_WORK))?;
        let mut parts = [const { None }; 2];
        let mut units = Units { data, at: entry.at };
        for (part, head) in parts.iter_mut().zip(entry.heads) {
            let Some((head, weights)) = head else { break };
            let weights = self.known.weights.get(weights).ok_or(missing)?;
            let slices = slices(&mut units, sequence, head.lines)?;
            *part = Some(Part { head, weights, slices });
        }
        let get = |own: Option<Anchor>| Some(&self.reel.get(own?.number)?.0);
        let others = Others {
            past: get(entry.past.filter(|_| !entry.spares)),
            next: get(entry.next),
            first: None,
        };
        let ways = Ways { threads: self.threads, stop };
        make(sequence, &parts, others, ways)
    }
}

impl Entry {
    /// It is made of nothing else: at most its second field of its first.
    fn is_apart(&self) -> bool {
        let [first, _] = &self.heads;
        first.is_some_and(|own| matches!(own.0.kind, Kind::Intra | Kind::Rough)) && !self.doubt
    }
}

/// The slices of a picture, up to the header of the next, each with the row it begins in.
fn slices<'a>(
    units: &mut Units<'a>,
    sequence: &Sequence,
    lines: Lines,
) -> Result<Vec<(usize, &'a [u8])>, Error> {
    let mut all = Vec::new();
    let rows = Shape::of(sequence).down;
    let rows = if lines == Lines::All { rows } else { rows.wrapping_div(2) };
    for unit in units {
        if unit.kind == PICTURE {
            break;
        }
        if !SLICES.contains(&unit.kind) {
            continue;
        }
        let mut row = usize::from(unit.kind).saturating_sub(1);
        if sequence.is_tall() {
            // (3 bits more, of 128 rows each.)
            let more = unit.rest.first().copied().unwrap_or(0).wrapping_shr(5);
            row = row.wrapping_add(usize::from(more).wrapping_mul(128));
        }
        if row >= rows {
            continue;
        }
        all.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        all.push((row, unit.rest));
    }
    Ok(all)
}

/// The part of a frame that is to be seen.
fn shown(frame: &Frame, sequence: &Sequence) -> Result<[Layer; 3], Error> {
    let layer = |plane: usize| -> Result<Layer, Error> {
        let (wide, high) = frame.shape.block(plane);
        let (across, _) = frame.shape.plane(plane);
        let size = |own: u32, by: usize| {
            let own = usize::try_from(own).unwrap_or(0);
            if by == 8 { own.div_ceil(2) } else { own }
        };
        let (width, height) = (size(sequence.size.0, wide), size(sequence.size.1, high));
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
