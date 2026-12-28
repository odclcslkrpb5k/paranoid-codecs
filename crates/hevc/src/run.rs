//! Pictures of a film in any order: which each is made of is known from their headers, before any is decoded.

use crate::bits::{Bits, plain};
use crate::crew::{Board, Crew, Place};
use crate::frame::Frame;
use crate::parallel;
use crate::picture::Spare;
use crate::rows::Makers;
use crate::sets::{Sequence, Settings};
use crate::slice::{self, Between, MOST, kind};
use crate::{
    BYTE_WORK, Error, Info, Limits, Picture, SAMPLE_WORK, Still, check, info, open, size, spend,
};
use paranoid_reel::{Beside, Film, Places, Plan, Reel, Worth};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

/// The most pictures of which it is known what they are made of: 9 hours at 30 a second.
const PICTURES: usize = 1 << 20;
/// The most times that sequences, or settings, may change.
const CHANGES: usize = 1 << 12;
/// The most bytes that the header of a slice has: 32 weights of 3 numbers and 3 more, of 3 bytes at the most, two sets of pictures, and 440 places
/// where parts begin, of 4 bytes.
pub(crate) const HEADER: usize = 4096;
/// The work of a slice's header: its pictures are each looked for among 16, and laid out in two lists.
pub(crate) const SLICE_WORK: u64 = 3000;
/// The most pictures of a kind that one may be made of (§A.4.2).
const HELD: usize = 16;
/// The most that are held: 16 near and 32 long before, as many as can be said, and the last one.
const MOST_HELD: usize = 49;
/// About how many bytes the sets of pictures take that a sequence says: most have some ten, of 140 bytes.
const MOST_SETS_BYTES: usize = 1400;
/// The message that says from where on all is sound (§D.2.8).
const RECOVERY: usize = 6;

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

/// A picture by its headers.
#[derive(Debug)]
pub(crate) struct Entry {
    /// Which sample it is in.
    pub(crate) sample: usize,
    /// By our numbers; and the one that slices say.
    pub(crate) settings: usize,
    pub(crate) named: usize,
    pub(crate) sequence: usize,
    /// When it is shown: after all before a new beginning, and by its order from there.
    pub(crate) turn: (u32, i32),
    /// The pictures that it is made of, and those that its vectors come from.
    pub(crate) uses: Vec<usize>,
    /// What it may be made of.
    pub(crate) listed: Listed,
    /// How many lists its slices have at the most.
    pub(crate) lists: usize,
    is_hidden: bool,
    /// Something is missing that it is made of.
    doubt: bool,
    /// The film can be entered with it.
    begins: bool,
}

/// A picture that is held for those that come.
#[derive(Clone, Copy, Debug)]
struct Held {
    order: i32,
    number: usize,
}

/// A picture that one may be made of; or where there is none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Other {
    pub(crate) number: Option<usize>,
    pub(crate) order: i32,
    pub(crate) is_long: bool,
}

/// What a picture may be made of (§8.3.2): those shown before it, those after it, and those of long before; the nearest first. And those
/// that are only held for others.
#[derive(Debug, Default)]
pub(crate) struct Listed {
    /// One kind after the other: a film has a hundred thousand pictures, which are made of three or four.
    all: Vec<Other>,
    /// Where each kind but the first begins.
    ends: [usize; 3],
}

/// The kind of those in [`Listed`] that the picture itself is not made of.
pub(crate) const ONLY_HELD: usize = 3;

/// The same while it is found.
#[derive(Default)]
struct Kinds {
    all: [[Other; HELD]; 4],
    counts: [usize; 4],
}

impl Kinds {
    fn push(&mut self, kind: usize, own: Other) -> Result<(), Error> {
        let wrong = Error::Corrupt("too many pictures");
        let (Some(all), Some(count)) = (self.all.get_mut(kind), self.counts.get_mut(kind)) else {
            return Err(wrong);
        };
        *all.get_mut(*count).ok_or(wrong)? = own;
        *count = count.saturating_add(1);
        Ok(())
    }

    fn listed(&self) -> Result<Listed, Error> {
        let [first, second, third, last] = self.counts;
        let second = first.saturating_add(second);
        let third = second.saturating_add(third);
        let ends = [first, second, third];
        let mut all = Vec::new();
        let count = third.saturating_add(last);
        all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        for (own, count) in self.all.iter().zip(self.counts) {
            all.extend(own.iter().take(count));
        }
        Ok(Listed { all, ends })
    }
}

impl Listed {
    pub(crate) fn len(&self) -> usize {
        self.all.len()
    }

    pub(crate) fn of(&self, kind: usize) -> &[Other] {
        let [first, second, third] = self.ends;
        let own = match kind {
            0 => self.all.get(..first),
            1 => self.all.get(first..second),
            2 => self.all.get(second..third),
            _ => self.all.get(third..),
        };
        own.unwrap_or_default()
    }

    /// The lists of a slice (§8.3.4).
    pub(crate) fn lists(&self, own: &Between) -> [[Other; MOST]; 2] {
        let mut lists = [[Other::default(); MOST]; 2];
        let kinds = [[0, 1, 2], [1, 0, 2]];
        let each = lists.iter_mut().zip(kinds).zip(own.counts.iter().zip(&own.orders));
        for ((list, kinds), (&count, order)) in each.take(own.lists) {
            // (Where there are fewer than it wants they come again.)
            let mut all = [Other::default(); 3 * HELD];
            let listed = kinds.iter().flat_map(|kind| self.of(*kind));
            let mut long = 0usize;
            for (slot, own) in all.iter_mut().zip(listed) {
                *slot = *own;
                long = long.saturating_add(1);
            }
            for (slot, at) in list.iter_mut().zip(0..count) {
                let at = order.map_or(at, |own| own.get(at).map_or(0, |own| usize::from(*own)));
                let at = at.checked_rem(long).unwrap_or(0);
                *slot = all.get(at).copied().unwrap_or_default();
            }
        }
        lists
    }
}

