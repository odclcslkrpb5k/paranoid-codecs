//! Matroska and `WebM` (RFC 9559): clusters of blocks, one after the other, each block a sample of a track or some of them. There is no table of
//! samples, only one of places where decoding can begin (`Cues`), so that all blocks are gone through, and only the head of each is read.

use crate::boxes::Span;
use crate::ebml::{HEADER, Head, broken, elements, far, first, floor, header, long, whole};
use crate::entry::{Entry, SECOND, cut, entry, reduced};
use crate::id;
use crate::line::{Line, One};
use crate::note::Notes;
use crate::note_mkv::{Attached, info, tags};
use crate::way::{Cue, Way};
use crate::woven::Woven;
use crate::{Error, Sample, Shown, Track, wide};

/// The most tracks a film may have, as of MP4: each block looks for its own among them.
const MOST_TRACKS: usize = 256;
/// How much is wanted at once while heads are read: a page of memory, as a disk gives no less. Small blocks lie side by side in it, and what a large one
/// holds is passed over.
const TASTE: usize = 1 << 12;
/// The longest head of a block: 255 lengths after its number, time, flags and count, each up to 256 bytes long, as those of 64 KiB are. A
/// longer one is taken for damage.
const LONGEST_HEAD: usize = 1 << 16;
/// How much is looked through at once for the next cluster, after damage.
const SEARCH: usize = 1 << 16;
/// The most bytes of the file's own head, of which only the name of its kind is of use: that has some 40.
const MOST_HEAD: u64 = 1 << 10;
/// The most bytes of all tags together that are read. Those of a season of films, with every actor, have some 100 KB.
const MOST_TAGS: usize = 1 << 22;
/// The most bytes of the name and the kind of an attached file.
const MOST_NAME: u64 = 1 << 12;

/// Whether these are the first bytes of such a file.
pub(crate) fn is_one(bytes: &[u8]) -> bool {
    bytes.starts_with(&id::EBML.to_be_bytes())
}

/// A track's samples, and by what they are read.
#[derive(Debug)]
struct Own {
    entry: Entry,
    line: Line,
    /// The first sample of a lace whose times are not told, until the next block says when that ends.
    lace: Option<usize>,
    starts: Starts,
}

/// Which samples are given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Starts {
    /// All.
    Any,
    /// Those from the next one on that decoding can begin with, as the film is read from its middle.
    Next,
    /// It began with one that is shown then. Those that are shown before it are made of one that is missing.
    From(i64),
}

#[derive(Debug, Clone, Copy)]
struct Cluster {
    at: u64,
    end: Option<u64>,
    time: Option<i64>,
}

/// A block, before its samples are put among the others.
#[derive(Debug, Clone, Copy)]
struct Block {
    track: usize,
    shown: i64,
    /// Where its first sample lies. The sizes of all are in [`Mkv::sizes`].
    at: u64,
    /// Where it begins and ends itself.
    around: (u64, u64),
    begins: bool,
}

/// A block with what is said of it alone.
#[derive(Debug, Clone, Copy)]
struct Group {
    end: u64,
    block: Option<Block>,
    long: Option<u64>,
    cut: u64,
}

/// An element that is kept whole until it is read, and where it ends.
#[derive(Debug, Clone, Copy)]
struct Keep {
    id: u32,
    from: u64,
    end: u64,
}

/// What comes of looking at the bytes there are.
enum Step {
    /// Something was read.
    On,
    /// So many are needed.
    Want(usize),
}

/// A film of this family, as far as it is known.
#[derive(Debug)]
#[expect(clippy::struct_excessive_bools, reason = "each is a thing of its own that is so or not")]
pub(crate) struct Mkv {
    at: u64,
    /// Where the film begins, from which all places in it are told, and where it ends if that is known.
    segment: Option<(u64, Option<u64>)>,
    /// How many nanoseconds a unit of time is.
    scale: u64,
    is_told: bool,
    /// The description of tracks, until the first cluster comes: what a unit of time is may be told later.
    described: Vec<u8>,
    /// Where the first cluster lies.
    first: Option<u64>,
    long: Option<u64>,
    cluster: Option<Cluster>,
    group: Option<Group>,
    sizes: Vec<u32>,
    keep: Option<Keep>,
    kept: Vec<u8>,
    /// Where to go on after something that lies elsewhere was read.
    back: Option<u64>,
    /// What comes next is not known: it is looked for.
    is_lost: bool,
    /// The film ends within a sample.
    is_cut: bool,
    /// Where decoding can begin, once that was read, or is not looked for.
    cues: Option<Vec<Cue>>,
    cues_at: Option<u64>,
    own: Vec<Own>,
    pub(crate) skipped: usize,
    room: usize,
    way: Option<Way>,
    /// Whether the file's head was read, and says that it is `WebM`.
    pub(crate) is_web: Option<bool>,
    pub(crate) notes: Notes,
    /// Notes are not looked for: this is read from its middle, after another.
    is_silent: bool,
    /// Tags that came before the tracks they may be of, and where each lies.
    early: Vec<(Vec<u8>, u64)>,
    attached: Option<Attached>,
}

