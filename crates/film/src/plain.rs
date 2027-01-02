//! Files of sound alone that say in chunks what it is, and have all of it in one: WAV (RIFF, RF64, W64), AIFF, CAF, Sun's AU,
//! DSDIFF and DSF, and Sony's two for ATRAC.
//!
//! Where a sample lies is reckoned, as all of them are as long as each other; only CAF has a table for sound where they are not. DSDIFF
//! may have one for frames that are packed, or else those are gone through by their heads.

use crate::bare::Bare;
use crate::boxes::{eight, four, two};
use crate::disc::{self, Disc};
use crate::entry::put;
use crate::id3::Tag;
use crate::line::{Line, One};
use crate::names::of_wave;
use crate::note::{About, Head, Letters, Notes};
use crate::sony;
use crate::{Container, Error, Kind, Sample, Shown, Sound, Track, wide};

/// The most bytes of a chunk that is read, with its head: all are far smaller but for pictures and what nobody knows, which are passed over.
const PIECE: usize = crate::bare::PIECE;
/// Moments of plain sound that are handed out at once: a tenth of a second, as a frame of most codecs. Fewer if that is more than `BYTES`.
const MOMENTS: u32 = 4096;
const BYTES: u32 = 1 << 15;
/// The most bytes that one packet's entry in CAF's table has: two numbers of 7 bits a byte.
const ENTRY: usize = 20;
/// The size that is written where nobody knew it: the file was made while it was sent.
const UNKNOWN: u64 = 0xFFFF_FFFF;
/// What Sony's W64 has after four letters for its first two names, and for all others.
const W64: [u8; 12] = [0x2E, 0x91, 0xCF, 0x11, 0xA5, 0xD6, 0x28, 0xDB, 0x04, 0xC1, 0x00, 0x00];

/// What kind of file it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// RIFF, and RF64 or BW64, which have the sizes that are too large for it in a chunk of their own.
    Wav,
    W64,
    /// And whether it is AIFF-C, which can have codecs.
    Aiff(bool),
    Caf,
    Au,
    Dsdiff,
    Dsf,
    Aea,
    Oma,
}

/// How samples lie in it.
#[derive(Debug)]
pub(crate) enum Rows {
    Unknown,
    /// So many blocks each, of so many bytes and so many moments of sound.
    Same {
        blocks: u32,
        bytes: u32,
        moments: u32,
    },
    /// As a table has them, from the beginning of the sound on.
    Told(Line),
}

/// What comes of a part that was gone on with.
enum Step {
    /// It is over, or something of it was read.
    Again,
    Wants(u64, usize),
    /// There is none.
    Over,
}

/// The table of CAF, while it is read.
#[derive(Debug, Clone, Copy)]
struct Table {
    end: u64,
    /// How many packets are left; and where the next begins, and when.
    left: u64,
    at: u64,
    shown: i64,
}

/// How far packed frames of DSDIFF were found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frames {
    /// All, or there are none. (Then there is no sound that is packed, or it was not come to.)
    Known,
    /// Where they are, but a table may come after them.
    Later,
    /// They are gone through, up to here.
    Walk(u64),
}

/// A file of this kind, as far as it is known.
#[derive(Debug)]
pub(crate) struct Plain {
    form: Form,
    at: u64,
    rows: Rows,
    /// Where the sound begins and ends.
    data: Option<(u64, u64)>,
    /// How long it is by RF64's own chunk.
    long: Option<u64>,
    /// The whole was not known when its head was written.
    is_open: bool,
    /// What there is, until both this and `data` are known.
    track: Option<Track>,
    /// Bytes and moments of a packet by CAF, or 0; and sound that is not to be heard at the beginning.
    each: (u32, u32),
    before: i64,
    table: Option<Table>,
    room: usize,
    /// Sound whose frames tell themselves how long they are, and whether all of them were read.
    bare: Option<(Bare, bool)>,
    /// A tag of another kind that some put into a chunk.
    tag: Option<(Tag, u64)>,
    is_cut: bool,
    /// Sound of one bit a sample.
    disc: Disc,
    frames: Frames,
    pub(crate) notes: Notes,
}

pub(crate) fn low_two(own: &[u8], at: usize) -> Option<u16> {
    own.get(at..)?.first_chunk().map(|own| u16::from_le_bytes(*own))
}

pub(crate) fn low_four(own: &[u8], at: usize) -> Option<u32> {
    own.get(at..)?.first_chunk().map(|own| u32::from_le_bytes(*own))
}

pub(crate) fn low_eight(own: &[u8], at: usize) -> Option<u64> {
    own.get(at..)?.first_chunk().map(|own| u64::from_le_bytes(*own))
}

/// Which kind a file is that begins so; there have to be 40 bytes, or all.
fn form(own: &[u8]) -> Option<Form> {
    let kind = own.get(8..12);
    match own.first_chunk::<4>()? {
        b"RIFF" | b"RF64" | b"BW64" if kind == Some(b"WAVE") => Some(Form::Wav),
        b"riff" if own.get(4..16) == Some(&W64) => Some(Form::W64),
        b"FORM" if kind == Some(b"AIFF") => Some(Form::Aiff(false)),
        b"FORM" if kind == Some(b"AIFC") => Some(Form::Aiff(true)),
        b"caff" if own.get(4..6) == Some(&[0, 1]) => Some(Form::Caf),
        b".snd" => Some(Form::Au),
        b"FRM8" if own.get(12..16) == Some(b"DSD ") => Some(Form::Dsdiff),
        b"DSD " if low_eight(own, 4) == Some(28) => Some(Form::Dsf),
        &sony::DISC if sony::disc(own).is_some() => Some(Form::Aea),
        b"EA3\x01" | b"ea3\x03" => Some(Form::Oma),
        _ => None,
    }
}