/// What was said of all pictures and of some, by numbers of ours: those in the order in which they came.
#[derive(Default)]
pub(crate) struct Known {
    /// Each with the bytes that say it, so that one that is told again is known.
    pub(crate) sequences: Vec<(Sequence, Vec<u8>)>,
    pub(crate) settings: Vec<(Settings, Vec<u8>)>,
    pub(crate) pictures: Vec<Entry>,
}

/// A film, or a part of one, whose pictures can be had in any order.
pub struct Run {
    limits: Limits,
    work: u64,
    /// Units have their length before them, in so many bytes; or start codes, if none.
    long: usize,
    /// Which sequences and settings slices mean now, by their numbers.
    sequences: [Option<usize>; 16],
    settings: [Option<usize>; 64],
    /// Why the last of these that could not be read could not: it is what is wrong with a slice that misses one.
    refused: Option<Error>,
    held: Vec<Held>,
    epoch: u32,
    /// The order of the last picture from which times are counted (§8.3.1).
    last: i32,
    /// The film begins, or begins again, with what comes.
    is_new: bool,
    /// So it did with the last picture at which it can be entered: those that come after it, and need what was before it, are not there.
    was_new: bool,
    /// From this turn on all is sound, as far as is known.
    sure: Option<i64>,
    known: Known,
    reel: Reel<Arc<Frame>>,
    threads: usize,
    /// How many pictures after the one that is wanted may be decoded with it.
    ahead: usize,
    /// Those that are not done yet, or were not asked for.
    board: Board,
    /// Memory for pictures to come, and room for each thread.
    gone: Option<Frame>,
    spares: Vec<Spare>,
    makers: Vec<Makers>,
    samples: Vec<(Said, Option<usize>)>,
    places: Places,
}

impl std::fmt::Debug for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Run").field("samples", &self.samples.len()).finish_non_exhaustive()
    }
}

/// What the header of a slice says.
struct Header {
    /// It is the first of its picture.
    first: bool,
    /// The number of its settings as it says; and by our numbers, as that of the sequence.
    named: usize,
    settings: usize,
    sequence: usize,
    /// How many bits say when a picture is.
    bits: u32,
    between: Between,
}

/// The picture that is read.
struct Open {
    kind: u8,
    number: usize,
    lacks: bool,
}

pub(crate) fn turn((epoch, order): (u32, i32)) -> i64 {
    i64::from(epoch).wrapping_shl(32).saturating_add(order.into())
}

/// The units of a sample: with start codes, or each after its length.
pub(crate) struct Units<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) long: usize,
}

impl<'a> Iterator for Units<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        if self.long > 0 {
            let (head, rest) = self.data.split_at_checked(self.long)?;
            let long = head.iter().fold(0usize, |all, own| all << 8 | usize::from(*own));
            // (What is cut off is read as far as it goes.)
            let (own, rest) = rest.split_at_checked(long).unwrap_or((rest, &[]));
            self.data = rest;
            return Some(own);
        }
        let begin = |data: &[u8]| data.windows(3).position(|own| own == [0, 0, 1]);
        let own = self.data.get(begin(self.data)?.saturating_add(3)..)?;
        let end = begin(own).unwrap_or(own.len());
        let (mut unit, rest) = own.split_at_checked(end)?;
        self.data = rest;
        while let Some((0, less)) = unit.split_last() {
            unit = less;
        }
        Some(unit)
    }
}

