//! Sound without a file around it, but for tags: frames of MP3, AAC, AC-3, DTS and AMR one after the other, and FLAC, which has some
//! blocks before them.
//!
//! Times are those of all samples before, so all is gone through once; the frames of FLAC have numbers besides, by which a place is found.

use crate::boxes::{eight, four, two};
use crate::entry::put;
use crate::frames::{ENOUGH, Form, HEAD, Head, LONGEST};
use crate::id3::{self, Tag};
use crate::line::{Line, One};
use crate::music;
use crate::note::{About, Head as Title, Letters, Notes, Value, text};
use crate::ogg_heads::comment;
use crate::{Container, Error, Kind, Sample, Shown, Sound, Track, wide};

/// So much is wanted at least: more than the first frames that a file is told by have, and any entry of a tag or block that is read.
pub(crate) const PIECE: usize = 1 << 16;
/// The longest frame of FLAC: 65,535 samples of 8 channels with 32 bits each, and their heads. No sample is said to be longer.
const LONGEST_FLAC: u64 = 1 << 22;
/// So many samples a decoder of MP3 is late, by the layer's filters: what is told of by `LAME` counts from after them.
const LATE: u32 = 529;
/// A part of a file so small is not cut into smaller ones to find a place in it.
const SMALL: u64 = 1 << 18;
/// The most points of a table of FLAC that are kept: one for each ten seconds of eleven hours.
const POINTS: usize = 4096;

/// What is read next.
#[derive(Debug, Clone, Copy)]
enum Stage {
    /// A tag, or what tells what kind of sound it is.
    Begin,
    Tag(Tag),
    /// FLAC: a block's head; and comments, of which so many come and that end there.
    Block,
    Comments {
        left: Option<u32>,
        end: u64,
    },
    /// The points of its table.
    Points {
        end: u64,
    },
    Frames,
    Flac,
    /// It is music of another kind: see [`Bare::other`].
    Other,
}

/// What STREAMINFO says of FLAC (RFC 9639, 8.2).
#[derive(Debug, Clone, Copy)]
struct Info {
    /// Samples of each frame but the last, if all have as many.
    long: u32,
    rate: u32,
    channels: u32,
    bits: u32,
    all: i64,
    /// Not all frames are as long; and they are counted all the same, so that no number tells a time.
    is_uneven: bool,
    is_odd: bool,
    /// Samples are counted where frames should be, as before the format was made a standard.
    is_sampled: bool,
}

/// A frame of FLAC whose end is not known yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Found {
    at: u64,
    /// The number that it has, of itself or of its first sample, and that of the next.
    number: i64,
    next: i64,
    /// Its first sample, by its number alone; and how many it has.
    first: i64,
    long: u32,
}

/// The way to a place in FLAC: when it is; up to where it is early enough, and from where on too late; and what is tried.
#[derive(Debug, Clone, Copy)]
struct Way {
    goal: i64,
    low: u64,
    high: u64,
    at: u64,
}

/// Such sound, as far as it is known.
#[derive(Debug)]
pub(crate) struct Bare {
    at: u64,
    /// Where it ends, if it is a part of a file.
    end: Option<u64>,
    stage: Stage,
    form: Option<Form>,
    /// What all frames are like; and whether the last was right, so that the next is where it ends.
    like: Option<Head>,
    is_sure: bool,
    /// A frame that others may belong to, that come after it.
    open: Option<One>,
    /// When the next begins; the rate that this counts by, and what is left over of frames with others.
    shown: i64,
    rate: u32,
    over: u64,
    info: Option<Info>,
    /// Where FLAC's frames begin.
    first: u64,
    points: Vec<(i64, u64)>,
    /// What the next frame's number has to be, if that is known; the last one, and one that nothing proves yet.
    next: Option<i64>,
    last: Option<Found>,
    doubt: Option<Found>,
    way: Option<Way>,
    line: Line,
    room: usize,
    /// The room it had at first.
    whole: usize,
    pub(crate) notes: Notes,
}