fn size(own: u64) -> usize {
    usize::try_from(own).unwrap_or(usize::MAX)
}

fn time(own: u64) -> i64 {
    i64::try_from(own).unwrap_or(i64::MAX)
}

impl Mkv {
    /// With so much memory for the index.
    pub(crate) fn new(room: usize) -> Self {
        Self {
            at: 0,
            segment: None,
            // (What is meant if nothing is said: thousandths of a second.)
            scale: 1_000_000,
            is_told: false,
            described: Vec::new(),
            first: None,
            long: None,
            cluster: None,
            group: None,
            sizes: Vec::new(),
            keep: None,
            kept: Vec::new(),
            back: None,
            is_lost: false,
            is_cut: false,
            cues: None,
            cues_at: None,
            own: Vec::new(),
            skipped: 0,
            room,
            way: None,
            is_web: None,
            notes: Notes::default(),
            is_silent: false,
            early: Vec::new(),
            attached: None,
        }
    }

    /// The same film without samples, to be read from where this time of a track is; `None` if there is no way yet. Also what it wants first.
    pub(crate) fn near(
        &self,
        track: usize,
        time: i64,
        length: u64,
    ) -> Option<(Self, (u64, usize))> {
        let first = self.first?;
        let mut other = Self::new(self.room);
        let entry = &self.own.get(track)?.entry;
        // (What is stored has the time before that delay is taken off.)
        let stored = time.saturating_add(self.units(entry.delay));
        other.own.try_reserve_exact(self.own.len()).ok()?;
        for own in &self.own {
            let mut entry = Entry { lead: Vec::new(), ..own.entry };
            entry.lead.try_reserve_exact(own.entry.lead.len()).ok()?;
            entry.lead.extend_from_slice(&own.entry.lead);
            let line = entry.line();
            other.own.push(Own { entry, line, lace: None, starts: Starts::Any });
        }
        if let Some(cues) = &self.cues {
            let mut own = Vec::new();
            own.try_reserve_exact(cues.len()).ok()?;
            own.extend_from_slice(cues);
            other.cues = Some(own);
        }
        (other.segment, other.scale, other.first) = (self.segment, self.scale, self.first);
        (other.is_told, other.cues_at) = (true, self.cues_at);
        (other.is_silent, other.is_web) = (true, self.is_web);
        (other.skipped, other.long) = (self.skipped, self.long);
        let end = self.segment.and_then(|own| own.1).map_or(length, |end| end.min(length));
        let way = Way::new(track, entry.number, (time, stored), first, end, self.second());
        other.way = Some(way);
        if other.cues.is_none()
            && let Some(at) = other.cues_at.filter(|own| *own < length)
        {
            other.back = Some(first);
            other.at = at;
        } else {
            other.set_out();
        }
        let next = (other.at, other.taste());
        Some((other, next))
    }

    /// How many units of time a second has.
    fn second(&self) -> i64 {
        time(SECOND.checked_div(self.scale).unwrap_or(1)).max(1)
    }

    /// Nanoseconds in units of the film, to the nearest.
    fn units(&self, own: u64) -> i64 {
        let half = self.scale.wrapping_div(2);
        time(own.saturating_add(half).checked_div(self.scale).unwrap_or(0))
    }

    fn taste(&self) -> usize {
        if self.is_lost { SEARCH } else { TASTE }
    }

    /// Goes to the place that the way has chosen, and begins the index there.
    fn set_out(&mut self) {
        let Some(way) = &mut self.way else { return };
        (self.at, self.is_lost) = way.next(self.cues.as_deref().unwrap_or_default());
        let is_late = way.is_late();
        (self.cluster, self.group, self.keep, self.back) = (None, None, None, None);
        self.is_cut = false;
        for own in &mut self.own {
            own.line.clear();
            own.lace = None;
            let is_cut = is_late && own.entry.is_picture();
            own.starts = if is_cut { Starts::Next } else { Starts::Any };
            own.entry.woven = own.entry.woven.map(|own| own.again(is_late));
        }
    }

    /// Looks whether what was looked for is there, or the way began too late.
    fn arrive(&mut self, is_whole: bool) -> bool {
        let Some(way) = &mut self.way else { return true };
        if !way.is_reading() {
            return !is_whole;
        }
        let shown = self.own.get(way.track).map_or(Shown::Nothing, |own| {
            let is_after = own.entry.woven.is_some_and(|own| own.is_after(way.time));
            // (What is not there will not come.)
            own.line.at(way.time, is_whole || is_after && own.line.count() == 0)
        });
        match shown {
            Shown::NotYet => true,
            Shown::Nothing if way.back(self.cues.as_deref().unwrap_or_default()) => {
                self.set_out();
                false
            }
            Shown::Nothing | Shown::Sample(_) => {
                self.way = None;
                true
            }
        }
    }

