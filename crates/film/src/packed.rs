//! The index of a film in packets: which nothing in the file has, so that all of it is read once.

use crate::coded::Units;
use crate::entry::put;
use crate::names::PRIVATE;
use crate::older::What;
use crate::packets::{Form, Named, Next, PUT_TOGETHER, Piece, Stream, Taker, Walk};
use crate::pictures::{Found, HALF_SECOND, Own, Scan, Sequence, Turn};
use crate::{Container, Error, Kind, Sample, Shown, Track, distance};

/// Units of time in a second.
const SECOND: u32 = 90_000;
/// After so many of them times begin again.
const ROUND: i64 = 1 << 33;
/// Further ahead a time does not go on from the last, but begins another count: a minute, as still pictures are shown for
/// some seconds.
const FAR: i64 = 60 * 90_000;
/// Pictures that take less than one part in so many of the time that a stream says are not of the same count of times.
const MOST: i64 = 8;
/// Pieces of a DVD's subtitle have times that are nearer to each other than this: half a second, which no subtitle is shorter than.
const SAME: i64 = 45_000;
/// Pictures, whose codec nothing tells but they themselves.
const PICTURES: [u8; 4] = *b"????";
/// H.264 with its parameters among its pictures.
const AVC: [u8; 4] = *b"avc3";
/// The kind of a stream of HEVC, as lists of streams have it (ISO/IEC 13818-1, table 2-34).
const HEVC: u8 = 0x24;
/// Kinds of streams of pictures that nothing here reads, from the same list: JPEG 2000, VVC, EVC, and the Chinese standards AVS 1 to 3; and Dirac, which has a
/// number of its own.
const STRANGE: [u8; 7] = [0x21, 0x33, 0x35, 0x42, 0xD1, 0xD2, 0xD4];
/// The most streams that are looked at.
const LINES: usize = 64;
/// After so many samples of sound, some seconds of it, no picture is waited for to tell when the film begins.
const SOUNDS: usize = 256;
/// The most pictures between two that others are made of: more are of no sense, and wait for the index.
const GROUP: usize = 1 << 12;

/// How the times of a programme are to be understood.
#[derive(Debug, Default)]
struct Clock {
    program: u16,
    has_pictures: bool,
    /// What is added to a time as it is written, now and before that was changed last.
    more: [i64; 2],
    /// When the film begins; and whether that is of pictures whose time nothing has told yet.
    begins: Option<i64>,
    is_guess: bool,
    /// The last time that any of its streams told.
    about: Option<i64>,
}

impl Clock {
    /// What a written time is, as near to `about` as it can be: with what is added now, or before.
    fn time(&self, which: usize, written: i64, about: i64) -> i64 {
        let own = written.saturating_add(self.more.get(which).copied().unwrap_or(0));
        let half = ROUND.wrapping_div(2);
        let rounds = about.saturating_sub(own).saturating_add(half).div_euclid(ROUND);
        own.saturating_add(rounds.saturating_mul(ROUND))
    }

    /// The first time of a stream: near those of the others.
    fn first(&self, written: i64) -> i64 {
        self.time(0, written, self.about.unwrap_or(written))
    }

    /// The same for another place in the file, of which it is only known that it comes later. (Times are told apart up to 26 hours after
    /// the film's beginning; and sound can be some seconds before it.)
    fn again(&self, is_first: bool) -> Self {
        let middle = ROUND.wrapping_div(2).saturating_sub(FAR);
        let about = self.begins.map(|own| own.saturating_add(middle));
        Self {
            program: self.program,
            has_pictures: self.has_pictures,
            more: if is_first { [0, 0] } else { self.more },
            begins: self.begins,
            is_guess: false,
            about: about.filter(|_| !is_first),
        }
    }

    /// From here on this written time is that one.
    fn set(&mut self, written: i64, time: i64) {
        self.more = [time.saturating_sub(written), self.more[0]];
    }
}

/// How subtitles that are pictures are told apart: one can lie in many pieces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gather {
    /// Discs of high definition: each piece has a kind; one of them begins a set, and one ends it.
    Sets,
    /// DVDs: the first two bytes say how many it has.
    Sized,
    /// Broadcasts: each piece is a sample.
    Each,
}

impl Gather {
    /// The kind of piece that ends a set.
    const END: u8 = 0x80;
    /// Where in the first piece of a set it says whether it needs others before it, in the first two bits: 0 if so.
    const STATE: usize = 10;

    /// How many bytes of a piece are looked at, at the most: of a broadcast's these are its head of two, a segment that says how large the whole
    /// picture is, of 19 at the most, and one of a page, as far as it says whether it begins anew.
    const FIRST: usize = 29;

    /// Whether a page of a broadcast's subtitles begins anew, or is told again (ETSI EN 300 743, 7.2.0.1 and 7.2.2).
    fn begins_page(own: &[u8]) -> bool {
        let mut rest = own.strip_prefix(&[0x20, 0]).unwrap_or(own);
        while let Some((&[0x0F, kind, _, _, a, b], after)) = rest.split_first_chunk() {
            if kind == 0x10 {
                return after.get(1).is_some_and(|own| own & 0x0C != 0);
            }
            rest = after.get(usize::from(u16::from_be_bytes([a, b]))..).unwrap_or_default();
        }
        false
    }

    const fn of(codec: [u8; 4]) -> Option<Self> {
        match &codec {
            b"pgs " => Some(Self::Sets),
            b"mp4s" => Some(Self::Sized),
            b"dvbs" => Some(Self::Each),
            _ => None,
        }
    }
}

/// A piece of subtitles that has begun, while it is not known yet what it is.
#[derive(Debug, Clone, Copy)]
struct Begun {
    piece: Piece,
    /// How many bytes it has so far, and where they end in the file.
    long: u64,
    end: u64,
    /// The first of them, and how many were read.
    first: [u8; Gather::FIRST],
    count: usize,
}

impl Begun {
    fn new(piece: Piece) -> Self {
        let end = piece.at.saturating_add(piece.size);
        Self { piece, long: piece.size, end, first: [0; Gather::FIRST], count: 0 }
    }

