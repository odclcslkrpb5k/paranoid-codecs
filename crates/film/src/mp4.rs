//! MP4 and MOV (ISO/IEC 14496-12, and Apple's `QuickTime` File Format): boxes in boxes, with a table of contents in `moov`,
//! or, of films in fragments, in a `moof` before each.

use crate::boxes::{HEADER, SHORT_HEADER, Span, boxes, eight, first, four, header, two};
use crate::entry::put;
use crate::facts::{self, Light};
use crate::note::{About, Notes, Value};
use crate::note_mp4::{From, read as notes, times};
use crate::tables::{Begin, Packet, Tables};
use crate::{Colour, Crop, Error, Kind, Layout, Limits, Sample, Shown, Sound, Track, wide as long};

/// The most tracks a film may have: each is asked by its number, and a fragment looks for its track among them.
const MOST_TRACKS: usize = 256;

/// The most samples looked at for one that is shown at some time. Those of one time lie as near each other as a codec can
/// put them out of order, which is 16 pictures; more are looked at only where a table says strange things.
const MOST_LOOKED_AT: usize = 1 << 10;

/// The most bytes that a file may have to name the kinds of film that it is: a thousand of them.
const MOST_BRANDS: u64 = 1 << 12;

/// The kinds of boxes a file of this family begins with.
const BEGINNINGS: [[u8; 4]; 9] =
    [*b"ftyp", *b"styp", *b"moov", *b"mdat", *b"free", *b"skip", *b"wide", *b"pnot", *b"sidx"];

/// Whether these are the first bytes of such a file.
pub(crate) fn is_one(bytes: &[u8]) -> bool {
    header(bytes).is_some_and(|(_, kind, _)| BEGINNINGS.contains(&kind))
}

/// Where reading stands.
#[derive(Debug, Default)]
enum State {
    /// At the header of a box, at the file's top.
    #[default]
    Between,
    /// Within a box that is kept, which begins at `from` and ends at `to`.
    In { part: Part, from: u64, to: u64 },
}

/// What is kept of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// `ftyp`: which kinds of film it is.
    Brands,
    /// `moov`.
    Index,
    /// `moof`.
    Fragment,
}

/// A sample of a fragment.
#[derive(Debug, Clone, Copy)]
struct Record {
    at: u64,
    size: u32,
    form: u32,
    /// When it is decoded, or the one before it if that is later: so they are in order.
    decoded: i64,
    shown: i64,
    begins: bool,
}

/// What a fragment's samples are where it does not say.
#[derive(Debug, Clone, Copy, Default)]
struct Usual {
    form: u32,
    long: u32,
    size: u32,
    flags: u32,
}

/// What is known of a track's samples.
#[derive(Debug)]
struct Own {
    id: u32,
    tables: Option<Tables>,
    /// How many samples those are of.
    in_tables: usize,
    records: Vec<Record>,
    usual: Usual,
    /// When the next is decoded, as the file has it.
    clock: i64,
    /// When all that are known are decoded.
    ends: i64,
    /// The least and the most that a sample is shown after it is decoded.
    spread: (i64, i64),
    /// What the edit list adds to each time.
    moved: i64,
}

/// A film of this family, as far as it is known.
#[derive(Debug, Default)]
pub(crate) struct Mp4 {
    state: State,
    /// Where the next box begins, or what is wanted of this one.
    at: u64,
    /// `moov`, as it lies in the file: tables are looked up in it.
    index: Vec<u8>,
    /// A fragment's box, while it is read.
    fragment: Vec<u8>,
    /// `ftyp`, whose second four bytes, a version, have the first name once more: so all names follow each other from there.
    brands: Vec<u8>,
    is_known: bool,
    /// What was an index, and is free now: where it begins and ends, without its header.
    given_up: Option<(u64, u64)>,
    in_fragments: bool,
    /// Samples come before the index.
    is_late: bool,
    own: Vec<Own>,
    records: usize,
    /// Where the last of the fragments' samples ends.
    farthest: u64,
    pub(crate) skipped: usize,
    pub(crate) notes: Notes,
}

/// What `bytes`, which lie at `from`, have of what begins at `at`.
fn past(bytes: &[u8], from: u64, at: u64) -> &[u8] {
    let skip = usize::try_from(at.saturating_sub(from)).unwrap_or(usize::MAX);
    bytes.get(skip..).unwrap_or_default()
}

fn size(own: u64) -> usize {
    usize::try_from(own).unwrap_or(usize::MAX)
}

