//! `RealMedia`, `.rm` and `.rmvb`, and `RealAudio` alone, `.ra`: chunks that say what is there, and then packets, each with a track and a time. Pictures lie
//! in pieces in them, and sound is woven over many. A list at the end says where decoding can begin.

use crate::boxes::{eight, four, two};
use crate::entry::put;
use crate::frames::aac;
use crate::halves::Way;
use crate::line::{Line, One, reserve};
use crate::note::{About, Head, Letters, Notes};
use crate::real_heads::{
    Form, List, Order, PACKET, Packet, Pictures, Piece, TURN, Voice, packets, text,
};
use crate::{Error, Kind, Sample, Shown, Track, wide};

/// The most that is wanted at once of a chunk, or to look for a packet in: 128 kB, which is two of the largest packets.
pub(crate) const MOST: usize = 1 << 17;
/// A film whose first packet has a later time than this, in milliseconds, was cut out of a longer one: its times are counted from there.
const LATE: i64 = 1000;
/// What is wanted at once where a place is only tried.
const TASTE: usize = 1 << 12;
/// The most of a packet's own bytes that say what is in it: the head of a piece, and four bytes of the picture; or how long each of 15 frames is.
const INNER: usize = 32;
/// More tracks than this no film has: it was made for a few kinds of lines, with a form of each track for each.
const TRACKS: usize = 64;
/// More places to begin at than this are not kept, of 16 bytes each: a day with one a second.
const PLACES: usize = 86_400;
/// So many lists at the end are read: one for each track.
const LISTS: u32 = 64;
/// The names that the four texts have which a file says of itself.
const TEXTS: [&str; 4] = ["title", "author", "copyright", "comment"];
/// A picture has no more bytes than this, among those of others: a file with more in it is broken.
const LARGEST: u64 = 1 << 28;

/// What is being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Stage {
    /// The head of a chunk.
    #[default]
    Chunk,
    /// One that is read, so long.
    Told([u8; 4], u32),
    /// The head of a list of where decoding can begin, and its entries.
    List,
    Entries(List),
    Packet,
    /// What is left of a packet: up to where, whether decoding can begin in it, its time, and whether nothing of it was read yet.
    Inner(Within),
    /// It is not known where a packet begins.
    Lost,
    /// Sound alone.
    Alone,
    Done,
}

/// Within a packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Within {
    stream: usize,
    end: u64,
    time: i64,
    begins: bool,
    /// Where the packet begins, if nothing of it was read.
    whole: Option<u64>,
}

/// A picture of which not all pieces were seen yet.
#[derive(Debug, Clone, Copy)]
struct Growing {
    at: u64,
    /// How much was left of its first packet, if it does not begin with one.
    within: Option<u16>,
    number: u8,
    all: u32,
    seen: u32,
    shown: i64,
    begins: bool,
}

/// What is known of a stream of sound so far.
#[derive(Debug, Clone, Copy, Default)]
struct Heard {
    /// Where the packets begin that belong together, when that is, and how many there were.
    now: Option<(u64, i64, usize)>,
    /// So many packets may be passed over until one says that it is the first.
    waits: usize,
    /// From this sample on none knows its own time; what that of the first is, and how long those before them were.
    same: Option<(usize, i64, i64)>,
}

/// What a stream is.
#[derive(Debug, Clone, Copy)]
enum What {
    Pictures {
        codec: [u8; 4],
        now: Option<Growing>,
        /// When the last one was shown that others may be shown before, and what it said of that itself.
        key: Option<(i64, u32)>,
    },
    Sound {
        order: Order,
        so_far: Heard,
    },
    /// Nothing that is decoded.
    Other,
}

#[derive(Debug)]
struct Stream {
    id: u32,
    /// Its place among the tracks.
    track: Option<usize>,
    /// Of its bytes the second comes first, and so on.
    is_swapped: bool,
    what: What,
    line: Line,
    /// Samples that begin within a packet, by their number, and how much is left of that.
    within: Vec<(u32, u16)>,
    /// When something is shown that nobody can decode who begins within the film.
    passed: Option<i64>,
}

/// The film.
#[derive(Debug, Default)]
pub(crate) struct Real {
    stage: Stage,
    at: u64,
    /// Where packets begin and end; where the list and what comes after the packets lie, if they are.
    first: u64,
    end: u64,
    lists: u64,
    next: u64,
    /// The bytes a second of the stream that is read, if there are other forms of it; and the most of pictures and of sound.
    rate: Option<u32>,
    best: [u32; 2],
    /// How many lists were read.
    seen: u32,
    streams: Vec<Stream>,
    /// Where decoding can begin, by time, and in which stream that is.
    places: Vec<(i64, u64)>,
    of: Option<u32>,
    pub(crate) notes: Notes,
    pub(crate) skipped: usize,
    room: usize,
    way: Option<Way>,
    is_near: bool,
    /// The time of the first packet, if that is late: what all times are counted from. None is known before it.
    zero: Option<i64>,
    /// It is sound alone.
    is_alone: bool,
    /// There are packets in more than one place.
    has_more: bool,
}

