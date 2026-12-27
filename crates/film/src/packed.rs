//! The index of a film in packets: which nothing in the file has, so that all of it is read once.

use crate::packets::{Form, Named, Next, Piece, Stream, Taker, Walk};
use crate::pictures::{Found, HALF_SECOND, Own, Scan, Sequence};
use crate::{Error, Kind, Sample, Shown, Track, distance};

/// Units of time in a second.
const SECOND: u32 = 90_000;
/// After so many of them times begin again.
const ROUND: i64 = 1 << 33;
/// Further ahead a time does not go on from the last, but begins another count: a minute, as still pictures are shown for
/// some seconds.
const FAR: i64 = 60 * 90_000;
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

/// How far a line has come that began anywhere in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Landing {
    /// It waits for a picture that decoding can begin with, and that has a time.
    Key,
    /// It has that one. Those that are shown before it, but come after it, may be made of one that is not here.
    Next,
    /// All that comes can be decoded.
    #[default]
    Done,
}

/// The samples of a stream.
#[derive(Debug, Default)]
struct Line {
    stream: Stream,
    clock: usize,
    codec: [u8; 4],
    language: Option<[u8; 3]>,
    /// What looks for pictures, if it is of pictures.
    scan: Option<Scan>,
    landing: Landing,
    /// What the header before the first picture says; and whether there is a track for this.
    sequence: Option<Sequence>,
    is_found: bool,
    all: Vec<Own>,
    /// Of pictures: the numbers of those that others are made of, and of those at which one can begin.
    anchors: Vec<u32>,
    keys: Vec<u32>,
    /// The last of the former, and those after it, whose times are not known yet.
    group: Vec<Found>,
    /// Of sound: the sample that is being read.
    open: Option<Own>,
    /// A time that is known, and how many fields' time went by since, and how long those are.
    known: Option<i64>,
    /// Nothing has told a time yet: they are counted from 0.
    is_guess: bool,
    since: u64,
    rate: (u32, u32),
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
fn reserve<T>(all: &mut Vec<T>, room: &mut usize) -> Result<(), Error> {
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
        let (by, over) = self.rate;
        let ticks = u128::from(self.since)
            .saturating_mul(u128::from(HALF_SECOND).saturating_mul(over.into()))
            .checked_div(by.into())
            .unwrap_or(0);
        self.known.unwrap_or(0).saturating_add(i64::try_from(ticks).unwrap_or(i64::MAX))
    }

    /// A time is told at last: all that were counted from 0 are so much later.
    fn shift(&mut self, by: i64, clock: &mut Clock) {
        for own in &mut self.all {
            own.shown = own.shown.saturating_add(by);
        }
        let later = |own: Option<i64>| own.map(|own| own.saturating_add(by));
        (self.known, self.last, self.is_guess) = (later(self.known), later(self.last), false);
        if std::mem::replace(&mut clock.is_guess, false) {
            clock.begins = later(clock.begins);
        }
    }

    /// Gives the pictures of the last group their times: first those that follow, and then the one they are made of.
    fn close_group(&mut self, clock: &mut Clock, room: &mut usize) -> Result<(), Error> {
        let mut group = std::mem::take(&mut self.group);
        let Some((anchor, others)) = group.split_first_mut() else { return Ok(()) };
        if self.known.is_none() {
            (self.known, self.is_guess, self.rate) = (Some(0), true, anchor.rate);
        }
        if self.is_guess {
            // (The first time that is told says when all was that came before it.)
            let since = self.since;
            for own in others.iter().chain([&*anchor]) {
                if let Some(written) = own.time.and_then(|own| i64::try_from(own).ok()) {
                    let by = clock.first(written).saturating_sub(self.expected());
                    self.shift(by, clock);
                    break;
                }
                self.since = self.since.saturating_add(own.fields.into());
            }
            self.since = since;
        }
        for own in others.iter_mut().chain([&mut *anchor]) {
            let expected = self.expected();
            if self.rate != own.rate {
                (self.known, self.since, self.rate) = (Some(expected), 0, own.rate);
            }
            if let Some(written) = own.time.and_then(|own| i64::try_from(own).ok()) {
                let time = clock.time(0, written, expected);
                let is_on = self.last.is_none_or(|last| time > last)
                    && time.saturating_sub(expected) <= FAR;
                if !is_on {
                    clock.set(written, expected);
                }
                let time = if is_on { time } else { expected };
                (self.known, self.since, clock.about) = (Some(time), 0, Some(time));
            }
            let least = self.last.map_or(i64::MIN, |last| last.saturating_add(1));
            own.own.shown = self.expected().max(least);
            self.last = Some(own.own.shown);
            if clock.begins.is_none() {
                (clock.begins, clock.is_guess) = (self.last, self.is_guess);
            }
            self.since = self.since.saturating_add(own.fields.into());
        }
        let first = number(self.all.len());
        reserve(&mut self.anchors, room)?;
        self.anchors.push(first);
        for own in &group {
            if own.own.begins {
                reserve(&mut self.keys, room)?;
                self.keys.push(number(self.all.len()));
            }
            reserve(&mut self.all, room)?;
            self.all.push(own.own);
        }
        // (Kept, as the next needs as much room.)
        group.clear();
        self.group = group;
        Ok(())
    }