impl Run {
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            work: 0,
            long: 0,
            sequences: [None; 16],
            settings: [None; 64],
            refused: None,
            held: Vec::new(),
            epoch: 0,
            last: 0,
            is_new: true,
            was_new: true,
            sure: None,
            known: Known::default(),
            reel: Reel::default(),
            threads: 1,
            ahead: 0,
            board: Board::default(),
            gone: None,
            spares: Vec::new(),
            makers: Vec::new(),
            samples: Vec::new(),
            places: Places::default(),
        }
    }

    /// On up to `threads` threads (the `threads` feature): they change nothing but time.
    #[cfg(feature = "threads")]
    #[must_use]
    pub fn on_threads(self, threads: std::num::NonZeroUsize) -> Self {
        Self { threads: threads.get(), ..self }
    }

    /// While a picture is decoded, up to so many pictures after it (as they are stored) may be begun with it, by threads that would have
    /// nothing to do; what is not done of them when that picture is there is left as it is, and gone on with at the next call. That is
    /// for one who wants the next pictures soon. The data of samples up to so many later is asked for then; for one that is not there it may
    /// be empty, if that sample is never asked for with other data. These pictures count as held, and what is worth more than
    /// they are does not go for them ([`Self::picture_by`]). For each that is not done some memory is held besides
    /// [`Limits::max_pixels`]: for each 16 by 16 pixels about 700 bytes, and 4 for each number that is stored.
    pub fn read_ahead(&mut self, frames: usize) {
        self.ahead = frames;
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

    /// Reads headers that the container has apart from all samples: those of MP4 and Matroska (`hvcC`, ISO/IEC 14496-15 §8.3.3.1), after
    /// which units have their length before them, or units with start codes.
    ///
    /// # Errors
    /// As [`Error`] says.
    pub fn setup(&mut self, data: &[u8]) -> Result<(), Error> {
        self.work = 0;
        self.pay(data)?;
        if data.starts_with(&[0, 0, 1]) || data.starts_with(&[0, 0, 0, 1]) {
            self.long = 0;
            return self.scan(data).map(|_| ());
        }
        let (head, mut rest) = data.split_first_chunk::<23>().ok_or(Error::Truncated)?;
        self.long = usize::from(head[21] & 3).saturating_add(1);
        // Units by their kind: how many of each, and each with its length before it.
        for _ in 0..head[22] {
            let (&[_, a, b], after) = rest.split_first_chunk().ok_or(Error::Truncated)?;
            rest = after;
            for _ in 0..u16::from_be_bytes([a, b]) {
                let (long, after) = rest.split_first_chunk().ok_or(Error::Truncated)?;
                let long = usize::from(u16::from_be_bytes(*long));
                let (unit, after) = after.split_at_checked(long).ok_or(Error::Truncated)?;
                rest = after;
                if let Some((kind, body)) = open(&unit) {
                    self.learn(kind, body)?;
                }
            }
        }
        Ok(())
    }

    fn pay(&mut self, data: &[u8]) -> Result<(), Error> {
        let cost = u64::try_from(data.len()).unwrap_or(u64::MAX).saturating_mul(BYTE_WORK);
        spend(&mut self.work, self.limits, cost)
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
        let read = self.pay(data).and_then(|()| self.scan(data));
        let number = read.unwrap_or(None);
        let said = self.tell(number);
        let entry = number.and_then(|own| self.known.pictures.get(own));
        let entry = entry.filter(|own| !own.is_hidden);
        let late = entry.and_then(|own| self.known.sequences.get(own.sequence));
        let late = late.map_or(0, |own| own.0.late.into());
        self.places.add(entry.map(|own| own.turn), late);
        self.samples.push((said, number));
        read.map(|_| said)
    }

    fn tell(&self, number: Option<usize>) -> Said {
        let entry = number.and_then(|number| self.known.pictures.get(number));
        entry.map_or(Said::default(), |own| Said {
            shows: !own.is_hidden,
            sound: !own.doubt,
            begins: own.begins,
            turn: turn(own.turn),
        })
    }

    /// What was said of a sample.
    #[must_use]
    pub fn said(&self, sample: usize) -> Said {
        self.samples.get(sample).map_or(Said::default(), |own| own.0)
    }

    /// Which of all samples this one is shown as, for films that tell no times but those of their samples, as AVI does. `None` if it is not known yet: a
    /// picture that is still to come may be shown earlier. How many of those there may be the film says, and 16 is the most.
    #[must_use]
    pub fn place(&self, sample: usize) -> Option<usize> {
        self.places.place(sample)
    }

    /// Says that no more samples come: then all places are known.
    pub fn end(&mut self) {
        self.places.end();
    }

    /// The samples whose pictures one is made of.
    pub fn uses(&self, sample: usize) -> impl Iterator<Item = usize> {
        let number = self.samples.get(sample).and_then(|own| own.1);
        let own = number.and_then(|own| self.known.pictures.get(own));
        let own = own.map_or(&[][..], |own| &own.uses);
        own.iter().filter_map(|own| Some(self.known.pictures.get(*own)?.sample))
    }

    /// How many lists of pictures the slices of a sample have at the most: 0 for one made of no other, 1 (P) or 2 (B).
    #[must_use]
    pub fn lists(&self, sample: usize) -> Option<usize> {
        let number = self.samples.get(sample)?.1?;
        self.known.pictures.get(number).map(|own| own.lists)
    }

    /// Keeps what a unit says of all pictures, or of some.
    pub(crate) fn learn(&mut self, unit: u8, data: &[u8]) -> Result<(), Error> {
        match unit {
            kind::SEQUENCE | kind::SETTINGS => self.learn_plain(unit, plain(data)?),
            _ => Ok(()),
        }
    }

    /// The same without what keeps it from looking like a start code.
    pub(crate) fn learn_plain(&mut self, unit: u8, plains: Vec<u8>) -> Result<(), Error> {
        if unit == kind::SEQUENCE {
            // (One that cannot be read may be in the place of any before it, so that none of those is certain any more.)
            let read = Sequence::read(&mut Bits::new(&plains));
            let Ok((number, own)) = read else {
                self.sequences = [None; 16];
                self.refused = read.as_ref().err().copied();
                return read.map(|_| ());
            };
            let at = keep(&mut self.known.sequences, own, plains)?;
            if let Some(slot) = self.sequences.get_mut(number) {
                *slot = Some(at);
            }
        } else {
            let read = Settings::read(&mut Bits::new(&plains));
            let Ok((number, own)) = read else {
                self.settings = [None; 64];
                self.refused = read.as_ref().err().copied();
                return read.map(|_| ());
            };
            let at = keep(&mut self.known.settings, own, plains)?;
            if let Some(slot) = self.settings.get_mut(number) {
                *slot = Some(at);
            }
        }
        Ok(())
    }

    /// Reads the units of a sample: the number of its picture.
    fn scan(&mut self, data: &[u8]) -> Result<Option<usize>, Error> {
        let mut now: Option<Open> = None;
        let mut recovers = None;
        let mut wrong = None;
        for unit in (Units { data, long: self.long }) {
            let Some((kind, body)) = open(&unit) else { continue };
            let layer = unit.get(1).copied().unwrap_or(0) & 7;
            if kind < kind::NO_SLICE {
                spend(&mut self.work, self.limits, SLICE_WORK)?;
                let head = plain(body.get(..HEADER).unwrap_or(body))?;
                match self.slice((kind, layer), &head, now.as_mut()) {
                    Ok(Some(own)) => now = Some(own),
                    Err(why) if now.is_none() => return Err(why),
                    // (What the other slices say is worth more than none.)
                    Err(Error::OutOfMemory) => return Err(Error::OutOfMemory),
                    Ok(None) | Err(_) => {}
                }
            } else if kind::ENDS.contains(&kind) {
                self.ends(kind);
            } else if kind == kind::MESSAGE {
                let head = plain(body.get(..HEADER).unwrap_or(body))?;
                recovers = recovery(&head).or(recovers);
            } else if let Err(why) = self.learn(kind, body) {
                if why == Error::OutOfMemory {
                    return Err(why);
                }
                wrong = Some(why);
            }
        }
        let Some(own) = now else { return wrong.map_or(Ok(None), Err) };
        self.judge(&own, recovers);
        Ok(Some(own.number))
    }

    /// Reads the header of a slice: of the first the picture that it begins.
    fn slice(
        &mut self,
        (unit, layer): (u8, u8),
        head: &[u8],
        now: Option<&mut Open>,
    ) -> Result<Option<Open>, Error> {
        let own = self.header(unit, head)?;
        let Header { first, named, settings, sequence, bits, between } = own;
        if let Some(now) = now {
            // (A picture that a second one follows in a sample is the only one that is shown.)
            if !first {
                return use_all(self.known.pictures.get_mut(now.number), now, &between)
                    .map(|()| None);
            }
            return Ok(None);
        }
        let order = self.order((unit, layer), bits, between.time);
        let (listed, lacks) = self.hold(order, bits, &between)?;
        let lacks = lacks || self.was_new && kind::EARLY_WITH.contains(&unit);
        let pictures = &mut self.known.pictures;
        if pictures.len() >= PICTURES {
            return Err(Error::Unsupported("films of so many pictures"));
        }
        pictures.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.held.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let number = pictures.len();
        pictures.push(Entry {
            sample: self.samples.len(),
            settings,
            named,
            sequence,
            turn: (self.epoch, order),
            uses: Vec::new(),
            listed,
            lists: 0,
            is_hidden: between.is_hidden,
            doubt: false,
            begins: false,
        });
        self.held.push(Held { order, number });
        let mut now = Open { kind: unit, number, lacks };
        use_all(pictures.last_mut(), &mut now, &between)?;
        Ok(Some(now))
    }

    /// Reads the header of a slice, with what is said of its picture and of all.
    fn header(&self, unit: u8, head: &[u8]) -> Result<Header, Error> {
        let mut bits = Bits::new(head);
        let (first, named) = slice::begin(&mut bits, unit)?;
        let missed = Error::Corrupt("a slice of which nothing is said");
        let missed = self.refused.unwrap_or(missed);
        let settings = self.settings.get(named).copied().flatten().ok_or(missed)?;
        let own = &self.known.settings.get(settings).ok_or(missed)?.0;
        let sequence = self.sequences.get(own.sequence).copied().flatten().ok_or(missed)?;
        let of = &self.known.sequences.get(sequence).ok_or(missed)?.0;
        check(of, self.limits)?;
        let side = |own: u32| own.div_ceil(1u32.wrapping_shl(of.blocks.1));
        let count = side(of.size.0).saturating_mul(side(of.size.1));
        let mut between = Between::default();
        // (A part that depends on the slice before says nothing new: it is an error here, which is passed over.)
        slice::read(&mut bits, (unit, first), (of, own, count), None, &mut between)?;
        let bits = of.time_bits;
        Ok(Header { first, named, settings, sequence, bits, between })
    }

    /// Of the first slice of a picture: when that is shown, and what is said of all.
    pub(crate) fn first(
        &mut self,
        (unit, layer): (u8, u8),
        head: &[u8],
    ) -> Result<((u32, i32), &Sequence), Error> {
        let own = self.header(unit, head)?;
        let order = self.order((unit, layer), own.bits, own.between.time);
        let sequence = self.known.sequences.get(own.sequence).ok_or(MISSING)?;
        Ok(((self.epoch, order), &sequence.0))
    }

    /// A unit that is no slice may end the film, or a part of it.
    pub(crate) fn ends(&mut self, unit: u8) {
        self.is_new |= kind::ENDS.contains(&unit);
    }

    /// The parameters that hold now, with the kinds of their units.
    pub(crate) fn told(&self) -> impl Iterator<Item = (u8, &[u8])> {
        let sequences = self.sequences.iter().flatten();
        let sequences = sequences.filter_map(|own| self.known.sequences.get(*own));
        let settings = self.settings.iter().flatten();
        let settings = settings.filter_map(|own| self.known.settings.get(*own));
        let sequences = sequences.map(|own| (kind::SEQUENCE, &own.1[..]));
        sequences.chain(settings.map(|own| (kind::SETTINGS, &own.1[..])))
    }

    /// About how many bytes all parameters take that were told.
    pub(crate) fn held_told(&self) -> usize {
        let (sequences, settings) = (&self.known.sequences, &self.known.settings);
        let one = size_of::<Sequence>().saturating_add(MOST_SETS_BYTES);
        let all = sequences.iter().map(|own| own.1.len().saturating_add(one));
        let one = size_of::<Settings>();
        let more = settings.iter().map(|own| own.1.len().saturating_add(one));
        all.chain(more).fold(0, usize::saturating_add)
    }

    /// When a picture is shown (§8.3.1).
    fn order(&mut self, (unit, layer): (u8, u8), bits: u32, time: u32) -> i32 {
        let order = self.order_of(unit, bits, time);
        // (From those of the lowest layer that others are made of.)
        let is_free = unit < kind::FREE && unit & 1 == 0 || kind::EARLY.contains(&unit);
        if layer == 1 && !is_free {
            self.last = order;
        }
        order
    }

    fn order_of(&mut self, unit: u8, bits: u32, time: u32) -> i32 {
        let is_first = kind::BEGINS.contains(&unit)
            && (self.is_new || kind::ALL_NEW.contains(&unit) || kind::CUT.contains(&unit));
        let time = time.cast_signed();
        let round = 1i32.wrapping_shl(bits);
        let order = if is_first || self.is_new {
            self.epoch = self.epoch.saturating_add(1);
            self.held.clear();
            time
        } else {
            // (Nearest to the one before: times go round.)
            let last = self.last & round.wrapping_sub(1);
            let half = round.wrapping_shr(1);
            let far = time.wrapping_sub(last);
            let more = if far <= half.wrapping_neg() {
                round
            } else if far > half {
                round.wrapping_neg()
            } else {
                0
            };
            self.last.wrapping_add(far).wrapping_add(more)
        };
        if kind::BEGINS.contains(&unit) {
            self.was_new = is_first;
        }
        self.is_new = false;
        order
    }

    /// Lets go of what is not to be held any longer, and lists what a picture may be made of (§8.3.2). It is also said whether any of it is missing.
    fn hold(&mut self, order: i32, bits: u32, own: &Between) -> Result<(Listed, bool), Error> {
        let mut listed = Kinds::default();
        let mut lacks = false;
        let mut kept = [false; MOST_HELD];
        let mask = 1i32.wrapping_shl(bits).wrapping_sub(1);
        let mut find = |held: &[Held], is_same: &dyn Fn(i32) -> bool| {
            let at = held.iter().position(|own| is_same(own.order))?;
            *kept.get_mut(at)? = true;
            held.get(at).copied()
        };
        for own in own.long() {
            let time = own.time.cast_signed();
            // (Its lower bits alone, if no more is said.)
            let whole = own.rounds.map(|rounds| {
                let base = order.wrapping_sub(order & mask);
                base.wrapping_sub(rounds.cast_signed().wrapping_shl(bits)).wrapping_add(time)
            });
            let there =
                find(&self.held, &|own| whole.map_or(own & mask == time, |whole| own == whole));
            lacks |= own.used && there.is_none();
            if own.used || there.is_some() {
                let order = there.map_or(whole.unwrap_or(time), |own| own.order);
                let number = there.map(|own| own.number);
                let kind = if own.used { 2 } else { ONLY_HELD };
                listed.push(kind, Other { number, order, is_long: true })?;
            }
        }
        for &(later, used) in own.near.all() {
            let order = order.wrapping_add(later);
            let there = find(&self.held, &|own| own == order);
            lacks |= used && there.is_none();
            if used || there.is_some() {
                let own = Other { number: there.map(|own| own.number), order, is_long: false };
                listed.push(if used { usize::from(later > 0) } else { ONLY_HELD }, own)?;
            }
        }
        let mut kept = kept.iter();
        self.held.retain(|_| kept.next().copied().unwrap_or(false));
        Ok((listed.listed()?, lacks))
    }

    /// Whether a picture is sound, and the film can be entered with it.
    fn judge(&mut self, own: &Open, recovers: Option<i32>) {
        let pictures = &self.known.pictures;
        let Some(entry) = pictures.get(own.number) else { return };
        let begins = kind::BEGINS.contains(&own.kind);
        let now = turn(entry.turn);
        if own.lacks && self.sure.is_some_and(|own| now >= own) {
            self.sure = None;
        }
        if self.sure.is_none() {
            self.sure = match recovers {
                _ if begins => Some(now),
                Some(more) => Some(now.saturating_add(more.into())),
                None => None,
            };
        }
        let mut uses = entry.uses.iter();
        let doubt = own.lacks || uses.any(|own| pictures.get(*own).is_none_or(|own| own.doubt));
        let is_sure = self.sure.is_some_and(|own| now >= own);
        if let Some(entry) = self.known.pictures.get_mut(own.number) {
            entry.doubt = doubt && !is_sure;
            entry.begins = begins;
        }
    }
}