/// Whether it is one.
pub(crate) fn is_one(own: &[u8]) -> bool {
    [&b".RMF"[..], b".RMP", b".ra\xFD"].iter().any(|name| own.starts_with(name))
}

impl Real {
    pub(crate) fn new(room: usize) -> Self {
        Self { room, ..Self::default() }
    }

    /// Whether it has no pictures and no packets.
    pub(crate) fn is_alone(&self) -> bool {
        self.is_alone
    }

    /// Reads on: where from, and how much is wanted; or `None` at the end.
    pub(crate) fn read(
        &mut self,
        (from, bytes): (u64, &[u8]),
        length: u64,
        tracks: &mut Vec<Track>,
    ) -> Result<Option<(u64, usize)>, Error> {
        loop {
            let end = if self.end > 0 { self.end.min(length) } else { length };
            let is_inner = matches!(self.stage, Stage::Packet | Stage::Lost);
            if is_inner && self.at >= end {
                // (More packets may follow elsewhere.)
                if self.next >= self.at && self.next > 0 && self.next < length {
                    self.has_more = true;
                    (self.at, self.stage, self.end) = (self.next, Stage::Chunk, 0);
                    continue;
                }
                self.stage = Stage::Done;
                if let Some(way) = self.way.filter(|own| !own.is_reading) {
                    // (Nothing has a time from there on.)
                    self.go(way.tried(false));
                    continue;
                }
                if self.is_late(true) && self.back() {
                    continue;
                }
                self.close();
            }
            let left = length.saturating_sub(self.at);
            let least = match self.stage {
                Stage::Chunk => 12,
                Stage::Told(_, size) => usize::try_from(size).unwrap_or(MOST).min(MOST),
                Stage::List => List::HEAD,
                Stage::Entries(list) => list.entry,
                Stage::Packet => PACKET,
                Stage::Inner(_) => INNER,
                Stage::Lost | Stage::Alone => MOST,
                Stage::Done => return Ok(None),
            };
            let least = usize::try_from(left).unwrap_or(usize::MAX).min(least);
            let skip = self.at.checked_sub(from).and_then(|own| usize::try_from(own).ok());
            // (Where the file ends, or after that, as a chunk may say of itself, there is nothing to ask for.)
            let own =
                if least == 0 { Some(&[][..]) } else { skip.and_then(|own| bytes.get(own..)) };
            let own = own.filter(|own| own.len() >= least);
            // (Never more than that, whatever was given: or what is found would depend on it.)
            let Some(own) = own.and_then(|own| own.get(..least)) else {
                // (Of packets all are read, and those of the index follow each other.)
                let is_try = self.way.is_some_and(|own| !own.is_reading);
                let is_all = matches!(
                    self.stage,
                    Stage::Packet | Stage::Inner(_) | Stage::Lost | Stage::Entries(_)
                );
                let much = if is_all && !is_try { usize::MAX } else { least.max(TASTE) };
                return Ok(Some((self.at, much)));
            };
            match self.stage {
                Stage::Chunk => self.chunk(own, length)?,
                Stage::Told(name, size) => {
                    self.at = self.at.saturating_add(size.into());
                    self.stage = Stage::Chunk;
                    self.told(name, own, length, tracks)?;
                }
                Stage::List => self.list(own, length),
                Stage::Entries(list) => self.entry(own, list, length)?,
                Stage::Packet => self.packet(own, length),
                Stage::Inner(within) => self.inner(own, within)?,
                Stage::Lost => self.look(own, left),
                Stage::Alone => return self.alone(own, length, tracks).map(|()| None),
                Stage::Done => return Ok(None),
            }
        }
    }

    /// The head of a chunk.
    fn chunk(&mut self, own: &[u8], length: u64) -> Result<(), Error> {
        let Some((name, size)) = own.first_chunk::<4>().zip(four(own, 4)) else {
            self.stage = Stage::Done;
            return Ok(());
        };
        if self.at == 0 && name == b".ra\xFD" {
            self.stage = Stage::Alone;
            return Ok(());
        }
        let after = self.at.saturating_add(size.into());
        match name {
            b"DATA" => {
                let is_wide = two(own, 8) == Some(2);
                self.stage = Stage::Told(*name, if is_wide { 30 } else { 18 });
                // (Some do not say how long it is.)
                self.end = if size > 30 { after } else { length };
            }
            b"PROP" | b"CONT" | b"MDPR" if size >= 10 => self.stage = Stage::Told(*name, size),
            _ if size >= 8 && after < length => self.at = after,
            _ if self.first > 0 => self.stage = Stage::Done,
            _ => return Err(Error::Invalid("RealMedia without packets")),
        }
        Ok(())
    }