/// A whole number out of one with a point of 80 bits, as AIFF has its rate.
fn extended(own: &[u8]) -> Option<u32> {
    let power = two(own, 0)?.checked_sub(16_383)?;
    let shift = 63u32.checked_sub(power.into())?;
    u32::try_from(eight(own, 2)?.wrapping_shr(shift)).ok()
}

/// A rate that is written as a number with a point of 64 bits.
fn real(own: &[u8]) -> Option<u32> {
    let rate = f64::from_bits(eight(own, 0)?);
    crate::ebml::floor(rate).and_then(|own| u32::try_from(own).ok())
}

/// A track of sound, unless it has no rate or no channels.
pub(crate) fn track(codec: [u8; 4], (rate, channels, bits): (u32, u32, u32)) -> Option<Track> {
    if rate == 0 || channels == 0 {
        return None;
    }
    let mut own = Track::new(Kind::Sound, codec, (0, 0), (rate, 1));
    own.sound = Some(Sound { channels, rate, bits });
    Some(own)
}

/// Says of plain numbers how they are stored, as MP4 does: in so many bytes, the lowest first or not.
pub(crate) fn numbers(own: &mut Track, bytes: u32, is_low: bool) -> Result<(), Error> {
    let bits = u8::try_from(bytes.saturating_mul(8)).unwrap_or(0);
    put(own, *b"pcmC", &[0, 0, 0, 0, u8::from(is_low), bits])
}

/// So many blocks of these as are handed out at once.
pub(crate) fn same(bytes: u32, moments: u32) -> Rows {
    let most = BYTES.checked_div(bytes).unwrap_or(1);
    let blocks = MOMENTS.checked_div(moments).unwrap_or(1).min(most).max(1);
    if bytes == 0 || moments == 0 { Rows::Unknown } else { Rows::Same { blocks, bytes, moments } }
}

/// The names that WAV's texts have in `LIST`, and AIFF's chunks; and what they are called here.
const TEXTS: [([u8; 4], &str); 15] = [
    (*b"INAM", "title"),
    (*b"IART", "artist"),
    (*b"IPRD", "album"),
    (*b"ICMT", "comment"),
    (*b"ICRD", "date"),
    (*b"IGNR", "genre"),
    (*b"ITRK", "track"),
    (*b"IPRT", "track"),
    (*b"ISFT", "software"),
    (*b"ICOP", "copyright"),
    (*b"IENG", "engineer"),
    (*b"NAME", "title"),
    (*b"AUTH", "author"),
    (*b"ANNO", "comment"),
    (*b"(c) ", "copyright"),
];

/// A name of four letters as text.
fn letters(own: &[u8; 4]) -> &str {
    let known = TEXTS.iter().find(|all| all.0 == *own).map(|own| own.1);
    known.unwrap_or_else(|| std::str::from_utf8(own).unwrap_or("????").trim_end())
}

/// Without the zeros and blanks that fill it up.
pub(crate) fn filled(own: &[u8]) -> &[u8] {
    let end = own.iter().position(|own| *own == 0).unwrap_or(own.len());
    own.get(..end).unwrap_or(own).trim_ascii()
}

impl Plain {
    /// Of a file that begins so; `None` if it is none of these.
    pub(crate) fn new(own: &[u8], room: usize) -> Option<Self> {
        let form = form(own)?;
        let (at, is_open) = match form {
            Form::Wav => (12, matches!(low_four(own, 4), Some(0 | u32::MAX))),
            Form::W64 => (40, low_eight(own, 16) == Some(0)),
            Form::Aiff(_) => (12, false),
            Form::Caf => (8, false),
            Form::Au | Form::Aea | Form::Oma => (0, false),
            Form::Dsdiff => (16, false),
            Form::Dsf => (28, false),
        };
        Some(Self {
            form,
            at,
            rows: Rows::Unknown,
            data: None,
            long: None,
            is_open,
            track: None,
            each: (0, 0),
            before: 0,
            table: None,
            room,
            bare: None,
            tag: None,
            is_cut: false,
            disc: Disc::default(),
            frames: Frames::Known,
            notes: Notes::default(),
        })
    }

    pub(crate) fn container(&self) -> Container {
        match self.form {
            Form::Wav | Form::W64 => Container::Wav,
            Form::Aiff(_) => Container::Aiff,
            Form::Caf => Container::Caf,
            Form::Au => Container::Au,
            Form::Dsdiff => Container::Dsdiff,
            Form::Dsf => Container::Dsf,
            Form::Aea => Container::Aea,
            Form::Oma => Container::Oma,
        }
    }

    /// The name of the chunk here, how long its head is, and how long what is in it; and what lies between it and the next. `None` says one thing only: there
    /// are too few bytes to tell. What can never be a head goes on to the end of all.
    fn head(&self, own: &[u8]) -> Option<([u8; 4], u64, u64, u64)> {
        let name = *own.first_chunk()?;
        Some(match self.form {
            Form::Wav => {
                let size = u64::from(low_four(own, 4)?);
                (name, 8, size, size & 1)
            }
            Form::Aiff(_) => {
                let size = u64::from(four(own, 4)?);
                (name, 8, size, size & 1)
            }
            Form::W64 => {
                let size = low_eight(own, 16)?.saturating_sub(24);
                (name, 24, size, size.wrapping_neg() & 7)
            }
            // (-1 for the sound: up to the end.)
            Form::Caf => (name, 12, eight(own, 4)?, 0),
            Form::Au => (name, 0, four(own, 4)?.into(), 0),
            Form::Dsdiff => {
                let size = eight(own, 4)?;
                (name, wide(disc::HEAD), size, size & 1)
            }
            Form::Aea => (name, 0, sony::HEAD, 0),
            // (A tag as MP3 has it may come first.)
            Form::Oma if name.starts_with(b"ea3") => match Tag::new(own, 0) {
                Some((tag, _)) => (*b"ID3 ", 0, tag.end(), 0),
                None if own.len() < crate::id3::HEAD => return None,
                None => (name, 0, u64::MAX, 0),
            },
            Form::Oma if name.starts_with(b"EA3") => (name, 0, two(own, 4)?.into(), 0),
            // (Nothing that is known: there is no more.)
            Form::Oma => (name, 0, u64::MAX, 0),
            // (Its size is that of the head too.)
            Form::Dsf => {
                (name, wide(disc::HEAD), low_eight(own, 4)?.saturating_sub(wide(disc::HEAD)), 0)
            }
        })
    }

