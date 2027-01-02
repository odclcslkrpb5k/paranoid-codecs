//! MXF, as broadcasters and editors keep films (SMPTE ST 377-1 and ST 379-2): keys, lengths and values, in parts that each begin with what is in them.
//!
//! What says where samples are is an index, in one part or in many, if there is any: else each element is looked at. Samples are given with the key and length
//! before them, which [`Mxf::unpack`] takes off, as nothing tells how long these are before they are read.

use crate::avi::{is_whole, settings};
use crate::entry::put;
use crate::line::{DEEP, Line, One, reserve};
use crate::mxf_heads::{self, Plain, Sets};
use crate::mxf_index::Index;
use crate::note::Notes;
use crate::{Error, Kind, Sample, Shown, Track, wide};

/// What all keys of SMPTE begin with.
const SMPTE: [u8; 4] = [6, 0x0E, 0x2B, 0x34];
/// The key of the first part, but for its last bytes: whether it is the first, and how much of it is known.
const PART: [u8; 13] = [6, 0x0E, 0x2B, 0x34, 2, 5, 1, 1, 0x0D, 1, 2, 1, 1];
/// A key and the longest length there is: of 8 bytes, and one that says so.
const HEAD: usize = 25;
/// How many bytes are wanted of a part's head: more than any has, and mostly what comes after it too.
const PACK: usize = 1 << 12;
/// How many bytes of the first picture are looked at: for what it is coded with and its first headers.
const FIRST: usize = 1 << 12;
/// And of each other, to see whether decoding can begin with it.
const LOOKED_AT: usize = 256;
/// The largest set that is read, and so much can be wanted at once: an index is cut into segments whose longest list has 64 KiB, with a few bytes more.
pub(crate) const SET: usize = 1 << 17;
/// The most parts: one for each ten seconds of a week, as cameras write them.
const PARTS: usize = 1 << 16;
/// The most elements of a unit that are tracks.
const ELEMENTS: usize = 64;
/// How many blocks of plain sound are a sample, where nothing cuts it into any: as of WAV.
const MOMENTS: u32 = 4096;

/// Something with a key and a length.
#[derive(Debug, Clone, Copy)]
struct Item {
    key: [u8; 16],
    /// How many bytes come before the value, and how many it has.
    lead: u32,
    size: u64,
}

impl Item {
    fn read(own: &[u8]) -> Option<Self> {
        let (key, own) = own.split_first_chunk::<16>()?;
        let (first, own) = own.split_first()?;
        if *first < 0x80 {
            return Some(Self { key: *key, lead: 17, size: u64::from(*first) });
        }
        let count = usize::from(first & 0x7F);
        let own = own.get(..count).filter(|_| (1..=8).contains(&count))?;
        let size = own.iter().fold(0u64, |all, own| all.wrapping_shl(8) | u64::from(*own));
        let lead = u32::try_from(count).unwrap_or(0).saturating_add(17);
        Some(Self { key: *key, lead, size })
    }

    fn all(self) -> u64 {
        self.size.saturating_add(self.lead.into())
    }

    fn is_part(self) -> bool {
        self.key.starts_with(&PART) && matches!(self.key[13], 2..=4)
    }

    /// (Its eighth byte is the version, which changes nothing.)
    fn is_fill(self) -> bool {
        self.key.starts_with(&SMPTE)
            && self.key[4..7] == [1, 1, 1]
            && self.key[8..14] == [3, 1, 2, 0x10, 1, 0]
    }

    fn is_index(self) -> bool {
        self.key[4..6] == [2, 0x53] && self.key[8..15] == [0x0D, 1, 2, 1, 1, 0x10, 1]
    }

    /// The number of an element of essence, if it is one that can be a track: pictures, sound, or both in one.
    fn element(self) -> Option<u32> {
        let [a, b, c, d] = [self.key[12], self.key[13], self.key[14], self.key[15]];
        let is_one = self.key.starts_with(&SMPTE)
            && self.key[4..7] == [1, 2, 1]
            // (Those of the second kind are Avid's own.)
            && matches!(self.key[8..12], [0x0D, 1, 3, 1] | [0x0E, 4, 3, 1])
            && matches!(a, 5 | 6 | 0x15 | 0x16 | 0x18);
        is_one.then_some(u32::from_be_bytes([a, b, c, d]))
    }
}

/// A part of the file with some of the essence of a stream.
#[derive(Debug, Clone, Copy, Default)]
struct Part {
    at: u64,
    body: u32,
    /// Where in the stream it begins.
    from: u64,
    /// Where that is in the file, or 0 if it has none; and where the part ends.
    essence: u64,
    end: u64,
}

/// An element that every unit of a stream has.
#[derive(Debug)]
struct Element {
    body: u32,
    number: u32,
    /// Where it begins in the first unit, and where what comes after it does.
    from: u64,
    next: u64,
    /// Where the first one is in the file.
    place: u64,
    first: Item,
    plain: Plain,
    /// It is all of its stream, in one piece.
    is_clip: bool,
    line: Line,
}

