//! Ogg (RFC 3533): pages, each with a sum of its bytes, that hold the packets of one stream or pieces of them. A page says when its last packet
//! ends, and nothing how long each is: that is read from the packets' first bytes, as each codec has it.

use crate::line::{Line, One};
use crate::note::{About, Notes};
use crate::ogg_heads::{Codec, Known, comments};
use crate::{Error, Sample, Shown, Track, wide};

/// What a page begins with.
const MARK: &[u8; 4] = b"OggS";
/// Bytes of a page's head before its table.
const HEAD: usize = 27;
/// The most bytes of a page: its head, a table of 255, and 255 times as many; and the mark of the next.
pub(crate) const PAGE: usize = HEAD + 255 + 255 * 255 + MARK.len();
/// The most streams at a time.
const STREAMS: usize = 64;
/// The most bytes of a codec's first packets together. Vorbis has some 5,000, and covers can be in them.
const MOST_KEPT: usize = 1 << 24;
/// First bytes of a packet that tell how long it is.
pub(crate) const FIRST: usize = 16;
/// The bits of a page's flags: it goes on with a packet, it is a stream's first, and its last.
const GOES_ON: u8 = 1;
const BEGINS: u8 = 2;
const ENDS: u8 = 4;
/// A part of the file so small is not cut into smaller ones: it is read as fast as another place is found.
const SMALL: u64 = 1 << 17;
/// So much sound, as a part of a second, is read before the time that is looked for: decoders need some to begin with (Opus 80 ms).
const LEAD: i64 = 4;
/// How many places that look like a page are tried for the last one. Each can cost the sum of a whole page, and true ones have at most a few
/// others after them: those of the film's other streams that end no packet.
const TRIES: usize = 64;
/// The divisor of the sum of a page, without its highest bit.
const SUM: u32 = 0x04C1_1DB7;

/// What a byte that is pushed out of the sum leaves in it.
static LEFT: [u32; 256] = left();

const fn left() -> [u32; 256] {
    let mut all = [0; 256];
    let mut at = 0u32;
    let mut rest = all.as_mut_slice();
    while let Some((to, after)) = rest.split_first_mut() {
        let mut own = at.wrapping_shl(24);
        let mut bit = 0u32;
        while bit < 8 {
            let top = own.wrapping_shr(31);
            own = own.wrapping_shl(1) ^ SUM.wrapping_mul(top);
            bit = bit.wrapping_add(1);
        }
        *to = own;
        at = at.wrapping_add(1);
        rest = after;
    }
    all
}

/// The sum of these bytes, after others.
fn sum(before: u32, own: &[u8]) -> u32 {
    own.iter().fold(before, |sum, own| {
        let [high, a, b, c] = sum.to_be_bytes();
        let left = LEFT.get(usize::from(high ^ own)).copied().unwrap_or(0);
        u32::from_be_bytes([a, b, c, 0]) ^ left
    })
}

/// Whether a file begins like one of these.
pub(crate) fn is_one(bytes: &[u8]) -> bool {
    bytes.starts_with(MARK)
}

/// A page, whose bytes are all there.
#[derive(Clone, Copy)]
struct Page<'a> {
    flags: u8,
    /// When its last packet ends, in the units of its codec; -1 if none ends in it.
    until: i64,
    serial: u32,
    table: &'a [u8],
    body: &'a [u8],
    /// How far its body is from its beginning, and how many bytes it has in all.
    skip: usize,
    size: usize,
}

/// What there is of a page.
enum There<'a> {
    Page(Page<'a>),
    /// It is none.
    None,
    /// So many bytes are needed.
    Want(usize),
}