    /// Goes on with bytes that lie at `from`, of which up to `range` are given at once: where the next it wants lie, and how many; or `None` if it is
    /// done.
    pub(crate) fn read(
        &mut self,
        (from, bytes): (u64, &[u8]),
        length: u64,
        range: usize,
        tracks: &mut Vec<Track>,
    ) -> Result<Option<(u64, usize)>, Error> {
        loop {
            let skip = usize::try_from(self.at.saturating_sub(from)).unwrap_or(usize::MAX);
            let rest = if self.at < from { &[] } else { bytes.get(skip..).unwrap_or_default() };
            let is_done = self.keep.is_some_and(|own| self.at >= own.end);
            if (self.at >= length && !is_done) || self.is_over() {
                if self.wander(length) {
                    continue;
                }
                self.finish(length, tracks)?;
                if self.arrive(true) {
                    return Ok(None);
                }
                continue;
            }
            let left = size(length.saturating_sub(self.at));
            let step = if let Some(keep) = self.keep {
                self.collect(rest, keep, length, tracks)?
            } else if self.is_lost {
                self.search(rest, left)
            } else if self.close(length, tracks)? {
                Step::On
            } else if rest.len() < HEADER.min(left) {
                Step::Want(HEADER.min(left))
            } else {
                self.enter(rest, length, range, tracks)?
            };
            // (What it says is there may go on past the end.)
            if let Step::Want(least) = step
                && self.at < length
            {
                if !self.arrive(false) {
                    continue;
                }
                return Ok(Some((self.at, least.max(self.taste()))));
            }
        }
    }

    /// Whether the film ends here, though the file may not.
    fn is_over(&self) -> bool {
        let end = self.segment.and_then(|own| own.1);
        self.back.is_none() && self.keep.is_none() && end.is_some_and(|end| self.at >= end)
    }

    /// Goes on elsewhere, if the end was only that of something else that was looked for.
    fn wander(&mut self, length: u64) -> bool {
        if let Some(back) = self.back.take().filter(|own| *own < length) {
            // (What was to lie there does not.)
            (self.keep, self.at) = (None, back);
            self.cues.get_or_insert_default();
            self.kept.clear();
            self.returned();
            return true;
        }
        if let Some(way) = &mut self.way
            && !way.is_reading()
        {
            // No cluster comes after that place.
            way.tried(None, length, None);
            self.set_out();
            return true;
        }
        false
    }

    /// After the cues were read: goes where they show.
    fn returned(&mut self) {
        if self.way.is_some() {
            self.set_out();
        }
    }

    /// The end of the film.
    fn finish(&mut self, length: u64, tracks: &mut Vec<Track>) -> Result<(), Error> {
        self.close_group(length, tracks)?;
        self.close_file()?;
        self.tell(tracks)?;
        let is_past = |own: Option<u64>| own.is_some_and(|end| end > length);
        let is_cut = self.is_cut
            || self.keep.is_some()
            || is_past(self.segment.and_then(|own| own.1))
            || is_past(self.cluster.and_then(|own| own.end));
        if is_cut && self.way.is_none() { Err(Error::Truncated) } else { Ok(()) }
    }

    /// Adds to an element that is kept, and reads it once it is whole.
    fn collect(
        &mut self,
        rest: &[u8],
        keep: Keep,
        length: u64,
        tracks: &mut Vec<Track>,
    ) -> Result<Step, Error> {
        let wanted = size(keep.end.saturating_sub(self.at));
        let there = rest.get(..wanted).unwrap_or(rest);
        self.kept.try_reserve(there.len()).map_err(|_unavailable| Error::OutOfMemory)?;
        self.kept.extend_from_slice(there);
        self.at = self.at.saturating_add(wide(there.len()));
        if there.len() < wanted {
            return Ok(Step::Want(wanted.saturating_sub(there.len())));
        }
        self.keep = None;
        let data = std::mem::take(&mut self.kept);
        let all = Span { from: 0, to: data.len() };
        match keep.id {
            id::EBML => {
                let kind = first(&data, all, id::DOC_TYPE).map(|own| own.of(&data));
                self.is_web = Some(kind.is_some_and(|own| own.starts_with(b"webm")));
            }
            id::TAGS => return self.tagged(data, keep.from),
            id::FILE_NAME | id::FILE_KIND => {
                if let Some(own) = &mut self.attached {
                    *(if keep.id == id::FILE_NAME { &mut own.name } else { &mut own.kind }) = data;
                }
                return Ok(Step::On);
            }
            id::SEEK_HEAD => self.places(&data, all),
            id::INFO => {
                let read = |id| first(&data, all, id).map(|own| own.of(&data));
                self.scale = read(id::SCALE).and_then(whole).unwrap_or(1_000_000);
                if self.scale == 0 {
                    return Err(Error::Invalid("time that does not pass"));
                }
                self.long =
                    read(id::DURATION).and_then(broken).and_then(floor).filter(|own| *own > 0);
                info(&mut self.notes, &data, all)?;
            }
            id::CUES => {
                self.cue(&data, all)?;
            }
            id::BLOCK => {
                // The head of a block, whole at last.
                self.at = keep.from;
                let step = self.enter(&data, length, 0, tracks);
                self.kept = data;
                self.kept.clear();
                return step;
            }
            _ => {
                self.room = self.room.checked_sub(data.len()).ok_or(Error::TooLarge)?;
                self.described = data;
                return Ok(Step::On);
            }
        }
        self.kept = data;
        self.kept.clear();
        if let Some(back) = self.back.take() {
            self.at = back;
            self.returned();
        }
        Ok(Step::On)
    }

