//! The subtitles of a DVD beside a film, as `VobSub` wrote them: an `.idx` of text, which says of each language when what is shown and where it lies in the
//! `.sub`, an MPEG stream with nothing else in it. (Nothing is published of the text; it is what programs write and read.)

use crate::entry::put;
use crate::names::{PRIVATE, language};
use crate::note::{About, Head, Letters, Notes};
use crate::packed::reserve;
use crate::packets::{Form, Named, Piece, Stream, Taker, Walk};
use crate::{Error, Kind, Sample, Shown, Track, distance};

/// What the text begins with, before its version.
const MARK: &[u8] = b"# VobSub index file";
/// What some programs put before any text in UTF-8.
const UTF8: &[u8] = b"\xEF\xBB\xBF";
/// The packets of a DVD with parts, and the first of the 32 parts that are subtitles.
const PARTS: u16 = 0xBD;
const FIRST: u8 = 0x20;
/// So many languages a DVD can have.
const LANGUAGES: u8 = 32;
/// The most bytes that one subtitle is looked for in: it has 65,535 at the most, and lies among those of other languages.
const MOST: u64 = 1 << 17;
/// Two that follow each other in the text within so many milliseconds are one that was cut in two: no subtitle is shown shorter than that.
const SAME: u64 = 500;

/// One that is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Own {
    /// In milliseconds. (In this order they are sorted.)
    shown: i64,
    at: u64,
    size: u32,
}

/// A language.
#[derive(Debug)]
struct Line {
    number: u8,
    all: Vec<Own>,
}

/// All of them, each a track.
#[derive(Debug, Default)]
pub(crate) struct Pair {
    lines: Vec<Line>,
    pub(crate) notes: Notes,
}

/// Lines, however they end.
fn lines(own: &[u8]) -> impl Iterator<Item = &[u8]> {
    own.split(|own| matches!(own, b'\n' | b'\r')).map(<[u8]>::trim_ascii)
}

/// What comes after this name and its colon, in whatever case it is written.
fn after<'a>(own: &'a [u8], name: &str) -> Option<&'a [u8]> {
    let (first, rest) = own.split_at_checked(name.len())?;
    let rest = rest.trim_ascii_start().strip_prefix(b":")?;
    first.eq_ignore_ascii_case(name.as_bytes()).then(|| rest.trim_ascii())
}

/// What is before a byte, and what after it.
fn cut(own: &[u8], byte: u8) -> (&[u8], &[u8]) {
    let mut parts = own.splitn(2, |own| *own == byte);
    let first = parts.next().unwrap_or_default();
    (first.trim_ascii(), parts.next().unwrap_or_default().trim_ascii())
}

/// A number, by its digits alone.
fn number(own: &[u8], base: u32) -> Option<u64> {
    let mut all = 0u64;
    for own in own {
        let digit = char::from(*own).to_digit(base)?;
        all = all.checked_mul(base.into())?.checked_add(digit.into())?;
    }
    (!own.is_empty()).then_some(all)
}

/// A time in milliseconds: `00:01:02:345`, with a sign or without.
fn time(own: &[u8]) -> Option<i64> {
    let (is_less, own) = match own {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        _ => (false, own),
    };
    let mut parts = own.split(|own| matches!(own, b':' | b'.'));
    let mut all = 0i64;
    for by in [1, 60, 60, 1000] {
        let own = i64::try_from(number(parts.next()?.trim_ascii(), 10)?).ok()?;
        all = all.checked_mul(by)?.checked_add(own)?;
    }
    parts.next().is_none().then_some(if is_less { all.wrapping_neg() } else { all })
}

/// The width and height of what they are drawn on: `720x576`.
fn size(own: &[u8]) -> Option<(u32, u32)> {
    let (width, height) = cut(own, b'x');
    let side = |own| number(own, 10).and_then(|own| u32::try_from(own).ok());
    side(width).zip(side(height))
}

