//! Pictures of a film in any order: which frames each is made of is known from their headers, before any is decoded.

use crate::bits::{Bits, Units, plain};
use crate::frame::{Frame, Planes, Sample, Shape};
use crate::header::{FIRST_SLICE, Kind, Lines, MESSAGE, PARAMETERS, PART, SEQUENCE, SLICE, Slice};
use crate::order::{Buffer, Held, List, Now, Placed};
use crate::parallel;
use crate::picture::{Head, Meant, Others, Past, Spare, Stored, Told, Tools, Whole, made, told};
use crate::sets::{Parameters, Sequence};
use crate::slice::Read;
use crate::split;
use crate::{BLOCK_WORK, BYTE_WORK, Error, Info, Layer, Limits, Picture, Samples, spend};
use paranoid_reel::{Film, Places, Plan, Reel, Worth};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

/// The most frames of which it is known what they are made of: 9 hours at 30 a second.
const FRAMES: usize = 1 << 20;
/// The most times that parameters may change.
const CHANGES: usize = 1 << 12;
/// The most bytes that the header of a slice has: 64 weights of 13 bytes at the most, 66 orders and 64 changes of 8 or less.
pub(crate) const HEADER: usize = 2048;

/// The work of a slice's header: its two lists are laid out from up to 32 fields, each looked for among 16.
const SLICE_WORK: u64 = 3000;
/// The message that says from where on all is sound (§D.1.1).
const RECOVERY: usize = 6;

/// Units that come before those of a picture (Table 7-1): what tells where one begins, and some that say more.
pub(crate) const DELIMITER: u8 = 9;
pub(crate) const PREFIX: u8 = 14;
pub(crate) const LAST_HEADER: u8 = 18;

/// What is said of a sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// It shows a picture.
    pub shows: bool,
    /// All that it is made of is there, as far as headers say. After a film was entered in the middle, or something was lost, that is so
    /// again from the next picture on that is made of no other, or from where the film says so (`recovery_point`): by the order in
    /// which they are shown. Those that come after it, but are shown before it, may be made of what was not read.
    pub sound: bool,
    /// Its picture needs nothing before it, nor should any that is shown after it: a [`Run`] can begin here.
    pub begins: bool,
    /// Pictures are shown in this order.
    pub turn: i64,
}

/// A frame, or one field of it, by its headers.
#[derive(Debug)]
pub(crate) struct Part {
    /// Which sample it is in, and where its first slice begins there.
    pub(crate) sample: usize,
    pub(crate) at: usize,
    pub(crate) sets: usize,
    pub(crate) sequence: usize,
    pub(crate) now: Now,
    /// What is held of others before it.
    pub(crate) held: Vec<Held>,
}

#[derive(Debug)]
pub(crate) struct Entry {
    pub(crate) parts: [Option<Part>; 2],
    /// When it is shown: after all before a new beginning, and by its order from there.
    turn: (u32, [i32; 2]),
    has: u8,
    /// The frames that it is made of.
    uses: Vec<usize>,
    kind: Kind,
    /// Something is missing that it is made of.
    doubt: bool,
    /// The film can be entered with it.
    begins: bool,
}

/// Which parameters are meant by each number.
type Table<const N: usize> = [Option<u16>; N];

#[derive(Debug, Default)]
pub(crate) struct Known {
    pub(crate) sequences: Vec<Sequence>,
    pub(crate) parameters: Vec<(Parameters, usize)>,
    tables: Vec<Table<256>>,
    pub(crate) frames: Vec<Entry>,
}

impl Entry {
    /// When it is shown, by the first of its fields.
    fn turn(&self) -> (u32, i32) {
        let (epoch, order) = self.turn;
        let order = match self.has {
            1 => order[0],
            2 => order[1],
            _ => order[0].min(order[1]),
        };
        (epoch, order)
    }
}

impl Known {
    /// How many frames may be stored before this one, and shown after it.
    fn late(&self, own: &Entry) -> usize {
        let part = own.parts[0].as_ref();
        part.and_then(|own| self.sequences.get(own.sequence)).map_or(0, Sequence::late)
    }
}

/// A film, or a part of one, whose pictures can be had in any order.
#[derive(Debug)]
pub struct Run {
    limits: Limits,
    work: u64,
    /// Units have their length before them, in so many bytes; or start codes, if none.
    long: usize,
    /// The sequences and parameters that slices mean now.
    sequences: Table<32>,
    /// Those that were told before their sequence was; or before it changed.
    told: Vec<Vec<u8>>,
    table: Table<256>,
    is_changed: bool,
    /// Which of all tables is as this one, once a slice went by it.
    now: usize,
    buffer: Buffer,
    epoch: u32,
    /// From this turn on all is sound, as far as is known.
    sure: Option<i64>,
    /// It will be from the picture with this number on.
    recovers: Option<u32>,
    known: Known,
    samples: Vec<(Said, Option<usize>)>,
    places: Places,
    reel: Reel<Whole>,
    threads: usize,
    /// How many frames after the one that is wanted may be read with it, and those that were, but are not made yet.
    ahead: usize,
    ready: Vec<(usize, Told)>,
    spare: Spare,
}