impl<'a> Page<'a> {
    /// Reads one without looking at its sum.
    fn read(bytes: &'a [u8]) -> There<'a> {
        let few = bytes.get(..5).unwrap_or(bytes);
        if !b"OggS\0".starts_with(few) {
            return There::None;
        }
        let Some((head, rest)) = bytes.split_first_chunk::<HEAD>() else {
            return There::Want(HEAD);
        };
        let &[_, _, _, _, _, flags, ref told @ .., count] = head;
        let (until, more) = told.split_first_chunk().unwrap_or((&[0; 8], &[]));
        let serial = more.first_chunk().copied().unwrap_or_default();
        let count = usize::from(count);
        let skip = HEAD.wrapping_add(count);
        let Some((table, body)) = rest.split_at_checked(count) else { return There::Want(skip) };
        let long = table.iter().fold(0usize, |all, own| all.wrapping_add((*own).into()));
        let size = skip.wrapping_add(long);
        let Some(body) = body.get(..long) else { return There::Want(size) };
        There::Page(Self {
            flags,
            until: i64::from_le_bytes(*until),
            serial: u32::from_le_bytes(serial),
            table,
            body,
            skip,
            size,
        })
    }

    /// Whether the page of these bytes is what it was.
    fn is_whole(bytes: &[u8]) -> bool {
        /// Where its sum lies, for which there are zeros while it is made.
        const AT: usize = 22;
        let Some((before, rest)) = bytes.split_at_checked(AT) else { return false };
        let Some((told, after)) = rest.split_first_chunk::<4>() else { return false };
        sum(sum(sum(0, before), &[0; 4]), after) == u32::from_le_bytes(*told)
    }

    /// The pieces of packets in it, with whether each is a packet's last.
    fn pieces(self) -> impl Iterator<Item = (&'a [u8], bool)> {
        let (mut table, mut body) = (self.table, self.body);
        std::iter::from_fn(move || {
            let mut long = 0usize;
            let mut is_last = false;
            if table.is_empty() {
                return None;
            }
            while let (false, Some((own, rest))) = (is_last, table.split_first()) {
                long = long.wrapping_add((*own).into());
                is_last = *own < 255;
                table = rest;
            }
            let (own, rest) = body.split_at_checked(long)?;
            body = rest;
            Some((own, is_last))
        })
    }
}

/// A packet that has begun, or one whose time is not known yet.
#[derive(Debug, Clone, Copy, Default)]
struct Packet {
    /// Where it begins, where its last piece ends, how many bytes it has, and how many of them are in its first page.
    at: u64,
    end: u64,
    size: usize,
    near: u32,
    first: [u8; FIRST],
    /// How long it is, in the units of its codec.
    long: u32,
    /// It is one of the codec's first, before any sound or picture.
    is_head: bool,
}

/// The samples of a track.
#[derive(Debug)]
struct Own {
    line: Line,
    /// The packets that go on in another page: their numbers, and how many bytes are in the first.
    crossing: Vec<(u32, u32)>,
    /// From which sample on another description is needed than the track's, by turns.
    forms: Vec<(u32, u32)>,
    serial: Vec<(u32, u32)>,
    /// When its last sample ends.
    end: i64,
}

/// A stream of packets.
#[derive(Debug)]
struct Stream {
    serial: u32,
    known: Known,
    /// The codec's first packets, one after the other, until all are there, and how long each is.
    kept: Vec<u8>,
    sizes: Vec<usize>,
    is_open: bool,
    track: Option<usize>,
    open: Option<Packet>,
    waiting: Vec<Packet>,
    /// When what comes next begins, as the pages count; and what is added to that to have the film's time.
    next: Option<i64>,
    zero: i64,
    is_ended: bool,
    /// It was begun in its middle: `zero` is known, and packets before the first that can be begun at are left out.
    is_late: bool,
}

/// A film of this kind, as far as it is known.
#[derive(Debug)]
pub(crate) struct Ogg {
    at: u64,
    own: Vec<Own>,
    streams: Vec<Stream>,
    pub(crate) skipped: usize,
    pub(crate) notes: Notes,
    room: usize,
    whole_room: usize,
    /// Bytes that were read twice, as what seemed to be a page was none.
    again: u64,
    /// The page before ended here.
    is_near: bool,
    /// A page was read that is no stream's first: another first one after it begins another part of the film.
    is_begun: bool,
    /// Where the part begins that is read, in nanoseconds; and what is taken off its times, if that is known.
    from: i64,
    late: Option<i64>,
    end: End,
    way: Option<Way>,
    /// Where the first page lies that has more than the codecs' first packets.
    first: Option<u64>,
}

/// What is known of the end of the file, whose last page tells how long the film is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Unread,
    /// It is wanted now, and then the bytes from here on.
    Wanted(u64),
    Read,
    /// Its last page is of a stream that the film begins with: it has one part, and times rise in it.
    OfOne,
}