    /// Reads the chunks in these bytes, which are those from its place on. Returns which are wanted next, or `None` if there are no more.
    pub(crate) fn read(
        &mut self,
        (from, bytes): (u64, &[u8]),
        length: u64,
        tracks: &mut Vec<Track>,
    ) -> Result<Option<(u64, usize)>, Error> {
        loop {
            let own = usize::try_from(self.at.saturating_sub(from)).ok();
            let own = own.and_then(|own| bytes.get(own..)).unwrap_or_default();
            let left = length.saturating_sub(self.at);
            if let Some(table) = self.table {
                let is_all = wide(own.len()) >= table.end.min(length).saturating_sub(self.at);
                if self.entries(table, own, is_all)? {
                    self.is_cut |= table.end > length;
                    self.table = None;
                    self.at = table.end;
                    self.told(tracks)?;
                } else if !is_all && own.len() < PIECE {
                    return Ok(Some((self.at, PIECE)));
                } else if is_all {
                    // (It has fewer than it says.)
                    self.table = None;
                    self.at = table.end;
                }
                continue;
            }
            match self.within((from, bytes), length, tracks)? {
                Step::Again => continue,
                Step::Wants(at, size) => return Ok(Some((at, size))),
                Step::Over => {}
            }
            if let Some(own) = self.of_bits((own, left), length) {
                match own {
                    Step::Again => continue,
                    Step::Wants(at, size) => return Ok(Some((at, size))),
                    Step::Over => return self.done(tracks),
                }
            }
            let is_last = left < 8 || self.is_open_end() && self.data.is_some();
            if is_last && self.none_told() {
                continue;
            }
            if is_last {
                return self.done(tracks);
            }
            let Some((name, head, size, gap)) = self.head(own) else {
                // (Once all are here that a head can have, or that are left, there is none.)
                if own.len() < PIECE && wide(own.len()) < left {
                    return Ok(Some((self.at, PIECE)));
                }
                if self.none_told() {
                    continue;
                }
                return self.done(tracks);
            };
            let inside = self.at.saturating_add(head);
            let end = inside.saturating_add(size);
            if self.is_sound(name) {
                let least = if self.form == Form::Aea { sony::NEEDED } else { 40 };
                if own.len() < least && left > wide(own.len()) {
                    return Ok(Some((self.at, PIECE)));
                }
                self.at = self.sound(own, (inside, size), length)?.saturating_add(gap);
                self.told(tracks)?;
                continue;
            }
            if matches!(&name, b"id3 " | b"ID3 ") && end <= length {
                if own.len() < 40 && left > wide(own.len()) {
                    return Ok(Some((self.at, PIECE)));
                }
                self.at = end.saturating_add(gap);
                let own = usize::try_from(head).ok().and_then(|head| own.get(head..));
                if let Some((tag, at)) = Tag::new(own.unwrap_or_default(), inside) {
                    self.tag = Some((tag, self.at));
                    self.at = at;
                }
                continue;
            }
            // Of what is not known, or is larger than all that is read, nothing is wanted.
            if name == *b"pakt" && self.form == Form::Caf {
                let Some(told) = own.get(12..36) else {
                    if end > length {
                        return self.done(tracks);
                    }
                    if size < 24 {
                        self.at = end;
                        continue;
                    }
                    return Ok(Some((self.at, PIECE)));
                };
                self.packets(told, end);
                self.told(tracks)?;
                continue;
            }
            if self.is_known(name) && size <= wide(PIECE.saturating_sub(24)) {
                let to = usize::try_from(head.saturating_add(size)).unwrap_or(usize::MAX);
                let Some(all) = own.get(..to) else {
                    if end > length {
                        self.is_cut = true;
                        return self.done(tracks);
                    }
                    return Ok(Some((self.at, PIECE)));
                };
                let all = all.get(usize::try_from(head).unwrap_or(0)..).unwrap_or_default();
                self.chunk(name, all)?;
                self.told(tracks)?;
            }
            self.at = end.saturating_add(gap);
        }
    }

    /// Goes on with what lies in a chunk and is read in parts: frames of sound, or a tag.
    fn within(
        &mut self,
        (from, bytes): (u64, &[u8]),
        length: u64,
        tracks: &mut Vec<Track>,
    ) -> Result<Step, Error> {
        if let Some((bare, is_read)) = self.bare.as_mut().filter(|own| !own.1) {
            match bare.read((from, bytes), length, tracks) {
                Ok(Some((at, size))) => return Ok(Step::Wants(at, size)),
                Ok(None) => *is_read = true,
                Err(Error::Unknown) => {
                    // (It is not what the file says, or nothing that is known here.)
                    self.bare = None;
                    self.push(tracks)?;
                }
                Err(own) => return Err(own),
            }
            return Ok(Step::Again);
        }
        if let Frames::Walk(end) = self.frames {
            return self.walk((from, bytes), end, tracks);
        }
        let Some((mut tag, end)) = self.tag else { return Ok(Step::Over) };
        let own = usize::try_from(self.at.saturating_sub(from)).ok();
        let own = own.and_then(|own| bytes.get(own..)).unwrap_or_default();
        let is_all = wide(own.len()) >= length.saturating_sub(self.at);
        if tag.read(&mut self.at, own, is_all, &mut self.notes)? {
            self.tag = Some((tag, end));
            return Ok(Step::Wants(self.at, PIECE));
        }
        (self.tag, self.at) = (None, end);
        Ok(Step::Again)
    }