    /// Reads its bytes, or some. Returns whether they are enough to tell what it is.
    fn read(&mut self, way: Gather, own: &[u8]) -> bool {
        for (to, own) in self.first.iter_mut().skip(self.count).zip(own) {
            *to = *own;
            self.count = self.count.saturating_add(1);
        }
        let needed = match way {
            Gather::Sized => 2,
            Gather::Each => self
                .first
                .len()
                .min(usize::try_from(self.piece.whole.unwrap_or(u64::MAX)).unwrap_or(usize::MAX)),
            Gather::Sets if self.first[0] == PUT_TOGETHER => Gather::STATE.saturating_add(1),
            Gather::Sets => 1,
        };
        self.count >= needed
    }

    /// The first of its bytes, as far as there are any.
    fn first(&self) -> &[u8] {
        self.first.get(..self.count).unwrap_or_default()
    }
}

/// How far a line has come that began anywhere in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Landing {
    /// It waits for a picture that decoding can begin with, and that has a time.
    Key,
    /// It has that one. Those that are shown before it, but come after it, may be made of one that is not here.
    Next,
    /// The same, where numbers tell: those before this one.
    From(i64),
    /// All that comes can be decoded.
    #[default]
    Done,
}

/// What looks for the pictures of a stream. Where nothing says which of the two it is, both do, and the first that finds one is right:
/// neither finds any in what is the other's.
#[derive(Debug, Default)]
struct Seeker {
    codec: [u8; 4],
    mpeg: Option<Scan>,
    coded: Option<Units>,
    /// How many bytes were counted of what the latter holds.
    held: usize,
}

impl Seeker {
    fn new(codec: [u8; 4]) -> Self {
        Self {
            codec,
            mpeg: What::of(if codec == PICTURES { *b"mpgv" } else { codec }).map(Scan::new),
            coded: Units::new(if codec == PICTURES { AVC } else { codec }),
            held: 0,
        }
    }

    /// It cannot find any picture, whatever comes.
    fn is_blind(&self) -> bool {
        self.mpeg.is_none() && self.coded.is_none()
    }

    /// For another place of the stream, or its beginning.
    fn again(&self, sequence: Option<Sequence>, is_first: bool) -> Result<Self, Error> {
        let what = What::of(self.codec).unwrap_or_default();
        let scan = || if is_first { Scan::new(what) } else { Scan::within(what, sequence) };
        let codec = if self.codec == PICTURES { AVC } else { self.codec };
        let units =
            |own: &Units| if is_first { Ok(Units::new(codec)) } else { own.again().map(Some) };
        Ok(Self {
            codec: self.codec,
            mpeg: self.mpeg.as_ref().map(|_| scan()),
            coded: self.coded.as_ref().map(units).transpose()?.flatten(),
            held: 0,
        })
    }

    fn piece(&mut self, own: Piece) {
        if let Some(scan) = &mut self.mpeg {
            scan.piece(own);
        }
        if let Some(units) = &mut self.coded {
            units.piece(own);
        }
    }

    /// How many bytes more it holds than when this was asked last.
    fn more(&mut self) -> usize {
        let held = self.coded.as_ref().map_or(0, Units::held);
        held.saturating_sub(std::mem::replace(&mut self.held, held))
    }

    /// Reads bytes, or that there are no more; and tells of the pictures that end there.
    fn read(
        &mut self,
        bytes: Option<&[u8]>,
        found: &mut impl FnMut(Found, Sequence) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut rest = bytes;
        // (One byte after the other: else it would depend on how many come at once which of them is first.)
        while let (Some((own, after)), true) =
            (rest.and_then(<[u8]>::split_first), self.mpeg.is_some() && self.coded.is_some())
        {
            self.read_all(Some(std::slice::from_ref(own)), found)?;
            rest = Some(after);
        }
        self.read_all(rest, found)
    }

    /// The same, by each that still looks.
    fn read_all(
        &mut self,
        bytes: Option<&[u8]>,
        found: &mut impl FnMut(Found, Sequence) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let has = std::cell::Cell::new(false);
        let mut noted = |own: Found, sequence: Sequence| {
            has.set(true);
            found(own, sequence)
        };
        if let Some(scan) = &mut self.mpeg {
            match bytes {
                Some(bytes) => scan.bytes(bytes, &mut noted)?,
                None => scan.end(&mut noted)?,
            }
            if has.get() {
                self.coded = None;
            }
        }
        if let Some(units) = &mut self.coded {
            match bytes {
                Some(bytes) => units.bytes(bytes, &mut noted)?,
                None => units.end(&mut noted)?,
            }
            if has.get() {
                self.mpeg = None;
            }
        }
        Ok(())
    }
}

/// The samples of a stream.
#[derive(Debug, Default)]
struct Line {
    stream: Stream,
    clock: usize,
    codec: [u8; 4],
    language: Option<[u8; 3]>,
    /// Of a broadcast's subtitles: the numbers of their pages.
    pages: Option<[u8; 4]>,
    /// What looks for pictures, if it is of pictures.
    scan: Option<Seeker>,
    landing: Landing,
    /// What the header before the first picture says; and whether there is a track for this.
    sequence: Option<Sequence>,
    is_found: bool,
    all: Vec<Own>,
    /// Of pictures: their numbers in the order in which they are shown, and how many of the first of these are in `all`.
    order: Vec<u32>,
    ready: usize,
    /// The numbers of those at which one can begin.
    keys: Vec<u32>,
    /// The last pictures: the time of the first is not known yet.
    group: Vec<Found>,
    /// Of sound and subtitles: the sample that is being read.
    open: Option<Own>,
    /// Of subtitles: how they lie, the piece that has begun if it is not known what it is, and how many bytes the open one has to have.
    gather: Option<Gather>,
    begun: Option<Begun>,
    needed: u32,
    /// A time that is known, and how many fields' time went by since, and how long those are.
    known: Option<i64>,
    /// Nothing has told a time yet: they are counted from 0.
    is_guess: bool,
    since: u64,
    rate: (u32, u32),
    /// How long so many fields took, where that is not as the rate says; and how many pictures were shown since the last time that was
    /// told.
    pace: Option<(i64, u64)>,
    untold: usize,
    /// When the last sample is shown, and how long the one before was.
    last: Option<i64>,
    step: i64,
}