impl Element {
    /// Eight channels of 32 bits each, as AES3 has them, 4 bytes after the beginning (SMPTE ST 331).
    fn is_woven(&self) -> bool {
        self.number.wrapping_shr(24) == 6 && self.number.wrapping_shr(8) & 0xFF == 0x10
    }
}

/// What is read next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// What a part begins with.
    Part,
    /// What may fill it up after that, so many bytes of sets, and so many of an index.
    Sets {
        size: u64,
        index: u64,
        is_wanted: bool,
        is_begun: bool,
    },
    Tables {
        end: u64,
    },
    /// What may come before its essence.
    Essence,
    /// The last four bytes of the file, which say how long the list of its parts is; and that list.
    Tail,
    List {
        end: u64,
        is_begun: bool,
    },
    /// What lies before the next part, where nothing says where that is.
    Between,
    /// The elements of the first unit of the stream of this part.
    First {
        part: usize,
    },
    /// All that is known goes to where samples are found.
    Lay,
    /// The last unit that the index of a stream knows: whether there is one.
    Check {
        element: usize,
    },
    /// Each element of the file.
    Walk,
    Over,
}

/// How the parts are found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// By the list at the end of the file, or from the last one back, as each says where the one before it is; or one after the other.
    List,
    Back,
    Blind,
}

/// A film of this kind, as far as it is known.
#[derive(Debug)]
pub(crate) struct Mxf {
    /// Where the first part begins: all places count from there.
    base: u64,
    at: u64,
    stage: Stage,
    sets: Sets,
    /// The parts to go to, the first of them the next.
    todo: std::collections::VecDeque<u64>,
    parts: Vec<Part>,
    /// What the first part says is not yet all.
    is_open: bool,
    way: Way,
    /// Where the last part begins, as the first one says, and where the one before that which was read last does; where the first one is over; and
    /// where all are. All these are places in the file.
    last: u64,
    before: u64,
    after: u64,
    end: Option<u64>,
    indexes: Vec<(u32, Index)>,
    /// The streams whose first unit was looked at, and how many these are.
    seen: [u32; ELEMENTS],
    streams: usize,
    elements: Vec<Element>,
    /// The stream that what is read belongs to, while all is gone through.
    body: u32,
    room: usize,
    pub(crate) notes: Notes,
    pub(crate) skipped: usize,
}

/// Where a file begins that is one of these: some have up to 64 KiB of something else before it, of which so many bytes are looked at as are there.
pub(crate) fn begins(own: &[u8]) -> Option<u64> {
    let mut all = own.windows(14);
    let at = all.position(|own| own.starts_with(&PART) && own.ends_with(&[2]))?;
    u64::try_from(at).ok()
}

/// The value of something, if all of it is there.
fn value(own: &[u8], item: Item) -> Option<&[u8]> {
    own.get(usize::try_from(item.lead).ok()?..)?.get(..usize::try_from(item.size).ok()?)
}

/// As much of it as is there.
fn inside(own: &[u8], item: Item) -> &[u8] {
    let own = usize::try_from(item.lead).ok().and_then(|lead| own.get(lead..));
    let own = own.unwrap_or_default();
    usize::try_from(item.size).ok().and_then(|size| own.get(..size)).unwrap_or(own)
}

/// Whether each picture of a codec stands for itself.
fn is_alone(codec: [u8; 4]) -> bool {
    matches!(&codec, b"AVdn" | b"apch" | b"dvc " | b"mjp2" | b"jpeg" | b"????")
}

/// What a part's head says.
#[derive(Debug, Clone, Copy)]
struct Pack {
    /// Where the part before this is, and the last one.
    before: u64,
    last: u64,
    /// How many bytes its sets have, and its index.
    sets: u64,
    index: u64,
    /// Where in its stream the essence begins, and which stream that is.
    from: u64,
    body: u32,
}

fn pack(own: &[u8]) -> Option<Pack> {
    let own = own.first_chunk::<64>()?;
    let eight = |at: usize| {
        let own = own.get(at..).and_then(<[u8]>::first_chunk);
        own.map_or(0, |own| u64::from_be_bytes(*own))
    };
    let body = u32::from_be_bytes([own[60], own[61], own[62], own[63]]);
    Some(Pack {
        before: eight(16),
        last: eight(24),
        sets: eight(32),
        index: eight(40),
        from: eight(52),
        body,
    })
}

impl Mxf {
    pub(crate) fn new(base: u64, room: usize) -> Self {
        Self {
            base,
            at: base,
            stage: Stage::Part,
            sets: Sets::default(),
            todo: std::collections::VecDeque::new(),
            parts: Vec::new(),
            is_open: false,
            way: Way::List,
            last: 0,
            before: 0,
            after: 0,
            end: None,
            indexes: Vec::new(),
            seen: [0; ELEMENTS],
            streams: 0,
            elements: Vec::new(),
            body: 0,
            room,
            notes: Notes::default(),
            skipped: 0,
        }
    }