/// What is still to be decoded for a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needs {
    /// Pictures, itself among them.
    pub frames: usize,
    /// The pixels that they have together.
    pub pixels: u64,
}

/// A picture that was planned for is not there: of no film that is read as it should be.
pub(crate) const MISSING: Error = Error::Corrupt("a picture that is not there");

/// (Not by `From`: with a second kind of error that may become this one, each `?` in a closure would have to say which it means.)
fn of_reel(own: paranoid_reel::Error) -> Error {
    match own {
        paranoid_reel::Error::WorkLimit => Error::WorkLimit,
        paranoid_reel::Error::OutOfMemory => Error::OutOfMemory,
        paranoid_reel::Error::Missing => MISSING,
        paranoid_reel::Error::Full => Error::TooLarge { width: 0, height: 0 },
    }
}

impl Film for Known {
    fn uses(&self, number: usize) -> impl Iterator<Item = Option<usize>> {
        let own = self.pictures.get(number).map_or(&[][..], |own| &own.uses);
        own.iter().copied().map(Some)
    }

    fn pixels(&self, number: usize) -> Option<u64> {
        let (wide, high) = self.sequence(number)?.size;
        Some(u64::from(wide).saturating_mul(high.into()))
    }
}

impl Known {
    fn sequence(&self, number: usize) -> Option<&Sequence> {
        let own = self.pictures.get(number)?.sequence;
        self.sequences.get(own).map(|own| &own.0)
    }