    /// Reads tags, or keeps them until the tracks are known.
    fn tagged(&mut self, data: Vec<u8>, at: u64) -> Result<Step, Error> {
        if self.is_told {
            let all = &self.own;
            let track = |own| all.iter().position(|all| all.entry.for_life == own);
            tags(&mut self.notes, (&data, at), track)?;
        } else {
            self.early.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            self.early.push((data, at));
        }
        Ok(Step::On)
    }

    /// How many bytes of tags there is room for.
    fn tag_room(&self) -> usize {
        let taken = self.early.iter().fold(0, |all: usize, own| all.saturating_add(own.0.len()));
        self.room.min(MOST_TAGS).saturating_sub(taken)
    }

    /// Goes into what tells of attached files, or keeps what is to be read of that: whether it did.
    fn attachment(&mut self, id: u32, (inside, end): (u64, u64)) -> Result<bool, Error> {
        match (id, &mut self.attached) {
            (id::ATTACHMENTS, _) => {}
            (id::FILE, _) => {
                self.close_file()?;
                self.attached = Some(Attached { end, ..Attached::default() });
            }
            (id::FILE_DATA, Some(own)) => {
                own.place = Some((inside, end.saturating_sub(inside)));
                return Ok(false);
            }
            (id::FILE_NAME | id::FILE_KIND, Some(_)) => {
                if end.saturating_sub(inside) > MOST_NAME {
                    return Ok(false);
                }
                self.keep = Some(Keep { id, from: inside, end });
            }
            _ => return Ok(false),
        }
        self.at = inside;
        Ok(true)
    }

    /// Tells of the attached file that ends here.
    fn close_file(&mut self) -> Result<(), Error> {
        self.attached.take().map_or(Ok(()), |own| own.tell(&mut self.notes))
    }

    /// Reads where the cues lie.
    fn places(&mut self, data: &[u8], all: Span) {
        let Some((begins, _)) = self.segment else { return };
        for (_, own) in elements(data, all).filter(|own| own.0 == id::SEEK) {
            let read = |id| first(data, own, id).and_then(|own| whole(own.of(data)));
            if read(id::SEEK_ID) == Some(id::CUES.into())
                && let Some(at) = read(id::SEEK_PLACE)
            {
                self.cues_at = Some(begins.saturating_add(at));
            }
        }
    }

    /// Reads the cues.
    fn cue(&mut self, data: &[u8], all: Span) -> Result<(), Error> {
        let Some((begins, _)) = self.segment else { return Ok(()) };
        let cues = self.cues.insert(Vec::new());
        for (_, own) in elements(data, all).filter(|own| own.0 == id::CUE) {
            let Some(time) = first(data, own, id::CUE_TIME).and_then(|own| whole(own.of(data)))
            else {
                continue;
            };
            for (_, own) in elements(data, own).filter(|own| own.0 == id::CUE_PLACE) {
                let read = |id| first(data, own, id).and_then(|own| whole(own.of(data)));
                let (Some(track), Some(at)) = (read(id::CUE_TRACK), read(id::CUE_CLUSTER)) else {
                    continue;
                };
                let Some(room) = self.room.checked_sub(size_of::<Cue>()) else {
                    // (A film without all its cues can be gone through as well.)
                    break;
                };
                self.room = room;
                cues.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
                let time = i64::try_from(time).unwrap_or(i64::MAX);
                cues.push(Cue { time, at: begins.saturating_add(at), track });
            }
        }
        cues.sort_unstable();
        Ok(())
    }