    /// Reads what is in these bytes, which are those from `from` on. Returns which are wanted next, or `None` if there are no more.
    pub(crate) fn read(
        &mut self,
        (from, bytes): (u64, &[u8]),
        length: u64,
        tracks: &mut Vec<Track>,
    ) -> Result<Option<(u64, usize)>, Error> {
        loop {
            let own = self.at.checked_sub(from).and_then(|own| usize::try_from(own).ok());
            let own = own.and_then(|own| bytes.get(own..)).unwrap_or_default();
            let left = length.saturating_sub(self.at);
            let item = Item::read(own);
            let whole = item.map_or(HEAD, |own| usize::try_from(own.all()).unwrap_or(usize::MAX));
            let least = match self.stage {
                Stage::Part => PACK.min(whole.max(HEAD)),
                // (What is too large is passed over.)
                Stage::Sets { .. } | Stage::Tables { .. } if whole <= SET => whole,
                Stage::Walk if item.is_some_and(|own| own.element().is_some()) => LOOKED_AT,
                Stage::Walk if item.is_some_and(Item::is_part) => PACK.min(whole),
                Stage::First { .. } => FIRST,
                Stage::Sets { .. }
                | Stage::Tables { .. }
                | Stage::Essence
                | Stage::Tail
                | Stage::List { .. }
                | Stage::Between
                | Stage::Lay
                | Stage::Check { .. }
                | Stage::Walk
                | Stage::Over => HEAD,
            };
            if own.len() < least && wide(own.len()) < left {
                // (Where sets and indexes end is known, and all of them are read.)
                let most =
                    if let Stage::Sets { size: end, is_begun: true, is_wanted: true, .. }
                    | Stage::Tables { end }
                    | Stage::List { end, is_begun: true } = self.stage
                    {
                        let all = usize::try_from(end.saturating_sub(self.at)).unwrap_or(SET);
                        all.clamp(PACK, SET).max(least)
                    } else if self.stage == Stage::Walk {
                        least
                    } else {
                        least.max(PACK)
                    };
                return Ok(Some((self.at, most)));
            }
            match self.stage {
                Stage::Part => self.part(own, item, length)?,
                Stage::Sets { .. } => self.set(own, item)?,
                Stage::Tables { end } => self.table(own, item, end)?,
                Stage::Essence => self.essence(item, length),
                Stage::Tail => self.tail(own, length),
                Stage::List { end, is_begun } => self.list(own, item, (end, is_begun), length)?,
                Stage::Between => self.between(item),
                Stage::First { part } => self.first(own, item, part, tracks)?,
                Stage::Lay => self.lay(tracks)?,
                Stage::Check { element } => self.check(item, element),
                Stage::Walk => self.walk(own, item, tracks)?,
                Stage::Over => {
                    self.cut(length, tracks)?;
                    return if tracks.is_empty() {
                        Err(Error::Invalid("a film without tracks"))
                    } else {
                        Ok(None)
                    };
                }
            }
        }
    }

    /// Reads what a part begins with.
    fn part(&mut self, own: &[u8], item: Option<Item>, length: u64) -> Result<(), Error> {
        let known = item.filter(|own| own.is_part()).and_then(|item| {
            // (Nothing beyond its own size, for how much of that is at hand differs.)
            Some((item, pack(inside(own, item))?))
        });
        let Some((item, pack)) = known else {
            if self.parts.is_empty() {
                return Err(Error::Invalid("the first part of a film in MXF"));
            }
            if self.way == Way::Blind {
                self.next(length);
            } else {
                // (It is not where it was said to be: nothing of that is believed then.)
                self.parts.truncate(1);
                self.forward();
            }
            return Ok(());
        };
        let is_first = self.parts.is_empty();
        if is_first {
            self.last = self.base.saturating_add(pack.last);
            // (1 and 3 are open: what is said there may not be all, or not be true.)
            self.is_open = item.key[14] & 1 > 0;
        }
        if self.parts.len() >= PARTS {
            return Err(Error::TooLarge);
        }
        reserve(&mut self.parts, &mut self.room)?;
        let Pack { from, body, .. } = pack;
        self.parts.push(Part { at: self.at, body, from, essence: 0, end: length });
        self.before = self.base.saturating_add(pack.before);
        self.at = self.at.saturating_add(item.all());
        // (At the end all is said again.)
        let is_wanted = is_first || (item.key[13] == 4 && (self.is_open || self.sets.is_empty()));
        if is_wanted && pack.sets > 0 {
            self.sets.clear();
        }
        self.stage = Stage::Sets { size: pack.sets, index: pack.index, is_wanted, is_begun: false };
        Ok(())
    }