    pub(crate) fn sample(&self, number: usize) -> usize {
        self.pictures.get(number).map_or(usize::MAX, |own| own.sample)
    }

    /// The work of making a picture of so many bytes.
    fn cost(&self, number: usize, bytes: usize) -> u64 {
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX).saturating_mul(BYTE_WORK);
        self.pixels(number).unwrap_or(0).saturating_mul(SAMPLE_WORK).saturating_add(bytes)
    }
}

impl Run {
    /// What [`Self::coded`] needs: what is known, how units are told apart, and what is spent and may be.
    pub(crate) fn parts(&mut self) -> (&Known, usize, &mut u64, Limits) {
        (&self.known, self.long, &mut self.work, self.limits)
    }

    pub(crate) fn number(&self, sample: usize) -> Option<usize> {
        self.samples.get(sample)?.1
    }

    /// What is said of the picture of a sample, if it has any.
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
        let copy = |own: Still| own.picture();
        self.show(sample, &data, stop, (None::<fn(usize) -> u64>, &|_| {}), copy)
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
        self.show(sample, &data, stop, (Some(worth), &|_| {}), |own| own.picture())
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
        self.show(sample, &data, stop, (Some(worth), &each), |own| own.picture())
    }

    /// [`Self::picture_told`], where the picture lies as it was decoded: no sample is copied. For one who shows it at once, and has no need of
    /// it after.
    ///
    /// # Errors
    /// As [`Self::picture`].
    pub fn still<'d>(
        &mut self,
        sample: usize,
        data: impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
        worth: impl Fn(usize) -> u64,
        each: impl Fn(usize),
    ) -> Result<Option<Still>, Error> {
        self.show(sample, &data, stop, (Some(worth), &each), Ok)
    }

    fn show<'d, R>(
        &mut self,
        sample: usize,
        data: &impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
        (worth, each): (Option<impl Fn(usize) -> u64>, &impl Fn(usize)),
        then: impl Fn(Still) -> Result<R, Error>,
    ) -> Result<Option<R>, Error> {
        self.work = 0;
        let Some(wanted) = self.number(sample) else { return Ok(None) };
        let mut ranks = Worth::default();
        if let Some(worth) = worth {
            let paid = (&mut self.work, self.limits.max_work);
            let own = |own| worth(self.known.sample(own));
            ranks = self
                .reel
                .worth(&self.known, (self.known.pictures.len(), own), paid)
                .map_err(of_reel)?;
        }
        let mut own = self.decode(wanted, data, stop, (&ranks, each), &then);
        // With those begun ahead of their time, or frames of earlier pictures, there may be more that are needed than there is room for.
        if matches!(own, Err(Error::TooLarge { .. })) && !self.board.places.is_empty() {
            self.board.places.clear();
            own = self.decode(wanted, data, stop, (&ranks, each), &then);
        }
        if matches!(own, Err(Error::TooLarge { .. })) && !self.reel.is_empty() {
            self.board.places.clear();
            self.reel.clear();
            own = self.decode(wanted, data, stop, (&ranks, each), &then);
        }
        own.map(Some)
    }

    /// What is still to be decoded for the picture of a sample, if it shows any, as long as nothing that is held is let go of.
    /// Nothing is decoded, and no data is asked for: so a player can look for a picture that is quickly there.
    ///
    /// # Errors
    /// [`Error::WorkLimit`] and [`Error::OutOfMemory`]: it takes a little work for each frame before it, a few bytes too.
    pub fn needs(&self, sample: usize) -> Result<Option<Needs>, Error> {
        let Some(wanted) = self.number(sample) else { return Ok(None) };
        let plan =
            self.reel.plan(&self.known, wanted, (&mut 0, self.limits.max_work)).map_err(of_reel)?;
        Ok(Some(Needs { frames: plan.todo.len(), pixels: plan.pixels(&self.known) }))
    }

    /// How many pixels the frames have together that are held.
    #[must_use]
    pub fn held(&self) -> u64 {
        self.reel.pixels().saturating_add(self.board.pixels())
    }

    /// Lets go of what was of no use for longest, until no more than so many pixels are held: for one who has several runs, and
    /// room for all of them together. What is let go of is decoded again when it is needed.
    pub fn let_go(&mut self, pixels: u64) {
        self.drop_spare(pixels);
        self.reel.let_go(pixels.saturating_sub(self.board.pixels()), &Worth::default());
    }

    /// The same, but what is worth least goes first, as [`Self::picture_by`] has it.
    pub fn let_go_by(&mut self, pixels: u64, worth: impl Fn(usize) -> u64) {
        let own = |own| worth(self.known.sample(own));
        let paid = (&mut 0, self.limits.max_work);
        // (Without memory for that, by their last use.)
        let ranks = self.reel.worth(&self.known, (self.known.pictures.len(), own), paid);
        self.drop_spare(pixels);
        self.reel.let_go(pixels.saturating_sub(self.board.pixels()), &ranks.unwrap_or_default());
    }

    /// Memory that is there for frames to come; and what was begun ahead of its time, if more is held than so many pixels.
    fn drop_spare(&mut self, pixels: u64) {
        if self.held() > pixels {
            self.board.places = VecDeque::new();
        }
        (self.gone, self.spares, self.makers) = (None, Vec::new(), Vec::new());
    }

    /// How much work each call may take from now on ([`Limits::max_work`]).
    pub fn set_max_work(&mut self, work: u64) {
        self.limits.max_work = work;
    }

    /// Changes [`Limits::max_pixels`] for all that comes. Nothing is let go of until a picture is made: see [`Self::let_go`].
    pub fn set_max_pixels(&mut self, pixels: u64) {
        self.limits.max_pixels = pixels;
    }

    /// Decodes a frame, and before it all that is needed for it and is not held; `then` is what is done with it, while others may still work ahead.
    fn decode<'d, R>(
        &mut self,
        wanted: usize,
        data: &impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
        (worth, each): (&Worth, &impl Fn(usize)),
        then: &impl Fn(Still) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let paid = (&mut self.work, self.limits.max_work);
        let plan = self.reel.plan(&self.known, wanted, paid).map_err(of_reel)?;
        self.reel.begin(&plan);
        // (Pictures are not shown in the order in which they are stored: those that were begun for one that is stored later than this one are
        // wanted soon.)
        let last = wanted.saturating_add(self.ahead);
        let kept = wanted..=last.saturating_add(self.ahead);
        self.board.keep(|own| plan.todo.contains(&own) || kept.contains(&own));
        let sequence = self.known.sequence(wanted).ok_or(MISSING)?;
        let rows = size(sequence.size.1.wrapping_shr(sequence.blocks.1)).saturating_add(1);
        let most = plan.todo.len().saturating_add(self.ahead).saturating_mul(rows);
        let threads = self.threads.min(most).max(1);
        self.makers.try_reserve(threads).map_err(|_e| Error::OutOfMemory)?;
        self.makers.resize_with(threads, Makers::default);
        let crew = Crew {
            known: &self.known,
            long: self.long,
            ready: threads.div_ceil(READERS).saturating_add(1),
            board: Mutex::new(std::mem::take(&mut self.board)),
            news: Condvar::new(),
            stop,
            is_over: AtomicBool::new(plan.todo.is_empty()),
        };
        let mut lead = Lead {
            crew: &crew,
            reel: &mut self.reel,
            gone: &mut self.gone,
            spares: &mut self.spares,
            work: &mut self.work,
            limits: self.limits,
            plan: &plan,
            turn: 0,
            is_paid: false,
            opened: 0,
            last,
            window: threads,
            worth,
        };
        let known = &self.known;
        let mut own = |makers: &mut Makers| {
            let own = lead.go(makers, data, each).and_then(|()| {
                let entry = known.pictures.get(wanted).ok_or(MISSING)?;
                let own = Arc::clone(lead.reel.get(wanted).ok_or(MISSING)?);
                let is_whole = own.is_whole.get() == Some(&true) && !entry.doubt;
                then(Still::of(own, sequence, is_whole))
            });
            crew.end();
            own
        };
        // (Without anything to decode no thread is needed.)
        let others = if plan.todo.is_empty() { 0 } else { threads.saturating_sub(1) };
        let own = match self.makers.split_first_mut() {
            Some((first, rest)) => {
                let others = rest.get_mut(..others).unwrap_or_default();
                parallel::beside(others, |makers| crew.work(makers), || own(first))
            }
            None => Err(Error::OutOfMemory),
        };
        self.board = crew.board.into_inner().unwrap_or_else(PoisonError::into_inner);
        own
    }
}