    /// Reads what is said of the tracks, once their first sample is near.
    fn tell(&mut self, tracks: &mut Vec<Track>) -> Result<(), Error> {
        if self.is_told {
            return Ok(());
        }
        let second = reduced(SECOND, self.scale);
        let data = std::mem::take(&mut self.described);
        for (_, own) in
            elements(&data, Span { from: 0, to: data.len() }).filter(|own| own.0 == id::TRACK)
        {
            let found = if tracks.len() < MOST_TRACKS { entry(&data, own, second)? } else { None };
            let Some((mut track, entry)) = found else {
                self.skipped = self.skipped.saturating_add(1);
                continue;
            };
            track.long = self.long.map(time);
            track.before = entry.delay;
            crate::note_mkv::track(&mut self.notes, &data, own, tracks.len())?;
            tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            self.own.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            tracks.push(track);
            let line = entry.line();
            self.own.push(Own { entry, line, lace: None, starts: Starts::Any });
        }
        self.is_told = true;
        for (data, at) in std::mem::take(&mut self.early) {
            self.tagged(data, at)?;
        }
        if tracks.is_empty() { Err(Error::Invalid("a film without tracks")) } else { Ok(()) }
    }

    /// Looks for the next cluster by the four bytes that it begins with; and for the tracks, if they are not known.
    fn search(&mut self, rest: &[u8], left: usize) -> Step {
        let wanted = id::CLUSTER.to_be_bytes();
        let others = [id::SEEK_HEAD, id::INFO, id::TRACKS].map(u32::to_be_bytes);
        let fits = |own: &[u8]| own == wanted || !self.is_told && others.iter().any(|id| own == id);
        if let Some(own) = rest.windows(wanted.len()).position(fits) {
            self.at = self.at.saturating_add(wide(own));
            self.is_lost = false;
            return Step::On;
        }
        // (The last three may begin it.)
        let passed = if rest.len() >= left { rest.len() } else { rest.len().saturating_sub(3) };
        self.at = self.at.saturating_add(wide(passed));
        if rest.len() >= left { Step::On } else { Step::Want(wanted.len()) }
    }

    /// Goes on with the next cluster, wherever it is.
    fn lose(&mut self) -> Step {
        (self.is_lost, self.cluster, self.group) = (true, None, None);
        for own in &mut self.own {
            own.entry.woven = own.entry.woven.map(|own| own.again(true));
        }
        self.at = self.at.saturating_add(1);
        Step::On
    }

    /// Leaves what ends here: whether it did.
    fn close(&mut self, length: u64, tracks: &mut [Track]) -> Result<bool, Error> {
        if self.back.is_some() {
            return Ok(false);
        }
        if self.attached.as_ref().is_some_and(|own| self.at >= own.end) {
            self.close_file()?;
            return Ok(true);
        }
        if self.group.is_some_and(|own| self.at >= own.end) {
            self.close_group(length, tracks)?;
            return Ok(true);
        }
        if self.cluster.is_some_and(|own| own.end.is_some_and(|end| self.at >= end)) {
            self.cluster = None;
            return Ok(true);
        }
        Ok(false)
    }

    /// Reads the head of an element, and goes into it, or past it.
    fn enter(
        &mut self,
        rest: &[u8],
        length: u64,
        range: usize,
        tracks: &mut Vec<Track>,
    ) -> Result<Step, Error> {
        let found = header(rest);
        if let Some(back) = self.back {
            // The cues are where they were said to be, or they are not looked for any more.
            let there = found.filter(|own| own.id == id::CUES).and_then(|own| {
                let inside = self.at.checked_add(wide(own.before))?;
                Some((inside, inside.checked_add(own.length?)?))
            });
            if let Some((inside, end)) = there
                .filter(|own| own.1 <= length && size(own.1.saturating_sub(own.0)) <= self.room)
            {
                (self.at, self.keep) = (inside, Some(Keep { id: id::CUES, from: inside, end }));
            } else {
                (self.at, self.back) = (back, None);
                self.cues.get_or_insert_default();
                self.returned();
            }
            return Ok(Step::On);
        }
        let Some(Head { before, id, length: own }) = found else { return self.odd() };
        let inside = self.at.saturating_add(wide(before));
        let end = own.map(|own| inside.saturating_add(own));
        match id {
            id::SEGMENT if self.segment.is_none() => {
                (self.at, self.segment) = (inside, Some((inside, end)));
                return Ok(Step::On);
            }
            id::CLUSTER => {
                self.close_group(length, tracks)?;
                self.tell(tracks)?;
                self.cluster = None;

                self.first = self.first.or(Some(self.at));
                if let (true, None, None, Some(at)) =
                    (self.is_begun(), &self.cues, &self.way, self.cues_at)
                {
                    (self.back, self.at) = (Some(self.at), at);
                    return Ok(Step::On);
                }
                self.cluster = Some(Cluster { at: self.at, end, time: None });
                self.at = inside;
                return Ok(Step::On);
            }
            id::SEEK_HEAD | id::INFO | id::TRACKS | id::CUES => {
                (self.cluster, self.group) = (None, None);
                let is_new = if id == id::CUES { self.cues.is_none() } else { !self.is_told };
                let Some(end) = end else { return self.odd() };
                let is_large = size(end.saturating_sub(inside)) > self.room;
                if is_large && id != id::CUES && is_new {
                    return Err(Error::TooLarge);
                }
                if is_new && !is_large && self.segment.is_some() {
                    (self.at, self.keep) = (inside, Some(Keep { id, from: inside, end }));
                    return Ok(Step::On);
                }
            }
            id::EBML | id::TAGS | id::CHAPTERS | id::ATTACHMENTS => {
                self.close_group(length, tracks)?;
                self.cluster = None;
                let Some(end) = end else { return self.odd() };
                let long = end.saturating_sub(inside);
                let is_kept = match id {
                    id::EBML => self.is_web.is_none() && long <= MOST_HEAD,
                    id::TAGS => !self.is_silent && size(long) <= self.tag_room(),
                    _ => false,
                };
                if is_kept {
                    (self.at, self.keep) = (inside, Some(Keep { id, from: inside, end }));
                    return Ok(Step::On);
                }
                if id == id::TAGS && !self.is_silent {
                    self.notes.left_out = self.notes.left_out.saturating_add(1);
                }
                if id == id::ATTACHMENTS && !self.is_silent && self.attachment(id, (inside, end))? {
                    return Ok(Step::On);
                }
            }
            id::FILE | id::FILE_NAME | id::FILE_KIND | id::FILE_DATA
                if self.cluster.is_none() && !self.is_silent =>
            {
                let Some(end) = end else { return self.odd() };
                if self.attachment(id, (inside, end))? {
                    return Ok(Step::On);
                }
            }
            _ if self.cluster.is_some() => {
                let Some(end) = end else { return Ok(self.lose()) };
                return self.within(
                    (rest, range),
                    (Head { before, id, length: own }, end),
                    length,
                    tracks,
                );
            }
            _ => {}
        }
        let Some(end) = end else { return self.odd() };
        self.at = end;
        Ok(Step::On)
    }