/// The way to a time, by halves.
#[derive(Debug, Clone, Copy)]
struct Way {
    /// Which stream's times are gone by, and what is looked for, as its pages count: the last page that ends at this time or before.
    stream: usize,
    goal: i64,
    /// It lies between these; and where pages are looked for now, up to `high`.
    low: u64,
    high: u64,
    middle: u64,
    at: u64,
    /// The page at `low` says which picture is the last whole one by its end: that is looked for then, once.
    key: Option<i64>,
    is_second: bool,
}

/// A second in nanoseconds.
const SECOND: i64 = 1_000_000_000;

/// So many units of which `second.0 / second.1` are a second, in nanoseconds, or the other way round.
fn to_nano(own: i64, second: (u32, u32)) -> i64 {
    let all = i128::from(own).wrapping_mul(SECOND.into()).wrapping_mul(second.1.into());
    let own = all.checked_div(second.0.into()).unwrap_or(0);
    i64::try_from(own).unwrap_or(i64::MAX)
}

fn from_nano(own: i64, second: (u32, u32)) -> i64 {
    // (To the nearest, below 0 too.)
    let all = i128::from(own).wrapping_mul(second.0.into()).wrapping_mul(2);
    let by = i128::from(SECOND).wrapping_mul(second.1.into());
    let own = all.wrapping_add(by).checked_div_euclid(by.wrapping_mul(2)).unwrap_or(0);
    i64::try_from(own).unwrap_or(i64::MAX)
}

/// Room for one more, which is counted.
fn reserve<T>(all: &mut Vec<T>, room: &mut usize) -> Result<(), Error> {
    if all.len() < all.capacity() {
        return Ok(());
    }
    let more = all.len().max(8);
    *room = room.checked_sub(more.saturating_mul(size_of::<T>())).ok_or(Error::TooLarge)?;
    all.try_reserve_exact(more).map_err(|_unavailable| Error::OutOfMemory)
}

/// Of a list of numbers of samples, each with something that is so from it on, what is so of this one.
fn since(all: &[(u32, u32)], number: usize) -> Option<(u32, u32)> {
    let number = u32::try_from(number).ok()?;
    let after = all.partition_point(|own| own.0 <= number);
    all.get(after.checked_sub(1)?).copied()
}

impl Ogg {
    pub(crate) fn new(room: usize) -> Self {
        Self {
            at: 0,
            own: Vec::new(),
            streams: Vec::new(),
            skipped: 0,
            notes: Notes::default(),
            room,
            whole_room: room,
            again: 0,
            is_near: true,
            is_begun: false,
            from: 0,
            late: None,
            end: End::Unread,
            way: None,
            first: None,
        }
    }

    /// The same film from another place on, to be found: that of a time. `None` if there is no way to it but to read all before.
    pub(crate) fn near(
        &self,
        track: usize,
        time: i64,
        length: u64,
        tracks: &[Track],
    ) -> Option<(Self, (u64, usize))> {
        if self.end != End::OfOne {
            return None;
        }
        let second = tracks.get(track)?.second;
        let which = self.streams.iter().position(|own| own.track == Some(track))?;
        let stream = self.streams.get(which)?;
        let lead = if stream.known.codec == Codec::Theora {
            0
        } else {
            i64::from(second.0).checked_div(i64::from(second.1).saturating_mul(LEAD)).unwrap_or(0)
        };
        let goal = time.saturating_sub(stream.zero).saturating_sub(lead);
        let mut own = Self::new(self.whole_room);
        (own.end, own.is_begun, own.first) = (End::Read, true, self.first);
        own.streams.try_reserve_exact(self.streams.len()).ok()?;
        for stream in &self.streams {
            own.streams.push(Stream {
                serial: stream.serial,
                known: stream.known.again(),
                kept: Vec::new(),
                sizes: Vec::new(),
                is_open: true,
                track: stream.track,
                open: None,
                waiting: Vec::new(),
                next: None,
                zero: stream.zero,
                is_ended: false,
                is_late: true,
            });
        }
        own.own.try_reserve_exact(self.own.len()).ok()?;
        for all in &self.own {
            let mut serial = Vec::new();
            serial.try_reserve_exact(1).ok()?;
            serial.extend(all.serial.first().copied());
            let line = Line::new(0);
            own.own.push(Own { line, crossing: Vec::new(), forms: Vec::new(), serial, end: 0 });
        }
        let middle = length.wrapping_shr(1).max(self.first?);
        let way = Way {
            stream: which,
            goal,
            low: self.first?,
            high: length,
            middle,
            at: middle,
            key: None,
            is_second: false,
        };
        own.way = Some(way);
        let next = own.halve(way);
        Some((own, next))
    }