/// A film in packets.
#[derive(Debug, Default)]
pub(crate) struct Packed {
    form: Form,
    /// Where the first packet is.
    pub(crate) first: u64,
    walk: Walk,
    lines: Vec<Line>,
    clocks: Vec<Clock>,
    /// Which line each track is; those that were not told of yet; and whether there is one of pictures, and of sound.
    tracks: Vec<usize>,
    found: Vec<Track>,
    has: (bool, bool),
    /// Bytes that the index may still take.
    room: usize,
    whole_room: usize,
    /// The file is read.
    is_whole: bool,
    pub(crate) skipped: usize,
    /// The streams that were skipped, as lists come again and again.
    others: Vec<Stream>,
}

/// Makes room for one more, where that is within `room`.
pub(crate) fn reserve<T>(all: &mut Vec<T>, room: &mut usize) -> Result<(), Error> {
    if all.len() == all.capacity() {
        let more = all.len().max(16);
        let bytes = more.saturating_mul(size_of::<T>());
        *room = room.checked_sub(bytes).ok_or(Error::TooLarge)?;
        all.try_reserve_exact(more).map_err(|_unavailable| Error::OutOfMemory)?;
    }
    Ok(())
}

fn number(own: usize) -> u32 {
    u32::try_from(own).unwrap_or(u32::MAX)
}

fn place(own: u32) -> usize {
    usize::try_from(own).unwrap_or(usize::MAX)
}

impl Line {
    /// The time that comes after all that is known.
    fn expected(&self) -> i64 {
        if let Some((ticks, fields)) = self.pace {
            let ticks = i128::from(ticks).saturating_mul(self.since.into());
            let ticks = ticks.checked_div(fields.into()).unwrap_or(0);
            let ticks = i64::try_from(ticks).unwrap_or(i64::MAX);
            return self.known.unwrap_or(0).saturating_add(ticks);
        }
        let (by, over) = self.rate;
        let ticks = u128::from(self.since)
            .saturating_mul(u128::from(HALF_SECOND).saturating_mul(over.into()))
            .checked_div(by.into())
            .unwrap_or(0);
        self.known.unwrap_or(0).saturating_add(i64::try_from(ticks).unwrap_or(i64::MAX))
    }

    /// A time is told at last: all that were counted from 0 are so much later.
    fn shift(&mut self, by: i64, clock: &mut Clock) {
        for own in self.all.iter_mut().chain(self.group.iter_mut().map(|own| &mut own.own)) {
            own.shown = own.shown.saturating_add(by);
        }
        let later = |own: Option<i64>| own.map(|own| own.saturating_add(by));
        (self.known, self.last, self.is_guess) = (later(self.known), later(self.last), false);
        if std::mem::replace(&mut clock.is_guess, false) {
            clock.begins = later(clock.begins);
        }
    }

    /// A time is told, and another was expected: if pictures without a time were shown since the last one, it is not so that they take as
    /// long as the stream says, and they are put between the two in equal parts. Not if it is so far off that the film goes on elsewhere.
    fn spread(&mut self, time: i64, expected: i64) {
        let Some(known) = self.known.filter(|_| self.untold > 1) else { return };
        let (span, usual) = (time.saturating_sub(known), expected.saturating_sub(known));
        let off = i64::try_from(self.untold).unwrap_or(i64::MAX);
        // (A tick more or less for each is how times are rounded.)
        let is_near = span >= usual.wrapping_div(MOST) && span <= usual.saturating_mul(2);
        if !is_near
            || span.abs_diff(usual) <= off.unsigned_abs()
            || span <= off.saturating_mul(MOST)
        {
            return;
        }
        let from = self.order.len().saturating_sub(self.untold).saturating_add(1);
        for which in self.order.get(from..).unwrap_or_default() {
            let which = place(*which);
            let own = match which.checked_sub(self.all.len()) {
                None => self.all.get_mut(which),
                Some(which) => self.group.get_mut(which).map(|own| &mut own.own),
            };
            if let Some(own) = own {
                let into = i128::from(own.shown.saturating_sub(known));
                let into = into.saturating_mul(span.into()).checked_div(usual.into()).unwrap_or(0);
                own.shown = known.saturating_add(i64::try_from(into).unwrap_or(0));
                self.last = Some(own.shown);
            }
        }
        self.pace = Some((span, self.since));
    }

    /// The next picture that is shown is this one of the group: gives it its time.
    fn show(&mut self, which: usize, clock: &mut Clock, room: &mut usize) -> Result<(), Error> {
        let Some(&own) = self.group.get(which) else { return Ok(()) };
        if self.known.is_none() {
            (self.known, self.is_guess, self.rate) = (Some(0), true, own.rate);
        }
        let written = own.time.and_then(|own| i64::try_from(own).ok());
        if let Some(written) = written.filter(|_| self.is_guess) {
            // (The first time that is told says when all was that came before it.)
            self.shift(clock.first(written).saturating_sub(self.expected()), clock);
        }
        let expected = self.expected();
        if self.rate != own.rate {
            (self.known, self.since, self.rate) = (Some(expected), 0, own.rate);
        }
        if let Some(written) = written {
            let time = clock.time(0, written, expected);
            self.spread(time, expected);
            let is_on =
                self.last.is_none_or(|last| time > last) && time.saturating_sub(expected) <= FAR;
            if !is_on {
                clock.set(written, expected);
            }
            let time = if is_on { time } else { expected };
            (self.known, self.since, clock.about) = (Some(time), 0, Some(time));
            self.untold = 0;
        }
        let least = self.last.map_or(i64::MIN, |last| last.saturating_add(1));
        let shown = self.expected().max(least);
        self.last = Some(shown);
        if clock.begins.is_none() {
            (clock.begins, clock.is_guess) = (self.last, self.is_guess);
        }
        self.since = self.since.saturating_add(own.fields.into());
        self.untold = self.untold.saturating_add(1);
        if let Some(own) = self.group.get_mut(which) {
            (own.own.shown, own.is_timed) = (shown, true);
        }
        reserve(&mut self.order, room)?;
        self.order.push(number(self.all.len().saturating_add(which)));
        Ok(())
    }