/// The picture that is read.
struct Open {
    slice: Slice,
    placed: Placed,
    frame: usize,
    /// All will be sound after so many more pictures, it says.
    recovers: Option<u32>,
    /// Something is not there that it chooses from.
    lacks: bool,
}

pub(crate) fn turn((epoch, order): (u32, i32)) -> i64 {
    i64::from(epoch).wrapping_shl(32).saturating_add(order.into())
}

impl Run {
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            work: 0,
            long: 0,
            sequences: [None; 32],
            told: Vec::new(),
            table: [None; 256],
            is_changed: true,
            now: 0,
            buffer: Buffer::default(),
            epoch: 0,
            sure: None,
            recovers: None,
            known: Known::default(),
            samples: Vec::new(),
            places: Places::default(),
            reel: Reel::default(),
            threads: 1,
            ahead: 0,
            ready: Vec::new(),
            spare: Spare::default(),
        }
    }

    /// On up to `threads` threads (the `threads` feature): they change nothing but time.
    #[cfg(feature = "threads")]
    #[must_use]
    pub fn on_threads(self, threads: std::num::NonZeroUsize) -> Self {
        Self { threads: threads.get(), ..self }
    }

    /// When a picture is asked for, up to so many frames after it (as they are stored) may be read with it, by threads that would have
    /// nothing to do; all but their samples, which are made when they are asked for. That is for one who wants the next pictures soon:
    /// much of a frame can only be read by one thread. The data of samples up to so many later is asked for then; for one that is not
    /// there it may be empty, if that sample is never asked for with other data. What is read so is held besides
    /// [`Limits::max_pixels`]: about 250 bytes a macroblock, and 4 for each number that is stored.
    pub fn read_ahead(&mut self, frames: usize) {
        self.ahead = frames;
    }

    /// Work that is counted anew, and what it may be.
    pub(crate) fn begin_work(&mut self) -> (&mut u64, Limits) {
        self.work = 0;
        (&mut self.work, self.limits)
    }

    /// What is known of all frames, and how units are told apart.
    pub(crate) fn known(&self) -> (&Known, usize) {
        (&self.known, self.long)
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

    /// Reads headers that the container has apart from all samples: those of MP4 and Matroska (`avcC`, ISO/IEC 14496-15 §5.3.3.1), after
    /// which units have their length before them, or units with start codes.
    ///
    /// # Errors
    /// As [`Error`] says.
    pub fn setup(&mut self, data: &[u8]) -> Result<(), Error> {
        self.work = 0;
        let cost = u64::try_from(data.len()).unwrap_or(u64::MAX).saturating_mul(BYTE_WORK);
        spend(&mut self.work, self.limits, cost)?;
        let Some((&[version, _, _, _, long, count], mut rest)) = data.split_first_chunk::<6>()
        else {
            return Err(Error::Truncated);
        };
        if version == 0 {
            self.long = 0;
            return self.scan(data).map(|_| ());
        }
        self.long = usize::from(long & 3).saturating_add(1);
        let mut plains = Vec::new();
        // Sequences, and then parameters: how many there are, and each with its length before it.
        for count in [Some(count & 31), None] {
            let count = if let Some(own) = count {
                own
            } else {
                let (&own, after) = rest.split_first().ok_or(Error::Truncated)?;
                rest = after;
                own
            };
            for _ in 0..count {
                let (head, after) = rest.split_first_chunk::<2>().ok_or(Error::Truncated)?;
                let long = usize::from(u16::from_be_bytes(*head));
                let (unit, after) = after.split_at_checked(long).ok_or(Error::Truncated)?;
                rest = after;
                let Some((&head, body)) = unit.split_first() else { continue };
                plain(body, &mut plains)?;
                match head & 31 {
                    SEQUENCE => self.learn(&plains)?,
                    PARAMETERS => self.learn_more(&plains)?,
                    _ => {}
                }
            }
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
        self.places.reserve().map_err(|_e| Error::OutOfMemory)?;
        let cost = u64::try_from(data.len()).unwrap_or(u64::MAX).saturating_mul(BYTE_WORK);
        let paid = spend(&mut self.work, self.limits, cost);
        let read = paid.and_then(|()| self.scan(data));
        let number = read.unwrap_or(None);
        let said = self.tell(number);
        // (The second field of a frame belongs to the first.)
        let is_new = self.samples.last().is_none_or(|own| own.1 != number);
        let entry = number.and_then(|own| self.known.frames.get(own)).filter(|_| is_new);
        let late = entry.map_or(0, |own| self.known.late(own));
        self.places.add(entry.map(Entry::turn), late);
        self.samples.push((said, number));
        read.map(|_| said)
    }

    fn tell(&self, number: Option<usize>) -> Said {
        let entry = number.and_then(|number| self.known.frames.get(number));
        entry.map_or(Said::default(), |own| Said {
            shows: true,
            sound: !own.doubt,
            begins: own.begins,
            turn: turn(own.turn()),
        })
    }

    /// What is said of a sample now: of one with one field only, more may be known since the other came.
    #[must_use]
    pub fn said(&self, sample: usize) -> Said {
        self.tell(self.number(sample))
    }

    /// Which of all samples this one is shown as, for films that tell no times but those of their samples, as AVI does. `None` if it is not known yet: a
    /// picture that is still to come may be shown earlier. How many of those there may be the film says, and 16 is the most.
    #[must_use]
    pub fn place(&self, sample: usize) -> Option<usize> {
        self.places.place(sample)
    }

    /// The samples whose pictures one is made of. Of a frame whose fields are in two samples it is both; and for the second of two fields the sample of
    /// the first is one of them.
    pub fn uses(&self, sample: usize) -> impl Iterator<Item = usize> {
        let get = |number: usize| self.known.frames.get(number);
        let own = self.number(sample).and_then(get);
        let both = |own: &Entry| {
            let [one, other] = own.parts.each_ref().map(|own| own.as_ref().map(|own| own.sample));
            [one, other.filter(|_| one != other)].into_iter().flatten()
        };
        let first =
            own.and_then(|own| Some(own.parts[0].as_ref()?.sample)).filter(|own| *own < sample);
        let others = own.map_or(&[][..], |own| &own.uses);
        others.iter().filter_map(move |own| get(*own)).flat_map(both).chain(first)
    }

    /// Says that no more samples come: then all places are known.
    pub fn end(&mut self) {
        self.places.end();
    }

    /// The number of the frame that a sample is of: two are of the same one if each has a field.
    #[must_use]
    pub fn number(&self, sample: usize) -> Option<usize> {
        self.samples.get(sample)?.1
    }

    /// What is said of a sample: more may be known of it since it was read.
    #[must_use]
    pub fn kind(&self, sample: usize) -> Option<Kind> {
        let number = self.samples.get(sample)?.1?;
        self.known.frames.get(number).map(|own| own.kind)
    }

    /// Reads the units of a sample: the number of its last frame.
    fn scan(&mut self, data: &[u8]) -> Result<Option<usize>, Error> {
        let mut plains = Vec::new();
        let mut open: Option<Open> = None;
        let mut last = None;
        let mut recovers = None;
        for unit in (Units { data, at: 0, long: self.long }) {
            let Some((&head, body)) = unit.data.split_first() else { continue };
            match head & 31 {
                SEQUENCE => {
                    plain(body, &mut plains)?;
                    self.learn(&plains)?;
                }
                PARAMETERS => {
                    plain(body, &mut plains)?;
                    self.learn_more(&plains)?;
                }
                MESSAGE => {
                    plain(body.get(..HEADER).unwrap_or(body), &mut plains)?;
                    recovers = recovery(&plains).or(recovers);
                }
                SLICE | PART | FIRST_SLICE => {
                    // (However short it is, all that it chooses from is laid out.)
                    spend(&mut self.work, self.limits, SLICE_WORK)?;
                    let few = body.get(..HEADER).unwrap_or(body);
                    plain(few, &mut plains)?;
                    let own = (head, &plains[..], few.len() < body.len());
                    let (slice, sets, sequence) = self.slice(own)?;
                    if slice.is_spare {
                        continue;
                    }
                    if let Some(before) = open.take_if(|own| slice.is_other(&own.slice)) {
                        self.close(&before)?;
                    }
                    if open.is_none() {
                        let own = self.open(&slice, (unit.at, sets, sequence))?;
                        last = Some(own.frame);
                        open = Some(own);
                    }
                    if let Some(own) = &mut open {
                        own.recovers = recovers.take().or(own.recovers);
                        self.made_of(own, &slice)?;
                    }
                }
                _ => {}
            }
        }
        if let Some(own) = open {
            self.close(&own)?;
        }
        Ok(last)
    }

    pub(crate) fn slice(&mut self, own: (u8, &[u8], bool)) -> Result<(Slice, usize, usize), Error> {
        let missing = Error::Corrupt("a slice whose parameters are not there");
        let whose = Slice::whose(own.1)?;
        let at = self.table.get(usize::from(whose)).copied().flatten().ok_or(missing)?;
        let (parameters, sequence) = self.known.parameters.get(usize::from(at)).ok_or(missing)?;
        let of = self.known.sequences.get(*sequence).ok_or(missing)?;
        let slice = Slice::read(own, of, parameters)?;
        if std::mem::replace(&mut self.is_changed, false) {
            // (Some films tell the same few by turns, before every picture.)
            let mut known = (0..usize::MAX).zip(&self.known.tables).rev().take(64);
            self.now = if let Some((at, _)) = known.find(|(_, own)| **own == self.table) {
                at
            } else {
                let at = self.known.tables.len();
                if at >= CHANGES {
                    // (It is asked for again with the next slice.)
                    self.is_changed = true;
                    return Err(Error::Unsupported("so many changes"));
                }
                self.known.tables.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
                self.known.tables.push(self.table);
                at
            };
        }
        Ok((slice, self.now, *sequence))
    }

    /// The sequence with this number of all there are.
    pub(crate) fn sequence_at(&self, number: usize) -> Option<&Sequence> {
        self.known.sequences.get(number)
    }

    /// About how many bytes all parameters take that were told.
    pub(crate) fn held_told(&self) -> usize {
        let sequences = self.known.sequences.len().saturating_mul(size_of::<Sequence>());
        let parameters =
            self.known.parameters.len().saturating_mul(size_of::<(Parameters, usize)>());
        let tables = self.known.tables.len().saturating_mul(size_of_val(&self.table));
        sequences.saturating_add(parameters).saturating_add(tables)
    }

    /// The parameters of pictures that hold now, as they were told.
    pub(crate) fn told(&self) -> &[Vec<u8>] {
        &self.told
    }

    /// A sequence is told.
    pub(crate) fn learn(&mut self, data: &[u8]) -> Result<(), Error> {
        let own = Sequence::read(data)?;
        let slot = usize::from(own.id);
        let before = self.sequences.get(slot).copied().flatten();
        let before = before.and_then(|at| self.known.sequences.get(usize::from(at)));
        if before == Some(&own) {
            return Ok(());
        }
        let number = self.known.sequences.len();
        if number >= CHANGES {
            return Err(Error::Unsupported("so many changes"));
        }
        self.known.sequences.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let id = own.id;
        self.known.sequences.push(own);
        if let Some(to) = self.sequences.get_mut(slot) {
            *to = u16::try_from(number).ok();
        }
        // What was told of its pictures may have another meaning now.
        let told = std::mem::take(&mut self.told);
        for own in &told {
            if Parameters::whose(own).is_ok_and(|own| own.1 == id) {
                let _one_that_is_wrong_is_not_there = self.set(own);
            }
        }
        self.told = told;
        Ok(())
    }

    /// The parameters of pictures are told.
    pub(crate) fn learn_more(&mut self, data: &[u8]) -> Result<(), Error> {
        let (id, _) = Parameters::whose(data)?;
        let is_same = |own: &Vec<u8>| Parameters::whose(own).is_ok_and(|own| own.0 == id);
        let mut own = Vec::new();
        own.try_reserve_exact(data.len()).map_err(|_e| Error::OutOfMemory)?;
        own.extend_from_slice(data);
        if let Some(slot) = self.told.iter_mut().find(|own| is_same(own)) {
            if *slot == own && self.table.get(usize::from(id)).copied().flatten().is_some() {
                return Ok(());
            }
            *slot = own;
        } else {
            self.told.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            self.told.push(own);
        }
        self.set(data)
    }

    fn set(&mut self, data: &[u8]) -> Result<(), Error> {
        let (id, sequence) = Parameters::whose(data)?;
        let slot = self.table.get_mut(usize::from(id)).ok_or(Error::Truncated)?;
        *slot = None;
        self.is_changed = true;
        let Some(of) = self.sequences.get(usize::from(sequence)).copied().flatten() else {
            return Ok(());
        };
        let of = usize::from(of);
        let sequence = self.known.sequences.get(of).ok_or(Error::Truncated)?;
        let own = (Parameters::read(data, sequence)?, of);
        // (Some films tell the same two by turns.)
        let mut known = (0..usize::MAX).zip(&self.known.parameters).rev().take(64);
        let at = if let Some((at, _)) = known.find(|(_, old)| **old == own) {
            at
        } else {
            let at = self.known.parameters.len();
            if at >= CHANGES {
                return Err(Error::Unsupported("so many changes"));
            }
            self.known.parameters.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            self.known.parameters.push(own);
            at
        };
        *slot = u16::try_from(at).ok();
        Ok(())
    }

    /// A picture begins with this slice.
    fn open(&mut self, slice: &Slice, own: (usize, usize, usize)) -> Result<Open, Error> {
        let (at, sets, sequence) = own;
        let missing = Error::Corrupt("a slice whose parameters are not there");
        let of = self.known.sequences.get(sequence).ok_or(missing)?;
        let [width, height] = [of.across, of.down].map(|own| own.saturating_mul(16));
        let pixels = u64::from(width).saturating_mul(height.into());
        if width.max(height) > self.limits.max_side || pixels > self.limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        let placed = self.buffer.begin(of, slice)?;
        if slice.begins && placed.other.is_none() {
            self.epoch = self.epoch.saturating_add(1);
        }
        let mut held = Vec::new();
        held.try_reserve_exact(self.buffer.held.len()).map_err(|_e| Error::OutOfMemory)?;
        held.extend_from_slice(&self.buffer.held);
        let now = placed.now;
        let part = Part { sample: self.samples.len(), at, sets, sequence, now, held };
        let mask = slice.lines.mask();
        if let Some(entry) = placed.other.and_then(|at| self.known.frames.get_mut(at)) {
            entry.parts[1] = Some(part);
            entry.turn.1 = now.order;
            entry.has |= mask;
            let frame = placed.other.unwrap_or(0);
            return Ok(Open { slice: *slice, placed, frame, recovers: None, lacks: false });
        }
        let frame = self.known.frames.len();
        if frame >= FRAMES {
            return Err(Error::Unsupported("so many frames"));
        }
        self.known.frames.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.known.frames.push(Entry {
            parts: [Some(part), None],
            turn: (self.epoch, now.order),
            has: mask,
            uses: Vec::new(),
            kind: slice.kind,
            doubt: false,
            begins: false,
        });
        Ok(Open { slice: *slice, placed, frame, recovers: None, lacks: false })
    }

    /// Notes what a slice is made of.
    fn made_of(&mut self, open: &mut Open, slice: &Slice) -> Result<(), Error> {
        let Some(entry) = self.known.frames.get_mut(open.frame) else { return Ok(()) };
        let rank = |own: Kind| own.lists();
        if rank(slice.kind) > rank(entry.kind) {
            entry.kind = slice.kind;
        }
        let lists = open.placed.now.lists(&self.buffer.held, slice);
        for own in lists.iter().flat_map(List::iter) {
            let Some(number) = own.and_then(|own| own.frame) else {
                open.lacks = true;
                continue;
            };
            if number != open.frame && !entry.uses.contains(&number) {
                entry.uses.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
                entry.uses.push(number);
            }
        }
        Ok(())
    }

    /// Whether a picture is sound, and what that says of those after it.
    fn judge(&mut self, open: &Open) {
        let frames = &self.known.frames;
        let Some(entry) = frames.get(open.frame) else { return };
        let is_first = open.placed.other.is_none();
        let own = entry.kind.lists() == 0;
        if open.placed.has_gap {
            (self.sure, self.recovers) = (None, None);
        }
        let (now, slice) = (&open.placed.now, &open.slice);
        let mask = now.round.wrapping_sub(1);
        if let Some(more) = open.recovers.filter(|_| self.sure.is_none()) {
            self.recovers = Some(slice.number.wrapping_add(more) & mask);
        }
        // (Numbers go round: it is reached, or passed by less than half of them.)
        let past = |own: u32| slice.number.wrapping_sub(own) & mask <= mask.wrapping_shr(1);
        let turns = now.order;
        let order = match slice.lines {
            Lines::Upper => turns[0],
            Lines::Lower => turns[1],
            Lines::All => turns[0].min(turns[1]),
        };
        let turn = turn((entry.turn.0, order));
        if slice.begins || self.sure.is_none() && (own || self.recovers.is_some_and(past)) {
            (self.sure, self.recovers) = (Some(turn), None);
        }
        let is_sure = self.sure.is_some_and(|own| turn >= own);
        let mut uses = entry.uses.iter();
        let doubt = open.lacks || uses.any(|own| frames.get(*own).is_none_or(|own| own.doubt));
        if let Some(entry) = self.known.frames.get_mut(open.frame) {
            entry.doubt |= doubt && !is_sure;
            entry.begins |= is_first && own;
        }
    }

    fn close(&mut self, open: &Open) -> Result<(), Error> {
        self.judge(open);
        let part = self.known.frames.get(open.frame).and_then(|own| own.parts[0].as_ref());
        let Some(of) = part.and_then(|own| self.known.sequences.get(own.sequence)) else {
            return Ok(());
        };
        let again = self.buffer.end(of, &open.slice, &open.placed, open.frame)?;
        if let Some(order) = again {
            self.epoch = self.epoch.saturating_add(1);
            if let Some(own) = self.known.frames.get_mut(open.frame) {
                own.turn = (self.epoch, order);
            }
        }
        Ok(())
    }
}

/// After how many pictures all is sound that is shown, if the film is entered here: of the message that says so (§D.1.8, §D.2.8).
pub(crate) fn recovery(data: &[u8]) -> Option<u32> {
    let mut rest = data;
    // (A number is as many bytes of 255 as there are, and the one after them.)
    let number = |rest: &mut &[u8]| -> Option<usize> {
        let long = rest.iter().position(|own| *own != 255)?;
        let (own, after) = rest.split_at_checked(long.saturating_add(1))?;
        *rest = after;
        Some(own.iter().fold(0usize, |sum, own| sum.saturating_add(usize::from(*own))))
    };
    loop {
        let (kind, long) = (number(&mut rest)?, number(&mut rest)?);
        if kind == RECOVERY {
            return Some(Bits::new(rest.get(..long).unwrap_or(rest)).long());
        }
        rest = rest.get(long..)?;
    }
}

/// What is still to be decoded for a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needs {
    /// Frames, itself among them.
    pub frames: usize,
    /// The pixels that they have together.
    pub pixels: u64,
}