    /// Where to look next: the middle of what is left, or where the film is to be read from.
    fn halve(&mut self, way: Way) -> (u64, usize) {
        let left = way.high.saturating_sub(way.low);
        if left > SMALL {
            let middle = way.low.saturating_add(left.wrapping_shr(1));
            self.way = Some(Way { middle, at: middle, ..way });
            return (middle, PAGE);
        }
        if let Some(key) = way.key.filter(|_| !way.is_second) {
            // The last page that ends before that picture begins.
            let (goal, high) = (key.saturating_sub(1), way.low.saturating_add(1));
            let low = self.first.unwrap_or(0).min(way.low);
            return self.halve(Way { goal, low, high, key: None, is_second: true, ..way });
        }
        self.way = None;
        self.at = way.low;
        self.is_near = false;
        (way.low, PAGE)
    }

    /// Looks for a page that tells a time, from the middle on.
    fn seek(&mut self, mut way: Way, bytes: &[u8], length: u64) -> (u64, usize) {
        let mut used = 0usize;
        while let Some(own) = bytes.get(used..).filter(|own| !own.is_empty()) {
            let at = way.at.saturating_add(wide(used));
            if at >= way.high {
                break;
            }
            let page = match Page::read(own) {
                There::Page(page) if own.get(..page.size).is_some_and(Page::is_whole) => page,
                There::Want(size) if used > 0 && at.saturating_add(wide(size)) <= length => {
                    way.at = at;
                    self.way = Some(way);
                    return (at, PAGE);
                }
                There::Page(page) => {
                    let Some(more) = self.damaged(own, at, page.size, length) else {
                        way.at = at;
                        self.way = Some(way);
                        return (at, PAGE);
                    };
                    used = used.saturating_add(more);
                    continue;
                }
                There::Want(_) | There::None => {
                    used = used.saturating_add(Self::search(own));
                    continue;
                }
            };
            used = used.saturating_add(page.size);
            let stream = self.streams.get(way.stream).filter(|own| own.serial == page.serial);
            let until =
                stream.filter(|_| page.until >= 0).and_then(|own| own.known.time(page.until));
            let (Some(stream), Some(until)) = (stream, until) else { continue };
            if until <= way.goal {
                way.low = at;
                way.key = stream.known.key(page.until);
            } else {
                way.high = way.middle;
            }
            return self.halve(way);
        }
        let at = way.at.saturating_add(wide(used));
        if at >= way.high || at >= length {
            // None from the middle on.
            way.high = way.middle;
            return self.halve(way);
        }
        way.at = at;
        self.way = Some(way);
        (at, PAGE)
    }

    /// Reads the pages in these bytes, which are those from its place on. Returns which are wanted next, or `None` if there are no more.
    pub(crate) fn read(
        &mut self,
        (from, bytes): (u64, &[u8]),
        length: u64,
        range: usize,
        tracks: &mut Vec<Track>,
    ) -> Result<Option<(u64, usize)>, Error> {
        if let Some(way) = self.way {
            return Ok(Some(self.seek(way, bytes, length)));
        }
        if let End::Wanted(back) = self.end {
            self.end = End::Read;
            self.length(bytes, tracks);
            self.at = back;
            return Ok(Some((back, range)));
        }
        let mut rest =
            bytes.get(usize::try_from(self.at.saturating_sub(from)).unwrap_or(usize::MAX)..);
        while let Some(own) = rest.filter(|own| !own.is_empty()) {
            let used = match Page::read(own) {
                There::Page(page) => {
                    let whole = own.get(..page.size).unwrap_or(own);
                    if Page::is_whole(whole) {
                        self.is_near = true;
                        self.page(page, tracks)?;
                        page.size
                    } else {
                        let Some(used) = self.damaged(own, self.at, page.size, length) else {
                            return Ok(Some((self.at, range)));
                        };
                        used
                    }
                }
                There::Want(size) => {
                    if self.at.saturating_add(wide(size)) <= length {
                        return Ok(Some((self.at, size.max(range))));
                    }
                    if self.is_near {
                        self.ended();
                        return Err(Error::Truncated);
                    }
                    Self::search(own)
                }
                There::None => {
                    self.is_near = false;
                    Self::search(own)
                }
            };
            self.at = self.at.saturating_add(wide(used));
            rest = own.get(used..);
            if self.end == End::Unread && self.has_begun() {
                // (How long it is, is told by its last page.)
                self.end = End::Read;
                let last = length.saturating_sub(wide(PAGE));
                if last > self.at {
                    self.end = End::Wanted(self.at);
                    return Ok(Some((last, PAGE)));
                }
            }
        }
        if self.at >= length {
            self.ended();
            return Ok(None);
        }
        Ok(Some((self.at, range)))
    }