    /// Moves the first pictures of the group to the others, whose times are known: up to one that has none.
    fn settle(&mut self, room: &mut usize) -> Result<(), Error> {
        let mut count = 0usize;
        for own in self.group.iter().take_while(|own| own.is_timed) {
            if own.own.begins {
                reserve(&mut self.keys, room)?;
                self.keys.push(number(self.all.len()));
            }
            reserve(&mut self.all, room)?;
            self.all.push(own.own);
            count = count.saturating_add(1);
        }
        self.group.retain(|_| {
            let is_left = count == 0;
            count = count.saturating_sub(1);
            is_left
        });
        let is_here = |own: &&u32| place(**own) < self.all.len();
        while self.order.get(self.ready).as_ref().is_some_and(is_here) {
            self.ready = self.ready.saturating_add(1);
        }
        Ok(())
    }

    /// Gives the pictures of the last group their times: first those that follow, and then the one they are made of. Where numbers tell
    /// the order, all of them by those.
    fn close_group(&mut self, clock: &mut Clock, room: &mut usize) -> Result<(), Error> {
        while self.show_least(clock, room)? {}
        for which in (1..self.group.len()).chain([0]) {
            if self.group.get(which).is_some_and(|own| !own.is_timed) {
                self.show(which, clock, room)?;
            }
        }
        self.settle(room)
    }

    /// Shows the one with the least number of those that wait. Returns whether there was one.
    fn show_least(&mut self, clock: &mut Clock, room: &mut usize) -> Result<bool, Error> {
        let waiting = (0..usize::MAX).zip(&self.group).filter_map(|(which, own)| match own.turn {
            Turn::Told { turn, .. } if !own.is_timed => Some((turn, which)),
            Turn::Told { .. } | Turn::Anchor | Turn::Within => None,
        });
        let Some((_, which)) = waiting.min() else { return Ok(false) };
        self.show(which, clock, room)?;
        Ok(true)
    }

    /// One more picture.
    fn found(&mut self, own: Found, clock: &mut Clock, room: &mut usize) -> Result<(), Error> {
        let is_key = own.own.begins && own.time.is_some();
        self.landing = match (self.landing, own.turn) {
            (Landing::Key, Turn::Told { turn, .. }) if is_key => Landing::From(turn),
            (Landing::Key, Turn::Anchor | Turn::Within) if is_key => Landing::Next,
            (Landing::Next, Turn::Anchor) | (Landing::Done, _) => Landing::Done,
            (Landing::From(first), Turn::Told { turn, .. }) if turn > first => self.landing,
            (Landing::Key | Landing::Next | Landing::From(_), _) => return Ok(()),
        };
        let is_group = matches!(own.turn, Turn::Anchor) || self.group.is_empty();
        if is_group && !matches!(own.turn, Turn::Told { .. }) || self.group.len() >= GROUP {
            self.close_group(clock, room)?;
        }
        self.group.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
        self.group.push(own);
        if let Turn::Told { late, .. } = own.turn {
            let mut waiting = 0usize;
            for own in &self.group {
                waiting = waiting.saturating_add(usize::from(!own.is_timed));
            }
            for _ in late..waiting {
                self.show_least(clock, room)?;
            }
            self.settle(room)?;
        }
        Ok(())
    }

    /// The sound that is being read ends.
    fn close_sound(&mut self, clock: &mut Clock, room: &mut usize) -> Result<(), Error> {
        let Some(own) = self.open.take() else { return Ok(()) };
        reserve(&mut self.all, room)?;
        self.all.push(own);
        if !clock.has_pictures && self.all.len() >= SOUNDS {
            clock.begins = clock.begins.or(self.all.first().map(|own| own.shown));
        }
        Ok(())
    }

    /// The sound that is read has so many bytes more, which end there in the file.
    fn lengthen(&mut self, size: u64, end: u64) {
        if let Some(open) = &mut self.open {
            open.long = open.long.saturating_add(u32::try_from(size).unwrap_or(u32::MAX));
            open.span = u32::try_from(end.saturating_sub(open.at)).unwrap_or(u32::MAX);
        }
    }

    /// A piece of sound begins.
    fn sound(&mut self, own: Piece, clock: &mut Clock) {
        let last = self.last;
        let expected = last.unwrap_or(0).saturating_add(self.step);
        let mut shown = last.unwrap_or(0);
        if let Some(written) = own.time.and_then(|own| i64::try_from(own).ok()) {
            let is_near = |time: i64| time.abs_diff(expected) <= FAR.unsigned_abs();
            let times = [0, 1].map(|which| clock.time(which, written, expected));
            shown = match (last, times) {
                (None, _) => clock.first(written),
                // (Where time jumps, sound and pictures do not do so at one place.)
                (_, [now, before]) if is_near(now) || is_near(before) => {
                    let is_now = now.abs_diff(expected) <= before.abs_diff(expected);
                    if is_now { now } else { before }
                }
                _ => {
                    if !clock.has_pictures {
                        clock.set(written, expected);
                    }
                    expected
                }
            };
            clock.about = Some(shown);
        }
        let shown = shown.max(last.unwrap_or(i64::MIN));
        self.step = last.map_or(0, |last| shown.saturating_sub(last));
        self.last = Some(shown);
        let left = u32::try_from(own.size).unwrap_or(u32::MAX);
        self.open = Some(Own { at: own.at, left, long: 0, span: 0, shown, begins: true });
    }