impl Mp4 {
    /// Goes on with bytes that lie at `from`: where the next it wants lie, and how many; or `None` if it is done.
    pub(crate) fn read(
        &mut self,
        (from, bytes): (u64, &[u8]),
        length: u64,
        limits: Limits,
        tracks: &mut Vec<Track>,
    ) -> Result<Option<(u64, usize)>, Error> {
        loop {
            let rest = past(bytes, from, self.at);
            match self.state {
                State::Between => {
                    if self.at >= length {
                        // (One that was given up is better than none.)
                        if let Some((from, to)) = self.given_up.take().filter(|_| !self.is_known) {
                            self.keep(Part::Index, (from, to), limits)?;
                            // (What is at hand lies after it.)
                            return Ok(Some((from, size(to.saturating_sub(from)))));
                        }
                        let is_all = self.is_known && self.farthest <= length;
                        return if is_all { Ok(None) } else { Err(Error::Truncated) };
                    }
                    let left = size(length.saturating_sub(self.at));
                    if rest.len() < HEADER.min(left) {
                        return Ok(Some((self.at, HEADER)));
                    }
                    self.enter(rest, length, limits)?;
                }
                State::In { part, from: begins, to } => {
                    let wanted = size(to.saturating_sub(self.at));
                    let there = rest.get(..wanted).unwrap_or(rest);
                    let kept = match part {
                        Part::Brands => &mut self.brands,
                        Part::Index => &mut self.index,
                        Part::Fragment => &mut self.fragment,
                    };
                    kept.try_reserve(there.len()).map_err(|_unavailable| Error::OutOfMemory)?;
                    kept.extend_from_slice(there);
                    self.at = self.at.saturating_add(long(there.len()));
                    if there.len() < wanted {
                        return Ok(Some((self.at, wanted.saturating_sub(there.len()))));
                    }
                    self.state = State::Between;
                    match part {
                        Part::Brands => {
                            if let Some(own) = self.brands.first_chunk_mut::<8>() {
                                let [a, b, c, d, ..] = *own;
                                *own = [a, b, c, d, a, b, c, d];
                            }
                        }
                        Part::Index => {
                            let is_packed = self.unpack(limits)?;
                            self.known(tracks)?;
                            if is_packed {
                                // (Nothing of it lies in the file as it is.)
                                let is_there = |own: &Value| {
                                    !matches!(own, Value::File { .. } | Value::Data { .. })
                                };
                                self.notes.all.retain(|own| is_there(&own.value));
                            }
                            if !self.in_fragments {
                                return Ok(None);
                            }
                        }
                        Part::Fragment => {
                            let data = std::mem::take(&mut self.fragment);
                            self.add(&data, begins, limits)?;
                            self.fragment = data;
                            self.fragment.clear();
                        }
                    }
                }
            }
        }
    }

    /// Reads the header of a box at the file's top, and passes over it unless it is of use.
    fn enter(&mut self, rest: &[u8], length: u64, limits: Limits) -> Result<(), Error> {
        let (head, kind, own) = header(rest).ok_or(Error::Truncated)?;
        let begins = self.at;
        let to = own.map_or(length, |own| begins.saturating_add(own));
        let inside = begins.saturating_add(long(head));
        if to < inside {
            return Err(Error::Invalid("a box shorter than its header"));
        }
        // A program that writes a new index at the end makes the old one free; some did and wrote none.
        let is_free = matches!(&kind, b"free" | b"skip" | b"hoov");
        if is_free && !self.is_known && self.given_up.is_none() {
            let first = rest.get(head..).and_then(header);
            self.given_up = first
                .filter(|own| matches!(&own.1, b"cmov" | b"mvhd") && to <= length)
                .map(|_| (inside, to));
        }
        if to > length {
            if self.given_up.is_some() && &kind == b"mdat" {
                self.at = length;
                return Ok(());
            }
            return Err(Error::Truncated);
        }
        let is_index = &kind == b"moov" && !self.is_known;
        let is_fragment = &kind == b"moof" && self.in_fragments;
        let has_brands = &kind == b"ftyp" && self.brands.is_empty() && !self.is_known;
        self.is_late |= &kind == b"mdat" && !self.is_known;
        let part = if is_index {
            Part::Index
        } else if is_fragment {
            Part::Fragment
        } else if has_brands && to.saturating_sub(inside) <= MOST_BRANDS {
            Part::Brands
        } else {
            self.at = to;
            return Ok(());
        };
        self.keep(part, (inside, to), limits)?;
        if let State::In { from, .. } = &mut self.state {
            *from = begins;
        }
        Ok(())
    }

    /// From here on what lies from one place to another is kept.
    fn keep(&mut self, part: Part, (from, to): (u64, u64), limits: Limits) -> Result<(), Error> {
        if size(to.saturating_sub(from)) > limits.index.saturating_sub(self.taken()) {
            return Err(Error::TooLarge);
        }
        self.state = State::In { part, from, to };
        self.at = from;
        Ok(())
    }

    pub(crate) fn layout(&self) -> Option<Layout> {
        self.is_known.then_some(match (self.in_fragments, self.is_late) {
            (true, _) => Layout::Fragments,
            (false, true) => Layout::IndexLast,
            (false, false) => Layout::IndexFirst,
        })
    }

    /// How much memory is taken.
    fn taken(&self) -> usize {
        self.index.len().saturating_add(self.records.saturating_mul(size_of::<Record>()))
    }

    /// Unpacks `moov` if it is compressed, as `QuickTime` could write it (`QuickTime` File Format, "Compressed movie resources"), and tells whether it was.
    /// In `cmov` there are `dcom`, how it is compressed, and `cmvd`: how long it was, and then a stream of a whole other `moov`.
    fn unpack(&mut self, limits: Limits) -> Result<bool, Error> {
        let all = Span { from: 0, to: self.index.len() };
        let Some(packed) = first(&self.index, all, *b"cmov") else { return Ok(false) };
        let how =
            first(&self.index, packed, *b"dcom").and_then(|own| own.of(&self.index).first_chunk());
        let own = first(&self.index, packed, *b"cmvd").and_then(|own| own.of(&self.index).get(4..));
        // (Nothing but zlib was ever used.)
        let (Some(b"zlib"), Some(own)) = (how, own) else {
            return Err(Error::Invalid("a film without tracks"));
        };
        let room = limits.index.saturating_sub(self.taken());
        let decoded = paranoid_inflate::zlib(own, room);
        if decoded.data.len() >= room {
            return Err(Error::TooLarge);
        }
        // (Of what is broken, all that came before is of use.)
        let mut all = decoded.data;
        let whole = Span { from: 0, to: all.len() };
        let inner = first(&all, whole, *b"moov").unwrap_or_default();
        all.truncate(inner.to);
        all.drain(..inner.from.min(all.len()));
        self.index = all;
        Ok(true)
    }