    /// Whether it is certain which picture is the first, so that it need not wait for what is only needed to find others.
    fn is_begun(&self) -> bool {
        let has_pictures = self.own.iter().any(|own| own.entry.is_picture());
        let mut own = self.own.iter().filter(|own| own.entry.is_picture() || !has_pictures);
        own.any(|own| own.line.count() > own.entry.depth)
    }

    /// What cannot be: damage, if there was a film before it.
    fn odd(&mut self) -> Result<Step, Error> {
        if self.segment.is_none() {
            return Err(Error::Invalid("an element that is none"));
        }
        Ok(self.lose())
    }

    /// Reads an element of a cluster, which ends at `end`.
    fn within(
        &mut self,
        (rest, range): (&[u8], usize),
        (own, end): (Head, u64),
        length: u64,
        tracks: &mut [Track],
    ) -> Result<Step, Error> {
        let Some(cluster) = &mut self.cluster else { return Ok(self.lose()) };
        let around = self.group.map(|own| own.end).or(cluster.end);
        // (What is not known here is passed over, if it ends within what it lies in; or, if that has no end, if it is not long.)
        let known = matches!(own.id, id::TIME | id::SIMPLE_BLOCK | id::GROUP)
            || id::PASSED.contains(&own.id)
            || around.is_some()
            || size(end.saturating_sub(self.at)) <= LONGEST_HEAD;
        if around.is_some_and(|around| end > around) || !known {
            return Ok(self.lose());
        }
        let long = size(end.saturating_sub(self.at)).saturating_sub(own.before);
        // A number: `None` if more bytes are needed for it.
        let number = || rest.get(own.before..own.before.checked_add(long)?);
        let is_number = matches!(own.id, id::TIME | id::LONG | id::CUT);
        if is_number && long <= 8 && number().is_none() && end <= length {
            return Ok(Step::Want(own.before.saturating_add(long)));
        }
        let number = number().filter(|_| is_number && long <= 8).unwrap_or_default();
        match (own.id, &mut self.group) {
            (id::TIME, None) => {
                cluster.time = whole(number).map(time);
                if let Some(way) = self.way.as_mut().filter(|own| !own.is_reading()) {
                    way.tried(cluster.time, cluster.at, cluster.end);
                    self.set_out();
                    return Ok(Step::On);
                }
            }
            (id::GROUP, None) => {
                self.group = Some(Group { end, block: None, long: None, cut: 0 });
                self.at = self.at.saturating_add(wide(own.before));
                return Ok(Step::On);
            }
            (id::SIMPLE_BLOCK, None) | (id::BLOCK, Some(_)) => {
                return self.block((rest, range), (own, end), length, tracks);
            }
            (id::LONG, Some(group)) => group.long = whole(number),
            (id::CUT, Some(group)) => group.cut = cut(number),
            (id::REFERENCE, Some(group)) => {
                // (It comes after the block.)
                if let Some(block) = &mut group.block {
                    block.begins = false;
                }
            }
            _ => {}
        }
        self.at = end;
        Ok(Step::On)
    }