    /// Reads a set, or what comes before the first of them.
    fn set(&mut self, own: &[u8], item: Option<Item>) -> Result<(), Error> {
        let Stage::Sets { size, index, is_wanted, is_begun } = self.stage else { return Ok(()) };
        if !is_begun {
            if let Some(item) = item.filter(|own| own.is_fill()) {
                self.at = self.at.saturating_add(item.all());
            }
            // (Of the sets, what is left is then where they end.)
            let size = self.at.saturating_add(size);
            self.stage = Stage::Sets { size, index, is_wanted, is_begun: true };
            return Ok(());
        }
        // (Keys of other owners do not begin like SMPTE's.)
        let item = item.filter(|own| is_wanted && self.at.saturating_add(own.all()) <= size);
        let Some(item) = item else {
            self.at = size;
            let end = size.saturating_add(index);
            self.stage = if index > 0 { Stage::Tables { end } } else { Stage::Essence };
            return Ok(());
        };
        if item.all() <= wide(SET)
            && let Some(own) = value(own, item)
        {
            self.sets.add(item.key, own)?;
        }
        self.at = self.at.saturating_add(item.all());
        Ok(())
    }

    /// Reads a segment of an index.
    fn table(&mut self, own: &[u8], item: Option<Item>, end: u64) -> Result<(), Error> {
        let item = item.filter(|own| self.at.saturating_add(own.all()) <= end);
        let Some(item) = item else {
            self.at = end;
            self.stage = Stage::Essence;
            return Ok(());
        };
        if let Some(own) = value(own, item).filter(|_| item.is_index()) {
            let number = Index::number(own);
            let known = self.indexes.iter().position(|own| own.0 == number);
            if known.is_none() && self.indexes.len() < ELEMENTS {
                reserve(&mut self.indexes, &mut self.room)?;
                self.indexes.push((number, Index::default()));
            }
            let known = self.indexes.iter_mut().find(|own| own.0 == number);
            if let Some((_, index)) = known {
                index.add(own, &mut self.room)?;
            }
        }
        self.at = self.at.saturating_add(item.all());
        Ok(())
    }

    /// Finds where the essence of a part begins: after what fills it up.
    fn essence(&mut self, item: Option<Item>, length: u64) {
        match item {
            Some(own) if own.is_fill() => self.at = self.at.saturating_add(own.all()),
            Some(own) if !own.is_part() && own.key.starts_with(&SMPTE) => {
                let at = self.at;
                if let Some(part) = self.parts.last_mut().filter(|own| own.body > 0) {
                    part.essence = at;
                }
                self.next(length);
            }
            _ => self.next(length),
        }
    }

    /// Goes to the next part, or on if there is none.
    fn next(&mut self, length: u64) {
        if self.end.is_none() {
            // (After the first: the end of the file may say where the others are.)
            self.after = self.at;
            self.end = Some(length);
            (self.at, self.stage) = (length.saturating_sub(4), Stage::Tail);
            return;
        }
        let here = self.parts.last().map_or(0, |own| own.at);
        let first = self.parts.first().map_or(0, |own| own.at);
        let has_essence = self.parts.iter().any(|own| own.essence > 0);
        let next = match self.way {
            Way::List => self.todo.pop_front(),
            // (Always further back, so that it ends.)
            Way::Back => {
                Some(self.before).filter(|own| (first..here).contains(own) && *own > first)
            }
            Way::Blind if !has_essence => {
                self.stage = Stage::Between;
                return;
            }
            Way::Blind => None,
        };
        if let Some(next) = next {
            (self.at, self.stage) = (next, Stage::Part);
        } else {
            self.known();
        }
    }

    /// Whether the last four bytes say how long the list of parts is.
    fn tail(&mut self, own: &[u8], length: u64) {
        let size = own.first_chunk().map_or(0, |own| u64::from(u32::from_be_bytes(*own)));
        if (28..length.saturating_sub(self.after)).contains(&size) {
            self.at = length.saturating_sub(size);
            self.stage = Stage::List { end: length.saturating_sub(4), is_begun: false };
        } else {
            self.unlisted();
        }
    }

    /// There is no list: but the first part may say where the last one is.
    fn unlisted(&mut self) {
        if self.last > self.after.saturating_sub(1) {
            self.way = Way::Back;
            (self.at, self.stage) = (self.last, Stage::Part);
        } else {
            self.forward();
        }
    }

    /// Goes from the first part on.
    fn forward(&mut self) {
        self.way = Way::Blind;
        self.at = self.after;
        let has_essence = self.parts.iter().any(|own| own.essence > 0);
        if has_essence {
            self.known();
        } else {
            self.stage = Stage::Between;
        }
    }