    /// What only DSDIFF and DSF have, if that is here.
    fn of_bits(&mut self, (own, left): (&[u8], u64), length: u64) -> Option<Step> {
        if !matches!(self.form, Form::Dsdiff | Form::Dsf) {
            return None;
        }
        let (name, _, size, gap) = self.head(own)?;
        // (More is needed of these than their heads.)
        let is_short = own.len() < 40 && left > wide(own.len());
        let inside = self.at.saturating_add(wide(disc::HEAD));
        let end = inside.saturating_add(size);
        if self.form == Form::Dsf {
            // (It has a tag as it is, at the end.)
            if !name.starts_with(b"ID3") {
                return None;
            }
            if is_short {
                return Some(Step::Wants(self.at, PIECE));
            }
            let Some((tag, at)) = Tag::new(own, self.at) else { return Some(Step::Over) };
            (self.tag, self.at) = (Some((tag, length)), at);
            return Some(Step::Again);
        }
        match &name {
            // (Others are within. The first has its kind before them, which is always the same.)
            b"PROP" => self.at = inside.saturating_add(4),
            b"DIIN" => self.at = inside,
            b"DSTI" if self.frames == Frames::Later && end <= length => {
                if is_short {
                    return Some(Step::Wants(self.at, PIECE));
                }
                self.at = self.index(own, (inside, end)).unwrap_or(end.saturating_add(gap));
            }
            _ => return None,
        }
        Some(Step::Again)
    }

    /// If there are packed frames and no table of them, goes back to them.
    fn none_told(&mut self) -> bool {
        let (Frames::Later, Some((from, end))) = (self.frames, self.data) else { return false };
        (self.frames, self.at) = (Frames::Walk(end), from);
        self.rows = Rows::Told(Line::new(0));
        true
    }

    /// DSDIFF's table of frames begins: returns from where on it is read, or nothing if it is not believed.
    fn index(&mut self, own: &[u8], (inside, end): (u64, u64)) -> Option<u64> {
        let from = self.data.map_or(0, |own| own.0);
        // (How many frames there are is told in 18 bytes before the first, which has a head. Where one is could be taken for that, or for what comes after it.)
        let first = eight(own, disc::HEAD).and_then(|own| own.checked_sub(from));
        let at = match first {
            Some(18) => wide(disc::HEAD),
            Some(30) => 0,
            _ => return None,
        };
        let left = end.saturating_sub(inside).checked_div(wide(disc::ENTRY)).unwrap_or(0);
        self.table = Some(Table { end, left, at, shown: 0 });
        self.rows = Rows::Told(Line::new(0));
        Some(inside)
    }

    /// Reads entries of that table: whether all were.
    fn places(&mut self, mut table: Table, own: &[u8], is_all: bool) -> Result<bool, Error> {
        let (Rows::Told(line), Some((from, end))) = (&mut self.rows, self.data) else {
            return Ok(true);
        };
        let mut rest = own;
        while table.left > 0
            && let Some((own, after)) = rest.split_first_chunk::<{ disc::ENTRY }>()
        {
            let at = eight(own, 0).unwrap_or(0).saturating_add(table.at);
            let size = four(own, 8).unwrap_or(0);
            if at < from || at.saturating_add(size.into()) > end {
                // (It makes no sense, or the file is cut off: they are looked for.)
                return Ok(true);
            }
            let one = One {
                at: at.saturating_sub(from),
                size,
                shown: table.shown,
                long: self.each.1,
                begins: true,
            };
            line.push(one, &mut self.room)?;
            table.shown = table.shown.saturating_add(self.each.1.into());
            table.left = table.left.saturating_sub(1);
            rest = after;
        }
        self.at = self.at.saturating_add(wide(own.len().saturating_sub(rest.len())));
        self.table = Some(table);
        if table.left == 0 && table.shown > 0 {
            self.frames = Frames::Known;
        }
        Ok(table.left == 0 || is_all)
    }

    /// Goes through packed frames by their heads.
    fn walk(
        &mut self,
        (from, bytes): (u64, &[u8]),
        end: u64,
        tracks: &mut Vec<Track>,
    ) -> Result<Step, Error> {
        let start = self.data.map_or(0, |own| own.0);
        let mut shown = self.shown();
        while end.saturating_sub(self.at) >= wide(disc::HEAD) {
            // (They may lie before these bytes, as this goes back.)
            let own = self.at.checked_sub(from).and_then(|own| usize::try_from(own).ok());
            let own = own.and_then(|own| bytes.get(own..)).unwrap_or_default();
            let Some((name, size)) = disc::head(own) else {
                return Ok(Step::Wants(self.at, disc::HEAD));
            };
            let at = self.at.saturating_add(wide(disc::HEAD));
            let small = u32::try_from(size).ok().filter(|_| at.saturating_add(size) <= end);
            let Some(size) = small else {
                self.is_cut = true;
                break;
            };
            if let (b"DSTF", Rows::Told(line)) = (&name, &mut self.rows) {
                let at = at.saturating_sub(start);
                let one = One { at, size, shown, long: self.each.1, begins: true };
                line.push(one, &mut self.room)?;
                shown = shown.saturating_add(self.each.1.into());
            }
            self.at = at.saturating_add(size.into()).saturating_add(u64::from(size & 1));
        }
        (self.frames, self.at) = (Frames::Known, u64::MAX);
        self.told(tracks)?;
        Ok(Step::Again)
    }