    /// Reads the head of a block.
    fn block(
        &mut self,
        (rest, range): (&[u8], usize),
        (own, end): (Head, u64),
        length: u64,
        tracks: &mut [Track],
    ) -> Result<Step, Error> {
        let begins = self.at;
        let long = size(end.saturating_sub(begins)).saturating_sub(own.before);
        let there = rest.get(own.before..).unwrap_or_default();
        // (What comes later is not looked at, even if it is there: or what a film is would depend on how much of it is given at once.)
        let most = long.min(LONGEST_HEAD);
        let there = there.get(..most).unwrap_or(there);
        let clock = self.cluster.and_then(|own| own.time);
        self.sizes.clear();
        let found = laced(there, long, &mut self.sizes)?;
        let to = begins.saturating_add(wide(rest.len()));
        if found.is_none() && there.len() < most && to < length {
            if rest.len() < TASTE.min(range) {
                return Ok(Step::Want(TASTE));
            }
            // It is longer than what is given at once: it is put together.
            let to = begins.saturating_add(wide(own.before.saturating_add(most))).min(length);
            self.keep = Some(Keep { id: id::BLOCK, from: begins, end: to });
            return Ok(Step::On);
        }
        self.at = end;
        let Some(Laced { number, after, flags, used }) = found else { return Ok(Step::On) };
        let track = self.own.iter().position(|own| own.entry.number == number);
        // (Those of tracks that are not given are passed over, and those that have no time.)
        let (Some(track), Some(clock)) = (track, clock) else { return Ok(Step::On) };
        if end > length {
            self.is_cut = true;
        }
        let at = begins.saturating_add(wide(own.before)).saturating_add(wide(used));
        let shown = clock.saturating_add(after.into());
        let block = Block { track, shown, at, around: (begins, end), begins: true };
        if let Some(group) = &mut self.group {
            // (Decoding can begin with it if it is not said to be made of another.)
            group.block = Some(block);
            return Ok(Step::On);
        }
        self.add(Block { begins: flags & 0x80 != 0, ..block }, (None, 0), length, tracks)?;
        Ok(Step::On)
    }

    fn close_group(&mut self, length: u64, tracks: &mut [Track]) -> Result<(), Error> {
        let Some(group) = self.group.take() else { return Ok(()) };
        let Some(block) = group.block else { return Ok(()) };
        self.add(block, (group.long, group.cut), length, tracks)
    }

    /// Puts the samples of a block among the others.
    fn add(
        &mut self,
        block: Block,
        (long, cut): (Option<u64>, u64),
        length: u64,
        tracks: &mut [Track],
    ) -> Result<(), Error> {
        let scale = self.scale;
        let units = |own: u64| {
            time(own.saturating_add(scale.wrapping_div(2)).checked_div(scale).unwrap_or(0))
        };
        let Some(own) = self.own.get_mut(block.track) else { return Ok(()) };
        let shown = block.shown.saturating_sub(units(own.entry.delay));
        if let Some(track) = tracks.get_mut(block.track).filter(|_| cut > 0) {
            track.after = cut;
        }
        if let Some(from) = own.lace.take() {
            own.line.spread(from, shown);
        }
        if let Some(woven) = &mut own.entry.woven {
            if block.around.1 <= length
                && let Some(one) = woven.next(block.around, shown, block.begins)
            {
                own.line.push(one, &mut self.room)?;
            }
            return Ok(());
        }
        let count = wide(self.sizes.len()).max(1);
        // How long each is: as is said of the block, or of all.
        let each = long.map_or(own.entry.each, |own| {
            own.saturating_mul(scale).checked_div(count).unwrap_or(0)
        });
        if each == 0 && count > 1 {
            own.lace = Some(own.line.count());
        }
        let begins = block.begins || own.entry.is_free;
        let (mut at, mut passed) = (block.at, 0u64);
        for size in &self.sizes {
            let next = at.saturating_add((*size).into());
            if next > length {
                break;
            }
            let shown = shown.saturating_add(units(passed));
            let is_seen = match own.starts {
                Starts::Any => true,
                Starts::Next => begins,
                Starts::From(first) => begins || shown >= first,
            };
            if is_seen {
                if own.starts == Starts::Next {
                    own.starts = Starts::From(shown);
                }
                let long = u32::try_from(units(each)).unwrap_or(0);
                own.line.push(One { at, size: *size, shown, long, begins }, &mut self.room)?;
            }
            at = next;
            passed = passed.saturating_add(each);
        }
        Ok(())
    }

    pub(crate) fn count(&self, track: usize) -> usize {
        self.own.get(track).map_or(0, |own| own.line.count())
    }