    /// Reads `moov`.
    fn known(&mut self, tracks: &mut Vec<Track>) -> Result<(), Error> {
        self.is_known = true;
        let data = &self.index;
        let all = Span { from: 0, to: data.len() };
        let second = first(data, all, *b"mvhd").and_then(|own| clock(own.of(data))).unwrap_or(0);
        let more = first(data, all, *b"mvex");
        let from = From { data, at: self.at.saturating_sub(long(data.len())) };
        notes(&mut self.notes, from, all, (About::Film, (0, 0)))?;
        let made = first(data, all, *b"mvhd").map(|own| times(own.of(data))).unwrap_or_default();
        self.in_fragments = more.is_some();
        for (_, own) in boxes(data, all).filter(|own| &own.0 == b"trak") {
            if tracks.len() >= MOST_TRACKS {
                self.skipped = self.skipped.saturating_add(1);
                continue;
            }
            let Some((track, samples)) = track(data, own, second)? else {
                self.skipped = self.skipped.saturating_add(1);
                continue;
            };
            tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            self.own.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            notes(&mut self.notes, from, own, (About::Track(tracks.len()), made))?;
            tracks.push(track);
            self.own.push(samples);
        }
        if tracks.is_empty() {
            return Err(Error::Invalid("a film without tracks"));
        }
        let usual = more.into_iter().flat_map(|own| boxes(data, own));
        for (_, own) in usual.filter(|own| &own.0 == b"trex") {
            let read = |at| four(own.of(data), at).unwrap_or(0);
            if let Some(track) = self.own.iter_mut().find(|track| track.id == read(4)) {
                track.usual =
                    Usual { form: read(8), long: read(12), size: read(16), flags: read(20) };
            }
        }
        Ok(())
    }

    /// Adds the samples of a fragment, whose `moof` begins at `begins` and holds `data`.
    fn add(&mut self, data: &[u8], begins: u64, limits: Limits) -> Result<(), Error> {
        let all = Span { from: 0, to: data.len() };
        // Where the samples go on that do not say where they lie.
        let mut goes_on = begins;
        for (_, part) in boxes(data, all).filter(|own| &own.0 == b"traf") {
            let Some(head) = first(data, part, *b"tfhd") else { continue };
            let head = head.of(data);
            let (Some(flags), Some(id)) = (four(head, 0), four(head, 4)) else { continue };
            let Some(number) = self.own.iter().position(|own| own.id == id) else { continue };
            let mut fields = Fields { data: head, at: 8 };
            let base = if flags & 1 == 0 { None } else { fields.eight() };
            let Some(own) = self.own.get_mut(number) else { continue };
            let usual = Usual {
                form: fields.four_if(flags & 2 != 0).unwrap_or(own.usual.form),
                long: fields.four_if(flags & 8 != 0).unwrap_or(own.usual.long),
                size: fields.four_if(flags & 0x10 != 0).unwrap_or(own.usual.size),
                flags: fields.four_if(flags & 0x20 != 0).unwrap_or(own.usual.flags),
            };
            // Bit 17: places are counted from this `moof`, and not from the end of the part before.
            let base = base.unwrap_or(if flags & 0x2_0000 == 0 { goes_on } else { begins });
            if let Some(time) = first(data, part, *b"tfdt").and_then(|own| time(own.of(data))) {
                own.clock = time;
            }
            goes_on = base;
            for (_, run) in boxes(data, part).filter(|own| &own.0 == b"trun") {
                let taken = self.index.len().saturating_add(data.len());
                let most = limits.index.saturating_sub(taken).checked_div(size_of::<Record>());
                let room = most.unwrap_or(0).saturating_sub(self.records);
                goes_on =
                    own.run((run.of(data), usual), (base, goes_on), room, &mut self.records)?;
                self.farthest = self.farthest.max(goes_on);
            }
        }
        Ok(())
    }

    /// The kinds of film that it says it is, the first of which it is above all.
    pub(crate) fn brands(&self) -> &[[u8; 4]] {
        self.brands.get(4..).unwrap_or_default().as_chunks().0
    }

    /// Whether something was read that tells what it is. (Files that were made before there were names of kinds have none.)
    pub(crate) fn is_told(&self) -> bool {
        self.is_known || !self.brands.is_empty()
    }

    pub(crate) fn count(&self, track: usize) -> usize {
        self.own.get(track).map_or(0, Own::count)
    }

    pub(crate) fn sample(&self, track: usize, number: usize, whole: bool) -> Option<Sample> {
        let own = self.own.get(track)?;
        let shown = own.times(&self.index, number)?.1;
        let (at, size, form) = own.place(&self.index, number)?;
        let begins = match own.begin(&self.index, number) {
            Begin::At(last) => Some(last == number),
            Begin::Nowhere => Some(false),
            Begin::Unsaid => None,
        };
        let until = own.until(&self.index, number, shown, whole || !self.in_fragments);
        let moved = |time: i64| time.saturating_add(own.moved);
        Some(Sample { at, size, form, shown: moved(shown), until: until.map(moved), begins })
    }

    pub(crate) fn begin(&self, track: usize, number: usize) -> Option<usize> {
        let own = self.own.get(track).filter(|own| number < own.count())?;
        if let Begin::At(own) = own.begin(&self.index, number) { Some(own) } else { None }
    }

    pub(crate) fn at(&self, track: usize, time: i64, whole: bool) -> Shown {
        let Some(own) = self.own.get(track) else { return Shown::Nothing };
        let time = time.saturating_sub(own.moved);
        // What is decoded later is not shown before this.
        if self.in_fragments && !whole && own.ends.saturating_add(own.spread.0) <= time {
            return Shown::NotYet;
        }
        own.at(&self.index, time).map_or(Shown::Nothing, Shown::Sample)
    }
}

impl Own {
    fn count(&self) -> usize {
        self.in_tables.saturating_add(self.records.len())
    }