    /// A chunk that says something.
    fn told(
        &mut self,
        name: [u8; 4],
        own: &[u8],
        length: u64,
        tracks: &mut Vec<Track>,
    ) -> Result<(), Error> {
        match &name {
            b"PROP" => {
                self.lists = if two(own, 8) == Some(2) {
                    eight(own, 38).unwrap_or(0)
                } else {
                    four(own, 38).unwrap_or(0).into()
                };
            }
            b"CONT" => {
                let mut at = 10usize;
                for name in TEXTS {
                    let Some(size) = two(own, at) else { break };
                    let from = at.saturating_add(2);
                    at = from.saturating_add(size.into());
                    let own = own.get(from..at).unwrap_or_default();
                    self.notes.text(&Head::new(About::Film, name), own, Letters::Latin)?;
                }
            }
            b"MDPR" => self.stream(own, tracks)?,
            _ => {
                // (What follows is packets: but first where decoding can begin is read.)
                let next =
                    if own.len() > 18 { eight(own, 22) } else { four(own, 14).map(u64::from) };
                self.next = next.unwrap_or(0);
                self.end = self.end.max(self.at);
                self.stage = Stage::Packet;
                if self.first == 0 {
                    self.first = self.at;
                    if (self.at..length).contains(&self.lists) {
                        (self.at, self.stage) = (self.lists, Stage::List);
                    }
                }
            }
        }
        Ok(())
    }

    /// What a chunk says of a stream.
    fn stream(&mut self, all: &[u8], tracks: &mut Vec<Track>) -> Result<(), Error> {
        let own = all;
        let Some(id) = two(own, 10) else { return Ok(()) };
        let long = four(own, 36).filter(|own| *own > 0).map(i64::from);
        let told = text(own, 40).and_then(|(_, at)| text(own, at));
        let Some((from, at)) = told else { return Ok(()) };
        let kind = own.get(from..at).unwrap_or_default();
        let own = own.get(at.saturating_add(4)..).unwrap_or_default();
        if kind.starts_with(b"logical-") {
            // (No packets: it says something of the others.)
            self.other(id.into())?;
            return if kind == b"logical-fileinfo" { self.said(own) } else { Ok(()) };
        }
        // (Forms of the same track may have numbers of their own: the best is the one to choose.)
        let is_form = kind.windows(9).any(|own| own == b"multirate");
        self.rate = four(all, 16).filter(|_| is_form);
        if !own.starts_with(b"MLTI") {
            return self.one(id.into(), own, long, tracks);
        }
        // (Forms of the same track, of which a server chooses: after the numbers of the rules that belong to each.)
        let rules = usize::from(two(own, 4).unwrap_or(0));
        let at = rules.saturating_mul(2).saturating_add(6);
        let count = u32::from(two(own, at).unwrap_or(0));
        let mut at = at.saturating_add(2);
        for form in 0..count.min(u32::try_from(TRACKS).unwrap_or(0)) {
            let Some(size) = four(own, at).and_then(|own| usize::try_from(own).ok()) else { break };
            let from = at.saturating_add(4);
            at = from.saturating_add(size);
            let own = own.get(from..at.min(own.len())).unwrap_or_default();
            self.one(u32::from(id) | form.wrapping_shl(16), own, long, tracks)?;
        }
        Ok(())
    }

    /// A stream that nothing is made of.
    fn other(&mut self, id: u32) -> Result<(), Error> {
        self.add(id, None, What::Other)
    }

    fn add(&mut self, id: u32, track: Option<usize>, what: What) -> Result<(), Error> {
        if self.streams.len() >= TRACKS || self.streams.iter().any(|own| own.id == id) {
            return Ok(());
        }
        self.streams.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
        let line = Line::new(1);
        self.streams.push(Stream {
            id,
            track,
            is_swapped: false,
            what,
            line,
            within: Vec::new(),
            passed: None,
        });
        Ok(())
    }

    /// One stream, by what sets up its codec.
    fn one(
        &mut self,
        id: u32,
        own: &[u8],
        long: Option<i64>,
        tracks: &mut Vec<Track>,
    ) -> Result<(), Error> {
        let is_known = self.streams.iter().any(|own| own.id == id);
        if is_known || self.streams.len() >= TRACKS {
            return Ok(());
        }
        let second = (1000, 1);
        let (mut track, what) = if let Some(told) = Pictures::new(own) {
            let track = Track::new(Kind::Picture, told.codec, told.size, second);
            (track, What::Pictures { codec: told.codec, now: None, key: None })
        } else if let Some(told) = Voice::new(own) {
            let mut track = Track::new(Kind::Sound, told.codec, (0, 0), second);
            track.sound = Some(told.sound);
            (track, What::Sound { order: told.order, so_far: Heard::default() })
        } else {
            self.skipped = self.skipped.saturating_add(1);
            return self.other(id);
        };
        (track.id, track.long) = (id, long);
        track.is_default = u16::try_from(id).is_ok();
        if let (Some(rate), [pictures, sound]) = (self.rate, &mut self.best) {
            let best = if track.kind == Kind::Picture { pictures } else { sound };
            track.is_default = rate > *best;
            if track.is_default {
                *best = rate;
                for own in tracks.iter_mut().filter(|own| own.kind == track.kind) {
                    own.is_default = false;
                }
            }
        }
        setup(&mut track, own)?;
        if track.kind == Kind::Picture && self.of.is_none() {
            self.of = Some(id);
        }
        tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
        self.add(id, Some(tracks.len()), what)?;
        if let Some(own) = self.streams.last_mut() {
            own.is_swapped = track.codec == *b"ac-3";
        }
        tracks.push(track);
        Ok(())
    }