    /// What the piece of subtitles is that has begun tells whether it goes on with the open ones.
    fn gather(&mut self, clock: &Clock, room: &mut usize) -> Result<(), Error> {
        let (Some(way), Some(begun)) = (self.gather, self.begun.take()) else { return Ok(()) };
        let (piece, own) = (begun.piece, begun.first());
        let first = own.first().copied();
        // (Between two there can be many minutes, so that the other streams tell what time it is about.)
        let time = piece.time.and_then(|own| i64::try_from(own).ok()).map(|written| {
            let about = clock.about.or(self.last).unwrap_or(written);
            let [now, before] = [0, 1].map(|which| clock.time(which, written, about));
            if before.abs_diff(about) < now.abs_diff(about) { before } else { now }
        });
        let is_new = match way {
            Gather::Each => true,
            Gather::Sets => first == Some(PUT_TOGETHER),
            // (Some programs give each piece a time, which can be some milliseconds off.)
            Gather::Sized => self.open.is_none_or(|open| {
                time.is_some_and(|time| time.abs_diff(open.shown) >= SAME.unsigned_abs())
            }),
        };
        if is_new {
            self.close_pictures(room)?;
            // (What has no time is never shown.)
            let Some(time) = time else { return Ok(()) };
            let shown = time.max(self.last.unwrap_or(i64::MIN));
            self.last = Some(shown);
            let begins = match way {
                Gather::Sets => own.get(Gather::STATE).is_none_or(|own| own & 0xC0 != 0),
                Gather::Sized => true,
                Gather::Each => Gather::begins_page(own),
            };
            self.needed = match (way, own.first_chunk()) {
                (Gather::Sized, Some(own)) => u16::from_be_bytes(*own).into(),
                (Gather::Each, _) => {
                    piece.whole.and_then(|own| u32::try_from(own).ok()).unwrap_or(u32::MAX)
                }
                _ => u32::MAX,
            };
            let left = u32::try_from(piece.size).unwrap_or(u32::MAX);
            self.open = Some(Own { at: piece.at, left, long: 0, span: 0, shown, begins });
        }
        self.lengthen(begun.long, begun.end);
        if way == Gather::Sets && first == Some(Gather::END) {
            return self.close_pictures(room);
        }
        self.close_enough(room)
    }

    /// The open subtitles end, if they have all bytes that they need.
    fn close_enough(&mut self, room: &mut usize) -> Result<(), Error> {
        if self.open.is_some_and(|own| own.long >= self.needed) {
            return self.close_pictures(room);
        }
        Ok(())
    }

    /// The subtitles that are being read end.
    fn close_pictures(&mut self, room: &mut usize) -> Result<(), Error> {
        let Some(own) = self.open.take() else { return Ok(()) };
        reserve(&mut self.all, room)?;
        self.all.push(own);
        Ok(())
    }

    /// What is shown at a time; `about` is how far the film's other streams were read, if they tell.
    fn at(&self, time: i64, is_whole: bool, about: Option<i64>) -> Shown {
        if self.scan.is_none() {
            let later = self.all.partition_point(|own| own.shown <= time);
            // (Subtitles lie in a film before the pictures that they are shown with, which can be told a little ahead.)
            let is_past = self.gather.is_some()
                && self.open.is_none_or(|own| own.shown > time)
                && about.is_some_and(|own| own.saturating_sub(SECOND.into()) > time);
            if later == self.all.len() && !is_whole && !is_past {
                return Shown::NotYet;
            }
            return later.checked_sub(1).map_or(Shown::Nothing, Shown::Sample);
        }
        let order = self.order.get(..self.ready).unwrap_or_default();
        let shown = |own: &u32| self.all.get(place(*own)).is_some_and(|own| own.shown <= time);
        let later = order.partition_point(shown);
        match later.checked_sub(1).and_then(|own| order.get(own)) {
            None if is_whole || !order.is_empty() => Shown::Nothing,
            Some(own) if is_whole || later < order.len() => Shown::Sample(place(*own)),
            None | Some(_) => Shown::NotYet,
        }
    }

    /// Until when a sample is shown.
    fn until(&self, which: usize) -> Option<i64> {
        let own = self.all.get(which)?.shown;
        if self.scan.is_none() {
            let later = self.all.partition_point(|other| other.shown <= own);
            return self.all.get(later).map(|own| own.shown);
        }
        let order = self.order.get(..self.ready)?;
        let shown =
            |other: &u32| self.all.get(place(*other)).is_some_and(|other| other.shown <= own);
        let next = order.get(order.partition_point(shown))?;
        self.all.get(place(*next)).map(|own| own.shown)
    }
}

impl Taker for Packed {
    type Error = Error;