/// The frame of FLAC that begins here (9.1), and whether it is like the stream says that they are. (The last is not so in streams that change
/// on the way, which are rare, and in what only looks like a frame.)
fn flac(own: &[u8], at: u64, info: &Info) -> Option<(Found, bool)> {
    let place = at;
    let [0xFF, kind @ (0xF8 | 0xF9), sizes, more, first, ..] = *own else { return None };
    let channels = match more.wrapping_shr(4) {
        own @ 0..=7 => u32::from(own).wrapping_add(1),
        8..=10 => 2,
        _ => return None,
    };
    let bits = match more.wrapping_shr(1) & 7 {
        0 => info.bits,
        1 => 8,
        2 => 12,
        4 => 16,
        5 => 20,
        6 => 24,
        7 => 32,
        _ => return None,
    };
    if more & 1 != 0 {
        return None;
    }
    // Its number, stored as letters are in UTF-8, but up to 36 bits.
    let long = usize::try_from(first.leading_ones()).unwrap_or(0);
    if long == 1 || long > 7 {
        return None;
    }
    let mask = 0x7Fu8.checked_shr(first.leading_ones()).unwrap_or(0);
    let mut number = i64::from(first & mask);
    let mut at = 5usize;
    for own in own.get(5..)?.iter().take(long.saturating_sub(1)) {
        if own & 0xC0 != 0x80 {
            return None;
        }
        number = number.wrapping_shl(6) | i64::from(own & 0x3F);
        at = at.saturating_add(1);
    }
    let count = match sizes.wrapping_shr(4) {
        0 => return None,
        1 => 192,
        own @ 2..=5 => 144u32.wrapping_shl(own.into()),
        6 => {
            at = at.saturating_add(1);
            u32::from(*own.get(at.checked_sub(1)?)?).saturating_add(1)
        }
        7 => {
            at = at.saturating_add(2);
            u32::from(two(own, at.checked_sub(2)?)?).saturating_add(1)
        }
        own => 1u32.wrapping_shl(own.into()),
    };
    match sizes & 15 {
        12 => at = at.saturating_add(1),
        13 | 14 => at = at.saturating_add(2),
        15 => return None,
        _ => {}
    }
    // (A sum with the polynomial x^8 + x^2 + x + 1.)
    let sum = own.get(..at)?.iter().fold(0u8, |sum, own| {
        (0..8).fold(sum ^ own, |sum, _| sum.wrapping_shl(1) ^ if sum & 0x80 > 0 { 0x07 } else { 0 })
    });
    if *own.get(at)? != sum {
        return None;
    }
    // (Of a stream whose frames are as long as each other they are counted, and otherwise the samples.)
    let is_sampled = kind == 0xF9 || info.is_sampled;
    let (each, step) = if is_sampled { (1, count.into()) } else { (i64::from(info.long), 1) };
    let first = number.checked_mul(each)?;
    let next = number.saturating_add(step);
    let own = Found { at: place, number, next, first, long: count };
    Some((own, (channels, bits) == (info.channels, info.bits)))
}

/// What the first frame of MP3 says of the others, if it has no sound but that: how many there are, and how many samples were put before
/// and after what was encoded, if a program wrote it that says so.
fn told(own: &[u8], head: &Head) -> Option<(u32, Option<(u32, u32)>)> {
    if let Some(own) = own.get(36..).and_then(|own| own.strip_prefix(b"VBRI")) {
        return Some((four(own, 10)?, None));
    }
    // (It is where the sound would begin, after what tells how that is stored.)
    let from = match (head.moments, head.channels) {
        (1152, 1) | (576, 2) => 21,
        (1152, _) => 36,
        _ => 13,
    };
    let own = own.get(from..)?;
    let own = own.strip_prefix(b"Xing").or_else(|| own.strip_prefix(b"Info"))?;
    let flags = four(own, 0)?;
    // Frames, bytes, a table of a hundred places, and how good it is: each if a bit says so.
    let count = if flags & 1 > 0 { four(own, 4)? } else { 0 };
    let sizes = [(1, 4), (2, 4), (4, 100), (8, 4)];
    let skip = sizes.iter().fold(4usize, |all, (bit, long)| {
        all.saturating_add(if flags & bit > 0 { *long } else { 0 })
    });
    let own = own.get(skip..)?;
    let is_known = [b"LAME", b"Lavf", b"Lavc"].iter().any(|name| own.starts_with(*name));
    let around = own.get(20..).and_then(|own| four(own, 0)).filter(|_| is_known);
    // (12 bits each, after a byte.)
    let around = around.map(|own| (own.wrapping_shr(12) & 0xFFF, own & 0xFFF));
    Some((count, around))
}