    /// Names and what they stand for, that programs wrote about the film.
    fn said(&mut self, own: &[u8]) -> Result<(), Error> {
        // (After its length and a version two lists come first, of entries of 6 bytes and of 2.)
        let mut at = 6usize;
        for size in [6usize, 2] {
            let count = usize::from(two(own, at).unwrap_or(0));
            at = at.saturating_add(count.saturating_mul(size)).saturating_add(2);
        }
        let count = two(own, at).unwrap_or(0);
        at = at.saturating_add(2);
        for _ in 0..count {
            // (Each has its length, and a version.)
            let Some(size) = four(own, at).and_then(|own| usize::try_from(own).ok()) else { break };
            let next = at.saturating_add(size.max(7));
            let Some((from, to)) = text(own, at.saturating_add(6)) else { break };
            let name = own.get(from..to).and_then(|own| std::str::from_utf8(own).ok());
            // (Of the kinds only 2 is a text.)
            let is_text = four(own, to) == Some(2);
            let from = to.saturating_add(6);
            let long = usize::from(two(own, to.saturating_add(4)).unwrap_or(0));
            let own = own.get(from..from.saturating_add(long));
            if let (Some(name), Some(own), true) = (name, own, is_text) {
                self.notes.text(&Head::new(About::Film, name), own, Letters::Latin)?;
            }
            at = next;
        }
        Ok(())
    }

    /// The head of a list of where decoding can begin.
    fn list(&mut self, own: &[u8], length: u64) {
        self.seen = self.seen.saturating_add(1);
        let list = List::new(own).filter(|list| {
            // (One that would go on after the end is none.)
            let size = u64::from(list.count).saturating_mul(wide(list.entry));
            size <= length.saturating_sub(self.at)
        });
        let Some(list) = list else { return self.start() };
        // (That of pictures, or else the first.)
        if list.id == *self.of.get_or_insert(list.id) && self.places.is_empty() {
            self.at = self.at.saturating_add(wide(list.head));
            self.stage = Stage::Entries(list);
        } else {
            self.after(list, length);
        }
    }

    /// Goes to the next list, or to the packets.
    fn after(&mut self, list: List, length: u64) {
        let is_there = list.next > self.at && list.next < length;
        if is_there && self.seen < LISTS && self.places.is_empty() {
            (self.at, self.stage) = (list.next, Stage::List);
        } else {
            self.start();
        }
    }

    fn entry(&mut self, own: &[u8], list: List, length: u64) -> Result<(), Error> {
        let Some(count) = list.count.checked_sub(1).filter(|_| self.places.len() < PLACES) else {
            self.after(list, length);
            return Ok(());
        };
        let before = self.places.last().copied().unwrap_or((i64::MIN, 0));
        if let Some(own) = list.entry(own)
            && own.0 > before.0
            && own.1 > before.1
            && (self.first..length).contains(&own.1)
        {
            reserve(&mut self.places, &mut self.room)?;
            self.places.push(own);
        }
        self.at = self.at.saturating_add(wide(list.entry));
        self.stage = Stage::Entries(List { count, ..list });
        Ok(())
    }

    /// Goes to the first packet.
    fn start(&mut self) {
        (self.at, self.stage) = (self.first, Stage::Packet);
    }

    /// The head of a packet.
    fn packet(&mut self, own: &[u8], length: u64) {
        let Some(head) = Packet::new(own) else {
            // (Less than one is what is left of a file that was cut off.)
            self.stage = Stage::Lost;
            self.forget();
            return;
        };
        if let Some(way) = self.way.filter(|own| !own.is_reading) {
            self.clear();
            let time = i64::from(head.time).saturating_sub(self.zero.unwrap_or(0));
            self.go(way.tried(time <= way.time));
            return;
        }
        let end = self.at.saturating_add(wide(head.size));
        if end > length {
            // (Of the last one something is missing.)
            self.at = length;
            return;
        }
        let fits = |own: &Stream| own.id == head.id && !matches!(own.what, What::Other);
        let Some(stream) = self.streams.iter().position(fits) else {
            self.at = end;
            return;
        };
        let time = i64::from(head.time);
        let zero = *self.zero.get_or_insert(if time > LATE { time } else { 0 });
        self.stage = Stage::Inner(Within {
            stream,
            end,
            time: time.saturating_sub(zero),
            begins: head.begins,
            whole: Some(self.at),
        });
        self.at = self.at.saturating_add(wide(head.head));
    }

    /// What is in a packet.
    fn inner(&mut self, own: &[u8], within: Within) -> Result<(), Error> {
        let left = usize::try_from(within.end.saturating_sub(self.at)).unwrap_or(0);
        self.stage = Stage::Packet;
        let what = self.streams.get(within.stream).map(|own| own.what);
        let at = std::mem::replace(&mut self.at, within.end);
        if left == 0 {
            return Ok(());
        }
        let own = own.get(..left).unwrap_or(own);
        match what {
            Some(What::Pictures { .. }) => {
                if let Some(piece) = Piece::new(own, left) {
                    let first = own.get(piece.skip..).unwrap_or_default();
                    let size = piece.skip.saturating_add(piece.size);
                    self.at = at.saturating_add(wide(size));
                    self.stage = Stage::Inner(Within { whole: None, ..within });
                    self.picture((at, left), piece, first, within)?;
                }
            }
            Some(What::Sound { order, so_far }) => {
                self.sound((own, at), order, so_far, within)?;
            }
            Some(What::Other) | None => {}
        }
        Ok(())
    }