impl From<paranoid_reel::Error> for Error {
    fn from(own: paranoid_reel::Error) -> Self {
        match own {
            paranoid_reel::Error::WorkLimit => Self::WorkLimit,
            paranoid_reel::Error::OutOfMemory => Self::OutOfMemory,
            paranoid_reel::Error::Missing => Self::Corrupt("a frame that is not there"),
            paranoid_reel::Error::Full => Self::TooLarge { width: 0, height: 0 },
        }
    }
}

impl Film for Known {
    fn uses(&self, number: usize) -> impl Iterator<Item = Option<usize>> {
        let own = self.frames.get(number).map_or(&[][..], |own| &own.uses);
        own.iter().copied().map(Some)
    }

    fn pixels(&self, number: usize) -> Option<u64> {
        let own = self.sequence(number)?;
        Some(u64::from(own.across).saturating_mul(own.down.into()).saturating_mul(256))
    }
}

impl Known {
    fn sequence(&self, number: usize) -> Option<&Sequence> {
        let part = self.frames.get(number)?.parts[0].as_ref()?;
        self.sequences.get(part.sequence)
    }

    /// The first sample that a frame is of.
    pub(crate) fn sample(&self, number: usize) -> usize {
        let part = self.frames.get(number).and_then(|own| own.parts[0].as_ref());
        part.map_or(usize::MAX, |own| own.sample)
    }
}