    fn wants(&mut self, stream: Stream, kind: Option<Named>) -> bool {
        if self.lines.iter().any(|own| own.stream == stream) {
            return true;
        }
        let codec = match (kind, stream.id, stream.part) {
            (Some(own), ..) => match (own.kind, own.sound) {
                (0x80, _) if own.is_disc => *b"blup",
                // (The last is what some American broadcasts have.)
                (1 | 2 | 0x80, _) => *b"mpgv",
                (0x1B, _) => AVC,
                (HEVC, _) => *b"hev1",
                (3 | 4, _) => *b"mpga",
                (0x0F, _) => *b"adts",
                (0x11, _) => *b"latm",
                (0x81, _) => *b"ac-3",
                // (In broadcasts of cable the first is subtitles, but these are not in packets of this kind, and so no track comes of them.)
                (0x82 | 0x8A, _) => *b"dtsc",
                // (On discs of high definition alone: elsewhere these are no sound. The last two are second tracks, to be mixed with others.)
                (0x85 | 0x86 | 0xA2, _) if own.is_disc => *b"dtsc",
                (0x83, _) if own.is_disc => *b"mlpa",
                (0x90, _) if own.is_disc => *b"pgs ",
                (0x84 | 0xA1, _) if own.is_disc => *b"ec-3",
                (0x87, _) => *b"ec-3",
                (6, Some(sound)) => sound,
                (0x10, _) => *b"mp4v",
                (0xEA, _) => *b"vc-1",
                (kind, _) => {
                    if STRANGE.contains(&kind) {
                        self.skip(stream);
                    }
                    return false;
                }
            },
            _ if self.form == Form::Pictures => *b"pgs ",
            (_, 0xE0..=0xEF, _) => PICTURES,
            (_, 0xC0..=0xDF, _) => *b"mpga",
            (_, 0xBD, 0x20..=0x3F) => *b"mp4s",
            (_, 0xBD, 0x80..=0x87) => *b"ac-3",
            (_, 0xBD, 0x88..=0x9F) => *b"dtsc",
            (_, 0xBD, 0xB0..=0xBF) => *b"mlpa",
            (_, 0xBD, 0xC0..=0xCF) => *b"ec-3",
            (_, 0xFD, _) => *b"vc-1",
            (_, 0xBD, 0xA0..=0xA7) => *b"dvdp",
            _ => return false,
        };
        let is_picture = matches!(&codec, b"mpgv" | b"mp4v" | b"vc-1" | b"hev1" | &AVC | &PICTURES);
        let program = kind.map_or(0, |own| own.program);
        let clock = self.clocks.iter().position(|own| own.program == program);
        let clock = clock.unwrap_or(self.clocks.len());
        let has_room = self.lines.len() < LINES
            && self.lines.try_reserve(1).is_ok()
            && self.clocks.try_reserve(1).is_ok();
        if !has_room {
            self.skip(stream);
            return false;
        }
        if clock == self.clocks.len() {
            self.clocks.push(Clock { program, ..Clock::default() });
        }
        let scan = is_picture.then(|| Seeker::new(codec));
        if let Some(own) = self.clocks.get_mut(clock) {
            // (Sound waits for the first picture's time: not for one that never comes.)
            own.has_pictures |= scan.as_ref().is_some_and(|own| !own.is_blind());
        }
        let language = kind.and_then(|own| own.language);
        let pages = kind.and_then(|own| own.pages);
        let gather = Gather::of(codec);
        self.lines.push(Line {
            stream,
            clock,
            codec,
            language,
            pages,
            scan,
            gather,
            ..Line::default()
        });
        true
    }

    fn piece(&mut self, stream: Stream, own: Piece) -> Result<(), Error> {
        let Some(line) = self.lines.iter_mut().find(|line| line.stream == stream) else {
            return Ok(());
        };
        let Some(clock) = self.clocks.get_mut(line.clock) else { return Ok(()) };
        if let Some(scan) = &mut line.scan {
            scan.piece(own);
            return Ok(());
        }
        if line.gather.is_some() {
            if own.begins {
                line.gather(clock, &mut self.room)?;
                line.begun = Some(Begun::new(own));
                return if line.is_found { Ok(()) } else { self.find() };
            }
            let end = own.at.saturating_add(own.size);
            if let Some(begun) = &mut line.begun {
                (begun.long, begun.end) = (begun.long.saturating_add(own.size), end);
                return Ok(());
            }
            line.lengthen(own.size, end);
            return line.close_enough(&mut self.room);
        }
        if own.begins {
            line.close_sound(clock, &mut self.room)?;
            if line.last.is_none() && own.time.is_none() {
                // (Before its first time nobody knows when it is heard.)
                return Ok(());
            }
            line.sound(own, clock);
            let is_new = !line.is_found;
            let end = own.at.saturating_add(own.size);
            line.lengthen(own.size, end);
            return if is_new { self.find() } else { Ok(()) };
        }
        line.lengthen(own.size, own.at.saturating_add(own.size));
        Ok(())
    }

    fn bytes(&mut self, stream: Stream, own: &[u8]) -> Result<bool, Error> {
        let Some(line) = self.lines.iter_mut().find(|line| line.stream == stream) else {
            return Ok(true);
        };
        let Some(clock) = self.clocks.get_mut(line.clock) else { return Ok(true) };
        if let (Some(way), Some(begun)) = (line.gather, &mut line.begun)
            && begun.read(way, own)
        {
            line.gather(clock, &mut self.room)?;
        }
        if let Some(mut scan) = line.scan.take() {
            let mut found = |own, sequence: Sequence| {
                line.sequence.get_or_insert(sequence);
                line.found(own, clock, &mut self.room)
            };
            let read = scan.read(Some(own), &mut found);
            let more = scan.more();
            line.scan = Some(scan);
            read?;
            self.room = self.room.checked_sub(more).ok_or(Error::TooLarge)?;
            if !line.is_found && !line.all.is_empty() {
                self.find()?;
            }
        }
        Ok(true)
    }
}

impl Packed {
    pub(crate) fn container(&self) -> Container {
        match self.form {
            Form::Alone | Form::Hevc => Container::Bare,
            Form::Disc => Container::ProgramStream,
            Form::Pictures => Container::Pgs,
            Form::Sent(_) => Container::TransportStream,
        }
    }

    pub(crate) fn new((form, at): (Form, u64), length: u64, room: usize) -> Self {
        let mut own = Self {
            form,
            first: at,
            walk: Walk::new((form, at), length),
            room,
            whole_room: room,
            ..Self::default()
        };
        if form.is_alone() {
            // (One stream of pictures, in one piece.)
            let whole = Stream { id: 0xE0, part: 0 };
            let size = length.saturating_sub(at);
            let kind = (form == Form::Hevc).then(|| Named { kind: HEVC, ..Named::default() });
            if own.wants(whole, kind) {
                let piece = Piece { at, size, begins: true, time: None, whole: None };
                let _of_pictures = own.piece(whole, piece);
            }
            own.walk = Walk::within(form, at, whole, size).unwrap_or_default();
        }
        own
    }