/// The head of a block's picture (RFC 9639, 8.8): what it shows, what kind it is, and where it begins.
fn picture(own: &[u8]) -> Option<(u32, &[u8], usize)> {
    let long = usize::try_from(four(own, 4)?).ok()?;
    let kind = own.get(8..)?.get(..long)?;
    let at = long.checked_add(8)?;
    let text = usize::try_from(four(own, at)?).ok()?;
    // (Its size, how many bits and colours it has, and how many bytes.)
    Some((four(own, 0)?, kind, at.checked_add(text)?.checked_add(24)?))
}

impl Bare {
    /// From here on, up to there or the file's end.
    pub(crate) fn new(at: u64, end: Option<u64>, room: usize) -> Self {
        Self {
            at,
            end,
            stage: Stage::Begin,
            form: None,
            like: None,
            is_sure: true,
            open: None,
            shown: 0,
            rate: 0,
            over: 0,
            info: None,
            first: 0,
            points: Vec::new(),
            next: Some(0),
            last: None,
            doubt: None,
            way: None,
            line: Line::new(0),
            room,
            whole: room,
            notes: Notes::default(),
        }
    }

    /// `None` as long as that is not known.
    pub(crate) fn container(&self) -> Option<Container> {
        match (self.info, self.form) {
            (Some(_), _) => Some(Container::Flac),
            (_, Some(_)) => Some(Container::Frames),
            _ => None,
        }
    }

    /// Reads what is in these bytes, which are those from `from` on. Returns which are wanted next, or `None` if there are no more.
    pub(crate) fn read(
        &mut self,
        (from, bytes): (u64, &[u8]),
        length: u64,
        tracks: &mut Vec<Track>,
    ) -> Result<Option<(u64, usize)>, Error> {
        let end = self.end.unwrap_or(length).min(length);
        loop {
            let skip = usize::try_from(self.at.saturating_sub(from)).unwrap_or(usize::MAX);
            let own = bytes.get(skip..).unwrap_or_default();
            let left = end.saturating_sub(self.at);
            let own = usize::try_from(left).ok().and_then(|left| own.get(..left)).unwrap_or(own);
            let is_all = wide(own.len()) >= left;
            if own.len() < PIECE && !is_all && !matches!(self.stage, Stage::Frames | Stage::Flac) {
                return Ok(Some((self.at, PIECE)));
            }
            let is_read = match self.stage {
                Stage::Begin => {
                    self.told_by(own, is_all)?;
                    false
                }
                Stage::Tag(mut tag) => {
                    let wants = tag.read(&mut self.at, own, is_all, &mut self.notes)?;
                    self.stage = if wants { Stage::Tag(tag) } else { Stage::Begin };
                    false
                }
                Stage::Block => {
                    self.block(own, left, tracks)?;
                    false
                }
                Stage::Comments { left, end } => {
                    self.comments(own, left, end)?;
                    false
                }
                Stage::Points { end } => {
                    self.table(own, end)?;
                    false
                }
                Stage::Other => return Ok(Some((self.at, PIECE))),
                Stage::Frames => self.frames(own, left, tracks)?,
                Stage::Flac => {
                    if let Some(way) = self.way {
                        return Ok(Some(self.search(way, own, is_all)));
                    }
                    self.flac(own, is_all)?;
                    true
                }
            };
            if is_read && is_all {
                self.finish(end)?;
                return Ok(None);
            }
            if is_read {
                return Ok(Some((self.at, usize::MAX)));
            }
        }
    }

    /// Where music of another kind begins after a tag, and what that said. It is read by [`music`], once this has returned.
    pub(crate) fn other(&mut self) -> Option<(u64, Notes)> {
        matches!(self.stage, Stage::Other).then(|| (self.at, std::mem::take(&mut self.notes)))
    }

    /// A tag, or what it is.
    fn told_by(&mut self, own: &[u8], is_all: bool) -> Result<(), Error> {
        if let Some((tag, at)) = Tag::new(own, self.at) {
            (self.stage, self.at) = (Stage::Tag(tag), at);
        } else if music::is_one(own) {
            self.stage = Stage::Other;
        } else if own.starts_with(b"fLaC") {
            (self.stage, self.at) = (Stage::Block, self.at.saturating_add(4));
        } else {
            // (By so many, whatever was given: or what it is would depend on that.)
            let is_all = is_all && own.len() <= PIECE;
            let own = own.get(..PIECE).unwrap_or(own);
            let (form, at) = Form::find(own, is_all).ok_or(Error::Unknown)?;
            self.form = Some(form);
            (self.stage, self.at) = (Stage::Frames, self.at.saturating_add(wide(at)));
        }
        Ok(())
    }