impl Run {
    /// What is said of the picture of a sample, if it shows any.
    #[must_use]
    pub fn info(&self, sample: usize) -> Option<Info> {
        self.known.sequence(self.number(sample)?).map(info)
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

    fn show<'d>(
        &mut self,
        sample: usize,
        data: &impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
        worth: Option<impl Fn(usize) -> u64>,
        each: &impl Fn(usize),
    ) -> Result<Option<Picture>, Error> {
        self.work = 0;
        let Some(wanted) = self.number(sample) else { return Ok(None) };
        let mut ranks = Worth::default();
        if let Some(worth) = worth {
            let paid = (&mut self.work, self.limits.max_work);
            let own = |own| worth(self.known.sample(own));
            ranks = self.reel.worth(&self.known, (self.known.frames.len(), own), paid)?;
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
        let sequence = self.known.sequence(wanted).ok_or(missing)?;
        let own = self.reel.get(wanted).ok_or(missing)?;
        let (_, order) = entry.turn;
        let is_apart = own.frame.is_apart || order[0] != order[1];
        let fields = (is_apart && !sequence.is_whole).then_some(if order[0] <= order[1] {
            Lines::Upper
        } else {
            Lines::Lower
        });
        Ok(Some(Picture {
            info: info(sequence),
            planes: shown(&own.frame, sequence)?,
            fields,
            complete: own.is_whole && !entry.doubt,
        }))
    }

    /// What is still to be decoded for the picture of a sample, if it shows any, as long as nothing that is held is let go of.
    /// Nothing is decoded, and no data is asked for: so a player can look for a picture that is quickly there.
    ///
    /// # Errors
    /// [`Error::WorkLimit`] and [`Error::OutOfMemory`]: it takes a little work for each frame before it, a few bytes too.
    pub fn needs(&self, sample: usize) -> Result<Option<Needs>, Error> {
        let Some(wanted) = self.number(sample) else { return Ok(None) };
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
        self.drop_spare();
    }

    /// The same, but what is worth least goes first, as [`Self::picture_by`] has it.
    pub fn let_go_by(&mut self, pixels: u64, worth: impl Fn(usize) -> u64) {
        let own = |own| worth(self.known.sample(own));
        let paid = (&mut 0, self.limits.max_work);
        // (Without memory for that, by their last use.)
        let ranks = self.reel.worth(&self.known, (self.known.frames.len(), own), paid);
        self.reel.let_go(pixels, &ranks.unwrap_or_default());
        self.drop_spare();
    }

    /// Memory that is there for frames to come, and what was read ahead.
    fn drop_spare(&mut self) {
        self.spare = Spare::default();
        self.ready = Vec::new();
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
        let ahead = wanted.saturating_add(self.ahead);
        // (Frames are not shown in the order in which they are stored: those that were read ahead for one that is stored later than this one
        // are wanted soon.)
        let kept = wanted..=ahead.saturating_add(self.ahead);
        self.ready.retain(|(own, _)| plan.todo.contains(own) || kept.contains(own));
        for (at, &number) in plan.todo.iter().enumerate() {
            each(plan.todo.len().saturating_sub(at));
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            // (Each is paid for in its turn, whenever it is read and by how many threads: so that the same is refused for all.)
            spend(&mut self.work, self.limits, self.known.cost(number, data))?;
            if let Some(gone) = self.room(number, &plan, worth)? {
                self.spare.frame = Some(gone.frame);
            }
            if !self.ready.iter().any(|own| own.0 == number) {
                let next = plan.todo.get(at..).unwrap_or_default();
                self.read(
                    next.iter().copied().chain(wanted.saturating_add(1)..=ahead),
                    data,
                    stop,
                )?;
            }
            let own = self.ready.iter().position(|own| own.0 == number);
            let own = own.map(|at| self.ready.swap_remove(at).1);
            let mut own = self.make(number, own.ok_or(Error::OutOfMemory)?, stop)?;
            // (What is made of a frame that is not whole is not either.)
            let mut uses = self.known.uses(number).flatten();
            own.is_whole &= uses.all(|used| self.reel.get(used).is_some_and(|own| own.is_whole));
            self.reel.put(&self.known, number, own);
        }
        Ok(())
    }

    fn room(&mut self, number: usize, plan: &Plan, worth: &Worth) -> Result<Option<Whole>, Error> {
        let most = self.limits.max_pixels;
        let own = self.reel.make_room(&self.known, (number, plan), most, worth);
        own.map_err(|own| match (own, self.known.sequence(number)) {
            (paranoid_reel::Error::Full, Some(own)) => Error::TooLarge {
                width: own.across.saturating_mul(16),
                height: own.down.saturating_mul(16),
            },
            _ => own.into(),
        })
    }

    /// Reads frames, the first of those given and as many more at once as there are threads: all but their samples.
    fn read<'d>(
        &mut self,
        numbers: impl Iterator<Item = usize>,
        data: &impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
    ) -> Result<(), Error> {
        let (known, reel, before) = (&self.known, &self.reel, &self.ready);
        let mut work = self.work;
        let mut jobs: Vec<Job<'_, _>> = Vec::new();
        for number in numbers {
            if jobs.len() >= self.threads {
                break;
            }
            let is_had =
                |own: usize| reel.get(own).is_some() || before.iter().any(|(at, _)| *at == own);
            // (One that comes after what is wanted can only be read if all that it is made of is there.)
            let mut uses = known.uses(number).flatten();
            let is_ready = uses.all(|own| is_had(own) || jobs.iter().any(|job| job.number == own));
            if is_had(number) || !(is_ready || jobs.is_empty()) {
                continue;
            }
            // (The first is paid for. The others will be: now they only have to be such that they can be.)
            if !jobs.is_empty() && spend(&mut work, self.limits, known.cost(number, data)).is_err()
            {
                break;
            }
            match known.job(number, data, self.long) {
                Ok(mut job) => {
                    let mut parts = job.parts.iter().flatten();
                    if !jobs.is_empty() && parts.any(|own| own.data.is_empty()) {
                        break;
                    }
                    job.spare = Mutex::new(self.spare.reads.pop());
                    jobs.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
                    jobs.push(job);
                }
                // (Of those that are read ahead of their time it is said once they are wanted.)
                Err(own) if jobs.is_empty() => return Err(own),
                Err(_) => break,
            }
        }
        let next = AtomicUsize::new(0);
        let past = |own: usize| {
            if let Some(own) = reel.get(own) {
                let motion = own.frame.motion.each_ref().map(|own| &own[..]);
                return Some(Past { motion, is_apart: own.frame.is_apart });
            }
            let own = match before.iter().find(|(at, _)| *at == own) {
                Some((_, own)) => own,
                // (Jobs are begun in their order: so some thread is at it, or was.)
                None => jobs.iter().find(|job| job.number == own)?.told.wait().as_ref().ok()?,
            };
            Some(own.past())
        };
        let mut threads = Vec::new();
        threads.try_reserve_exact(jobs.len()).map_err(|_e| Error::OutOfMemory)?;
        threads.resize(jobs.len(), ());
        parallel::run(&mut threads, |()| {
            while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                let shape = |own: usize| {
                    known.uses(job.number).flatten().find(|used| *used == own)?;
                    known.sequence(own).map(Shape::of)
                };
                let of = Others { number: job.number, shape: &shape, past: &past, stop };
                let _it_is_empty = job.told.set(told(&job.parts, of, take(&job.spare)));
            }
        });
        let mut all = Vec::new();
        all.try_reserve_exact(jobs.len()).map_err(|_e| Error::OutOfMemory)?;
        for job in jobs {
            match job.told.into_inner() {
                Some(Ok(told)) => all.push((job.number, told)),
                // (Of the others it is said once they are wanted.)
                Some(Err(own)) if all.is_empty() => return Err(own),
                _ => break,
            }
        }
        self.ready.try_reserve(all.len()).map_err(|_e| Error::OutOfMemory)?;
        self.ready.append(&mut all);
        Ok(())
    }

    /// Makes the samples of a frame that was read, of which all it is made of is held.
    fn make(&mut self, number: usize, told: Told, stop: &AtomicBool) -> Result<Whole, Error> {
        let (known, reel) = (&self.known, &self.reel);
        let entry = known.frames.get(number).ok_or(MISSING)?;
        let heads = entry.parts.each_ref().map(|own| known.head(own.as_ref()?));
        let tools = Tools {
            number,
            get: &|own| reel.get(own).map(|own| &own.frame),
            parameters: &|own| known.parameters.get(own).map(|own| &own.0),
            threads: self.threads,
            stop,
        };
        made(told, &heads, tools, &mut self.spare)
    }
}