    /// One more picture.
    fn found(&mut self, own: Found, clock: &mut Clock, room: &mut usize) -> Result<(), Error> {
        self.landing = match self.landing {
            Landing::Key if own.own.begins && own.time.is_some() => Landing::Next,
            Landing::Next if own.is_anchor => Landing::Done,
            Landing::Done => Landing::Done,
            Landing::Key | Landing::Next => return Ok(()),
        };
        if own.is_anchor || self.group.is_empty() || self.group.len() >= GROUP {
            self.close_group(clock, room)?;
        }
        self.group.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
        self.group.push(own);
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

    fn at(&self, time: i64, is_whole: bool) -> Shown {
        let later = |own: &u32| {
            let own = place(*own);
            // (The first that is shown of a group: the one after its anchor, if that is not the next one.)
            let next = own.saturating_add(1);
            let first = if self.anchors.binary_search(&number(next)).is_ok() { own } else { next };
            self.all.get(first).or(self.all.get(own)).is_some_and(|own| own.shown <= time)
        };
        if self.scan.is_none() {
            let later = self.all.partition_point(|own| own.shown <= time);
            if later == self.all.len() && !is_whole {
                return Shown::NotYet;
            }
            return later.checked_sub(1).map_or(Shown::Nothing, Shown::Sample);
        }
        let groups = self.anchors.partition_point(later);
        let Some(anchor) = groups.checked_sub(1).and_then(|own| self.anchors.get(own)) else {
            return if is_whole || !self.all.is_empty() { Shown::Nothing } else { Shown::NotYet };
        };
        let anchor = place(*anchor);
        if self.all.get(anchor).is_some_and(|own| own.shown <= time) {
            let is_last = groups == self.anchors.len() && !is_whole;
            return if is_last { Shown::NotYet } else { Shown::Sample(anchor) };
        }
        let end = self.anchors.get(groups).map_or(self.all.len(), |own| place(*own));
        let from = anchor.saturating_add(1);
        let others = self.all.get(from..end).unwrap_or_default();
        let count = others.partition_point(|own| own.shown <= time);
        Shown::Sample(anchor.saturating_add(count))
    }

    /// Until when a sample is shown.
    fn until(&self, which: usize) -> Option<i64> {
        let own = self.all.get(which)?.shown;
        let next = which.checked_add(1)?;
        if self.scan.is_none() {
            let later = self.all.partition_point(|other| other.shown <= own);
            return self.all.get(later).map(|own| own.shown);
        }
        let shown = |own: usize| self.all.get(own).map(|own| own.shown);
        let group = self.anchors.partition_point(|own| place(*own) <= which).checked_sub(1)?;
        let anchor = place(*self.anchors.get(group)?);
        let after = self.anchors.get(group.saturating_add(1)).map(|own| place(*own));
        let is_end = |own: usize| own == after.unwrap_or(self.all.len());
        if which != anchor {
            return if is_end(next) { shown(anchor) } else { shown(next) };
        }
        // Of an anchor: the first of the next group.
        let after = after?;
        let first = after.saturating_add(1);
        let is_alone = self.anchors.binary_search(&number(first)).is_ok();
        if is_alone { shown(after) } else { shown(first).or(shown(after)) }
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
                (0x80, _) if own.is_disc => *b"lpcm",
                // (The last is what some American broadcasts have.)
                (1 | 2 | 0x80, _) => *b"mpgv",
                (3 | 4, _) => *b"mpga",
                (0x0F, _) => *b"adts",
                (0x11, _) => *b"latm",
                (0x81, _) => *b"ac-3",
                (0x87, _) => *b"ec-3",
                (6, Some(sound)) => sound,
                (kind, _) => {
                    // (MPEG-4, H.264, HEVC, VC-1: pictures all the same.)
                    let is_picture = matches!(kind, 0x10 | 0x1B | 0x24 | 0xEA);
                    if is_picture {
                        self.skip(stream);
                    }
                    return false;
                }
            },
            (_, 0xE0..=0xEF, _) => *b"mpgv",
            (_, 0xC0..=0xDF, _) => *b"mpga",
            (_, 0xBD, 0x80..=0x87) => *b"ac-3",
            (_, 0xBD, 0x88..=0x8F) => *b"dtsc",
            (_, 0xBD, 0xA0..=0xA7) => *b"lpcm",
            _ => return false,
        };
        let is_picture = codec == *b"mpgv";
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
        if let Some(own) = self.clocks.get_mut(clock) {
            own.has_pictures |= is_picture;
        }
        let scan = is_picture.then(Scan::default);
        let language = kind.and_then(|own| own.language);
        self.lines.push(Line { stream, clock, codec, language, scan, ..Line::default() });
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
        if let Some(mut scan) = line.scan.take() {
            let mut found = |own, sequence: Sequence| {
                line.sequence.get_or_insert(sequence);
                line.found(own, clock, &mut self.room)
            };
            let read = scan.bytes(own, &mut found);
            line.scan = Some(scan);
            read?;
            if !line.is_found && !line.all.is_empty() {
                self.find()?;
            }
        }
        Ok(true)
    }
}