    fn record(&self, number: usize) -> Option<&Record> {
        self.records.get(number.checked_sub(self.in_tables)?)
    }

    /// When a sample is decoded, and when it is shown.
    fn times(&self, data: &[u8], number: usize) -> Option<(i64, i64)> {
        if let Some(own) = self.record(number) {
            return Some((own.decoded, own.shown));
        }
        self.tables.as_ref()?.times(data, number)
    }

    fn place(&self, data: &[u8], number: usize) -> Option<(u64, u32, usize)> {
        if let Some(own) = self.record(number) {
            let form = usize::try_from(own.form).unwrap_or(0).saturating_sub(1);
            return Some((own.at, own.size, form));
        }
        self.tables.as_ref()?.place(data, number).map(|own| (own.at, own.size, own.form))
    }

    /// The last sample up to this one that decoding can begin with.
    fn begin(&self, data: &[u8], number: usize) -> Begin {
        let before = self.in_tables;
        if let Some(own) = number.checked_sub(before) {
            let own = self.records.get(..=own).unwrap_or_default();
            if let Some(last) = own.iter().rposition(|own| own.begins) {
                return Begin::At(last.saturating_add(before));
            }
        }
        match (&self.tables, before.checked_sub(1)) {
            (Some(tables), Some(last)) => tables.begin(data, number.min(last)),
            _ => Begin::Nowhere,
        }
    }

    /// The last sample that is decoded by a time.
    fn decoded_by(&self, data: &[u8], time: i64) -> Option<usize> {
        let own = self.records.partition_point(|own| own.decoded <= time);
        if let Some(last) = own.checked_sub(1) {
            return Some(last.saturating_add(self.in_tables));
        }
        self.tables.as_ref()?.decoded_by(data, time)
    }

    /// The sample that is shown at a time: of those shown by then the last one. Among those shown at once, the one that is
    /// decoded last.
    fn at(&self, data: &[u8], time: i64) -> Option<usize> {
        // None that is decoded after this is shown by then.
        let last = self.decoded_by(data, time.saturating_sub(self.spread.0))?;
        let mut best: Option<(i64, usize)> = None;
        for number in (0..=last).rev().take(MOST_LOOKED_AT) {
            let (decoded, shown) = self.times(data, number)?;
            if let Some((found, _)) = best
                && decoded.saturating_add(self.spread.1) <= found
            {
                return best.map(|own| own.1);
            }
            if shown <= time && best.is_none_or(|own| shown > own.0) {
                best = Some((shown, number));
            }
        }
        best.map(|own| own.1)
    }

    /// Until when a sample is shown: until another is; and the last one as long as the file says.
    fn until(&self, data: &[u8], number: usize, shown: i64, is_all: bool) -> Option<i64> {
        // None that is decoded by then is shown later than this one.
        let from = self.decoded_by(data, shown.saturating_sub(self.spread.1)).unwrap_or(0);
        let mut next: Option<i64> = None;
        for other in (from..self.count()).take(MOST_LOOKED_AT) {
            let (decoded, own) = self.times(data, other)?;
            if next.is_some_and(|next| decoded.saturating_add(self.spread.0) >= next) {
                return next;
            }
            if own > shown {
                next = Some(next.map_or(own, |next| next.min(own)));
            }
        }
        if next.is_some() || !is_all {
            return next;
        }
        let long = match self.record(number) {
            Some(own) => {
                let after =
                    self.record(number.checked_add(1)?).map_or(self.ends, |own| own.decoded);
                after.saturating_sub(own.decoded)
            }
            None => self.tables.as_ref()?.long(data, number)?,
        };
        (long > 0).then(|| shown.saturating_add(long))
    }

    /// Adds the samples of a `trun`, and says where the last one ends. `room` is for how many there is.
    fn run(
        &mut self,
        (data, usual): (&[u8], Usual),
        (base, goes_on): (u64, u64),
        room: usize,
        records: &mut usize,
    ) -> Result<u64, Error> {
        let (Some(flags), Some(count)) = (four(data, 0), four(data, 4)) else {
            return Ok(goes_on);
        };
        let mut fields = Fields { data, at: 8 };
        let away = fields.four_if(flags & 1 != 0).map(|own| i64::from(own.cast_signed()));
        let mut at = away.map_or(goes_on, |own| base.saturating_add_signed(own));
        let first_flags = fields.four_if(flags & 4 != 0);
        let each = usize::try_from((flags & 0xf00).count_ones()).unwrap_or(0).saturating_mul(4);
        // A run that says more than it has is of those it has. (One may say nothing of each, and so any number.)
        let there = data.len().saturating_sub(fields.at).checked_div(each).unwrap_or(usize::MAX);
        let count = usize::try_from(count).unwrap_or(usize::MAX).min(there);
        if count > room {
            return Err(Error::TooLarge);
        }
        self.records.try_reserve(count).map_err(|_unavailable| Error::OutOfMemory)?;
        *records = records.saturating_add(count);
        for number in 0..count {
            let long = fields.four_if(flags & 0x100 != 0).unwrap_or(usual.long);
            let size = fields.four_if(flags & 0x200 != 0).unwrap_or(usual.size);
            let own = fields.four_if(flags & 0x400 != 0);
            let own = own.or(first_flags.filter(|_| number == 0)).unwrap_or(usual.flags);
            let later = fields.four_if(flags & 0x800 != 0).unwrap_or(0).cast_signed();
            // A fragment may begin before the last one ended. Its times are kept to, or all that come after would be late.
            let shown = self.clock.saturating_add(later.into());
            let decoded = self.ends.max(self.clock);
            let after = shown.saturating_sub(decoded);
            self.spread = (self.spread.0.min(after), self.spread.1.max(after));
            self.clock = self.clock.saturating_add(long.into());
            self.ends = self.ends.max(self.clock);
            self.records.push(Record {
                at,
                size,
                form: usual.form,
                decoded,
                shown,
                // Bit 16: it is no place to begin at.
                begins: own & 0x1_0000 == 0,
            });
            at = at.saturating_add(size.into());
        }
        Ok(at)
    }
}