    /// How long all packed frames are that were found.
    fn shown(&self) -> i64 {
        let Rows::Told(line) = &self.rows else { return 0 };
        i64::try_from(line.count()).unwrap_or(i64::MAX).saturating_mul(self.each.1.into())
    }

    fn done(&self, tracks: &[Track]) -> Result<Option<(u64, usize)>, Error> {
        if self.is_cut {
            return Err(Error::Truncated);
        }
        if tracks.is_empty() {
            Err(Error::Invalid("sound of which nothing is told"))
        } else {
            Ok(None)
        }
    }

    /// Its sound goes up to the end, or nothing that is known comes after it.
    fn is_open_end(&self) -> bool {
        matches!(self.form, Form::Au | Form::Aea | Form::Oma)
    }

    fn is_sound(&self, name: [u8; 4]) -> bool {
        self.data.is_none()
            && match self.form {
                Form::Wav | Form::W64 | Form::Caf | Form::Dsf => name == *b"data",
                Form::Aiff(_) => name == *b"SSND",
                Form::Au | Form::Aea => true,
                Form::Oma => name.starts_with(b"EA3"),
                Form::Dsdiff => matches!(&name, b"DSD " | b"DST "),
            }
    }

    fn is_known(&self, name: [u8; 4]) -> bool {
        match self.form {
            Form::Wav => matches!(&name, b"fmt " | b"ds64" | b"fact" | b"LIST" | b"bext"),
            Form::W64 => matches!(&name, b"fmt " | b"fact" | b"LIST"),
            Form::Aiff(_) => matches!(&name, b"COMM" | b"NAME" | b"AUTH" | b"ANNO" | b"(c) "),
            Form::Caf => matches!(&name, b"desc" | b"kuki" | b"info" | b"chan"),
            Form::Au | Form::Aea | Form::Oma => false,
            Form::Dsdiff => {
                matches!(&name, b"FS  " | b"CHNL" | b"CMPR" | b"DIAR" | b"DITI" | b"COMT")
            }
            Form::Dsf => name == *b"fmt ",
        }
    }

    /// The sound itself: where it is. Returns where it ends.
    fn sound(&mut self, own: &[u8], (inside, size): (u64, u64), length: u64) -> Result<u64, Error> {
        let (from, size, is_open) = match self.form {
            Form::Wav => {
                let is_open = size == UNKNOWN || self.is_open && size == 0;
                let long = self.long.filter(|_| is_open);
                (inside, long.unwrap_or(size), is_open && long.is_none())
            }
            Form::W64 => (inside, size, self.is_open),
            Form::Dsdiff | Form::Dsf => {
                self.of_disc(own.starts_with(b"DST "));
                (inside, size, false)
            }
            // (How much comes before it, for those that wanted it to begin at a round number.)
            Form::Aiff(_) => {
                let skip = u64::from(four(own, 8).unwrap_or(0)).saturating_add(8);
                (inside.saturating_add(skip), size.saturating_sub(skip), false)
            }
            // (How often it was changed.)
            Form::Caf => (inside.saturating_add(4), size.saturating_sub(4), size == u64::MAX),
            Form::Au => {
                self.track = sun(own).map(|(own, rows)| {
                    self.rows = rows;
                    own
                });
                let all = four(own, 8).unwrap_or(0).into();
                (inside.saturating_add(size), all, all == UNKNOWN)
            }
            Form::Aea | Form::Oma => {
                let told = if self.form == Form::Aea {
                    sony::title(&mut self.notes, own)?;
                    sony::disc(own)
                } else {
                    sony::file(own)
                };
                if let Some(told) = told {
                    let (track, rows) = told.track()?;
                    (self.track, self.rows) = (Some(track), rows);
                }
                (inside.saturating_add(size), 0, true)
            }
        };
        let end = if is_open { length } else { from.saturating_add(size) };
        self.is_cut |= end > length;
        self.data = Some((from.min(length), end.min(length)));
        Ok(end)
    }

    /// What is known of sound of one bit a sample, once that begins.
    fn of_disc(&mut self, is_frames: bool) {
        let Disc { rate, channels, is_packed, block, count, .. } = self.disc;
        let codec = if is_packed { *b"DST " } else { *b"DSD " };
        self.track = track(codec, (rate, channels, 1)).filter(|_| is_packed == is_frames);
        if is_packed {
            self.each.1 = rate.wrapping_div(disc::FRAMES);
            self.frames = Frames::Later;
        } else if self.form == Form::Dsf {
            let bytes = block.checked_mul(channels).unwrap_or(0);
            self.rows = if bytes == 0 {
                Rows::Unknown
            } else {
                Rows::Same { blocks: 1, bytes, moments: block }
            };
            if let Some(track) = &mut self.track {
                track.ends = Some(count).filter(|own| *own > 0);
            }
        } else {
            self.rows = same(channels, 1);
        }
    }

    /// Whether the bytes of samples have to be put in order.
    pub(crate) fn is_packed(&self) -> bool {
        self.form == Form::Dsf
    }

    pub(crate) fn unpack(&self, own: &[u8], to: &mut Vec<u8>) -> Result<(), Error> {
        disc::unpack(own, self.disc, to)
    }