    /// Reads the list of parts: for each, which stream it has, and where it begins.
    fn list(
        &mut self,
        own: &[u8],
        item: Option<Item>,
        (end, is_begun): (u64, bool),
        length: u64,
    ) -> Result<(), Error> {
        if !is_begun {
            let item = item.filter(|own| {
                own.key[..8] == PART[..8] && own.key[8..14] == [0x0D, 1, 2, 1, 1, 0x11]
            });
            let Some(item) = item else {
                self.unlisted();
                return Ok(());
            };
            self.end = Some(self.at);
            self.at = self.at.saturating_add(item.lead.into());
            self.stage = Stage::List { end, is_begun: true };
            return Ok(());
        }
        let mut last = self.todo.back().copied().unwrap_or(self.after.saturating_sub(1));
        let (all, _) = own.as_chunks::<12>();
        for own in all {
            if self.at.saturating_add(12) > end {
                break;
            }
            self.at = self.at.saturating_add(12);
            let [_, _, _, _, at @ ..] = *own;
            let at = self.base.saturating_add(u64::from_be_bytes(at));
            // (In the order of the file, each once.)
            if at > last && at < end && self.todo.len() < PARTS {
                self.todo.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
                self.todo.push_back(at);
                last = at;
            }
        }
        if all.is_empty() || self.at.saturating_add(12) > end {
            self.next(length);
        }
        Ok(())
    }

    /// Goes on to the next part.
    fn between(&mut self, item: Option<Item>) {
        match item {
            Some(own) if own.is_part() => self.stage = Stage::Part,
            Some(own) => self.at = self.at.saturating_add(own.all()),
            None => self.known(),
        }
    }

    /// All parts are known: goes on to what is in the first unit of each stream.
    fn known(&mut self) {
        if self.way == Way::Back {
            self.parts.get_mut(1..).unwrap_or_default().reverse();
        }
        let mut end = self.end.unwrap_or(u64::MAX);
        for own in self.parts.iter_mut().rev() {
            own.end = end;
            end = own.at;
        }
        self.stream(0);
    }

    /// Goes to the first part, from this one on, of a stream that is not known yet.
    fn stream(&mut self, from: usize) {
        (self.at, self.stage) = (0, Stage::Lay);
        for part in from..self.parts.len() {
            let Some(own) = self.parts.get(part).filter(|own| own.essence > 0) else { continue };
            if self.seen.contains(&own.body) {
                continue;
            }
            // (As many as there can be elements, in no more time than that.)
            let Some(place) = self.seen.get_mut(self.streams) else { return };
            *place = own.body;
            self.streams = self.streams.saturating_add(1);
            (self.at, self.stage) = (own.essence, Stage::First { part });
            return;
        }
    }

    fn index(&self, body: u32) -> Option<&Index> {
        self.indexes.iter().map(|own| &own.1).find(|own| own.body == body && !own.is_broken)
    }

    /// Reads one thing of the first unit of a stream.
    fn first(
        &mut self,
        own: &[u8],
        item: Option<Item>,
        number: usize,
        tracks: &mut Vec<Track>,
    ) -> Result<(), Error> {
        let Some(part) = self.parts.get(number).copied() else {
            self.stream(usize::MAX);
            return Ok(());
        };
        let from = self.at.saturating_sub(part.essence);
        let unit = self.index(part.body).and_then(|own| own.unit(1));
        let item = item.filter(|own| self.at < part.end && !own.is_part());
        let name = item.and_then(Item::element);
        let mut all = self.elements.iter_mut().filter(|own| own.body == part.body);
        let is_again = name.is_some() && all.any(|own| Some(own.number) == name);
        if !item.is_some_and(Item::is_fill) {
            let all = self.elements.iter_mut().filter(|own| own.body == part.body);
            all.filter(|own| own.next == 0).for_each(|own| own.next = from);
        }
        // (Nor is more looked at than there can be.)
        let is_again = is_again || self.skipped >= ELEMENTS;
        if let Some(item) = item.filter(|_| !is_again && unit.is_none_or(|unit| from < unit)) {
            if let Some(name) = name {
                let second = self.index(part.body).and_then(|own| own.second);
                let element = Element {
                    body: part.body,
                    number: name,
                    from,
                    next: 0,
                    place: self.at,
                    first: item,
                    plain: Plain::default(),
                    is_clip: false,
                    line: Line::new(if matches!(name.to_be_bytes()[0], 6 | 0x16) {
                        0
                    } else {
                        DEEP
                    }),
                };
                self.element(own, element, second, tracks)?;
            }
            self.at = self.at.saturating_add(item.all());
            return Ok(());
        }
        // One element that is larger than a unit, or all that there is, has all units in it.
        let parts = self.parts.iter().filter(|own| own.body == part.body && own.essence > 0);
        let is_one = parts.take(2).zip(1..).last().is_some_and(|own| own.1 == 1);
        let is_end = item.is_none();
        let mut all = self.elements.iter_mut().filter(|own| own.body == part.body);
        if let (Some(own), None) = (all.next(), all.next())
            && is_one
            && !is_again
        {
            own.is_clip = is_end || unit.is_some_and(|unit| own.first.size > unit);
        }
        self.stream(number.saturating_add(1));
        Ok(())
    }