    /// Reads a block's head, and what is short of what it has.
    fn block(&mut self, own: &[u8], left: u64, tracks: &mut Vec<Track>) -> Result<(), Error> {
        let Some(head) = four(own, 0) else { return Err(Error::Truncated) };
        let size = u64::from(head & 0x00FF_FFFF);
        let kind = head.wrapping_shr(24) & 127;
        let at = self.at.saturating_add(4);
        let end = at.saturating_add(size);
        if size.saturating_add(4) > left {
            return Err(Error::Truncated);
        }
        let inside = own.get(4..).unwrap_or_default();
        let inside = usize::try_from(size).ok().and_then(|own| inside.get(..own)).unwrap_or(inside);
        // (The last has the upper bit; what comes after comments and points sees that again by where frames begin.)
        let is_last = head.wrapping_shr(31) == 1;
        self.at = end;
        if is_last {
            self.first = end;
        }
        self.stage = if is_last { Stage::Flac } else { Stage::Block };
        match kind {
            0 if self.info.is_none() => {
                let info =
                    info(inside).ok_or(Error::Invalid("FLAC that does not say what it is"))?;
                self.info = Some(info);
                let mut track = Track::new(Kind::Sound, *b"fLaC", (0, 0), (info.rate, 1));
                track.sound =
                    Some(Sound { channels: info.channels, rate: info.rate, bits: info.bits });
                track.ends = Some(info.all).filter(|own| *own > 0);
                track.long = track.ends;
                let mut all = [0u8; 42];
                // (Version 0, and then the block, which is the last here: as MP4 has it.)
                let lead = [0, 0, 0, 0, 0x80, 0, 0, 34];
                for (to, own) in all.iter_mut().zip(lead.iter().chain(inside)) {
                    *to = *own;
                }
                put(&mut track, *b"dfLa", &all)?;
                tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
                tracks.push(track);
            }
            3 => (self.stage, self.at) = (Stage::Points { end }, at),
            4 => (self.stage, self.at) = (Stage::Comments { left: None, end }, at),
            6 => {
                if let Some((shows, kind, skip)) = picture(inside) {
                    let kind = text(kind, Letters::Utf8)?.0;
                    let at = at.saturating_add(wide(skip)).min(end);
                    let own = Value::File { kind, at, size: end.saturating_sub(at) };
                    self.notes.file("PICTURE", matches!(shows, 0 | 3), own)?;
                }
            }
            _ => {}
        }
        if self.info.is_none() {
            return Err(Error::Invalid("FLAC that does not say what it is"));
        }
        Ok(())
    }

    /// After a block that was read in parts: another, or the frames.
    fn after(&mut self, end: u64) {
        self.at = end;
        self.stage = if self.first == end { Stage::Flac } else { Stage::Block };
    }

    /// Reads comments: who wrote them, how many there are, and each with its length before it.
    fn comments(&mut self, own: &[u8], left: Option<u32>, end: u64) -> Result<(), Error> {
        let low = |own: &[u8]| own.first_chunk().map(|own| u32::from_le_bytes(*own));
        let room = end.saturating_sub(self.at);
        let Some(size) = low(own).filter(|own| u64::from(*own).saturating_add(4) <= room) else {
            self.after(end);
            return Ok(());
        };
        if left == Some(0) {
            self.after(end);
            return Ok(());
        }
        let long = usize::try_from(size).unwrap_or(usize::MAX);
        let inside = own.get(4..).and_then(|own| own.get(..long));
        self.at = self.at.saturating_add(4).saturating_add(size.into());
        let Some(left) = left else {
            if let Some(own) = inside {
                let head = Title::new(About::Film, "vendor");
                self.notes.text(&head, own, Letters::Utf8)?;
            }
            let count = own.get(long.saturating_add(4)..).and_then(low).unwrap_or(0);
            self.at = self.at.saturating_add(4);
            self.stage = Stage::Comments { left: Some(count), end };
            return Ok(());
        };
        match inside {
            Some(own) => comment(&mut self.notes, About::Film, own)?,
            // (So long is only a picture that is written as letters.)
            None => self.notes.left_out = self.notes.left_out.saturating_add(1),
        }
        self.stage = Stage::Comments { left: Some(left.saturating_sub(1)), end };
        Ok(())
    }