/// Numbers that are read one after the other.
struct Fields<'a> {
    data: &'a [u8],
    at: usize,
}

impl Fields<'_> {
    fn eight(&mut self) -> Option<u64> {
        let own = eight(self.data, self.at);
        self.at = self.at.saturating_add(8);
        own
    }

    /// The next one, if it is there as the flags say.
    fn four_if(&mut self, is_there: bool) -> Option<u32> {
        if !is_there {
            return None;
        }
        let own = four(self.data, self.at);
        self.at = self.at.saturating_add(4);
        own
    }
}

/// The units of a second in `mvhd` or `mdhd`, which come after two dates.
fn clock(own: &[u8]) -> Option<u32> {
    four(own, if own.first() == Some(&1) { 20 } else { 12 })
}

/// A number after version and flags, which version 1 has in eight bytes.
fn time(own: &[u8]) -> Option<i64> {
    let own = if own.first() == Some(&1) { eight(own, 4)? } else { four(own, 4)?.into() };
    Some(i64::try_from(own).unwrap_or(i64::MAX))
}

/// A track, and what is known of its samples; `None` where it makes no sense. The film counts `film` units a second.
fn track(data: &[u8], own: Span, film: u32) -> Result<Option<(Track, Own)>, Error> {
    let find = |own, kind: &[u8; 4]| first(data, own, *kind);
    let media = || {
        let media = find(own, b"mdia")?;
        let table = find(find(media, b"minf")?, b"stbl")?;
        Some((media, table, find(own, b"tkhd")?, find(table, b"stsd")?))
    };
    let Some((media, table, head, forms)) = media() else { return Ok(None) };
    let head = head.of(data);
    let times = find(media, b"mdhd").map(|own| own.of(data)).unwrap_or_default();
    let is_long = head.first() == Some(&1);
    let (Some(second), Some(id)) = (clock(times), four(head, if is_long { 20 } else { 12 })) else {
        return Ok(None);
    };
    if second == 0 {
        return Ok(None);
    }
    let kind = match find(media, b"hdlr")
        .and_then(|own| four(own.of(data), 8))
        .map(u32::to_be_bytes)
    {
        Some(own) if &own == b"vide" => Kind::Picture,
        Some(own) if &own == b"soun" => Kind::Sound,
        Some(own) if matches!(&own, b"text" | b"sbtl" | b"subt" | b"subp" | b"clcp") => Kind::Text,
        _ => Kind::Other,
    };
    let mut track = Track::new(kind, *b"\0\0\0\0", (0, 0), (second, 1));
    track.id = id;
    track.is_default = four(head, 0).unwrap_or(0) & 1 != 0;
    // The matrix lies after the times, and 16 bytes of layers and loudness.
    (track.turn, track.is_mirrored) =
        head.get(if is_long { 52 } else { 40 }..).and_then(turned).unwrap_or((0, false));
    // (After the units of a second; all bits are set where nobody knows.)
    let long = if times.first() == Some(&1) {
        eight(times, 24).filter(|own| *own != u64::MAX)
    } else {
        four(times, 16).filter(|own| *own != u32::MAX).map(u64::from)
    };
    track.long = long.and_then(|own| i64::try_from(own).ok()).filter(|own| *own > 0);
    let language = two(times, if times.first() == Some(&1) { 32 } else { 20 }).unwrap_or(0);
    track.language = letters(language);
    track.form = usual_form(data, table, forms);
    let packet = describe(&mut track, data, forms)?;
    let Some(tables) = Tables::new(data, table, packet)? else { return Ok(None) };
    let edits = find(own, b"edts").and_then(|own| find(own, b"elst")).map(|own| own.of(data));
    let moved = edit(&mut track, edits.unwrap_or_default(), film);
    let samples = Own {
        id,
        clock: tables.ends(),
        ends: tables.ends(),
        spread: tables.spread,
        in_tables: tables.count(data),
        tables: Some(tables),
        records: Vec::new(),
        usual: Usual::default(),
        moved,
    };
    Ok(Some((track, samples)))
}

/// Three letters of five bits each. (Below that range are Macintosh's own numbers for languages, which are not told.)
pub(crate) fn letters(own: u16) -> Option<[u8; 3]> {
    let letter = |by: u32| (own.wrapping_shr(by) & 31).to_be_bytes()[1].saturating_add(0x60);
    let all = [letter(10), letter(5), letter(0)];
    all.iter().all(u8::is_ascii_lowercase).then_some(all)
}

/// Quarter turns clockwise, and whether it is mirrored from left to right before; `None` for what is neither.
fn turned(matrix: &[u8]) -> Option<(u8, bool)> {
    // Two rows of three numbers: what a step to the right becomes, and what a step down does.
    let sign = |at| four(matrix, at).map(|own| own.cast_signed().signum());
    match (sign(0)?, sign(4)?, sign(12)?, sign(16)?) {
        (1, 0, 0, 1) => Some((0, false)),
        (0, 1, -1, 0) => Some((1, false)),
        (-1, 0, 0, -1) => Some((2, false)),
        (0, -1, 1, 0) => Some((3, false)),
        (-1, 0, 0, 1) => Some((0, true)),
        (0, -1, -1, 0) => Some((1, true)),
        (1, 0, 0, -1) => Some((2, true)),
        (0, 1, 1, 0) => Some((3, true)),
        _ => None,
    }
}