    /// Every stream has a time, so that whichever the last page is of tells how long that is.
    fn has_begun(&self) -> bool {
        let mut all = self.streams.iter().filter(|own| own.known.codec != Codec::Unknown);
        !self.streams.is_empty() && all.all(|own| own.next.is_some())
    }

    /// How far it is to where the next page can begin.
    fn search(own: &[u8]) -> usize {
        let next = own.windows(MARK.len()).skip(1).position(|own| own == MARK);
        // (Its first bytes may be there, and not all of its mark.)
        let last = own.len().saturating_sub(MARK.len().saturating_sub(1)).max(1);
        next.map_or(last, |own| own.saturating_add(1))
    }

    /// A page is not what it was: how far to go on. If one comes right after it, there; or to the next within it, as long as not
    /// too much is read again and again.
    /// `None` if what comes after it is not there yet, though the file has it.
    fn damaged(&mut self, own: &[u8], at: u64, size: usize, length: u64) -> Option<usize> {
        let after = size.saturating_add(MARK.len());
        if own.len() < after && at.saturating_add(wide(after)) <= length {
            return None;
        }
        self.is_near = false;
        if own.get(size..).is_some_and(|own| own.starts_with(MARK)) {
            return Some(size);
        }
        self.again = self.again.saturating_add(wide(size));
        let is_much = self.again > length.saturating_mul(4);
        Some(if is_much { size } else { Self::search(own) })
    }

    /// Reads from the last page how long the film is. (Of one made of several parts it does not say it.)
    fn length(&mut self, bytes: &[u8], tracks: &mut [Track]) {
        let mut end = bytes.len();
        for _ in 0..TRIES {
            let marks = bytes.get(..end).map(|own| own.windows(MARK.len()));
            let last = marks.and_then(|mut own| own.rposition(|own| own == MARK));
            let Some(at) = last else { return };
            end = at.saturating_add(MARK.len()).saturating_sub(1);
            let Some(own) = bytes.get(at..) else { return };
            let There::Page(page) = Page::read(own) else { continue };
            if page.until < 0 || !own.get(..page.size).is_some_and(Page::is_whole) {
                continue;
            }
            let Some(stream) = self.streams.iter().find(|own| own.serial == page.serial) else {
                return;
            };
            self.end = End::OfOne;
            let own = stream.track.and_then(|own| tracks.get_mut(own));
            let until = stream.known.time(page.until);
            if let (Some(track), Some(own)) = (own, stream.next.and(until)) {
                track.long = Some(own.saturating_add(stream.zero)).filter(|own| *own > 0);
            }
            return;
        }
    }

    /// No more comes: what waits for its time gets one.
    fn ended(&mut self) {
        for own in &mut self.streams {
            own.is_ended = true;
            own.open = None;
        }
    }

    /// A stream begins.
    fn starts(&mut self, page: Page<'_>, tracks: &[Track]) -> Result<(), Error> {
        if self.is_begun {
            // All streams of the part before are over.
            let ends =
                self.own.iter().zip(tracks).map(|(own, track)| to_nano(own.end, track.second));
            self.from = ends.fold(self.from, i64::max);
            self.late = None;
            self.is_begun = false;
            self.streams.clear();
        }
        let first = page.pieces().next().map_or(&[][..], |own| own.0);
        let known = Known::new(first);
        if known.codec == Codec::Unknown {
            // (One kind has nothing to be played: it says where the others are.)
            let is_index = first.starts_with(b"fishead\0");
            self.skipped = self.skipped.saturating_add(usize::from(!is_index));
        }
        if self.streams.len() >= STREAMS || self.streams.iter().any(|own| own.serial == page.serial)
        {
            return Ok(());
        }
        reserve(&mut self.streams, &mut self.room)?;
        self.streams.push(Stream {
            serial: page.serial,
            known,
            kept: Vec::new(),
            sizes: Vec::new(),
            is_open: false,
            track: None,
            open: None,
            waiting: Vec::new(),
            next: None,
            zero: 0,
            is_ended: false,
            is_late: false,
        });
        Ok(())
    }