    /// Reads the table of FLAC: samples, and where they are from the first frame on.
    fn table(&mut self, own: &[u8], end: u64) -> Result<(), Error> {
        /// A sample's number, where its frame is, and how long that is.
        const POINT: usize = 18;
        let most = usize::try_from(end.saturating_sub(self.at)).unwrap_or(usize::MAX);
        let all = own.get(..most).unwrap_or(own).as_chunks::<POINT>().0;
        for own in all.iter().take(POINTS) {
            let read = |at| eight(own, at);
            let (Some(first), Some(at)) = (read(0), read(8)) else { break };
            // (All ones are for points that may come later.)
            let Ok(first) = i64::try_from(first) else { break };
            self.points.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            self.points.push((first, at));
        }
        self.after(end);
        Ok(())
    }

    fn close(&mut self) -> Result<(), Error> {
        if let Some(own) = self.open.take() {
            self.line.push(own, &mut self.room)?;
        }
        Ok(())
    }

    /// Reads frames as far as there are any: whether nothing here is left to read.
    fn frames(&mut self, own: &[u8], left: u64, tracks: &mut Vec<Track>) -> Result<bool, Error> {
        let Some(form) = self.form else { return Ok(true) };
        let mut rest = own;
        loop {
            let before = wide(own.len().saturating_sub(rest.len()));
            let left = left.saturating_sub(before);
            let is_all = wide(rest.len()) >= left;
            if rest.is_empty() || rest.len() < HEAD && !is_all {
                return Ok(true);
            }
            let head = form.read(rest).map(|own| own.among(&self.like.unwrap_or(own)));
            let head = head.filter(|own| self.like.is_none_or(|like| own.is_like(&like)));
            let Some(head) = head.filter(|_| self.is_sure) else {
                let Some(like) = self.like else { return Ok(true) };
                // Something else, or what is damaged: up to where two follow each other again.
                self.is_sure = false;
                let most = if is_all { rest.len() } else { rest.len().saturating_sub(ENOUGH) };
                let found = form.again(rest, most, &like, is_all);
                self.is_sure = found.is_some();
                if found.is_some() {
                    let head = found.and_then(|at| form.read(rest.get(at..)?));
                    self.like = head.map(|own| own.among(&own));
                }
                if found.is_none() && is_all && self.notes.all.is_empty() {
                    id3::old(rest, &mut self.notes)?;
                }
                let by = found.unwrap_or(most);
                self.at = self.at.saturating_add(wide(by));
                rest = rest.get(by..).unwrap_or_default();
                if found.is_none() {
                    return Ok(true);
                }
                continue;
            };
            let size = usize::try_from(head.size).unwrap_or(usize::MAX);
            if u64::from(head.size) > left {
                self.close()?;
                return Err(Error::Truncated);
            }
            if self.like.is_none() {
                if size <= LONGEST && rest.len() < size && !is_all {
                    return Ok(true);
                }
                let first = rest.get(..size).unwrap_or(rest);
                self.like = Some(head);
                if self.begun(first, &head, tracks)? {
                    self.at = self.at.saturating_add(head.size.into());
                    rest = rest.get(size..).unwrap_or_default();
                    continue;
                }
            }
            if let Some(open) = self.open.as_mut().filter(|_| head.is_more) {
                open.size = open.size.saturating_add(head.size);
            } else if !head.is_more {
                self.close()?;
                let shown = self.shown;
                let long = self.long(&head);
                self.open = Some(One { at: self.at, size: head.size, shown, long, begins: true });
                self.shown = shown.saturating_add(long.into());
            }
            self.at = self.at.saturating_add(head.size.into());
            let Some(after) = rest.get(size..) else { return Ok(true) };
            rest = after;
        }
    }

    /// How long a frame is in the track's units, which are samples of the first one's rate.
    fn long(&mut self, head: &Head) -> u32 {
        if head.rate == self.rate {
            return head.moments;
        }
        let all =
            u64::from(head.moments).saturating_mul(self.rate.into()).saturating_add(self.over);
        let rate = u64::from(head.rate);
        // (What is less than one of these is added to the next.)
        self.over = all.checked_rem(rate).unwrap_or(0);
        all.checked_div(rate).and_then(|own| u32::try_from(own).ok()).unwrap_or(head.moments)
    }