    /// The same film without its samples, to be read from another place on; or from the first, as if nothing was known of its times.
    pub(crate) fn again(&self, at: u64, is_first: bool) -> Result<Self, Error> {
        let none = |_unavailable| Error::OutOfMemory;
        let walk = self.walk.again((self.form, at), None, is_first).ok_or(Error::OutOfMemory)?;
        let mut lines = Vec::new();
        lines.try_reserve(self.lines.len()).map_err(none)?;
        for own in &self.lines {
            let scan = own.scan.as_ref().map(|scan| scan.again(own.sequence, is_first));
            let landing = if is_first { Landing::Done } else { Landing::Key };
            lines.push(Line {
                stream: own.stream,
                clock: own.clock,
                codec: own.codec,
                language: own.language,
                gather: own.gather,
                scan: scan.transpose()?,
                landing,
                sequence: own.sequence,
                is_found: own.is_found,
                pace: own.pace.filter(|_| !is_first),
                ..Line::default()
            });
        }
        let mut clocks = Vec::new();
        clocks.try_reserve(self.clocks.len()).map_err(none)?;
        clocks.extend(self.clocks.iter().map(|own| own.again(is_first)));
        let mut tracks = Vec::new();
        tracks.try_reserve(self.tracks.len()).map_err(none)?;
        tracks.extend_from_slice(&self.tracks);
        let mut others = Vec::new();
        others.try_reserve(self.others.len()).map_err(none)?;
        others.extend_from_slice(&self.others);
        let (form, first, room) = (self.form, self.first, self.whole_room);
        let (has, skipped) = (self.has, self.skipped);
        Ok(Self {
            form,
            first,
            walk,
            lines,
            clocks,
            tracks,
            has,
            room,
            whole_room: room,
            skipped,
            others,
            ..Self::default()
        })
    }

    /// What this time of a track is as the file counts it; and the last place before it that is known, with its time. `None` if the
    /// film has no times, or none is known yet.
    pub(crate) fn known(&self, track: usize, time: i64) -> Option<(i64, (u64, i64))> {
        let is_dense = |own: &(&Line, i64)| own.0.gather.is_none() && !self.form.is_alone();
        let (line, begins) = self.line(track).filter(is_dense)?;
        if self.clocks.get(line.clock)?.is_guess {
            return None;
        }
        let time = time.saturating_add(begins);
        let shown = |own: usize| line.all.get(own).map_or(i64::MAX, |own| own.shown);
        let last = if line.scan.is_some() {
            let keys = line.keys.partition_point(|own| shown(place(*own)) <= time);
            keys.checked_sub(1).and_then(|own| line.keys.get(own)).map(|own| place(*own))
        } else {
            line.all.partition_point(|own| own.shown <= time).checked_sub(1)
        };
        let last = last.and_then(|own| line.all.get(own));
        Some((time, last.map_or((self.first, begins), |own| (own.at, own.shown))))
    }

    /// Where the packet begins that this place is in, if they are all of one length.
    pub(crate) fn packet(&self, at: u64) -> u64 {
        let Form::Sent(step) = self.form else { return at };
        let into = at.saturating_sub(self.first).checked_rem(u64::try_from(step).unwrap_or(1));
        at.saturating_sub(into.unwrap_or(0))
    }

    /// What goes through the packets of a track alone, from a place on.
    pub(crate) fn walk_of(&self, track: usize, at: u64) -> Option<(Walk, Stream)> {
        let stream = self.line(track)?.0.stream;
        Some((self.walk.again((self.form, at), Some(stream), false)?, stream))
    }

    /// What a written time of a track is, anywhere in the file.
    pub(crate) fn time(&self, track: usize, written: u64) -> Option<i64> {
        let clock = self.clocks.get(self.line(track)?.0.clock)?;
        Some(clock.first(i64::try_from(written).ok()?))
    }

    pub(crate) fn count_tracks(&self) -> usize {
        self.tracks.len()
    }

    /// Counts a stream that is left out, once.
    fn skip(&mut self, stream: Stream) {
        let is_new = self.others.len() < LINES && !self.others.contains(&stream);
        if is_new && self.others.try_reserve(1).is_ok() {
            self.others.push(stream);
            self.skipped = self.others.len();
        }
    }

    /// Reads on: where from, and that as much as can be is wanted; or `None` at the end.
    pub(crate) fn read(
        &mut self,
        bytes: &[u8],
        length: u64,
        tracks: &mut Vec<Track>,
    ) -> Result<Option<(u64, usize)>, Error> {
        let mut walk = std::mem::take(&mut self.walk);
        let next = walk.read(bytes, length, self);
        self.walk = walk;
        self.tell(tracks)?;
        let next = next?;
        if next == Next::Done {
            self.finish(tracks)?;
        }
        Ok(match next {
            Next::At(at, _) => Some((at, usize::MAX)),
            Next::Done => None,
        })
    }

    /// The file ends here: what is known of the last samples is all there is.
    pub(crate) fn finish(&mut self, tracks: &mut Vec<Track>) -> Result<(), Error> {
        if std::mem::replace(&mut self.is_whole, true) {
            return Ok(());
        }
        for line in &mut self.lines {
            let Some(clock) = self.clocks.get_mut(line.clock) else { continue };
            if let Some(mut scan) = line.scan.take() {
                let read = scan.read(None, &mut |own, sequence| {
                    line.sequence.get_or_insert(sequence);
                    line.found(own, clock, &mut self.room)
                });
                line.scan = Some(scan);
                read?;
                line.close_group(clock, &mut self.room)?;
            }
            if line.gather.is_some() {
                line.gather(clock, &mut self.room)?;
                line.close_pictures(&mut self.room)?;
            } else {
                line.close_sound(clock, &mut self.room)?;
            }
        }
        for line in self.lines.iter().filter(|own| own.gather.is_none()) {
            let first = line.all.first().map(|own| own.shown);
            if let Some(clock) = self.clocks.get_mut(line.clock) {
                clock.begins = clock.begins.or(first);
            }
        }
        // (Subtitles alone are for a film that lies elsewhere, and their times are its own.)
        for clock in &mut self.clocks {
            clock.begins = clock.begins.or(Some(0));
        }
        self.find()?;
        self.tell(tracks)
    }

    /// Tells of the tracks that were found.
    fn tell(&mut self, tracks: &mut Vec<Track>) -> Result<(), Error> {
        tracks.try_reserve(self.found.len()).map_err(|_unavailable| Error::OutOfMemory)?;
        tracks.append(&mut self.found);
        Ok(())
    }