/// So many threads make what one reads, about.
const READERS: usize = 4;

/// The thread that decides which pictures are begun, and which are held.
struct Lead<'a, 'b> {
    crew: &'a Crew<'a>,
    reel: &'b mut Reel<Arc<Frame>>,
    gone: &'b mut Option<Frame>,
    spares: &'b mut Vec<Spare>,
    work: &'b mut u64,
    limits: Limits,
    plan: &'a Plan,
    /// Which picture of the plan is the next to be done, and whether its work is counted.
    turn: usize,
    is_paid: bool,
    /// How many of the plan were begun.
    opened: usize,
    /// The last picture that may be begun.
    last: usize,
    /// So many may be begun and not done.
    window: usize,
    worth: &'a Worth,
}

impl Lead<'_, '_> {
    /// Until all of the plan is done.
    fn go<'d>(
        &mut self,
        makers: &mut Makers,
        data: &impl Fn(usize) -> &'d [u8],
        each: &impl Fn(usize),
    ) -> Result<(), Error> {
        while !self.turns(data, each)? {
            while self.open(data)? {}
            if !self.crew.one(makers, self.plan.todo.get(self.turn).copied()) {
                let is_stopped = self.crew.stop.load(Ordering::Relaxed);
                return Err(if is_stopped { Error::Stopped } else { MISSING });
            }
        }
        Ok(())
    }

    /// Holds all pictures of the plan that are done, in their order: whether that is all of them.
    fn turns<'d>(
        &mut self,
        data: &impl Fn(usize) -> &'d [u8],
        each: &impl Fn(usize),
    ) -> Result<bool, Error> {
        let known = self.crew.known;
        while let Some(&number) = self.plan.todo.get(self.turn) {
            if !self.is_paid {
                each(self.plan.todo.len().saturating_sub(self.turn));
                if self.crew.stop.load(Ordering::Relaxed) {
                    return Err(Error::Stopped);
                }
                // (Each is paid for in its turn, whenever it is decoded and by how many threads: so that the same is refused for all.)
                let cost = known.cost(number, data(known.sample(number)).len());
                spend(self.work, self.limits, cost)?;
                self.is_paid = true;
            }
            let Some(own) = self.crew.lock().take(number)? else { return Ok(false) };
            // (What is made of a frame that is not whole is not either.)
            let uses = &own.slot().uses;
            let is_whole =
                known.pictures.get(number).is_some_and(|own| own.uses.len() == uses.len())
                    && uses.iter().all(|own| own.1.is_whole.get() == Some(&true));
            let (frame, spare) = own.end(is_whole);
            self.reel.put(known, number, frame);
            if let Some(spare) = spare.filter(|_| self.spares.try_reserve(1).is_ok()) {
                self.spares.push(spare);
            }
            self.turn = self.turn.saturating_add(1);
            self.is_paid = false;
        }
        Ok(true)
    }

    /// Begins with one more picture, if there is one, and time and room for it: whether there may be another.
    fn open<'d>(&mut self, data: &impl Fn(usize) -> &'d [u8]) -> Result<bool, Error> {
        let Some(&front) = self.plan.todo.get(self.turn) else { return Ok(false) };
        let known = self.crew.known;
        // (Those that were begun at an earlier call may be done before it is asked whether they are.)
        self.opened = self.opened.max(self.turn);
        let board = self.crew.lock();
        let is_open = |own: usize| board.places.iter().any(|place| place.slot().number == own);
        if self.plan.todo.get(self.opened).is_some_and(|own| is_open(*own)) {
            self.opened = self.opened.saturating_add(1);
            return Ok(true);
        }
        if !is_open(front) {
            // (It is not refused for want of what it does not need itself.)
            drop(board);
            let own = self.begin(front, data(known.sample(front)), false)?;
            self.opened = self.opened.saturating_add(1);
            return own.ok_or(MISSING).map(|()| true);
        }
        let mut under_way = board.places.iter().filter(|own| !own.is_done());
        if under_way.nth(self.window.saturating_sub(1)).is_some() {
            return Ok(false);
        }
        let next = self.plan.todo.get(self.opened).copied();
        let after = self.plan.todo.last().map_or(0, |own| own.saturating_add(1));
        let is_ahead = next.is_none();
        let had = |own: usize| self.reel.get(own).is_some() || is_open(own);
        let mut others = after..=self.last;
        let next = next.or_else(|| {
            // (One can only be begun once all is that it is made of.)
            others.find(|own| !had(*own) && known.uses(*own).flatten().all(had))
        });
        let Some(number) = next.filter(|own| *own < known.pictures.len()) else {
            return Ok(false);
        };
        let sample = data(known.sample(number));
        // (Of those that are begun ahead of their time nothing is said where they are not there; and what is not paid for has to be such that
        // it can be.)
        let cost = known.cost(number, sample.len());
        let costs = board.places.iter().filter(|own| own.slot().number != front);
        let all = costs.fold(cost, |sum, own| sum.saturating_add(own.cost));
        let is_dear = self.work.saturating_add(all) > self.limits.max_work;
        drop(board);
        if is_ahead && sample.is_empty() || is_dear {
            return Ok(false);
        }
        // (Whatever is wrong with it is said in its turn.)
        let is_begun = matches!(self.begin(number, sample, is_ahead), Ok(Some(())));
        if is_begun && !is_ahead {
            self.opened = self.opened.saturating_add(1);
        }
        Ok(is_begun)
    }

    /// Begins with a picture.
    fn begin(&mut self, number: usize, sample: &[u8], is_ahead: bool) -> Result<Option<()>, Error> {
        let known = self.crew.known;
        let (Some(entry), Some(sequence)) = (known.pictures.get(number), known.sequence(number))
        else {
            return Ok(None);
        };
        let board = self.crew.lock();
        let mut uses = Vec::new();
        uses.try_reserve_exact(entry.uses.len()).map_err(|_e| Error::OutOfMemory)?;
        for used in &entry.uses {
            let place = || board.places.iter().find(|own| own.slot().number == *used);
            let own = self.reel.get(*used).or_else(|| place().map(|own| &own.slot().frame));
            if let Some(own) = own {
                uses.push((*used, Arc::clone(own)));
            }
        }
        let beside = Beside { frames: board.places.len(), pixels: board.pixels() };
        let worth = self.worth;
        let is_kept = |own: usize| {
            let mut places = board.places.iter();
            entry.uses.contains(&own)
                || places.any(|place| place.slot().uses.iter().any(|used| used.0 == own))
                || is_ahead && worth.of(own) > worth.of(number)
        };
        let gone = self.reel.make_room_beside(
            known,
            (number, self.plan),
            self.limits.max_pixels,
            worth,
            (beside, &is_kept),
        );
        drop(board);
        let gone = gone.map_err(|own| match own {
            paranoid_reel::Error::Full => {
                Error::TooLarge { width: sequence.size.0, height: sequence.size.1 }
            }
            own @ (paranoid_reel::Error::WorkLimit
            | paranoid_reel::Error::OutOfMemory
            | paranoid_reel::Error::Missing) => of_reel(own),
        })?;
        if let Some(gone) = gone.and_then(Arc::into_inner) {
            *self.gone = Some(gone);
        }
        let frame = Frame::new(sequence, entry.turn.1, self.gone.take())?;
        let (cost, pixels) = (known.cost(number, sample.len()), known.pixels(number).unwrap_or(0));
        let spare = self.spares.pop().unwrap_or_default();
        let own = Place::new(known, number, (sample, cost, pixels), (frame, uses), spare)?;
        let mut board = self.crew.lock();
        board.put(own)?;
        self.crew.call(board);
        Ok(Some(()))
    }
}