    /// With the first frame there is a track. Whether it has no sound but tells of the others.
    fn begun(&mut self, own: &[u8], head: &Head, tracks: &mut Vec<Track>) -> Result<bool, Error> {
        let mut track = Track::new(Kind::Sound, head.codec, (0, 0), (head.rate, 1));
        self.rate = head.rate;
        track.sound = Some(Sound { channels: head.channels, rate: head.rate, bits: 0 });
        let told = if self.form == Some(Form::Mpeg) { told(own, head) } else { None };
        if let Some((count, around)) = told {
            let all = i64::from(count).saturating_mul(head.moments.into());
            let (before, after) = around.unwrap_or((0, 0));
            if around.is_some() {
                self.shown = i64::from(before.saturating_add(LATE)).saturating_neg();
            }
            let long = all.saturating_sub(before.into()).saturating_sub(after.into());
            track.long = Some(long).filter(|own| count > 0 && *own > 0);
            track.ends = track.long.filter(|_| around.is_some());
        }
        tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
        tracks.push(track);
        Ok(told.is_some())
    }

    /// Looks for frames of FLAC, up to a place: what was found first that is one, and is proven by that after it or before it.
    fn seek(&mut self, own: &[u8], is_all: bool, high: u64) -> Option<(Found, Option<Found>)> {
        let mut info = self.info?;
        // (Whether it is one is told by up to 16 bytes.)
        let most = if is_all { own.len() } else { own.len().saturating_sub(HEAD) };
        let from = self.at;
        let mut at = 0usize;
        while let Some(skip) =
            own.get(at..most).and_then(|own| own.iter().position(|own| *own == 0xFF))
        {
            at = at.saturating_add(skip);
            let place = from.saturating_add(wide(at));
            if place >= high {
                self.at = place;
                return None;
            }
            let found = own.get(at..).and_then(|own| flac(own, place, &info));
            at = at.saturating_add(1);
            let Some((mut found, is_like)) = found else { continue };
            if place == self.first && found.number == 0 {
                // (Its first is as long as all but the last, whatever the stream says.)
                info.long = found.long;
                info.is_odd = info.is_uneven && found.next == 1;
                self.info = Some(info);
            }
            self.at = place.saturating_add(1);
            let is_second = |last: &Found| (last.number, last.next) == (0, 1);
            if let Some(last) = self.last.filter(|own| info.is_uneven && is_second(own))
                && found.number > 1
                && found.number == i64::from(last.long)
            {
                (info.is_sampled, info.is_odd) = (true, false);
                self.info = Some(info);
                let next = found.number.saturating_add(found.long.into());
                (found.first, found.next, self.next) = (found.number, next, Some(found.number));
            }
            if let Some(last) = self.last.filter(|_| self.next == Some(found.number)) {
                // (One program counts frames that are not as long as each other.)
                found.first = last.first.saturating_add(last.long.into());
            }
            if self.next == Some(found.number) && is_like {
                self.doubt = None;
                return Some((found, None));
            }
            // It is not the one that was to come: it is one only if another follows it.
            let is_later = |own: &Found| self.next.is_none_or(|next| own.number >= next);
            let before = self.doubt.filter(|own| own.next == found.number && is_later(own));
            self.doubt = if before.is_some() { None } else { Some(found) };
            if let Some(before) = before {
                found.first = before.first.saturating_add(before.long.into());
                return Some((before, Some(found)));
            }
        }
        self.at = from.saturating_add(wide(most));
        None
    }

    fn add(&mut self, own: Found) -> Result<(), Error> {
        let last = self.last.replace(own);
        self.next = Some(own.next);
        last.map_or(Ok(()), |last| self.ended(last, own.at))
    }

    fn ended(&mut self, own: Found, end: u64) -> Result<(), Error> {
        let size = end.saturating_sub(own.at).min(LONGEST_FLAC);
        let size = u32::try_from(size).unwrap_or(u32::MAX);
        let one = One { at: own.at, size, shown: own.first, long: own.long, begins: true };
        self.line.push(one, &mut self.room)
    }

    /// Reads FLAC's frames that are in these bytes.
    fn flac(&mut self, own: &[u8], is_all: bool) -> Result<(), Error> {
        let from = self.at;
        loop {
            let skip = usize::try_from(self.at.saturating_sub(from)).unwrap_or(usize::MAX);
            let rest = own.get(skip..).unwrap_or_default();
            let Some((one, two)) = self.seek(rest, is_all, u64::MAX) else {
                // (At the end nothing can prove it but its number.)
                let last = self.doubt.filter(|own| is_all && self.next == Some(own.number));
                return last.map_or(Ok(()), |own| self.add(own));
            };
            self.add(one)?;
            if let Some(two) = two {
                self.add(two)?;
            }
        }
    }