    /// Makes a track for an element, if it is one that can be.
    fn element(
        &mut self,
        own: &[u8],
        mut element: Element,
        second: Option<(u32, u32)>,
        tracks: &mut Vec<Track>,
    ) -> Result<(), Error> {
        let [class, _, kind, _] = element.number.to_be_bytes();
        let own = inside(own, element.first);
        let (is_sound, codec) = match (class, kind) {
            (6, 0x10) | (0x16, 1..=4 | 0x0B) => (true, *b"ipcm"),
            (0x16, 8..=0x0A) => (true, *b"alaw"),
            (6 | 0x16, _) => (true, *b"????"),
            _ => (false, mxf_heads::codec(own)),
        };
        let kind = if is_sound { Kind::Sound } else { Kind::Picture };
        let is_first = !self.elements.iter().any(|own| own.body == element.body);
        let name = (element.body, element.number);
        let made = self.sets.made(name, (kind, codec), second, is_first)?;
        let Some((mut track, plain)) = made.filter(|_| self.elements.len() < ELEMENTS) else {
            self.skipped = self.skipped.saturating_add(1);
            return Ok(());
        };
        if !is_sound {
            mxf_heads::headers(&mut track, own)?;
            if let Some((name, own)) =
                settings(codec, own).filter(|_| matches!(&codec, b"avc3" | b"hev1"))
            {
                put(&mut track, name, own)?;
            }
        }
        element.plain = if matches!(&codec, b"ipcm" | b"alaw") { plain } else { Plain::default() };
        reserve(&mut self.elements, &mut self.room)?;
        tracks.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.elements.push(element);
        tracks.push(track);
        Ok(())
    }

    /// Puts the samples of all elements down by the indexes: or goes through all of the file, if one has none that is of use.
    fn lay(&mut self, tracks: &mut [Track]) -> Result<(), Error> {
        for (number, track) in (0..self.elements.len()).zip(tracks) {
            let Some(own) = self.elements.get_mut(number) else { break };
            let mut line = std::mem::take(&mut own.line);
            let mut room = self.room;
            // (An index that was found on the way may be one of several.)
            let is_known = own.is_clip || self.way != Way::Blind;
            let is_laid = is_known && self.by_index(number, track, &mut line, &mut room)?;
            self.room = room;
            if let Some(own) = self.elements.get_mut(number) {
                own.line = line;
            }
            if !is_laid {
                self.through();
                return Ok(());
            }
        }
        self.look(0);
        Ok(())
    }

    /// Puts the samples of an element down by the index of its stream: whether there is one that is of use.
    fn by_index(
        &self,
        number: usize,
        track: &mut Track,
        line: &mut Line,
        room: &mut usize,
    ) -> Result<bool, Error> {
        let Some(own) = self.elements.get(number) else { return Ok(false) };
        if own.is_clip && own.plain.block > 0 {
            return Ok(true);
        }
        let parts = || self.parts.iter().filter(|part| part.body == own.body && part.essence > 0);
        let Some(index) = self.index(own.body) else {
            // (All in one, and nothing says where it would be cut.)
            return Ok(own.is_clip && push(line, own.place, own.first.all(), (0, true), room)?);
        };
        // Where it is in a unit, and what comes after it: in all alike, or from a slice on that each says the place of.
        let is_even = index.each > 0;
        let delta = |from: u64| {
            index.deltas.iter().copied().find(|own| index.element(0, *own) == Some(from))
        };
        let (here, after) = (delta(own.from), delta(own.next).filter(|_| own.next > own.from));
        let is_known =
            own.is_clip || is_even || here.is_some() || (own.from == 0 && index.deltas.is_empty());
        let is_inter = own.number.wrapping_shr(24) != 5
            && track.kind == Kind::Picture
            && !is_alone(track.codec);
        // (An even one does not say where decoding can begin.)
        if !is_known || (is_even && is_inter) {
            return Ok(false);
        }
        let end = parts()
            .next_back()
            .map_or(0, |part| part.from.saturating_add(part.end.saturating_sub(part.essence)));
        let end = if own.is_clip { end.min(own.first.size) } else { end };
        let count = if is_even {
            let all = end.checked_div(index.each.into()).unwrap_or(0);
            usize::try_from(if index.long > 0 { all.min(index.long) } else { all }).unwrap_or(0)
        } else {
            index.units.len()
        };
        let is_moved = index.units.iter().any(|own| own.moved != 0);
        let times = if is_moved && here.is_some_and(|own| own.is_moved) {
            order(index, room)?
        } else {
            Vec::new()
        };
        track.is_counted = is_inter && times.is_empty();
        let mut parts = parts().peekable();
        let Some(mut part) = parts.next() else { return Ok(false) };
        for unit in 0..count {
            let Some(from) = index.unit(unit).filter(|from| *from < end) else { break };
            while let Some(next) = parts.next_if(|next| next.from <= from) {
                part = next;
            }
            let Some(into) = from.checked_sub(part.from) else { return Ok(false) };
            let begin = part.essence.saturating_add(into);
            let next = index.unit(unit.saturating_add(1)).unwrap_or(end).min(end);
            let Some(long) = next.checked_sub(from) else { return Ok(false) };
            let last = begin.saturating_add(long).min(part.end);
            let begins = track.kind == Kind::Sound
                || !is_inter
                || index.units.get(unit).is_some_and(|own| own.begins);
            let shown = times.get(unit).copied().unwrap_or(i64::try_from(unit).unwrap_or(i64::MAX));
            let (at, last) = if own.is_clip {
                let lead = u64::from(own.first.lead);
                (begin.saturating_add(lead), last.saturating_add(lead))
            } else if is_even {
                let to = if own.next > own.from {
                    begin.saturating_add(own.next).min(last)
                } else {
                    last
                };
                (begin.saturating_add(own.from), to)
            } else {
                let place = |own| Some(begin.saturating_add(index.element(unit, own)?));
                let Some(at) = place(here.unwrap_or_default()) else { return Ok(false) };
                (at, after.and_then(place).unwrap_or(last).min(last))
            };
            let Some(size) = last.checked_sub(at).filter(|size| *size > 0) else {
                return Ok(false);
            };
            push(line, at, size, (shown, begins), room)?;
        }
        Ok(line.count() > 0)
    }