impl Packed {
    pub(crate) fn new((form, at): (Form, u64), length: u64, room: usize) -> Self {
        let mut own = Self {
            form,
            first: at,
            walk: Walk::new((form, at), length),
            room,
            whole_room: room,
            ..Self::default()
        };
        if form == Form::Alone {
            // (One stream of pictures, in one piece.)
            let whole = Stream { id: 0xE0, part: 0 };
            let size = length.saturating_sub(at);
            if own.wants(whole, None) {
                let piece = Piece { at, size, begins: true, time: None };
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
            let scan = if is_first { Scan::default() } else { Scan::within(own.sequence) };
            let landing = if is_first { Landing::Done } else { Landing::Key };
            lines.push(Line {
                stream: own.stream,
                clock: own.clock,
                codec: own.codec,
                language: own.language,
                scan: own.scan.is_some().then_some(scan),
                landing,
                sequence: own.sequence,
                is_found: own.is_found,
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
        let (line, begins) = self.line(track).filter(|_| self.form != Form::Alone)?;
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
                let read = scan.end(&mut |own, sequence| {
                    line.sequence.get_or_insert(sequence);
                    line.found(own, clock, &mut self.room)
                });
                line.scan = Some(scan);
                read?;
                line.close_group(clock, &mut self.room)?;
            }
            line.close_sound(clock, &mut self.room)?;
        }
        for line in &self.lines {
            let first = line.all.first().map(|own| own.shown);
            if let Some(clock) = self.clocks.get_mut(line.clock) {
                clock.begins = clock.begins.or(first);
            }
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
        for has_pictures in [true, false] {
            for (which, line) in (0..usize::MAX).zip(&mut self.lines) {
                let has_time = self.clocks.get(line.clock).is_some_and(|own| own.begins.is_some());
                let is_new = !line.is_found && !line.all.is_empty() && has_time;
                if line.scan.is_some() != has_pictures || !is_new {
                    continue;
                }
                let codec = match line.sequence {
                    Some(own) if own.is_two => *b"mpg2",
                    Some(_) => *b"mpg1",
                    None => line.codec,
                };
                let kind = if has_pictures { Kind::Picture } else { Kind::Sound };
                let size = line.sequence.map_or((0, 0), |own| own.size);
                let mut track = Track::new(kind, codec, size, (SECOND, 1));
                track.id = u32::from(line.stream.id).wrapping_shl(8) | u32::from(line.stream.part);
                track.language = line.language;
                // (Of each kind the first.)
                let has_one = if has_pictures { &mut self.has.0 } else { &mut self.has.1 };
                track.is_default = !std::mem::replace(has_one, true);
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
            return (number < line.all.len()).then_some(number);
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
        self.line(track).map_or(Shown::Nothing, |(line, _)| line.at(time, is_whole))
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