impl Known {
    pub(crate) fn sets(&self, entry: &Entry) -> Option<(&Sequence, &Settings)> {
        let settings = self.settings.get(entry.settings)?;
        Some((&self.sequences.get(entry.sequence)?.0, &settings.0))
    }
}

/// Keeps one that was told, unless it is there already: its place.
fn keep<T>(all: &mut Vec<(T, Vec<u8>)>, own: T, data: Vec<u8>) -> Result<usize, Error> {
    // (The last ones are those that come again.)
    let known = all.iter().rposition(|own| own.1 == data);
    if let Some(at) = known {
        return Ok(at);
    }
    if all.len() >= CHANGES {
        return Err(Error::Unsupported("so many changes of settings"));
    }
    all.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    all.push((own, data));
    Ok(all.len().saturating_sub(1))
}

/// Notes the pictures that a slice may be made of.
fn use_all(entry: Option<&mut Entry>, now: &mut Open, own: &Between) -> Result<(), Error> {
    let Some(entry) = entry else { return Ok(()) };
    let lists = entry.listed.lists(own);
    entry.lists = entry.lists.max(own.lists);
    for (list, count) in lists.iter().zip(own.counts).take(own.lists) {
        for own in list.iter().take(count) {
            let Some(number) = own.number else {
                now.lacks = true;
                continue;
            };
            if !entry.uses.contains(&number) {
                entry.uses.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
                entry.uses.push(number);
            }
        }
    }
    Ok(())
}