    /// A piece of pictures.
    fn picture(
        &mut self,
        (at, left): (u64, usize),
        piece: Piece,
        first: &[u8],
        within: Within,
    ) -> Result<(), Error> {
        let Some(stream) = self.streams.get_mut(within.stream) else { return Ok(()) };
        let What::Pictures { codec, now, key } = &mut stream.what else { return Ok(()) };
        let size = u32::try_from(piece.size).unwrap_or(u32::MAX);
        let (number, all, is_first, is_last, time) = match piece.form {
            Form::Whole(time) => (
                0,
                size,
                true,
                true,
                time.map_or(within.time, |own| {
                    i64::from(own).saturating_sub(self.zero.unwrap_or(0))
                }),
            ),
            Form::Part { all, number, is_first, is_last } => {
                (number, all, is_first, is_last, within.time)
            }
        };
        let is_other = is_first || now.is_none_or(|own| own.number != number);
        let mut grown = match *now {
            Some(own) if !is_other => own,
            _ => {
                let turn = Pictures::turn(*codec, first);
                let (shown, begins) = match (turn, *key) {
                    // (Shown before the last one that is not of this kind, whose time its packet has.)
                    (Some((3, Some(own))), Some((time, last))) => {
                        (time.saturating_sub(i64::from(last.wrapping_sub(own) & TURN)), false)
                    }
                    (Some((kind, own)), _) => {
                        *key = own.filter(|_| kind < 3).map(|own| (time, own)).or(*key);
                        (time, kind < 2)
                    }
                    (None, _) => (time, within.begins && is_first),
                };
                let is_whole = matches!(piece.form, Form::Whole(_));
                let rest = if within.whole.is_none() && !is_whole { Some(left) } else { None };
                Growing {
                    at: within.whole.filter(|_| !is_whole).unwrap_or(at),
                    within: rest.and_then(|own| u16::try_from(own).ok()),
                    number,
                    all,
                    seen: 0,
                    shown,
                    begins,
                }
            }
        };
        grown.seen = grown.seen.saturating_add(size);
        if !is_last && grown.seen < grown.all {
            *now = Some(grown);
            return Ok(());
        }
        *now = None;
        let long = self.at.saturating_sub(grown.at);
        let Some(size) = u32::try_from(long).ok().filter(|_| long <= LARGEST) else {
            return Ok(());
        };
        let one = One { at: grown.at, size, shown: grown.shown, long: 0, begins: grown.begins };
        self.push(within.stream, one, grown.within)
    }

    /// A packet of sound.
    fn sound(
        &mut self,
        (own, at): (&[u8], u64),
        order: Order,
        so_far: Heard,
        within: Within,
    ) -> Result<(), Error> {
        let Within { stream: which, end, time, begins, whole } = within;
        let one = |at: u64, end: u64, shown| One {
            at,
            size: u32::try_from(end.saturating_sub(at)).unwrap_or(u32::MAX),
            shown,
            long: 0,
            begins: true,
        };
        let mut next = so_far;
        let Heard { now, waits, same } = so_far;
        let result = match order {
            Order::Plain => self.push(which, one(at, end, time), None),
            Order::Several => {
                // (How many, in the upper half of the second byte, and how long each is.)
                let count = usize::from(own.get(1).map_or(0, |own| own.wrapping_shr(4)));
                let number = self.streams.get(which).map_or(0, |own| own.line.count());
                if let (Some((from, then, _)), Some(stream)) = (same, self.streams.get_mut(which)) {
                    // (Those before them lie at equal distances up to this time.)
                    stream.line.spread(from, time);
                    next.same = Some((number, time, time.saturating_sub(then)));
                } else {
                    next.same = Some((number, time, 0));
                }
                let mut at = at.saturating_add(wide(count.saturating_mul(2))).saturating_add(2);
                for number in 0..count {
                    let place = number.saturating_mul(2).saturating_add(2);
                    let to = at.saturating_add(two(own, place).unwrap_or(0).into());
                    if to > end || to == at {
                        break;
                    }
                    self.push(which, one(at, to, time), None)?;
                    at = to;
                }
                Ok(())
            }
            Order::Woven { .. } => {
                let at = whole.unwrap_or(at);
                let started = if begins { None } else { now };
                if started.is_none() && !begins && waits > 0 {
                    // (It begins with one that does not say so, if none of so many does.)
                    next = Heard { now: None, waits: waits.saturating_sub(1), same };
                    if let Some(stream) = self.streams.get_mut(which) {
                        stream.passed = Some(time);
                    }
                    Ok(())
                } else {
                    let (from, shown, count) = started.unwrap_or((at, time, 0));
                    let count = count.saturating_add(1);
                    let is_all = count >= order.rows().0;
                    let now = if is_all { None } else { Some((from, shown, count)) };
                    next = Heard { now, waits: 0, same };
                    if is_all && end.saturating_sub(from) <= LARGEST {
                        self.push(which, one(from, end, shown), None)
                    } else {
                        Ok(())
                    }
                }
            }
        };
        // (Unless it went elsewhere, where all that was begun is forgotten.)
        if self.stage == Stage::Packet
            && self.at == end
            && let Some(stream) = self.streams.get_mut(which)
        {
            stream.what = What::Sound { order, so_far: next };
        }
        result
    }