    /// Tries a place: which bytes are wanted next, for the same or another.
    fn search(&mut self, way: Way, own: &[u8], is_all: bool) -> (u64, usize) {
        let mut way = way;
        match self.seek(own, is_all, way.high) {
            Some((own, _)) if own.first <= way.goal => way.low = own.at,
            Some(_) => way.high = way.at,
            None if is_all || self.at >= way.high => way.high = way.at,
            None => return (self.at, PIECE),
        }
        self.halve(way)
    }

    /// Where to look next: the middle of what is left, or where all is to be read from.
    fn halve(&mut self, way: Way) -> (u64, usize) {
        let left = way.high.saturating_sub(way.low);
        self.doubt = None;
        if left <= SMALL {
            (self.way, self.at) = (None, way.low);
            self.next = (way.low == self.first).then_some(0);
            return (way.low, usize::MAX);
        }
        let at = way.low.saturating_add(left.wrapping_shr(1));
        (self.way, self.at) = (Some(Way { at, ..way }), at);
        (at, PIECE)
    }

    /// The same from another place on, to be found: that of a time. `None` if there is no way to it but to read all before.
    pub(crate) fn near(&self, time: i64, length: u64) -> Option<(Self, (u64, usize))> {
        self.info.filter(|own| self.first > 0 && !own.is_odd)?;
        let end = self.end.unwrap_or(length).min(length);
        let mut own = Self::new(self.first, self.end, self.whole);
        (own.info, own.first, own.stage, own.next) = (self.info, self.first, Stage::Flac, None);
        let mut way = Way { goal: time, low: self.first, high: end, at: 0 };
        // (The table may be wrong: what it says is only taken if it leaves as much that is right as any place that is tried.)
        for (first, at) in &self.points {
            let at = self.first.saturating_add(*at);
            if *first <= time && (way.low..way.high).contains(&at) {
                way.low = at;
            } else if *first > time && at > way.low {
                way.high = way.high.min(at.saturating_add(SMALL));
                break;
            }
        }
        let next = own.halve(way);
        Some((own, next))
    }

    /// All was read.
    fn finish(&mut self, end: u64) -> Result<(), Error> {
        self.close()?;
        let mut all = 0;
        if let Some(last) = self.last.take() {
            all = last.first.saturating_add(last.long.into());
            self.ended(last, end)?;
        }
        let is_cut = self.info.is_some_and(|own| all < own.all);
        if is_cut { Err(Error::Truncated) } else { Ok(()) }
    }

    pub(crate) fn count(&self) -> usize {
        self.line.count()
    }

    pub(crate) fn sample(&self, number: usize, is_whole: bool) -> Option<Sample> {
        let own = self.line.get(number)?;
        let until = self.line.until(own, is_whole);
        Some(Sample {
            at: own.at,
            size: own.size,
            form: 0,
            shown: own.shown,
            until,
            begins: Some(true),
        })
    }

    pub(crate) fn at(&self, time: i64, is_whole: bool) -> Shown {
        self.line.at(time, is_whole)
    }

    pub(crate) fn begin(&self, number: usize) -> Option<usize> {
        self.line.begin(number)
    }
}

/// What STREAMINFO says.
fn info(own: &[u8]) -> Option<Info> {
    let packed = own.get(10..).and_then(<[u8]>::first_chunk).map(|own| u64::from_be_bytes(*own))?;
    let part =
        |from: u32, bits: u32| packed.wrapping_shr(from) & 1u64.wrapping_shl(bits).wrapping_sub(1);
    let small = |own: u64| u32::try_from(own).unwrap_or(0);
    own.get(..34)?;
    let own = Info {
        long: two(own, 2)?.into(),
        rate: small(part(44, 20)),
        channels: small(part(41, 3)).wrapping_add(1),
        bits: small(part(36, 5)).wrapping_add(1),
        all: i64::try_from(part(0, 36)).unwrap_or(0),
        is_uneven: own.get(..2) != own.get(2..4),
        is_odd: false,
        is_sampled: false,
    };
    (own.rate > 0).then_some(own)
}