    pub(crate) fn sample(&self, track: usize, number: usize, is_whole: bool) -> Option<Sample> {
        let line = &self.own.get(track)?.line;
        let own = line.get(number)?;
        let until = line.until(own, is_whole);
        let One { at, size, shown, begins, .. } = own;
        Some(Sample { at, size, form: 0, shown, until, begins: Some(begins) })
    }

    pub(crate) fn begin(&self, track: usize, number: usize) -> Option<usize> {
        self.own.get(track)?.line.begin(number)
    }

    pub(crate) fn at(&self, track: usize, time: i64, is_whole: bool) -> Shown {
        // (While the way is looked for, what was found is not what it is looked for.)
        if self.way.is_some() && !is_whole {
            return Shown::NotYet;
        }
        self.own.get(track).map_or(Shown::Nothing, |own| own.line.at(time, is_whole))
    }

    /// What was taken off the beginning of each sample of a track.
    pub(crate) fn lead(&self, track: usize) -> &[u8] {
        self.own.get(track).map_or(&[], |own| &own.entry.lead)
    }

    /// Whether each sample of a track is a stream of zlib.
    pub(crate) fn is_zlib(&self, track: usize) -> bool {
        self.own.get(track).is_some_and(|own| own.entry.is_zlib)
    }

    /// A track's own number, and how its blocks belong together, if they do.
    pub(crate) fn woven(&self, track: usize) -> Option<(u64, &Woven)> {
        let entry = &self.own.get(track)?.entry;
        Some((entry.number, entry.woven.as_ref()?))
    }

    pub(crate) fn is_packed(&self) -> bool {
        let is_packed = |own: &Entry| own.is_zlib || !own.lead.is_empty() || own.woven.is_some();
        self.own.iter().any(|own| is_packed(&own.entry))
    }
}

/// What a block says at its beginning: its track, how long after the cluster it is shown, its flags, and how many bytes that took.
struct Laced {
    number: u64,
    after: i16,
    flags: u8,
    used: usize,
}

/// Reads the head of a block of so many bytes, and the sizes of the samples in it; `None` if it goes on after `own`, or makes no sense.
fn laced(own: &[u8], all: usize, sizes: &mut Vec<u32>) -> Result<Option<Laced>, Error> {
    let read = || {
        let (used, number) = long(own)?;
        let [high, low, flags] = *own.get(used..)?.first_chunk()?;
        Some((number?, i16::from_be_bytes([high, low]), flags, used.checked_add(3)?))
    };
    let Some((number, after, flags, mut used)) = read() else { return Ok(None) };
    let done = |used| Ok(Some(Laced { number, after, flags, used }));
    // (Two bits: not laced, lengths in bytes of 255, all of one length, or lengths by their differences.)
    let how = flags.wrapping_shr(1) & 3;
    let count = if how == 0 {
        0
    } else {
        let Some(count) = own.get(used) else { return Ok(None) };
        used = used.saturating_add(1);
        usize::from(*count)
    };
    sizes.try_reserve(count.saturating_add(1)).map_err(|_unavailable| Error::OutOfMemory)?;
    let (mut taken, mut last) = (0usize, 0i64);
    for number in 0..if how == 2 { 0 } else { count } {
        let Some((more, value)) = own.get(used..).and_then(|own| length(own, how, number, last))
        else {
            return Ok(None);
        };
        used = used.saturating_add(more);
        let Ok(value) = u32::try_from(value) else { return Ok(None) };
        last = value.into();
        taken = taken.saturating_add(size(value.into()));
        sizes.push(value);
    }
    let Some(rest) = all.checked_sub(used).and_then(|own| own.checked_sub(taken)) else {
        return Ok(None);
    };
    if how == 2 {
        let each = rest.checked_div(count.saturating_add(1)).unwrap_or(0);
        let Ok(each) = u32::try_from(each) else { return Ok(None) };
        for _ in 0..count.saturating_add(1) {
            sizes.push(each);
        }
        return done(used);
    }
    let Ok(rest) = u32::try_from(rest) else { return Ok(None) };
    sizes.push(rest);
    done(used)
}

/// The length of the sample of this number in a lace, after one that is `last` long: how many bytes it takes, and its value.
fn length(own: &[u8], how: u8, number: usize, last: i64) -> Option<(usize, i64)> {
    if how == 1 {
        let full = own.iter().take_while(|own| **own == 255);
        let full = full.fold(0usize, |all, _| all.saturating_add(1));
        let rest = i64::from(*own.get(full)?);
        let value = i64::try_from(full).ok()?.checked_mul(255)?.checked_add(rest)?;
        return Some((full.checked_add(1)?, value));
    }
    if number == 0 {
        let (used, value) = long(own)?;
        return Some((used, i64::try_from(value?).ok()?));
    }
    let (used, more) = far(own)?;
    Some((used, last.checked_add(more)?))
}