    /// A sample is there.
    fn push(&mut self, which: usize, own: One, within: Option<u16>) -> Result<(), Error> {
        let Some(stream) = self.streams.get_mut(which) else { return Ok(()) };
        let number = stream.line.count();
        // (Who begins within a film can do nothing with pictures before one that is whole, nor with those that are shown before it.)
        let is_lost = if number == 0 {
            !own.begins
        } else {
            stream.line.get(0).is_some_and(|first| own.shown < first.shown)
        };
        if self.is_near && is_lost {
            if number == 0 {
                stream.passed = Some(own.shown);
            }
        } else {
            if let (Some(rest), Ok(number)) = (within, u32::try_from(number)) {
                reserve(&mut stream.within, &mut self.room)?;
                stream.within.push((number, rest));
            }
            stream.line.push(own, &mut self.room)?;
        }
        let Some(way) = self.way.filter(|own| own.is_reading) else { return Ok(()) };
        if self.is_late(false) {
            self.back();
        } else if matches!(self.at(way.track, way.time, false), Shown::Sample(_)) {
            self.way = None;
        }
        Ok(())
    }

    /// Looks for the next packet: one of a stream that is known, after which another comes, or the end.
    fn look(&mut self, own: &[u8], left: u64) {
        let new = |own: &[u8]| {
            Packet::new(own).filter(|head| self.streams.iter().any(|own| own.id == head.id))
        };
        let is_all = wide(own.len()) >= left;
        let found = (0..own.len()).find(|at| {
            let own = own.get(*at..).unwrap_or_default();
            let Some(next) = new(own).and_then(|head| own.get(head.size..)) else { return false };
            new(next).is_some() || next.starts_with(b"INDX") || is_all && next.is_empty()
        });
        if let Some(at) = found {
            self.at = self.at.saturating_add(wide(at));
            self.stage = Stage::Packet;
        } else if is_all {
            self.at = u64::MAX;
        } else {
            // (One may begin in here and end after it.)
            let size = own.len().saturating_sub(usize::from(u16::MAX)).saturating_sub(PACKET);
            self.at = self.at.saturating_add(wide(size.max(1)));
        }
    }

    /// What was begun is not gone on with.
    fn forget(&mut self) {
        for own in &mut self.streams {
            match &mut own.what {
                What::Pictures { now, .. } => *now = None,
                What::Sound { order, so_far } => {
                    (so_far.now, so_far.waits) = (None, order.rows().0);
                }
                What::Other => {}
            }
        }
    }

    fn clear(&mut self) {
        self.forget();
        for own in &mut self.streams {
            own.line.clear();
            own.within.clear();
            own.passed = None;
            if let What::Sound { so_far, .. } = &mut own.what {
                so_far.same = None;
            }
        }
    }

    /// At the end: the last frames of a packet are as long as those before them.
    fn close(&mut self) {
        for own in &mut self.streams {
            if let What::Sound { so_far, .. } = own.what
                && let Some((from, time, long)) = so_far.same
            {
                own.line.spread(from, time.saturating_add(long));
            }
        }
    }

    /// Goes there, to try it or to read.
    fn go(&mut self, way: Way) {
        self.at = way.from;
        self.stage = if way.is_at_first() { Stage::Packet } else { Stage::Lost };
        self.way = Some(way);
    }

    /// Whether what is looked for lies before the place that was begun at, as far as is known.
    fn is_late(&self, is_whole: bool) -> bool {
        let Some(way) = self.way.filter(|own| own.is_reading && !own.is_at_first()) else {
            return false;
        };
        self.at(way.track, way.time, is_whole) == Shown::Nothing
            || self.of(way.track).is_some_and(|own| {
                own.passed.is_some_and(|own| own > way.time) && own.line.count() == 0
            })
    }

    /// Reads from an earlier place on, if there is one.
    fn back(&mut self) -> bool {
        let Some(way) = self.way.and_then(Way::earlier) else { return false };
        self.clear();
        self.go(way);
        true
    }