    /// Takes a page.
    fn page(&mut self, page: Page<'_>, tracks: &mut Vec<Track>) -> Result<(), Error> {
        if page.flags & BEGINS != 0 {
            self.starts(page, tracks)?;
        } else {
            self.is_begun = true;
        }
        let Some(which) = self.streams.iter().position(|own| own.serial == page.serial) else {
            return Ok(());
        };
        let mut at = self.at.saturating_add(wide(page.skip));
        let mut is_first = true;
        for (piece, is_last) in page.pieces() {
            let end = at.saturating_add(wide(piece.len()));
            let goes_on = std::mem::take(&mut is_first) && page.flags & GOES_ON != 0;
            self.piece(which, (piece, (at, end)), (goes_on, is_last), tracks)?;
            at = end;
        }
        let Some(stream) = self.streams.get_mut(which) else { return Ok(()) };
        stream.is_ended |= page.flags & ENDS != 0;
        if page.until >= 0 {
            return self.time(which, page.until, tracks);
        }
        Ok(())
    }

    /// Takes a piece of a packet.
    fn piece(
        &mut self,
        which: usize,
        (own, (at, end)): (&[u8], (u64, u64)),
        (goes_on, is_last): (bool, bool),
        tracks: &mut Vec<Track>,
    ) -> Result<(), Error> {
        let Some(stream) = self.streams.get_mut(which) else { return Ok(()) };
        if stream.known.codec == Codec::Unknown {
            return Ok(());
        }
        // (If what it goes on with was lost, it is of no use. And what did not go on is lost.)
        let open = stream.open.take();
        let mut packet = match (goes_on, open) {
            (true, None) => return Ok(()),
            (true, Some(own)) => own,
            (false, _) => {
                let near = u32::try_from(own.len()).unwrap_or(0);
                Packet { at, near, ..Packet::default() }
            }
        };
        let firsts = packet.first.iter_mut().skip(packet.size);
        for (to, own) in firsts.zip(own) {
            *to = *own;
        }
        let begins = packet.size == 0;
        packet.size = packet.size.saturating_add(own.len());
        packet.end = end;
        if begins {
            packet.is_head =
                !stream.is_open && stream.known.is_head(&packet.first, stream.sizes.len());
        }
        let is_head = packet.is_head;
        if is_head {
            let room = MOST_KEPT.min(self.room).checked_sub(stream.kept.len());
            if begins {
                stream.sizes.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
                stream.sizes.push(0);
            }
            if room.is_some_and(|room| own.len() <= room) {
                stream.kept.try_reserve(own.len()).map_err(|_unavailable| Error::OutOfMemory)?;
                stream.kept.extend_from_slice(own);
                if let Some(last) = stream.sizes.last_mut() {
                    *last = packet.size;
                }
            }
        }
        if !is_last {
            stream.open = Some(packet);
            return Ok(());
        }
        if is_head {
            if stream.known.is_done(stream.sizes.len()) {
                self.open(which, tracks)?;
            }
            return Ok(());
        }
        if !stream.is_open {
            self.open(which, tracks)?;
        }
        let Some(stream) = self.streams.get_mut(which).filter(|own| own.track.is_some()) else {
            return Ok(());
        };
        // (Of sound an empty one is none; of pictures it is one that is shown again.)
        if packet.size == 0 && stream.known.codec != Codec::Theora {
            return Ok(());
        }
        let first = packet.first;
        self.first.get_or_insert(self.at);
        packet.long = stream.known.long(first.get(..packet.size).unwrap_or(&first));
        reserve(&mut stream.waiting, &mut self.room)?;
        stream.waiting.push(packet);
        Ok(())
    }