    /// Goes to the last sample of the next element, from this one on, whose samples an index has told of.
    fn look(&mut self, from: usize) {
        (self.at, self.stage) = (0, Stage::Over);
        for element in from..self.elements.len() {
            let Some(own) = self.elements.get(element).filter(|own| !own.is_clip) else { continue };
            let last = own.line.count().checked_sub(1).and_then(|last| own.line.get(last));
            if let Some(last) = last {
                (self.at, self.stage) = (last.at, Stage::Check { element });
                return;
            }
        }
    }

    fn check(&mut self, item: Option<Item>, element: usize) {
        let wanted = self.elements.get(element).map(|own| own.number);
        if item.and_then(Item::element) == wanted {
            self.look(element.saturating_add(1));
        } else {
            self.through();
        }
    }

    /// Goes through all of the file from its first essence on.
    fn through(&mut self) {
        for own in self.elements.iter_mut().filter(|own| !own.is_clip) {
            own.line.clear();
        }
        let first = self.parts.iter().find(|own| own.essence > 0);
        (self.at, self.body) = first.map_or((0, 0), |own| (own.essence, own.body));
        self.stage = Stage::Walk;
    }

    fn walk(&mut self, own: &[u8], item: Option<Item>, tracks: &mut [Track]) -> Result<(), Error> {
        let Some(item) = item else {
            self.stage = Stage::Over;
            return Ok(());
        };
        if item.is_part() {
            self.body = pack(inside(own, item)).map_or(0, |own| own.body);
        } else if let Some(number) = item.element() {
            let body = self.body;
            let mut all = self.elements.iter_mut().zip(tracks);
            let found = all.find(|(own, _)| own.body == body && own.number == number);
            if let Some((element, track)) = found.filter(|own| !own.0.is_clip) {
                let codec =
                    if matches!(&track.codec, b"mpg1" | b"mpg2") { *b"mpgv" } else { track.codec };
                let begins = track.kind == Kind::Sound
                    || is_alone(codec)
                    || is_whole(codec, inside(own, item));
                track.is_counted = track.kind == Kind::Picture && !is_alone(codec);
                let shown = i64::try_from(element.line.count()).unwrap_or(i64::MAX);
                push(&mut element.line, self.at, item.all(), (shown, begins), &mut self.room)?;
            }
        }
        self.at = self.at.saturating_add(item.all());
        Ok(())
    }

    /// Cuts plain sound that is in one piece into samples, whose times count what is heard at once.
    fn cut(&mut self, length: u64, tracks: &mut [Track]) -> Result<(), Error> {
        for (own, track) in self.elements.iter_mut().zip(tracks) {
            let Plain { block, rate, .. } = own.plain;
            if block == 0 || rate == 0 || own.is_woven() || !(own.is_clip || own.line.count() == 1)
            {
                continue;
            }
            let units = track.second;
            track.starts = scaled(track.starts, units, rate);
            track.ends = track.ends.map(|own| scaled(own, units, rate));
            track.long = track.long.map(|own| scaled(own, units, rate));
            track.second = (rate, 1);
            own.is_clip = true;
            own.line.clear();
            let mut at = own.place.saturating_add(own.first.lead.into());
            let mut left = own.first.size.min(length.saturating_sub(at));
            let mut shown = 0i64;
            // (Of what is left at the end, whole blocks.)
            while left >= block.into() {
                let blocks = left.checked_div(block.into()).unwrap_or(0).min(MOMENTS.into());
                let size = blocks.saturating_mul(block.into());
                push(&mut own.line, at, size, (shown, true), &mut self.room)?;
                shown = shown.saturating_add(i64::try_from(blocks).unwrap_or(0));
                (at, left) = (at.saturating_add(size), left.saturating_sub(size));
            }
        }
        Ok(())
    }

    pub(crate) fn count(&self, track: usize) -> usize {
        self.elements.get(track).map_or(0, |own| own.line.count())
    }