    /// The same film from another place on, to be found: that of a time of a track. Also what it wants first.
    pub(crate) fn near(
        &self,
        (track, time): (usize, i64),
        length: u64,
        room: usize,
    ) -> Option<(Self, (u64, usize))> {
        self.of(track)?;
        // (Without a packet nobody knows what times are counted from.)
        let zero = self.zero?;
        // (Where forms of the tracks follow each other, times begin again with each.)
        (self.first > 0 && !self.is_alone && self.next == 0 && !self.has_more).then_some(())?;
        let mut streams = Vec::new();
        streams.try_reserve_exact(self.streams.len()).ok()?;
        for own in &self.streams {
            let what = match own.what {
                What::Pictures { codec, .. } => What::Pictures { codec, now: None, key: None },
                What::Sound { order, .. } => {
                    let so_far = Heard { waits: order.rows().0, ..Heard::default() };
                    What::Sound { order, so_far }
                }
                What::Other => What::Other,
            };
            let line = Line::new(1);
            streams.push(Stream { what, line, within: Vec::new(), passed: None, ..*own });
        }
        let end = if self.end > 0 { self.end.min(length) } else { length };
        let mut own = Self {
            streams,
            first: self.first,
            end: self.end,
            is_near: true,
            zero: self.zero,
            ..Self::new(room)
        };
        let count = self.places.partition_point(|own| own.0 <= time.saturating_add(zero));
        let place = |back: usize| self.places.get(count.checked_sub(back)?).map(|own| own.1);
        own.go(Way::new((track, time), (self.first, end), (place(1), place(2))));
        let next = (own.at, MOST);
        Some((own, next))
    }

    /// Sound alone: its head, which says all.
    fn alone(&mut self, own: &[u8], length: u64, tracks: &mut Vec<Track>) -> Result<(), Error> {
        /// So much of sound that is not woven is one sample: a second of the only codec that has that.
        const SECOND: u32 = 1000;
        self.is_alone = true;
        self.stage = Stage::Done;
        let told =
            Voice::new(own).ok_or(Error::Invalid("RealAudio of a kind that is not known"))?;
        let mut at = told.texts;
        for name in TEXTS {
            let Some((from, to)) = text(own, at).filter(|own_at| own_at.1 <= own.len()) else {
                break;
            };
            let own = own.get(from..to).unwrap_or_default();
            self.notes.text(&Head::new(About::Film, name), own, Letters::Latin)?;
            at = to;
        }
        // (The first version says how long its head is.)
        if own.get(4..6) == Some(&[0, 3]) {
            at = usize::from(two(own, 6).unwrap_or(0)).saturating_add(8);
        }
        let all = match told.order {
            Order::Woven { .. } => u32::try_from(told.order.all()).unwrap_or(0),
            Order::Plain | Order::Several => SECOND,
        };
        let (bytes, samples) = told.frame;
        let step = i64::from(all.checked_div(bytes).unwrap_or(0)).saturating_mul(samples.into());
        if step == 0 || told.sound.rate == 0 {
            return Err(Error::Invalid("RealAudio of which nobody knows how long it is"));
        }
        let mut track = Track::new(Kind::Sound, told.codec, (0, 0), (told.sound.rate, 1));
        track.sound = Some(told.sound);
        let end = told.setup.0.saturating_add(told.setup.1).max(told.texts);
        setup(&mut track, own.get(..end).unwrap_or(own))?;
        self.add(0, Some(0), What::Sound { order: told.order, so_far: Heard::default() })?;
        let mut shown = 0i64;
        let mut at = wide(at);
        let Some(stream) = self.streams.first_mut() else { return Ok(()) };
        while length.saturating_sub(at) >= all.into() {
            let one = One { at, size: all, shown, long: 0, begins: true };
            stream.line.push(one, &mut self.room)?;
            at = at.saturating_add(all.into());
            shown = shown.saturating_add(step);
        }
        // (Frames that are not woven need not be so many.)
        let rest = u32::try_from(length.saturating_sub(at)).unwrap_or(0);
        let count = rest.checked_div(bytes).filter(|_| told.order == Order::Plain).unwrap_or(0);
        if count > 0 {
            let size = count.saturating_mul(bytes);
            stream.line.push(One { at, size, shown, long: 0, begins: true }, &mut self.room)?;
            shown = shown.saturating_add(i64::from(count).saturating_mul(samples.into()));
        }
        (track.long, track.ends) = (Some(shown), Some(shown));
        tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
        tracks.push(track);
        Ok(())
    }

    /// Adds a sample as its codec has it. Of pictures that is how many pieces there are, less one, and where each begins, as Matroska has them too;
    /// and then the pieces.
    pub(crate) fn unpack(
        &self,
        (track, number): (usize, usize),
        bytes: &[u8],
        to: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let none = Error::Invalid("no such sample");
        let (Some(stream), Some(one)) = (self.of(track), self.one_of(track, number)) else {
            return Err(none);
        };
        let size = usize::try_from(one.size).unwrap_or(usize::MAX);
        let own = bytes.get(..size).unwrap_or(bytes);
        let is_cut = own.len() < size;
        match stream.what {
            What::Pictures { .. } => {
                let which = u32::try_from(number).ok();
                let known = stream.within.binary_search_by_key(&which, |own| Some(own.0));
                let within = known.ok().and_then(|own| stream.within.get(own));
                picture(own, stream.id, within.map(|own| own.1.into()), to)?;
            }
            What::Sound { order, .. } => {
                let from = to.len();
                if let Order::Woven { .. } = order {
                    let (rows, row) = order.rows();
                    to.try_reserve(order.all()).map_err(|_unavailable| Error::OutOfMemory)?;
                    to.resize(from.saturating_add(order.all()), 0);
                    let to = to.get_mut(from..).unwrap_or_default();
                    if self.is_alone {
                        for (number, own) in (0..rows).zip(own.chunks(row.max(1))) {
                            order.put(number, own, to);
                        }
                    } else {
                        let mut number = 0usize;
                        packets(own, stream.id, None, &mut |own| {
                            order.put(number, own.get(..row).unwrap_or(own), to);
                            number = number.saturating_add(1);
                            Ok(())
                        })?;
                    }
                    order.finish(to);
                } else {
                    to.try_reserve(own.len()).map_err(|_unavailable| Error::OutOfMemory)?;
                    to.extend_from_slice(own);
                    if stream.is_swapped {
                        // (Two bytes at a time, the later one first.)
                        for own in to.get_mut(from..).unwrap_or_default().as_chunks_mut::<2>().0 {
                            own.reverse();
                        }
                    }
                }
            }
            What::Other => {}
        }
        if is_cut { Err(Error::Truncated) } else { Ok(()) }
    }