    /// Makes tracks of the streams that have samples now, and had none: at once, so that their order is the film's own and not
    /// that of how it is read.
    fn find(&mut self) -> Result<(), Error> {
        for kind in [Kind::Picture, Kind::Sound, Kind::Text] {
            let has_pictures = kind == Kind::Picture;
            for (which, line) in (0..usize::MAX).zip(&mut self.lines) {
                let has_time = self.clocks.get(line.clock).is_some_and(|own| own.begins.is_some());
                // (Pictures that nothing here can read are told of all the same, and have no samples: at once where the film says what
                // they are, and else once all was looked at.)
                let is_lost = line.scan.as_ref().is_some_and(|own| {
                    own.is_blind()
                        || self.is_whole && !cfg!(feature = "h264") && line.all.is_empty()
                });
                // (Subtitles are told of before there are any: it may be long until then.)
                let is_text = line.gather.is_some();
                let is_new =
                    !line.is_found && (is_lost || (is_text || !line.all.is_empty()) && has_time);
                let own = match (is_text, line.scan.is_some()) {
                    (true, _) => Kind::Text,
                    (_, true) => Kind::Picture,
                    _ => Kind::Sound,
                };
                if own != kind || !is_new {
                    continue;
                }
                let codec = match line.sequence {
                    _ if matches!(line.scan, Some(Seeker { mpeg: None, .. })) => {
                        if line.codec == PICTURES { AVC } else { line.codec }
                    }
                    _ if matches!(&line.codec, b"mp4v" | b"vc-1") => line.codec,
                    Some(own) if own.is_two => *b"mpg2",
                    Some(_) => *b"mpg1",
                    None => line.codec,
                };
                let size = line.sequence.map_or((0, 0), |own| own.size);
                let mut track = Track::new(kind, codec, size, (SECOND, 1));
                track.id = u32::from(line.stream.id).wrapping_shl(8) | u32::from(line.stream.part);
                track.language = line.language;
                let heads = line.scan.as_ref().and_then(|own| own.mpeg.as_ref()).map(Scan::heads);
                if let Some(own) = heads.filter(|own| !own.is_empty()) {
                    put(&mut track, PRIVATE, own)?;
                }
                if let Some(own) = line.pages {
                    put(&mut track, PRIVATE, &own)?;
                }
                // (Of each kind the first.)
                let has_one = if has_pictures { &mut self.has.0 } else { &mut self.has.1 };
                track.is_default = !is_text && !std::mem::replace(has_one, true);
                self.tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
                self.found.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
                self.tracks.push(which);
                self.found.push(track);
                line.is_found = true;
            }
        }
        Ok(())
    }

    fn line(&self, track: usize) -> Option<(&Line, i64)> {
        let line = self.lines.get(*self.tracks.get(track)?)?;
        Some((line, self.clocks.get(line.clock)?.begins?))
    }

    pub(crate) fn count(&self, track: usize) -> usize {
        self.line(track).map_or(0, |own| own.0.all.len())
    }

    pub(crate) fn sample(&self, track: usize, number: usize) -> Option<Sample> {
        let (line, begins) = self.line(track)?;
        let own = line.all.get(number)?;
        Some(Sample {
            at: own.at,
            size: own.span,
            form: 0,
            shown: own.shown.saturating_sub(begins),
            until: line.until(number).map(|own| own.saturating_sub(begins)),
            begins: Some(own.begins),
        })
    }

    pub(crate) fn begin(&self, track: usize, number: usize) -> Option<usize> {
        let (line, _) = self.line(track)?;
        if line.scan.is_none() {
            return line.all.get(..=number)?.iter().rposition(|own| own.begins);
        }
        let keys = line.keys.partition_point(|own| place(*own) <= number);
        line.keys.get(keys.checked_sub(1)?).map(|own| place(*own))
    }

    pub(crate) fn at(&self, track: usize, time: i64, is_whole: bool) -> Shown {
        let begins = self.line(track).map_or(0, |own| own.1);
        self.shown(track, time.saturating_add(begins), is_whole)
    }

    /// The same at a time as the file counts it.
    pub(crate) fn shown(&self, track: usize, time: i64, is_whole: bool) -> Shown {
        self.line(track).map_or(Shown::Nothing, |(line, _)| {
            let about = self.clocks.get(line.clock).and_then(|own| own.about);
            line.at(time, is_whole, about)
        })
    }

    /// Adds a sample's own bytes to `to`, out of those of the file that it is strewn over.
    pub(crate) fn unpack(
        &self,
        (track, number): (usize, usize),
        bytes: &[u8],
        to: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let (line, _) = self.line(track).ok_or(Error::Invalid("no such track"))?;
        let own = line.all.get(number).ok_or(Error::Invalid("no such sample"))?;
        // (No more than there can be.)
        let left = place(own.long).min(bytes.len());
        to.try_reserve(left).map_err(|_unavailable| Error::OutOfMemory)?;
        let mut one = One { stream: line.stream, left: place(own.long), to };
        let mut walk = Walk::within(self.form, own.at, line.stream, own.left.into())
            .ok_or(Error::OutOfMemory)?;
        walk.read(bytes, own.at.saturating_add(distance(bytes, &[])), &mut one)?;
        if one.left > 0 { Err(Error::Truncated) } else { Ok(()) }
    }
}

/// A sample whose bytes are put together.
struct One<'a> {
    stream: Stream,
    left: usize,
    to: &'a mut Vec<u8>,
}

impl Taker for One<'_> {
    type Error = Error;

    fn wants(&mut self, stream: Stream, _: Option<Named>) -> bool {
        stream == self.stream
    }

    fn piece(&mut self, _: Stream, _: Piece) -> Result<(), Error> {
        Ok(())
    }

    fn bytes(&mut self, _: Stream, own: &[u8]) -> Result<bool, Error> {
        let own = own.get(..self.left).unwrap_or(own);
        self.to.try_reserve(own.len()).map_err(|_unavailable| Error::OutOfMemory)?;
        self.to.extend_from_slice(own);
        self.left = self.left.saturating_sub(own.len());
        Ok(self.left > 0)
    }
}