/// What `elst` does to a track: what it adds to each time. It says when the track begins, and which part of it is shown.
fn edit(track: &mut Track, own: &[u8], film: u32) -> i64 {
    let is_long = own.first() == Some(&1);
    let width = if is_long { 20 } else { 12 };
    let count = four(own, 4).and_then(|own| usize::try_from(own).ok()).unwrap_or(0);
    let entries = own.get(8..).unwrap_or_default().chunks_exact(width).take(count);
    // How long, in the film's units; and from which time of the track on, or -1 for nothing.
    let mut entries = entries.filter_map(|own| {
        Some(if is_long {
            (eight(own, 0)?, eight(own, 8)?.cast_signed())
        } else {
            (four(own, 0)?.into(), four(own, 4)?.cast_signed().into())
        })
    });
    let units = |own: u64| {
        let own = u128::from(own).saturating_mul(track.second.0.into());
        i64::try_from(own.checked_div(film.into()).unwrap_or(0)).unwrap_or(i64::MAX)
    };
    let mut late = 0i64;
    let mut shown = None;
    for (long, from) in entries.by_ref() {
        if from >= 0 {
            shown = Some((units(long), from));
            break;
        }
        late = late.saturating_add(units(long));
    }
    let Some((long, from)) = shown else { return 0 };
    // Nothing, at the end, changes nothing.
    track.is_edited = entries.any(|own| own.1 >= 0);
    track.starts = late;
    // (Films in fragments say 0, as they do not know.)
    if long > 0 && !track.is_edited {
        track.ends = Some(late.saturating_add(long));
    }
    late.saturating_sub(from)
}

/// The codecs of `QuickTime` whose samples are kept as they are.
const PLAIN: [[u8; 4]; 4] = [*b"raw ", *b"twos", *b"sowt", *b"NONE"];

/// What `QuickTime` calls MP3: by its name, and by the number that it has in WAV and AVI files.
const MP3: [[u8; 4]; 2] = [*b".mp3", *b"ms\0U"];

/// Its old codecs whose packets are all alike: how many moments each has, and how many bytes for each channel. The first
/// version of a description does not say, so it has to be known.
const PACKED: [([u8; 4], u32, u32); 7] = [
    (*b"ulaw", 1, 1),
    (*b"alaw", 1, 1),
    (*b"ima4", 64, 34),
    (*b"MAC3", 6, 2),
    (*b"MAC6", 6, 1),
    (*b"agsm", 160, 33),
    (*b"Qclp", 160, 35),
];

/// AMR, narrow and wide, and its samples a second. Files say two channels, or none, or another rate: 3GPP leaves both without a meaning (TS 26.244, 6.5).
const PHONES: [([u8; 4], u32); 2] = [(*b"samr", 8_000), (*b"sawb", 16_000)];

/// Bytes of the description of a track of 3GPP's text before the first box in it: 8 that all have, flags, how it is set, the colour behind it, its box,
/// and the first style.
const TIMED: usize = 8 + 4 + 2 + 4 + 8 + 12;
/// The flag among them that says that all its texts are to be shown also to those who want none (`QuickTime` File Format, "Subtitle sample
/// description").
const ALL_FORCED: u32 = 0x8000_0000;

/// `QuickTime`'s codecs whose pictures go by how many bits a pixel has, and by a palette. (Of these, all descriptions are given: the palette may change from
/// one to the next.)
const PAINTED: [[u8; 4]; 6] = [*b"cvid", *b"rle ", *b"rpza", *b"smc ", *b"CRAM", *b"msvc"];

/// How long the palette is that a description of pictures has before its boxes, if it has one: only one of few colours does, and it says so with a 0 where
/// others have the number of a palette that all know, or -1 (`QuickTime` File Format, "Video sample description").
fn palette(all: &[u8]) -> Option<usize> {
    let has_one = matches!(two(all, 74), Some(1 | 2 | 4 | 8)) && two(all, 76) == Some(0);
    let count = usize::from(two(all, 84).filter(|_| has_one)?).saturating_add(1);
    Some(count.saturating_mul(8).saturating_add(8))
}

/// Which description of a track's samples more than half of them have, if one does: some films begin with a still picture of another codec.
fn usual_form(data: &[u8], table: Span, forms: Span) -> usize {
    let count = forms.past(SHORT_HEADER).map_or(0, |own| boxes(data, own).take(2).count());
    let chunks = first(data, table, *b"stsc").and_then(|own| own.past(SHORT_HEADER));
    let Some(chunks) = chunks.filter(|_| count > 1) else { return 0 };
    let all = || chunks.of(data).as_chunks::<12>().0.iter();
    let number = |own: &[u8; 12], at| four(own, at).unwrap_or(0);
    // Each has a say against all others: one that more than half have is left at the end.
    let (mut best, mut ahead) = (1, 0u64);
    // (The last goes on to the last chunk: how many there are is in another table.)
    let places = first(data, table, *b"stco").or_else(|| first(data, table, *b"co64"));
    let last = places.and_then(|own| four(own.of(data), 4)).unwrap_or(0).saturating_add(1);
    let ends = all().skip(1).map(|next| number(next, 0)).chain([last]);
    for (own, end) in all().zip(ends) {
        let chunks = end.saturating_sub(number(own, 0));
        let many = u64::from(chunks).saturating_mul(number(own, 4).into());
        let form = number(own, 8);
        if form == best {
            ahead = ahead.saturating_add(many);
        } else if many > ahead {
            (best, ahead) = (form, many.saturating_sub(ahead));
        } else {
            ahead = ahead.saturating_sub(many);
        }
    }
    let own = usize::try_from(best).unwrap_or(0).saturating_sub(1);
    let is_there = forms.past(SHORT_HEADER).is_some_and(|all| boxes(data, all).nth(own).is_some());
    if is_there { own } else { 0 }
}