impl Pair {
    /// Reads the text. `length` is that of the `.sub`, and `room` how much memory all may take.
    pub(crate) fn read(
        own: &[u8],
        length: u64,
        mut room: usize,
        tracks: &mut Vec<Track>,
    ) -> Result<Self, Error> {
        let own = own.strip_prefix(UTF8).unwrap_or(own).trim_ascii_start();
        if !own.get(..MARK.len()).is_some_and(|own| own.eq_ignore_ascii_case(MARK)) {
            return Err(Error::Unknown);
        }
        let mut all = Self::default();
        let mut head = Vec::new();
        let (mut canvas, mut usual, mut has_begun) = ((0, 0), None, false);
        // The language that is being told: its number, its name, and what is to be added to its times.
        let (mut whose, mut called, mut title, mut later) = (None, None, &[][..], 0i64);
        for own in lines(own) {
            if let Some(own) = after(own, "id") {
                let (name, rest) = cut(own, b',');
                let which = after(rest, "index").map_or(Some(0), |own| number(own, 10));
                whose = which.and_then(|own| u8::try_from(own).ok()).filter(|own| *own < LANGUAGES);
                (called, title, later, has_begun) = (language(name), &[], 0, true);
            } else if let Some(own) = after(own, "alt") {
                title = own;
            } else if let Some(own) = after(own, "delay") {
                later = later.saturating_add(time(own).unwrap_or(0));
            } else if let Some(own) = after(own, "timestamp") {
                let (when, rest) = cut(own, b',');
                let at = after(rest, "filepos").and_then(|own| number(own, 16));
                let (Some(number), Some(when), Some(at)) = (whose, time(when), at) else {
                    continue;
                };
                let shown = when.saturating_add(later);
                if !all.lines.iter().any(|own| own.number == number) {
                    let mut track = Track::new(Kind::Text, *b"mp4s", canvas, (1000, 1));
                    (track.id, track.language) = (number.into(), called);
                    room = room.checked_sub(head.len()).ok_or(Error::TooLarge)?;
                    put(&mut track, PRIVATE, &head)?;
                    let name = Head::new(About::Track(tracks.len()), "alt");
                    all.notes.text(&name, title, Letters::Latin)?;
                    tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
                    tracks.push(track);
                    all.lines.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
                    all.lines.push(Line { number, all: Vec::new() });
                }
                if let Some(line) = all.lines.iter_mut().find(|own| own.number == number) {
                    line.add(Own { shown, at, size: 0 }, &mut room)?;
                }
            } else if let Some(own) = after(own, "langidx") {
                usual = number(own, 10);
            } else if !has_begun && !own.is_empty() && !own.starts_with(b"#") {
                // (Its decoder finds colours in it.)
                if let Some(own) = after(own, "size") {
                    canvas = size(own).unwrap_or(canvas);
                }
                let more = own.len().saturating_add(1);
                room = room.checked_sub(more).ok_or(Error::TooLarge)?;
                head.try_reserve(more).map_err(|_unavailable| Error::OutOfMemory)?;
                head.extend_from_slice(own);
                head.push(b'\n');
            }
        }
        // (Where the one that is meant is not there, the first is as good as any.)
        let is_there = tracks.iter().any(|own| Some(own.id.into()) == usual);
        let first = tracks.first().map(|own| own.id.into());
        for own in tracks.iter_mut() {
            own.is_default = Some(own.id.into()) == if is_there { usual } else { first };
        }
        for own in &mut all.lines {
            own.finish(length);
        }
        Ok(all)
    }

    fn one(&self, track: usize, number: usize) -> Option<(&Line, &Own)> {
        let line = self.lines.get(track)?;
        Some((line, line.all.get(number)?))
    }

    pub(crate) fn count(&self, track: usize) -> usize {
        self.lines.get(track).map_or(0, |own| own.all.len())
    }

    pub(crate) fn sample(&self, track: usize, number: usize) -> Option<Sample> {
        let (line, own) = self.one(track, number)?;
        let next = line.all.get(line.later(own.shown));
        Some(Sample {
            at: own.at,
            size: own.size,
            form: 0,
            shown: own.shown,
            until: next.map(|own| own.shown),
            begins: Some(true),
        })
    }

    pub(crate) fn begin(&self, track: usize, number: usize) -> Option<usize> {
        self.one(track, number).map(|_| number)
    }

    pub(crate) fn at(&self, track: usize, time: i64) -> Shown {
        let later = self.lines.get(track).map_or(0, |own| own.later(time));
        later.checked_sub(1).map_or(Shown::Nothing, Shown::Sample)
    }

    /// Takes one out of its packets: as many bytes as its first two say that it has.
    pub(crate) fn unpack(
        &self,
        (track, number): (usize, usize),
        bytes: &[u8],
        to: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let (line, own) = self.one(track, number).ok_or(Error::Invalid("no such sample"))?;
        let few = usize::try_from(own.size).unwrap_or(usize::MAX);
        let bytes = bytes.get(..few).unwrap_or(bytes);
        let stream = Stream { id: PARTS, part: FIRST.wrapping_add(line.number) };
        let mut one = One { stream, from: to.len(), to, is_whole: false };
        let end = own.at.saturating_add(distance(bytes, &[]));
        Walk::new((Form::Disc, own.at), end).read(bytes, end, &mut one)?;
        if one.is_whole { Ok(()) } else { Err(Error::Truncated) }
    }
}

impl Line {
    fn add(&mut self, own: Own, room: &mut usize) -> Result<(), Error> {
        if self.all.last().is_some_and(|last| last.shown.abs_diff(own.shown) < SAME) {
            return Ok(());
        }
        reserve(&mut self.all, room)?;
        self.all.push(own);
        Ok(())
    }

    /// Finds how far each goes: up to the next, as the text has them. Then they are put in the order of their times, which some programs do not keep.
    fn finish(&mut self, length: u64) {
        let mut next = length;
        for own in self.all.iter_mut().rev() {
            let most = own.at.saturating_add(MOST).min(length.max(own.at));
            let end = if next > own.at { next.min(most) } else { most };
            own.size = u32::try_from(end.saturating_sub(own.at)).unwrap_or(0);
            next = own.at;
        }
        self.all.sort_unstable();
    }

    /// The first one that is shown after this time.
    fn later(&self, time: i64) -> usize {
        self.all.partition_point(|own| own.shown <= time)
    }
}

/// One that is put together.
struct One<'a> {
    stream: Stream,
    /// Where it begins in `to`.
    from: usize,
    to: &'a mut Vec<u8>,
    is_whole: bool,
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
        self.to.try_reserve(own.len()).map_err(|_unavailable| Error::OutOfMemory)?;
        self.to.extend_from_slice(own);
        let all = self.to.get(self.from..).unwrap_or_default();
        let long = all.first_chunk().map(|own| usize::from(u16::from_be_bytes(*own)));
        if let Some(long) = long.filter(|own| *own <= all.len()) {
            self.to.truncate(self.from.saturating_add(long));
            self.is_whole = true;
        }
        Ok(!self.is_whole)
    }
}