    pub(crate) fn sample(&self, track: usize, number: usize, is_whole: bool) -> Option<Sample> {
        let line = &self.elements.get(track)?.line;
        let own = line.get(number)?;
        Some(Sample {
            at: own.at,
            size: own.size,
            form: 0,
            shown: own.shown,
            until: line.until(own, is_whole),
            begins: Some(own.begins),
        })
    }

    pub(crate) fn at(&self, track: usize, time: i64, is_whole: bool) -> Shown {
        self.elements.get(track).map_or(Shown::Nothing, |own| own.line.at(time, is_whole))
    }

    pub(crate) fn begin(&self, track: usize, number: usize) -> Option<usize> {
        self.elements.get(track)?.line.begin(number)
    }

    /// Adds a sample's own bytes to `to`: without the key and length before them, and with sound as plain numbers.
    pub(crate) fn unpack(
        &self,
        (track, number): (usize, usize),
        bytes: &[u8],
        to: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let none = Error::Invalid("no such sample");
        let element = self.elements.get(track).ok_or(none)?;
        let size = element.line.get(number).ok_or(none)?.size;
        let size = usize::try_from(size).unwrap_or(usize::MAX);
        let bytes = bytes.get(..size).unwrap_or(bytes);
        if element.is_clip {
            to.try_reserve(bytes.len()).map_err(|_e| Error::OutOfMemory)?;
            to.extend_from_slice(bytes);
            return if bytes.len() < size { Err(Error::Truncated) } else { Ok(()) };
        }
        let item = Item::read(bytes).ok_or(Error::Truncated)?;
        let own = inside(bytes, item);
        if element.is_woven() {
            woven(own, element.plain, to)?;
        } else {
            to.try_reserve(own.len()).map_err(|_e| Error::OutOfMemory)?;
            to.extend_from_slice(own);
        }
        if wide(own.len()) < item.size { Err(Error::Truncated) } else { Ok(()) }
    }
}

/// A time in such units as one in units of which a second has `rate`.
fn scaled(own: i64, (many, by): (u32, u32), rate: u32) -> i64 {
    let all = i128::from(own).saturating_mul(rate.into()).saturating_mul(by.into());
    i64::try_from(all.checked_div(many.into()).unwrap_or(0)).unwrap_or(i64::MAX)
}

/// Adds a sample, with the time it is shown at, and whether decoding can begin with it. (Always true: for who has to say that there is one.)
fn push(
    line: &mut Line,
    at: u64,
    size: u64,
    (shown, begins): (i64, bool),
    room: &mut usize,
) -> Result<bool, Error> {
    let size = u32::try_from(size).unwrap_or(u32::MAX);
    line.push(One { at, size, shown, long: 0, begins }, room)?;
    Ok(true)
}

/// When each unit is shown, whose order is another than that in which they are stored: the entry of a time says how much later the unit for it is stored.
fn order(index: &Index, room: &mut usize) -> Result<Vec<i64>, Error> {
    let count = index.units.len();
    let bytes = count.saturating_mul(size_of::<i64>());
    *room = room.checked_sub(bytes).ok_or(Error::TooLarge)?;
    let mut all = Vec::new();
    all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    all.extend((0..count).map(|own| i64::try_from(own).unwrap_or(i64::MAX)));
    for (own, number) in index.units.iter().zip(0usize..) {
        let stored = number.checked_add_signed(own.moved.into());
        if let Some(to) = stored.and_then(|own| all.get_mut(own)) {
            *to = i64::try_from(number).unwrap_or(i64::MAX);
        }
    }
    Ok(all)
}

/// Sound of eight channels, each in 32 bits, of which the 4 lowest and the 4 highest are not sound: as numbers of 16 or 24 bits of those channels that
/// there are. Before them stands for how many moments there are some, in two bytes after the first.
fn woven(own: &[u8], plain: Plain, to: &mut Vec<u8>) -> Result<(), Error> {
    let Some((&[_, low, high, _], own)) = own.split_first_chunk::<4>() else { return Ok(()) };
    let (moments, _) = own.as_chunks::<32>();
    let count = usize::from(u16::from_le_bytes([low, high]));
    let count = if count > 0 { count.min(moments.len()) } else { moments.len() };
    let channels = usize::try_from(plain.channels).unwrap_or(0).min(8);
    let is_short = plain.bytes == 2;
    let bytes = count.saturating_mul(channels).saturating_mul(if is_short { 2 } else { 3 });
    to.try_reserve(bytes).map_err(|_e| Error::OutOfMemory)?;
    for own in moments.iter().take(count) {
        for own in own.as_chunks::<4>().0.iter().take(channels) {
            let [low, middle, high, _] = u32::from_le_bytes(*own).wrapping_shr(4).to_le_bytes();
            to.extend_from_slice(
                [low, middle, high].get(usize::from(is_short)..).unwrap_or_default(),
            );
        }
    }
    Ok(())
}