/// Reads the description of a track's samples that most of them have, in `stsd`. Of sound it returns how many moments there are in a packet
/// and how many bytes, as far as that is told: sizes of 1 in the tables stand for this.
fn describe(track: &mut Track, data: &[u8], own: Span) -> Result<Option<Packet>, Error> {
    let mut packet = None;
    let version = own.of(data).first().copied().unwrap_or(0);
    let Some((codec, form)) =
        own.past(SHORT_HEADER).and_then(|own| boxes(data, own).nth(track.form))
    else {
        return Ok(None);
    };
    track.codec = codec;
    let all = form.of(data);
    // What comes before the boxes: a picture's 78 bytes, a sound's 28, and 8 of any other.
    let before = match track.kind {
        Kind::Picture => {
            track.size = (two(all, 24).unwrap_or(0).into(), two(all, 26).unwrap_or(0).into());
            if PAINTED.contains(&codec) {
                put(track, *b"stsd", own.past(SHORT_HEADER).unwrap_or_default().of(data))?;
            }
            78usize.saturating_add(palette(all).unwrap_or(0))
        }
        Kind::Sound => {
            let rate = four(all, 24).unwrap_or(0).wrapping_shr(16);
            let channels = u32::from(two(all, 16).unwrap_or(0));
            let bits = u32::from(two(all, 18).unwrap_or(0));
            track.sound = Some(Sound { channels, rate, bits });
            if let Some((_, rate)) = PHONES.iter().find(|own| own.0 == codec) {
                track.sound = Some(Sound { channels: 1, rate: *rate, bits });
            }
            let both = |moments, bytes| {
                Some(Packet { moments: four(all, moments)?, bytes: four(all, bytes)? })
            };
            let (moments, bytes) = if PLAIN.contains(&codec) {
                (1, bits.div_ceil(8))
            } else {
                let known = PACKED.iter().find(|own| own.0 == codec);
                known.map_or((1, 1), |own| (own.1, own.2))
            };
            packet = Some(Packet { moments, bytes: bytes.saturating_mul(channels) });
            // QuickTime's later versions say more, which MP4 never does (its version 1 has one in `stsd` too).
            match two(all, 8) {
                Some(1) if version == 0 => {
                    packet = both(28, 36);
                    44
                }
                Some(2) if version == 0 => {
                    let rate = whole(eight(all, 32).unwrap_or(0));
                    let channels = four(all, 40).unwrap_or(0);
                    let bits = four(all, 48).unwrap_or(0);
                    track.sound = Some(Sound { channels, rate, bits });
                    packet = both(60, 56);
                    64
                }
                _ => 28,
            }
        }
        Kind::Text if codec == *b"tx3g" => {
            // (How all its texts look is in no box of its own: it is given as one of the codec's name.)
            put(track, codec, all.get(8..TIMED).unwrap_or_default())?;
            track.is_forced = four(all, 8).unwrap_or(0) & ALL_FORCED != 0;
            TIMED
        }
        Kind::Text | Kind::Other => 8,
    };
    let inside = form.past(before).unwrap_or_default();
    let setup = inside.of(data);
    track.setup.try_reserve_exact(setup.len()).map_err(|_unavailable| Error::OutOfMemory)?;
    track.setup.extend_from_slice(setup);
    if let Some(own) = track.setup(*b"pasp") {
        let (across, down) = (four(own, 0).unwrap_or(0), four(own, 4).unwrap_or(0));
        if across > 0 && down > 0 {
            track.pixel = (across, down);
        }
    }
    if codec == *b"lpcm" && track.kind == Kind::Sound && version == 0 && two(all, 8) == Some(2) {
        numbers(track, all)?;
    }
    track.colour = track.setup(*b"colr").and_then(colour);
    range(track);
    track.fields = track.setup(*b"fiel").and_then(fields);
    let screen = track.setup(*b"mdcv").and_then(facts::screen);
    let screen = screen.or_else(|| track.setup(*b"SmDm").and_then(facts::screen_of_web));
    let mut light = Light { screen, ..Light::default() };
    // (The second is VP9's, and has a version.)
    let levels = track.setup(*b"clli").or_else(|| track.setup(*b"CoLL")?.get(4..));
    light.levels(levels.unwrap_or_default());
    track.light = light.told();
    if let Some(own) = track.setup(*b"esds").and_then(object).filter(|_| codec == *b"mp4a") {
        track.codec = match own {
            // (AAC of MPEG-4, and of MPEG-2 the three kinds.)
            0x40 | 0x66..=0x68 => codec,
            0x69 | 0x6B => *b"mpga",
            0xA5 => *b"ac-3",
            0xA6 => *b"ec-3",
            0xA9 => *b"dtsc",
            0xAD => *b"Opus",
            _ => *b"????",
        };
    } else if MP3.contains(&codec) {
        track.codec = *b"mpga";
    }
    // (How large what it is read into has to be, and then bits a second at the most and altogether: ISO/IEC 14496-12, 8.5.2.2.)
    track.speed = track.setup(*b"btrt").and_then(|own| four(own, 8)).unwrap_or(0);
    track.crop = track.setup(*b"clap").and_then(|own| crop(own, track.size));
    Ok(packet)
}

/// What `fiel` says (`QuickTime` File Format, "Field/Frame Information"): how many fields there are, and their order.
fn fields(own: &[u8]) -> Option<crate::Fields> {
    let [2, order @ (1 | 6 | 9 | 14), ..] = own else { return None };
    let is_upper_stored_first = matches!(order, 1 | 9);
    Some(crate::Fields { is_upper_stored_first, is_upper_shown_first: matches!(order, 1 | 14) })
}