/// How much later all is sound that is shown, if the film is entered here: of the message that says so (§D.2.8, §D.3.8).
fn recovery(data: &[u8]) -> Option<i32> {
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
            let own = rest.get(..long).unwrap_or(rest);
            return Bits::new(own).signed((-(1 << 15), 1 << 15), "a time").ok();
        }
        rest = rest.get(long..)?;
    }
}

/// The samples of a film without a container: each picture, with the headers before it.
pub fn cut(film: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = film;
    std::iter::from_fn(move || {
        let data = rest;
        let begin = |from: usize| -> Option<usize> {
            let more = data.get(from..)?;
            Some(more.windows(3).position(|own| own == [0, 0, 1])?.saturating_add(from))
        };
        let mut at = begin(0)?;
        let mut has_picture = false;
        // Where what belongs to the next picture begins.
        let end = loop {
            let own = data.get(at.saturating_add(3)..).unwrap_or_default();
            if let &[first, second, third, ..] = own {
                let kind = first >> 1 & 63;
                let is_first = kind < kind::NO_SLICE && third & 0x80 != 0;
                // (Headers, what tells where a picture begins, and what is said before it: Table 7-1.)
                let is_before = matches!(kind, 32..=35 | 39 | 41..=44 | 48..=55);
                if first & 1 == 0 && second < 8 && has_picture && (is_first || is_before) {
                    // (A start code may have one more zero.)
                    let zero = at.checked_sub(1).filter(|at| data.get(*at) == Some(&0));
                    break zero.unwrap_or(at);
                }
                has_picture |= is_first && second < 8;
            }
            match begin(at.saturating_add(3)) {
                Some(next) => at = next,
                None => break data.len(),
            }
        };
        let (own, after) = data.split_at_checked(end)?;
        rest = after;
        Some(own)
    })
}