    fn of(&self, track: usize) -> Option<&Stream> {
        self.streams.iter().find(|own| own.track == Some(track))
    }

    fn one_of(&self, track: usize, number: usize) -> Option<One> {
        self.of(track)?.line.get(number)
    }

    pub(crate) fn count(&self, track: usize) -> usize {
        self.of(track).map_or(0, |own| own.line.count())
    }

    pub(crate) fn sample(&self, track: usize, number: usize, is_whole: bool) -> Option<Sample> {
        let own = self.one_of(track, number)?;
        let until = self.of(track)?.line.until(own, is_whole);
        let begins = Some(own.begins);
        Some(Sample { at: own.at, size: own.size, form: 0, shown: own.shown, until, begins })
    }

    pub(crate) fn begin(&self, track: usize, number: usize) -> Option<usize> {
        self.of(track)?.line.begin(number)
    }

    pub(crate) fn at(&self, track: usize, time: i64, is_whole: bool) -> Shown {
        self.of(track).map_or(Shown::Nothing, |own| own.line.at(time, is_whole))
    }
}

/// Keeps what sets a codec up: all that the file says of the stream, as Matroska does; and of AAC what MP4 has.
fn setup(track: &mut Track, own: &[u8]) -> Result<(), Error> {
    let told = Voice::new(own).filter(|own| own.codec == *b"mp4a");
    let Some(told) = told else { return put(track, *b"priv", own) };
    let end = told.setup.0.saturating_add(told.setup.1);
    let own = own.get(told.setup.0..end).unwrap_or_default();
    track.sound = aac(own).or(track.sound);
    put(track, *b"esds", own)
}

/// Goes through the pieces of one picture.
fn pieces(
    own: &[u8],
    id: u32,
    within: Option<usize>,
    each: &mut dyn FnMut(&[u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    let (mut seen, mut is_done) = (0usize, false);
    let mut packet = |own: &[u8]| {
        let mut rest = own;
        while let Some(piece) = Piece::new(rest, rest.len()).filter(|_| !is_done) {
            let end = piece.skip.saturating_add(piece.size);
            each(rest.get(piece.skip..end).unwrap_or_default())?;
            seen = seen.saturating_add(piece.size);
            is_done = match piece.form {
                Form::Whole(_) => true,
                Form::Part { all, is_last, .. } => {
                    is_last || usize::try_from(all).is_ok_and(|all| seen >= all)
                }
            };
            rest = rest.get(end..).unwrap_or_default();
        }
        Ok(())
    };
    // (Packets begin with a byte that is 0; what is whole has a head that is not.)
    if own.first().is_some_and(|own| *own >= 0x40) {
        return packet(own);
    }
    packets(own, id, within, &mut packet)
}

/// A picture as its codec has it.
fn picture(own: &[u8], id: u32, within: Option<usize>, to: &mut Vec<u8>) -> Result<(), Error> {
    /// So many pieces can be told of, in a byte that has one less.
    const PIECES: usize = 256;
    let mut count = 0usize;
    pieces(own, id, within, &mut |_| {
        count = count.saturating_add(1);
        Ok(())
    })?;
    let count = count.min(PIECES);
    let Some(last) = count.checked_sub(1).and_then(|own| u8::try_from(own).ok()) else {
        return Ok(());
    };
    let more = own.len().saturating_add(PIECES.saturating_mul(8)).saturating_add(1);
    to.try_reserve(more).map_err(|_unavailable| Error::OutOfMemory)?;
    to.extend_from_slice(&[last]);
    let (mut number, mut at) = (0usize, 0u32);
    pieces(own, id, within, &mut |own| {
        if number < count {
            to.extend_from_slice(&1u32.to_le_bytes());
            to.extend_from_slice(&at.to_le_bytes());
            number = number.saturating_add(1);
            at = at.saturating_add(u32::try_from(own.len()).unwrap_or(u32::MAX));
        }
        Ok(())
    })?;
    let mut number = 0usize;
    pieces(own, id, within, &mut |own| {
        if number < count {
            to.extend_from_slice(own);
            number = number.saturating_add(1);
        }
        Ok(())
    })
}