/// A frame that was planned for is not there: of no film that is read as it should be.
const MISSING: Error = Error::Corrupt("a frame that is not there");

/// A frame that is to be read, and what came of it.
struct Job<'a, M> {
    number: usize,
    parts: [Option<Stored<'a, M>>; 2],
    told: OnceLock<Result<Told, Error>>,
    /// Memory for it.
    spare: Mutex<Option<Read>>,
}

fn take(own: &Mutex<Option<Read>>) -> Read {
    own.lock().unwrap_or_else(PoisonError::into_inner).take().unwrap_or_default()
}

impl Known {
    /// The work of reading a frame, and of making it then.
    fn cost<'d>(&self, number: usize, data: &impl Fn(usize) -> &'d [u8]) -> u64 {
        let count = |own: usize| u64::try_from(own).unwrap_or(u64::MAX);
        let shape = self.sequence(number).map(Shape::of);
        let blocks = shape.map_or(0, |own| own.across.saturating_mul(own.down));
        let parts = self.frames.get(number).map(|own| &own.parts);
        let parts = parts.into_iter().flatten().flatten();
        let bytes = parts.fold(0u64, |sum, own| sum.saturating_add(count(data(own.sample).len())));
        count(blocks).saturating_mul(BLOCK_WORK).saturating_add(bytes.saturating_mul(BYTE_WORK))
    }

    fn head<'a>(&'a self, part: &'a Part) -> Option<Head<'a>> {
        let sequence = self.sequences.get(part.sequence)?;
        Some(Head { sequence, now: part.now, held: &part.held })
    }

    /// Which parameters a slice means by a number, where it is.
    fn meant(&self, sets: usize, id: u8) -> Option<(usize, &Parameters)> {
        let at = self.tables.get(sets)?.get(usize::from(id)).copied().flatten()?;
        let at = usize::from(at);
        self.parameters.get(at).map(|own| (at, &own.0))
    }

    /// A frame or a field in the sample that it is of.
    pub(crate) fn stored<'a>(
        &'a self,
        part: &'a Part,
        data: &'a [u8],
        long: usize,
    ) -> Option<Stored<'a, impl Meant<'a> + Sync>> {
        let sets = part.sets;
        Some(Stored {
            head: self.head(part)?,
            data,
            // (What tells where it begins is before it.)
            at: part.at.saturating_sub(if long == 0 { 3 } else { long }),
            long,
            parameters: move |id| self.meant(sets, id),
        })
    }

    fn job<'a, 'd: 'a>(
        &'a self,
        number: usize,
        data: &impl Fn(usize) -> &'d [u8],
        long: usize,
    ) -> Result<Job<'a, impl Meant<'a> + Sync>, Error> {
        let entry = self.frames.get(number).ok_or(MISSING)?;
        let parts = entry.parts.each_ref().map(|part| {
            let part = part.as_ref()?;
            self.stored(part, data(part.sample), long)
        });
        Ok(Job { number, parts, told: OnceLock::new(), spare: Mutex::default() })
    }
}