    /// One of the other chunks.
    fn chunk(&mut self, name: [u8; 4], own: &[u8]) -> Result<(), Error> {
        match (&name, self.form) {
            (b"fmt ", Form::Dsf) => self.disc = Disc::sony(own).unwrap_or_default(),
            (b"FS  " | b"CHNL" | b"CMPR", _) => self.disc.told(name, own),
            (b"DIAR" | b"DITI" | b"COMT", _) => disc::text(&mut self.notes, name, own)?,
            (b"ds64", _) => self.long = low_eight(own, 8),
            (b"fmt ", _) if self.track.is_none() => {
                if let Some((track, rows)) = wave(own)? {
                    (self.track, self.rows) = (Some(track), rows);
                }
            }
            // (How many moments there are, of sound whose last block is not full.)
            (b"fact", _) => {
                let is_plain = matches!(self.rows, Rows::Same { moments: 1, .. });
                let count = low_four(own, 0).filter(|own| *own > 0 && !is_plain);
                if let (Some(track), Some(count)) = (&mut self.track, count) {
                    track.ends = Some(count.into());
                }
            }
            (b"COMM", Form::Aiff(is_coded)) if self.track.is_none() => {
                if let Some((track, rows)) = common(own, is_coded)? {
                    (self.track, self.rows) = (Some(track), rows);
                }
            }
            (b"desc", _) if self.track.is_none() => self.described(own)?,
            (b"kuki", _) => {
                if let Some(track) = &mut self.track {
                    cookie(track, own)?;
                }
            }
            (b"LIST", _) => list(&mut self.notes, own)?,
            (b"bext", _) => {
                // (What broadcasters write: what it is, who made it, and when.)
                for (name, from, to) in
                    [("description", 0, 256), ("originator", 256, 288), ("date", 320, 330)]
                {
                    let own = filled(own.get(from..to).unwrap_or_default());
                    self.notes.text(&Head::new(About::Film, name), own, Letters::Utf8)?;
                }
            }
            (b"info", _) => {
                // (Pairs of texts, each with a zero after it.)
                let mut all = own.get(4..).unwrap_or_default().split(|own| *own == 0);
                while let (Some(name), Some(text)) = (all.next(), all.next()) {
                    let Ok(name) = std::str::from_utf8(name) else { continue };
                    self.notes.text(&Head::new(About::Film, name), text, Letters::Utf8)?;
                }
            }
            (b"NAME" | b"AUTH" | b"ANNO" | b"(c) ", _) => {
                let head = Head::new(About::Film, letters(&name));
                self.notes.text(&head, filled(own), Letters::Mac)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// What CAF's first chunk says.
    fn described(&mut self, own: &[u8]) -> Result<(), Error> {
        let read = |at| four(own, at).unwrap_or(0);
        let codec = own.get(8..).and_then(<[u8]>::first_chunk).copied().unwrap_or_default();
        let (flags, bytes, moments) = (read(12), read(16), read(20));
        let (channels, bits) = (read(24), read(28));
        let is_plain = codec == *b"lpcm";
        let every = bytes.checked_div(channels).unwrap_or(0);
        let named = match &codec {
            b"lpcm" if flags & 1 != 0 => *b"fpcm",
            b"lpcm" => *b"ipcm",
            b"aac " | b"aach" | b"aacp" => *b"mp4a",
            b".mp3" | b".mp2" | b".mp1" => *b"mpga",
            b"opus" => *b"Opus",
            b"flac" => *b"fLaC",
            _ => codec,
        };
        let Some(mut track) = track(named, (real(own).unwrap_or(0), channels, bits)) else {
            return Ok(());
        };
        if is_plain {
            numbers(&mut track, every, flags & 2 != 0)?;
        }
        self.each = (bytes, moments);
        if bytes > 0 && moments > 0 {
            self.rows = same(bytes, moments);
        }
        self.track = Some(track);
        Ok(())
    }

    /// CAF's table begins: how many packets there are, how much of them is to be heard, and what comes before and after that.
    fn packets(&mut self, own: &[u8], end: u64) {
        let left = eight(own, 0).unwrap_or(0);
        let long = eight(own, 8).and_then(|own| i64::try_from(own).ok()).unwrap_or(0);
        self.before = four(own, 16).unwrap_or(0).into();
        if let Some(track) = &mut self.track {
            track.ends = Some(long).filter(|own| *own > 0);
        }
        self.at = self.at.saturating_add(36);
        let shown = self.before.saturating_neg();
        if matches!(self.rows, Rows::Unknown) {
            self.rows = Rows::Told(Line::new(0));
        }
        self.table = Some(Table { end, left, at: 0, shown });
    }

    /// Reads entries of the table: whether all were.
    fn entries(&mut self, mut table: Table, own: &[u8], is_all: bool) -> Result<bool, Error> {
        if self.form == Form::Dsdiff {
            return self.places(table, own, is_all);
        }
        let Rows::Told(line) = &mut self.rows else { return Ok(true) };
        let mut rest = own;
        // (Seven bits a byte, the highest first; all but the last have the upper bit.)
        let number = |rest: &mut &[u8]| {
            let mut all = 0u32;
            while let Some((own, after)) = rest.split_first() {
                all = all.checked_mul(128)? | u32::from(own & 127);
                *rest = after;
                if own & 128 == 0 {
                    return Some(all);
                }
            }
            None
        };
        while table.left > 0 && (is_all || rest.len() >= ENTRY) {
            let size = if self.each.0 > 0 { Some(self.each.0) } else { number(&mut rest) };
            let long = if self.each.1 > 0 { Some(self.each.1) } else { number(&mut rest) };
            let (Some(size), Some(long)) = (size, long) else { return Ok(true) };
            let one = One { at: table.at, size, shown: table.shown, long, begins: true };
            line.push(one, &mut self.room)?;
            table.at = table.at.saturating_add(size.into());
            table.shown = table.shown.saturating_add(long.into());
            table.left = table.left.saturating_sub(1);
        }
        self.at = self.at.saturating_add(wide(own.len().saturating_sub(rest.len())));
        self.table = Some(table);
        Ok(table.left == 0)
    }

    /// Once it is known what the sound is and where, there is a track.
    fn told(&mut self, tracks: &mut Vec<Track>) -> Result<(), Error> {
        let Some((from, end)) = self.data else { return Ok(()) };
        if matches!(self.rows, Rows::Unknown) && self.form == Form::Caf && self.table.is_none() {
            return Ok(());
        }
        if self.frames != Frames::Known {
            return Ok(());
        }
        let is_told =
            |own: &Track| matches!(&own.codec, b"mpga" | b"ac-3" | b"dtsc" | b"mp4a" | b"adts");
        let is_wave = matches!(self.form, Form::Wav | Form::W64 | Form::Oma);
        if is_wave && self.track.as_ref().is_some_and(is_told) && self.bare.is_none() {
            self.bare = Some((Bare::new(from, Some(end), self.room), false));
            return Ok(());
        }
        self.push(tracks)
    }

    fn push(&mut self, tracks: &mut Vec<Track>) -> Result<(), Error> {
        let Some((from, end)) = self.data else { return Ok(()) };
        if let Some(mut track) = self.track.take() {
            if let Rows::Same { bytes, moments, .. } = self.rows {
                let blocks = end.saturating_sub(from).checked_div(bytes.into()).unwrap_or(0);
                let all = blocks.saturating_mul(moments.into());
                let all = i64::try_from(all).unwrap_or(i64::MAX);
                track.ends = Some(track.ends.map_or(all, |own| own.min(all)));
            }
            if track.codec == *b"DST " {
                track.ends = Some(self.shown());
            }
            track.long = track.ends;
            tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            tracks.push(track);
        }
        Ok(())
    }

    /// How many blocks there are.
    fn blocks(&self) -> u64 {
        let (Some((from, end)), Rows::Same { bytes, .. }) = (self.data, &self.rows) else {
            return 0;
        };
        end.saturating_sub(from).checked_div((*bytes).into()).unwrap_or(0)
    }

    pub(crate) fn count(&self) -> usize {
        if let Some((own, _)) = &self.bare {
            return own.count();
        }
        match &self.rows {
            Rows::Unknown => 0,
            Rows::Same { blocks, .. } => {
                let all = self.blocks().div_ceil(u64::from(*blocks).max(1));
                usize::try_from(all).unwrap_or(usize::MAX)
            }
            Rows::Told(line) => line.count(),
        }
    }

    pub(crate) fn sample(&self, number: usize, is_whole: bool) -> Option<Sample> {
        if let Some((own, _)) = &self.bare {
            return own.sample(number, is_whole);
        }
        let from = self.data?.0;
        let sample = |at: u64, size, shown, until| {
            let at = from.saturating_add(at);
            Sample { at, size, form: 0, shown, until, begins: Some(true) }
        };
        match &self.rows {
            Rows::Unknown => None,
            Rows::Same { blocks, bytes, moments } => {
                let first = wide(number).checked_mul((*blocks).into())?;
                let left = self.blocks().checked_sub(first).filter(|own| *own > 0)?;
                let count = u32::try_from(left).unwrap_or(u32::MAX).min(*blocks);
                let moment = |own: u64| i64::try_from(own.saturating_mul((*moments).into())).ok();
                let until = moment(first.saturating_add(count.into()))?;
                let at = first.saturating_mul((*bytes).into());
                Some(sample(at, count.saturating_mul(*bytes), moment(first)?, Some(until)))
            }
            Rows::Told(line) => {
                let own = line.get(number)?;
                Some(sample(own.at, own.size, own.shown, line.until(own, is_whole)))
            }
        }
    }

    pub(crate) fn at(&self, time: i64, is_whole: bool) -> Shown {
        if let Some((own, _)) = &self.bare {
            return own.at(time, is_whole);
        }
        match &self.rows {
            Rows::Told(line) => line.at(time, is_whole),
            Rows::Unknown => Shown::Nothing,
            Rows::Same { blocks, moments, .. } => {
                let long = u64::from(*blocks).saturating_mul((*moments).into()).max(1);
                let last = self.count().checked_sub(1);
                let (Ok(time), Some(last)) = (u64::try_from(time), last) else {
                    return Shown::Nothing;
                };
                let own = time.checked_div(long).and_then(|own| usize::try_from(own).ok());
                let own = own.unwrap_or(usize::MAX);
                Shown::Sample(own.min(last))
            }
        }
    }

    pub(crate) fn begin(&self, number: usize) -> Option<usize> {
        (number < self.count()).then_some(number)
    }
}

/// Texts of WAV and AVI: a kind, and then chunks within it.
pub(crate) fn list(to: &mut Notes, own: &[u8]) -> Result<(), Error> {
    let Some(mut rest) = own.strip_prefix(b"INFO") else { return Ok(()) };
    while let (Some(name), Some(size)) = (rest.first_chunk::<4>(), low_four(rest, 4)) {
        let size = usize::try_from(size).unwrap_or(usize::MAX);
        let inside = rest.get(8..).unwrap_or_default();
        let text = filled(inside.get(..size).unwrap_or(inside));
        to.text(&Head::new(About::Film, letters(name)), text, Letters::Utf8)?;
        rest = inside.get(size.saturating_add(size & 1)..).unwrap_or_default();
    }
    Ok(())
}

/// What WAV's `fmt ` says, and AVI of its sound.
pub(crate) fn wave(own: &[u8]) -> Result<Option<(Track, Rows)>, Error> {
    let read = |at| low_two(own, at).unwrap_or(0);
    // (0xFFFE is that the number comes later, and how many of the bits are used, and where the channels are.)
    let is_long = read(0) == 0xFFFE;
    let number = if is_long { read(24) } else { read(0) };
    let (channels, block, bits) = (u32::from(read(2)), u32::from(read(12)), u32::from(read(14)));
    let mut codec = of_wave(number);
    let is_plain = matches!(&codec, b"ipcm" | b"fpcm" | b"alaw" | b"ulaw");
    let used = Some(u32::from(read(18))).filter(|own| is_long && *own > 0 && *own <= bits);
    let every = bits.div_ceil(8);
    if codec == *b"ipcm" && every == 1 {
        codec = *b"raw ";
    }
    let rate = low_four(own, 4).unwrap_or(0);
    let Some(mut track) = track(codec, (rate, channels, used.unwrap_or(bits))) else {
        return Ok(None);
    };
    (track.speakers, track.speed) = crate::heard::of_wave(own);
    if matches!(&codec, b"ipcm" | b"fpcm") {
        numbers(&mut track, every, true)?;
    }
    if !is_plain {
        put(&mut track, *b"priv", own)?;
        if let Some(own) = own.get(18..).filter(|own| codec == *b"mp4a" && !own.is_empty()) {
            put(&mut track, *b"esds", own)?;
        }
        // Microsoft's and IMA's ADPCM, and GSM, say how much sound a block has. (Intel's two have 64 bytes for 256 samples of a channel.)
        let moments = match &codec {
            b"atr3" => sony::THREE,
            b"at3p" => sony::PLUS,
            _ if matches!(number, 0x02 | 0x11 | 0x31) => read(18).into(),
            _ if matches!(number, 0x0401 | 0x0402) => {
                block.checked_div(channels).unwrap_or(0).saturating_mul(4)
            }
            _ => 0,
        };
        return Ok(Some((track, same(block, moments))));
    }
    // (Some write a wrong block, and what each number has goes before it.)
    let block = every.max(1).saturating_mul(channels);
    Ok(Some((track, same(block, 1))))
}

/// What AIFF's `COMM` says.
fn common(own: &[u8], is_coded: bool) -> Result<Option<(Track, Rows)>, Error> {
    let channels = u32::from(two(own, 0).unwrap_or(0));
    let bits = u32::from(two(own, 6).unwrap_or(0));
    let rate = own.get(8..18).and_then(extended).unwrap_or(0);
    let codec = own.get(18..).and_then(<[u8]>::first_chunk).filter(|_| is_coded);
    let codec = codec.copied().unwrap_or(*b"NONE");
    let every = bits.div_ceil(8);
    // (Those with a sign, in whole bytes, and the bits that are used are the highest.)
    let (named, every, is_low) = match &codec {
        b"NONE" | b"twos" => (*b"ipcm", every, false),
        b"sowt" => (*b"ipcm", every, true),
        b"in24" => (*b"ipcm", 3, false),
        b"in32" => (*b"ipcm", 4, false),
        b"fl32" | b"FL32" => (*b"fpcm", 4, false),
        b"fl64" | b"FL64" => (*b"fpcm", 8, false),
        b"raw " => (*b"raw ", 1, false),
        b"alaw" | b"ALAW" => (*b"alaw", 1, false),
        b"ulaw" | b"ULAW" => (*b"ulaw", 1, false),
        _ => (codec, 0, false),
    };
    let Some(mut track) = track(named, (rate, channels, bits)) else { return Ok(None) };
    if matches!(&named, b"ipcm" | b"fpcm") {
        numbers(&mut track, every, is_low)?;
    }
    let count = four(own, 2).unwrap_or(0);
    let rows = if named == *b"ima4" {
        // (`QuickTime`'s: 34 bytes a channel for 64 moments, which is what is counted.)
        track.ends = Some(i64::from(count).saturating_mul(64));
        same(channels.saturating_mul(34), 64)
    } else {
        track.ends = Some(count.into());
        same(channels.saturating_mul(every), 1)
    };
    track.ends = track.ends.filter(|own| *own > 0);
    Ok(Some((track, rows)))
}

/// Sun's head: its size, that of the sound, how it is stored, the rate and the channels.
fn sun(own: &[u8]) -> Option<(Track, Rows)> {
    let channels = four(own, 20)?;
    let (codec, bytes) = match four(own, 12)? {
        1 => (*b"ulaw", 1),
        own @ 2..=5 => (*b"ipcm", own.wrapping_sub(1)),
        6 => (*b"fpcm", 4),
        7 => (*b"fpcm", 8),
        27 => (*b"alaw", 1),
        _ => return None,
    };
    let mut track = track(codec, (four(own, 16)?, channels, bytes.wrapping_mul(8)))?;
    if matches!(&codec, b"ipcm" | b"fpcm") {
        numbers(&mut track, bytes, false).ok()?;
    }
    Some((track, same(channels.saturating_mul(bytes), 1)))
}

/// What sets the codec up, which CAF has as each codec's own programs do.
fn cookie(track: &mut Track, own: &[u8]) -> Result<(), Error> {
    match &track.codec {
        b"alac" => put(track, *b"alac", own),
        b"mp4a" => {
            let mut all = Vec::new();
            let most = own.len().saturating_add(4);
            all.try_reserve_exact(most).map_err(|_unavailable| Error::OutOfMemory)?;
            // (As in its box: a version and flags before it.)
            all.extend_from_slice(&[0; 4]);
            all.extend_from_slice(own);
            put(track, *b"esds", &all)
        }
        b"Opus" => put(track, *b"dOps", own),
        b"fLaC" => put(track, *b"dfLa", own),
        _ => put(track, *b"priv", own),
    }
}