    /// The first packets of a stream are there: it becomes a track, or goes on with one.
    fn open(&mut self, which: usize, tracks: &mut Vec<Track>) -> Result<(), Error> {
        let Some(stream) = self.streams.get_mut(which) else { return Ok(()) };
        stream.is_open = true;
        let kept = std::mem::take(&mut stream.kept);
        let sizes = std::mem::take(&mut stream.sizes);
        let Some(mut track) = stream.known.track(&kept, &sizes)? else {
            stream.known.codec = Codec::Unknown;
            self.skipped = self.skipped.saturating_add(1);
            return Ok(());
        };
        track.id = stream.serial;
        let serial = stream.serial;
        let taken = |own: usize| self.streams.iter().any(|stream| stream.track == Some(own));
        // One of the same kind that no other stream of this part goes on with.
        let same = |(at, own): &(usize, &Track)| {
            own.codec == track.codec && own.second == track.second && !taken(*at)
        };
        let before = (0..tracks.len()).zip(&*tracks).find(same).map(|own| own.0);
        let number = before.unwrap_or(tracks.len());
        if number >= STREAMS {
            self.skipped = self.skipped.saturating_add(1);
            return Ok(());
        }
        // (What is said of the whole is mostly said in its only stream, or its first.)
        let about = if number == 0 { About::Film } else { About::Track(number) };
        if before.is_none() {
            comments(&mut self.notes, about, stream_comments(&kept, &sizes, track.codec))?;
        }
        if let Some(own) = self.own.get_mut(number) {
            let Some(known) = tracks.get(number) else { return Ok(()) };
            let first = u32::try_from(own.line.count()).unwrap_or(u32::MAX);
            let last = own.forms.last().map_or(0, |own| own.1);
            let form = if known.setup == track.setup { 0 } else { last.saturating_add(1) };
            for (all, value) in [(&mut own.forms, form), (&mut own.serial, serial)] {
                reserve(all, &mut self.room)?;
                all.push((first, value));
            }
        } else {
            let mut own = Own {
                line: Line::new(0),
                crossing: Vec::new(),
                forms: Vec::new(),
                serial: Vec::new(),
                end: 0,
            };
            reserve(&mut own.serial, &mut self.room)?;
            own.serial.push((0, serial));
            track.is_default = tracks.iter().all(|own| own.kind != track.kind);
            self.room = self.room.checked_sub(track.setup.len()).ok_or(Error::TooLarge)?;
            reserve(&mut self.own, &mut self.room)?;
            self.own.push(own);
            tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            tracks.push(track);
        }
        if let Some(stream) = self.streams.get_mut(which) {
            stream.track = Some(number);
        }
        Ok(())
    }

    /// The packets that end up to here end then.
    fn time(&mut self, which: usize, until: i64, tracks: &mut [Track]) -> Result<(), Error> {
        let Some(stream) = self.streams.get_mut(which) else { return Ok(()) };
        let Some(number) = stream.track else { return Ok(()) };
        let (Some(track), Some(own)) = (tracks.get_mut(number), self.own.get_mut(number)) else {
            return Ok(());
        };
        let Some(until) = stream.known.time(until) else { return Ok(()) };
        if stream.waiting.is_empty() {
            return Ok(());
        }
        let long = stream.waiting.iter().fold(0i64, |all, own| all.saturating_add(own.long.into()));
        let counted = until.saturating_sub(long);
        let mut start = if let Some(next) = stream.next {
            // (The last page can end sooner than its packets do. Else what is told is right: something was lost.)
            if stream.is_ended && counted < next {
                next
            } else {
                counted.max(next.saturating_sub(long))
            }
        } else {
            // (If it is all there is, its end is cut off, and not its beginning.)
            let start = if stream.is_ended && !stream.is_late { counted.max(0) } else { counted };
            let first = to_nano(start, track.second);
            // A part that was taken out of a broadcast begins where that was. Others do at 0, or nearly so.
            if !stream.is_late {
                let late = *self.late.get_or_insert(if first >= SECOND { first } else { 0 });
                stream.zero = from_nano(self.from.saturating_sub(late), track.second)
                    .saturating_sub(stream.known.before.into());
            }
            start
        };
        stream.next = Some(until);
        if stream.is_ended {
            track.ends = Some(until.saturating_add(stream.zero));
        } else {
            track.ends = None;
        }
        own.end = until.saturating_add(stream.zero);
        for packet in stream.waiting.drain(..) {
            let shown = start.saturating_add(stream.zero);
            start = start.saturating_add(packet.long.into());
            let Ok(size) = u32::try_from(packet.end.saturating_sub(packet.at)) else { continue };
            let count = own.line.count();
            if usize::try_from(packet.near).unwrap_or(usize::MAX) < packet.size {
                reserve(&mut own.crossing, &mut self.room)?;
                own.crossing.push((u32::try_from(count).unwrap_or(u32::MAX), packet.near));
            }
            let begins = stream.known.begins(packet.first, packet.size);
            if stream.is_late && !begins && count == 0 {
                continue;
            }
            let one = One { at: packet.at, size, shown, long: packet.long, begins };
            own.line.push(one, &mut self.room)?;
        }
        Ok(())
    }