/// How large the part is that is to be seen.
fn size(own: &Sequence) -> (u32, u32) {
    let [left, right, top, bottom] = own.crop;
    let part =
        |all: u32, a: u32, b: u32| all.saturating_mul(16).saturating_sub(a).saturating_sub(b);
    (part(own.across, left, right), part(own.down, top, bottom))
}

pub(crate) fn info(own: &Sequence) -> Info {
    let (width, height) = size(own);
    Info {
        width,
        height,
        chroma: own.chroma,
        depths: own.depths,
        pixel: own.pixel,
        rate: own.rate,
        colour: own.colour,
        is_full_range: own.is_full_range,
        chroma_place: own.chroma_place,
    }
}

/// The part of a frame that is to be seen.
fn shown(frame: &Frame, sequence: &Sequence) -> Result<Vec<Layer>, Error> {
    let mut all = Vec::new();
    all.try_reserve_exact(3).map_err(|_e| Error::OutOfMemory)?;
    let own = |own: u32| usize::try_from(own).unwrap_or(0);
    let (width, height) = size(sequence);
    let [left, _, top, _] = sequence.crop;
    for plane in 0..3 {
        let (wide, high) = frame.shape.block(plane);
        if wide == 0 {
            break;
        }
        let (over, down) = (split(16, wide).1, split(16, high).1);
        let part = Area {
            x: own(left).checked_div(over).unwrap_or(0),
            y: own(top).checked_div(down).unwrap_or(0),
            width: own(width).div_ceil(over.max(1)),
            height: own(height).div_ceil(down.max(1)),
            across: frame.shape.plane(plane).0,
        };
        let samples = match &frame.planes {
            Planes::Narrow(own) => Samples::Narrow(part.cut(own.get(plane))?),
            Planes::Wide(own) => Samples::Wide(part.cut(own.get(plane))?),
        };
        all.push(Layer { width: part.width, height: part.height, samples });
    }
    Ok(all)
}

struct Area {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    across: usize,
}

impl Area {
    fn cut<T: Sample>(&self, own: Option<&Vec<T>>) -> Result<Vec<T>, Error> {
        let mut all = Vec::new();
        let count = self.width.saturating_mul(self.height);
        all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        let rows = own.map_or(&[][..], Vec::as_slice).chunks(self.across.max(1));
        for row in rows.skip(self.y).take(self.height) {
            let to = self.x.saturating_add(self.width);
            all.extend_from_slice(row.get(self.x..to).unwrap_or_default());
        }
        Ok(all)
    }
}