/// Of plain sound that says itself how its numbers are, as the second version of a description of sound does: calls it by the name that MP4 has for
/// this, and adds its `pcmC`. Any other keeps `lpcm`: numbers without a sign, or in more bytes than they need and in the lower of them.
fn numbers(track: &mut Track, all: &[u8]) -> Result<(), Error> {
    /// What the flags say (`CoreAudio`'s `kAudioFormatFlagIs...`): numbers with a point,
    const POINT: u32 = 1;
    /// the highest byte first,
    const HIGH_FIRST: u32 = 2;
    /// with a sign,
    const SIGNED: u32 = 4;
    /// and the bits that are used are the highest.
    const HIGH: u32 = 16;
    let (Some(sound), Some(flags), Some(bytes)) = (track.sound, four(all, 52), four(all, 56))
    else {
        return Ok(());
    };
    let every = bytes.checked_div(sound.channels).unwrap_or(0);
    let Some(bits) = every.checked_mul(8).and_then(|own| u8::try_from(own).ok()) else {
        return Ok(());
    };
    let is_whole = every.checked_mul(sound.channels) == Some(bytes) && four(all, 60) == Some(1);
    let is_plain = sound.bits.div_ceil(8) == every || flags & HIGH != 0;
    let is_real = flags & POINT != 0;
    let is_known = if is_real {
        sound.bits == bits.into() && matches!(bits, 32 | 64)
    } else {
        flags & SIGNED != 0 && (8..=32).contains(&bits)
    };
    if is_whole && is_plain && is_known {
        track.codec = if is_real { *b"fpcm" } else { *b"ipcm" };
        put(track, *b"pcmC", &[0, 0, 0, 0, u8::from(flags & HIGH_FIRST == 0), bits])?;
    }
    Ok(())
}

/// What kind of sound an `esds` says it is of, by the numbers of the MP4 registration authority: it is the first thing in the second of two
/// parts, one within the other.
fn object(own: &[u8]) -> Option<u8> {
    // (Each part has its kind, and then its length in up to four bytes, of which all but the last have the upper bit.)
    let part = |own: &[u8], kind: u8| -> Option<usize> {
        let (first, rest) = own.split_first()?;
        let long = rest
            .iter()
            .take(3)
            .take_while(|own| **own & 0x80 != 0)
            .fold(0usize, |all, _| all.saturating_add(1));
        (*first == kind).then(|| long.saturating_add(2))
    };
    // (Four bytes of version and flags.)
    let own = own.get(4..)?;
    let own = own.get(part(own, 3)?..)?;
    let (&[_, _, flags], mut rest) = own.split_first_chunk()?;
    if flags & 0x80 != 0 {
        rest = rest.get(2..)?;
    }
    if flags & 0x40 != 0 {
        let (long, more) = rest.split_first()?;
        rest = more.get(usize::from(*long)..)?;
    }
    if flags & 0x20 != 0 {
        rest = rest.get(2..)?;
    }
    rest.get(part(rest, 4)?).copied()
}

/// The whole part of a number that is kept in 64 bits with its point moved, from those bits: a rate of sound.
fn whole(bits: u64) -> u32 {
    // The sign, 11 bits that say how far (1023 for not at all), and 52 bits after the point, before which is 1.
    let Some(far) = bits.wrapping_shr(52).checked_sub(1023) else { return 0 };
    let all = bits & ((1 << 52) - 1) | 1 << 52;
    let Some(by) = 52u64.checked_sub(far).and_then(|by| u32::try_from(by).ok()) else { return 0 };
    u32::try_from(all.wrapping_shr(by)).unwrap_or(0)
}

/// Whether samples use all of their range, as Avid's programs say it, if nothing else does: after its name and version, which are in it once more, 1 for
/// black at 16 of 255, and 2 for all.
fn range(track: &mut Track) {
    let is_full = match track.setup(*b"ACLR").and_then(|own| four(own, 8)) {
        Some(1) => Some(false),
        Some(2) => Some(true),
        _ => return,
    };
    let none = Colour { primaries: 2, transfer: 2, matrix: 2, is_full };
    let own = track.colour.get_or_insert(none);
    own.is_full = own.is_full.or(is_full);
}

fn colour(own: &[u8]) -> Option<Colour> {
    let is_full = match own.first_chunk::<4>()? {
        b"nclx" => Some(own.get(10)? & 0x80 != 0),
        // QuickTime's, which says nothing of it.
        b"nclc" => None,
        _ => return None,
    };
    let read = |at| two(own, at);
    Some(Colour { primaries: read(4)?, transfer: read(6)?, matrix: read(8)?, is_full })
}

/// The part of a picture that is meant to be seen: whole pixels, rounded down where the file has fractions, and only what
/// lies in the picture.
fn crop(own: &[u8], (wide, high): (u32, u32)) -> Option<Crop> {
    // Width, height, and how far the middle is from the picture's, to the right and down; each as one number over another.
    let part =
        |at: usize| Some((four(own, at)?, four(own, at.checked_add(4)?).filter(|own| *own > 0)?));
    let side = |long: usize, off: usize, all: u32| {
        let (long, over) = part(long)?;
        let long = long.checked_div(over)?;
        let (off, by) = part(off)?;
        let off = i64::from(off.cast_signed()).checked_div(by.into())?;
        let from = i64::from(all.checked_sub(long)?).checked_div(2)?.checked_add(off)?;
        let from = u32::try_from(from).ok()?;
        (long > 0 && from.checked_add(long)? <= all).then_some((from, long))
    };
    let (x, width) = side(0, 16, wide)?;
    let (y, height) = side(8, 24, high)?;
    Some(Crop { x, y, width, height })
}