    pub(crate) fn count(&self, track: usize) -> usize {
        self.own.get(track).map_or(0, |own| own.line.count())
    }

    pub(crate) fn sample(&self, track: usize, number: usize, is_whole: bool) -> Option<Sample> {
        let all = self.own.get(track)?;
        let own = all.line.get(number)?;
        let until = all.line.until(own, is_whole);
        let form = since(&all.forms, number).map_or(0, |own| own.1);
        let One { at, size, shown, begins, .. } = own;
        let form = usize::try_from(form).unwrap_or(usize::MAX);
        Some(Sample { at, size, form, shown, until, begins: Some(begins) })
    }

    pub(crate) fn begin(&self, track: usize, number: usize) -> Option<usize> {
        self.own.get(track)?.line.begin(number)
    }

    pub(crate) fn at(&self, track: usize, time: i64, is_whole: bool) -> Shown {
        // (While the way is looked for, nothing is known.)
        if self.way.is_some() && !is_whole {
            return Shown::NotYet;
        }
        self.own.get(track).map_or(Shown::Nothing, |own| own.line.at(time, is_whole))
    }

    /// Puts the pieces of a packet together.
    pub(crate) fn unpack(
        &self,
        (track, number): (usize, usize),
        bytes: &[u8],
        to: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let none = Error::Invalid("no such sample");
        let own = self.own.get(track).ok_or(none)?;
        let one = own.line.get(number).ok_or(none)?;
        let serial = since(&own.serial, number).map_or(0, |own| own.1);
        let size = usize::try_from(one.size).unwrap_or(usize::MAX);
        let is_cut = bytes.len() < size;
        let bytes = bytes.get(..size).unwrap_or(bytes);
        to.try_reserve(bytes.len()).map_err(|_unavailable| Error::OutOfMemory)?;
        let near = since(&own.crossing, number).filter(|own| usize::try_from(own.0) == Ok(number));
        let near = near.and_then(|own| usize::try_from(own.1).ok()).unwrap_or(bytes.len());
        let (own, mut rest) = bytes.split_at_checked(near).unwrap_or((bytes, &[]));
        to.extend_from_slice(own);
        while !rest.is_empty() {
            // (The last page goes on after it.)
            let head = rest.get(..HEAD.min(rest.len())).unwrap_or_default();
            let count = head.get(HEAD.wrapping_sub(1)).copied().map_or(0, usize::from);
            let skip = HEAD.saturating_add(count);
            let (Some(told), true) = (head.get(14..18), head.starts_with(MARK)) else {
                return Err(if is_cut { Error::Truncated } else { Error::Invalid("no page") });
            };
            let table = rest.get(HEAD..skip).unwrap_or_default();
            let body = rest.get(skip..).unwrap_or_default();
            let long = |table: &[u8]| {
                table.iter().fold(0usize, |all, own| all.wrapping_add((*own).into()))
            };
            if *told == serial.to_le_bytes() {
                let end = table
                    .iter()
                    .position(|own| *own < 255)
                    .map_or(count, |own| own.wrapping_add(1));
                let long = long(table.get(..end).unwrap_or(table));
                to.extend_from_slice(body.get(..long).unwrap_or(body));
            }
            rest = body.get(long(table)..).unwrap_or_default();
        }
        if is_cut { Err(Error::Truncated) } else { Ok(()) }
    }
}

/// The packet with a stream's comments, and how it is stored: all have the second one for it.
fn stream_comments<'a>(kept: &'a [u8], sizes: &[usize], codec: [u8; 4]) -> &'a [u8] {
    let first = sizes.first().copied().unwrap_or(0);
    let own = kept.get(first..).unwrap_or_default();
    let own = own.get(..sizes.get(1).copied().unwrap_or(0)).unwrap_or(own);
    let skip = match &codec {
        b"vorb" | b"theo" => 7,
        b"Opus" => 8,
        b"fLaC" => 4,
        _ => 0,
    };
    own.get(skip..).unwrap_or_default()
}
