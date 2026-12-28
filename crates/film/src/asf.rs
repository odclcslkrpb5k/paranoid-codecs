//! ASF, Microsoft's (its specification 01.20.05, 2010): `.wmv`, `.wma`, `.asf`. What the film is comes first, in objects with names of 16 bytes; then
//! packets of one size, in which the samples of all streams lie in pieces.
//!
//! Nothing says where the samples are but the packets themselves, so that all of them are gone through.

use crate::avi::PIECE;
use crate::line::{DEEP, Line, One};
use crate::note::{About, Head, Letters, Notes, Value};
use crate::plain::{low_eight, low_four, low_two, wave};
use crate::{Error, Kind, Sample, Shown, Track, wide};

/// The names of what is read here, as they are stored.
const HEADER: [u8; 16] = *b"\x30\x26\xB2\x75\x8E\x66\xCF\x11\xA6\xD9\x00\xAA\x00\x62\xCE\x6C";
/// The packets.
const DATA: [u8; 16] = *b"\x36\x26\xB2\x75\x8E\x66\xCF\x11\xA6\xD9\x00\xAA\x00\x62\xCE\x6C";
/// Title, author, copyright, description and rating.
const CONTENT: [u8; 16] = *b"\x33\x26\xB2\x75\x8E\x66\xCF\x11\xA6\xD9\x00\xAA\x00\x62\xCE\x6C";
/// What else is said of the film, by names.
const MORE_CONTENT: [u8; 16] = *b"\x40\xA4\xD0\xD2\x07\xE3\xD2\x11\x97\xF0\x00\xA0\xC9\x5E\xA8\x50";
/// How long it is, and how large its packets are.
const FILE: [u8; 16] = *b"\xA1\xDC\xAB\x8C\x47\xA9\xCF\x11\x8E\xE4\x00\xC0\x0C\x20\x53\x65";
/// What a stream is.
const STREAM: [u8; 16] = *b"\x91\x07\xDC\xB7\xB7\xA9\xCF\x11\x8E\xE6\x00\xC0\x0C\x20\x53\x65";
/// Objects that later editions added are in this one.
const EXTENSION: [u8; 16] = *b"\xB5\x03\xBF\x5F\x2E\xA9\xCF\x11\x8E\xE3\x00\xC0\x0C\x20\x53\x65";
/// More of a stream: its language, and how long a picture is shown.
const MORE_STREAM: [u8; 16] = *b"\xCB\xA5\xE6\x14\x72\xC6\x32\x43\x83\x99\xA9\x69\x52\x06\x5B\x5A";
/// The languages that others have the numbers of.
const LANGUAGES: [u8; 16] = *b"\xA9\x46\x43\x7C\xE0\xEF\xFC\x4B\xB2\x29\x39\x3E\xDE\x41\x5C\x85";
/// What is said of streams, by names; and of all, with larger values.
const METADATA: [u8; 16] = *b"\xEA\xCB\xF8\xC5\xAF\x5B\x77\x48\x84\x67\xAA\x8C\x44\xFA\x4C\xCA";
const LIBRARY: [u8; 16] = *b"\x94\x1C\x23\x44\x98\x94\xD1\x49\xA1\x41\x1D\x13\x4E\x45\x70\x54";
/// Kinds of streams.
const SOUND: [u8; 16] = *b"\x40\x9E\x69\xF8\x4D\x5B\xCF\x11\xA8\xFD\x00\x80\x5F\x5C\x44\x2B";
const PICTURE: [u8; 16] = *b"\xC0\xEF\x19\xBC\x4D\x5B\xCF\x11\xA8\xFD\x00\x80\x5F\x5C\x44\x2B";
/// Sound whose bytes are strewn over several samples, so that a lost packet is heard less.
const SPREAD: [u8; 16] = *b"\x50\xCD\xC3\xBF\x8F\x61\xCF\x11\x8B\xB2\x00\xAA\x00\xB4\xE2\x20";

/// The head of an object: its name, and how large it is with that.
const OBJECT: usize = 24;
/// What the packets' object has before the first of them: its head, the file's number, how many packets there are, and two bytes.
const BEFORE: usize = 50;
/// The most streams: their numbers have 7 bits.
const STREAMS: usize = 127;
/// So many bytes at least are looked at where a time is looked for: some packets, so that one of them has something of each stream.
const TASTE: usize = 1 << 15;
/// Of so little it is not worth to look for the right half: a quarter of a megabyte. That is also how far to go back first.
const SMALL: u64 = 1 << 18;
/// From 1601, when Windows' times begin, to 1970, in seconds.
const FROM_1601: i64 = 11_644_473_600;

/// Names that are for programs, not for people: they say what others say too, or how the film was cut.
const DULL: [&str; 4] =
    ["IsVBR", "WMFSDKNeeded", "DeviceConformanceTemplate", "ASFLeakyBucketPairs"];

/// How the bytes of a stream are strewn: over so many samples, of so many bytes, in such pieces.
#[derive(Debug, Clone, Copy, Default)]
struct Strewn {
    span: usize,
    size: usize,
    piece: usize,
}

/// A sample whose pieces are not all there yet.
#[derive(Debug, Clone, Copy)]
struct Open {
    /// The packet where it begins, and its number there.
    at: u64,
    object: u8,
    size: u32,
    /// So many bytes of it were there.
    had: u32,
    shown: i64,
    begins: bool,
}

#[derive(Debug, Default)]
struct Stream {
    id: u8,
    track: Option<usize>,
    is_sound: bool,
    strewn: Option<Strewn>,
    line: Line,
    /// The number of each sample, by which its pieces are known, and how many bytes it has.
    objects: Vec<(u8, u32)>,
    open: Option<Open>,
    /// When the last picture is shown that was left out, as there was none before it to begin with.
    passed: Option<i64>,
}

/// What names are read of: a film's, or a stream's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Named {
    Content,
    Library,
}

/// What is read next.
#[derive(Debug, Clone, Copy)]
enum Stage {
    /// Objects of the head.
    Objects,
    /// Things with names: how many more, and where what they are in ends.
    Names {
        how: Named,
        left: u16,
        end: u64,
    },
    Packets,
    /// Which of them has this time: one is tried.
    Way(Way),
    Over,
}

/// The way to a time of a track.
#[derive(Debug, Clone, Copy)]
struct Way {
    /// The number of its stream.
    stream: u8,
    goal: i64,
    /// Up to here it is not later, and from here on it is.
    low: u64,
    high: u64,
    /// The packet that is tried.
    tried: u64,
}

/// What a player looks for, while it is not known whether the packets are read from early enough on.
#[derive(Debug, Clone, Copy)]
struct Goal {
    track: usize,
    time: i64,
    from: u64,
    /// How many bytes to go back if it is not.
    back: u64,
}

/// What is said of a stream, maybe before it is known.
#[derive(Debug, Clone, Copy)]
struct Told {
    id: u16,
    /// The number of its language.
    language: Option<u16>,
    pixel: (u32, u32),
}

/// A film of this kind, as far as it is known.
#[derive(Debug)]
pub(crate) struct Asf {
    at: u64,
    stage: Stage,
    streams: Vec<Stream>,
    languages: Vec<[u8; 3]>,
    told: Vec<Told>,
    /// Notes of streams: which, and the stream's number.
    of_streams: Vec<(usize, u16)>,
    goal: Option<Goal>,
    /// Where the packets begin and end, and how large each is.
    first: u64,
    end: u64,
    packet: u32,
    /// So many milliseconds later than it is shown a sample is marked.
    preroll: i64,
    long: Option<i64>,
    room: usize,
    /// It is read from some place within it on.
    is_near: bool,
    pub(crate) notes: Notes,
    pub(crate) skipped: usize,
}

/// Whether a file begins like one of these.
pub(crate) fn is_one(own: &[u8]) -> bool {
    own.starts_with(&HEADER)
}

/// Bytes from the front on.
struct Front<'a>(&'a [u8]);

impl<'a> Front<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (own, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(own)
    }

    fn one(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    /// A number of 0, 1, 2 or 4 bytes, as two bits say.
    fn number(&mut self, how: u8) -> Option<u32> {
        Some(match how & 3 {
            0 => 0,
            1 => self.one()?.into(),
            2 => low_two(self.take(2)?, 0)?.into(),
            _ => low_four(self.take(4)?, 0)?,
        })
    }
}

/// A piece of a sample.
struct Piece<'a> {
    stream: u8,
    begins: bool,
    /// Which sample of its stream, which of its bytes these are, and how many it has.
    object: u8,
    from: u32,
    size: u32,
    time: u32,
    own: &'a [u8],
}

/// Goes through the pieces in a packet. `None` from where it makes no sense.
fn pieces(
    packet: &[u8],
    mut each: impl FnMut(Piece<'_>) -> Result<(), Error>,
) -> Result<Option<()>, Error> {
    // (Bytes that could mend others come first, if there are any.)
    let mut own = Front(packet);
    let front = packet.first().copied().unwrap_or(0);
    if front & 0x80 != 0 && own.take(usize::from(front & 15).saturating_add(1)).is_none() {
        return Ok(None);
    }
    let head = |own: &mut Front<'_>| {
        let (how, sizes) = (own.one()?, own.one()?);
        let size = own.number(how.wrapping_shr(5))?;
        let _sequence = own.number(how.wrapping_shr(1))?;
        let filled = own.number(how.wrapping_shr(3))?;
        // (When it is sent, and how long that takes.)
        own.take(6)?;
        let count = if how & 1 == 0 { None } else { Some(own.one()?) };
        Some((sizes, usize::try_from(size).ok()?, usize::try_from(filled).ok()?, count))
    };
    let Some((sizes, size, filled, count)) = head(&mut own) else { return Ok(None) };
    // What nothing is in: at the end of what the packet says that it has, or of all of it.
    let read = packet.len().saturating_sub(own.0.len());
    let end = if size == 0 { packet.len() } else { size.min(packet.len()) };
    let Some(inside) = end.checked_sub(filled).and_then(|own| own.checked_sub(read)) else {
        return Ok(None);
    };
    own.0 = own.0.get(..inside).unwrap_or(own.0);
    let (many, long) = count.map_or((1, 0), |own| (own & 63, own.wrapping_shr(6)));
    for _ in 0..many {
        let Some(()) = piece(&mut own, (sizes, count.map(|_| long)), &mut each)? else {
            return Ok(None);
        };
    }
    Ok(Some(()))
}

/// One of them, or many small samples that lie in one. `long` says how the piece's length is stored, if it is.
fn piece(
    own: &mut Front<'_>,
    (sizes, long): (u8, Option<u8>),
    each: &mut impl FnMut(Piece<'_>) -> Result<(), Error>,
) -> Result<Option<()>, Error> {
    let mut head = || {
        let stream = own.one()?;
        let object = own.number(sizes.wrapping_shr(4))?;
        let from = own.number(sizes.wrapping_shr(2))?;
        let more = own.number(sizes)?;
        let more = own.take(usize::try_from(more).ok()?)?;
        let inside = match long {
            Some(how) => own.number(how).and_then(|long| own.take(usize::try_from(long).ok()?))?,
            None => std::mem::take(&mut own.0),
        };
        let [object, ..] = object.to_le_bytes();
        Some((stream, object, from, more, inside))
    };
    let Some((stream, object, from, more, inside)) = head() else { return Ok(None) };
    let (stream, begins) = (stream & 0x7F, stream & 0x80 != 0);
    if let &[step] = more {
        // Many, each with its length before it, and so much later than the last: where they begin is said by when they do.
        let (mut inside, mut time, mut object) = (Front(inside), from, object);
        while let Some(long) = inside.one() {
            let Some(own) = inside.take(long.into()) else { return Ok(None) };
            each(Piece { stream, begins, object, from: 0, size: long.into(), time, own })?;
            time = time.wrapping_add(step.into());
            object = object.wrapping_add(1);
        }
        return Ok(Some(()));
    }
    let (Some(size), Some(time)) = (low_four(more, 0), low_four(more, 4)) else {
        return Ok(None);
    };
    each(Piece { stream, begins, object, from, size, time, own: inside })?;
    Ok(Some(()))
}

/// A language as Windows names it (`en-us`), by the three letters of ISO 639-2: of those that films have mostly.
fn language(own: &str) -> Option<[u8; 3]> {
    /// Two letters, and the three that mean the same.
    const ALL: [(&[u8; 2], &[u8; 3]); 24] = [
        (b"en", b"eng"),
        (b"de", b"ger"),
        (b"fr", b"fre"),
        (b"es", b"spa"),
        (b"it", b"ita"),
        (b"pt", b"por"),
        (b"nl", b"dut"),
        (b"sv", b"swe"),
        (b"da", b"dan"),
        (b"no", b"nor"),
        (b"nb", b"nob"),
        (b"fi", b"fin"),
        (b"pl", b"pol"),
        (b"cs", b"cze"),
        (b"hu", b"hun"),
        (b"ru", b"rus"),
        (b"uk", b"ukr"),
        (b"tr", b"tur"),
        (b"el", b"gre"),
        (b"he", b"heb"),
        (b"ar", b"ara"),
        (b"ja", b"jpn"),
        (b"ko", b"kor"),
        (b"zh", b"chi"),
    ];
    let two = own.as_bytes().first_chunk::<2>()?;
    ALL.iter().find(|own| own.0.eq_ignore_ascii_case(two)).map(|own| *own.1)
}

impl Asf {
    pub(crate) fn new(room: usize) -> Self {
        Self {
            // (Its size, how many objects there are, and two bytes, come after the header's name.)
            at: 30,
            stage: Stage::Objects,
            streams: Vec::new(),
            languages: Vec::new(),
            told: Vec::new(),
            of_streams: Vec::new(),
            goal: None,
            first: 0,
            end: 0,
            packet: 0,
            preroll: 0,
            long: None,
            room,
            is_near: false,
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
            // (A way goes back too, to before these bytes.)
            let own = self.at.checked_sub(from).and_then(|own| usize::try_from(own).ok());
            let own = own.and_then(|own| bytes.get(own..)).unwrap_or_default();
            let is_there = matches!(self.stage, Stage::Packets | Stage::Way(_));
            let end = if is_there { self.end } else { length };
            let left = end.saturating_sub(self.at);
            let is_all = wide(own.len()) >= left;
            let least = match self.stage {
                Stage::Packets => place(self.packet),
                Stage::Way(_) => place(self.packet).max(TASTE),
                Stage::Objects | Stage::Names { .. } | Stage::Over => PIECE,
            };
            if own.len() < least && !is_all {
                // (Little at a time as long as something is looked for, as it may be elsewhere.)
                let is_way = matches!(self.stage, Stage::Way(_));
                let most =
                    if self.goal.is_some() { place_of(SMALL).max(least) } else { usize::MAX };
                return Ok(Some((self.at, if is_way { least } else { most })));
            }
            match self.stage {
                Stage::Objects => self.object(own, length, tracks)?,
                Stage::Names { how, left, end } => self.name(own, (how, left, end))?,
                Stage::Packets => {
                    let size = place(self.packet);
                    if let Some(own) = own.get(..size) {
                        self.packet(own)?;
                        self.at = self.at.saturating_add(self.packet.into());
                        self.arrived();
                    } else if self.goal.is_some_and(|own| own.from > self.first)
                        && self.is_late(true)
                    {
                        self.back();
                    } else {
                        // (Of the last there may be a part.)
                        self.stage = Stage::Over;
                        if left > 0 {
                            return Err(Error::Truncated);
                        }
                    }
                }
                Stage::Way(way) => self.way(own, way)?,
                Stage::Over => return Ok(None),
            }
        }
    }

    /// Reads an object of the head, or begins with the packets.
    fn object(&mut self, own: &[u8], length: u64, tracks: &mut Vec<Track>) -> Result<(), Error> {
        let (Some(name), Some(size)) = (own.first_chunk::<16>(), low_eight(own, 16)) else {
            return Err(Error::Truncated);
        };
        let next = self.at.saturating_add(size.max(wide(OBJECT)));
        let whole = own.get(..usize::try_from(size).unwrap_or(usize::MAX)).unwrap_or(own);
        let inside = whole.get(OBJECT..).unwrap_or_default();
        let here = self.at;
        self.at = next;
        match name {
            &DATA => return self.packets(here, (size, length), tracks),
            &FILE => self.file(inside)?,
            &STREAM => self.stream(inside, tracks)?,
            // (A number of 16 bytes, two bytes, and the size of what follows.)
            &EXTENSION => self.at = here.saturating_add(46),
            &LANGUAGES => self.tongues(inside)?,
            &MORE_STREAM => {
                if let Some(at) = self.more(inside) {
                    self.at = here.saturating_add(wide(at.saturating_add(OBJECT)));
                }
            }
            &CONTENT => self.content(inside)?,
            &MORE_CONTENT | &METADATA | &LIBRARY => {
                let how = if *name == MORE_CONTENT { Named::Content } else { Named::Library };
                let left = low_two(inside, 0).unwrap_or(0);
                self.at = here.saturating_add(26);
                self.stage = Stage::Names { how, left, end: next };
            }
            _ => {}
        }
        Ok(())
    }

    /// How long the film is, when it was made, and how large its packets are.
    fn file(&mut self, own: &[u8]) -> Result<(), Error> {
        let made = low_eight(own, 24).unwrap_or(0);
        if made > 0 {
            // (Units of 100 nanoseconds.)
            let seconds = i64::try_from(made.wrapping_div(10_000_000)).unwrap_or(i64::MAX);
            let rest = u32::try_from(made.wrapping_rem(10_000_000)).unwrap_or(0);
            let value = Value::Time {
                seconds: seconds.saturating_sub(FROM_1601),
                nanoseconds: rest.saturating_mul(100),
            };
            self.notes.add(&Head::new(About::Film, "created"), value)?;
        }
        self.preroll = low_eight(own, 56).and_then(|own| i64::try_from(own).ok()).unwrap_or(0);
        // (Not of one that is sent while it is made. The lead is in it.)
        let is_sent = low_four(own, 64).unwrap_or(0) & 1 == 1;
        let long = low_eight(own, 40).and_then(|own| i64::try_from(own.wrapping_div(10_000)).ok());
        let long = long.map(|own| own.saturating_sub(self.preroll));
        self.long = long.filter(|own| *own > 0 && !is_sent);
        let (least, most) = (low_four(own, 68), low_four(own, 72));
        self.packet = most.filter(|_| least == most).unwrap_or(0);
        Ok(())
    }

    /// What a stream is.
    fn stream(&mut self, own: &[u8], tracks: &mut Vec<Track>) -> Result<(), Error> {
        let (Some(kind), Some(guard)) =
            (own.first_chunk::<16>(), own.get(16..).and_then(<[u8]>::first_chunk::<16>))
        else {
            return Ok(());
        };
        let flags = low_two(own, 48).unwrap_or(0);
        let [id, _] = flags.to_le_bytes();
        let id = id & 0x7F;
        let long = low_four(own, 40).map_or(0, place);
        let rest = own.get(54..).unwrap_or_default();
        let (own, after) = rest.split_at_checked(long).unwrap_or((rest, &[]));
        let track = match *kind {
            SOUND => wave(own)?.map(|own| own.0),
            PICTURE => pictures(own)?,
            _ => None,
        };
        // (One that is locked says so in its highest bit: nobody could decode it.)
        let track = track.filter(|_| flags & 0x8000 == 0 && self.streams.len() < STREAMS);
        let is_known = self.streams.iter().any(|own| own.id == id);
        let Some(mut track) = track.filter(|_| !is_known) else {
            self.skipped = self.skipped.saturating_add(1);
            return Ok(());
        };
        track.second = (1000, 1);
        track.id = id.into();
        let is_sound = track.kind == Kind::Sound;
        let strewn = after.first().zip(low_two(after, 1)).zip(low_two(after, 3));
        let strewn = strewn.filter(|_| *guard == SPREAD).map(|((span, size), piece)| Strewn {
            span: usize::from(*span),
            size: size.into(),
            piece: piece.into(),
        });
        // (One sample, or one piece of it: that is nothing strewn.)
        let strewn = strewn.filter(|own| {
            own.span > 1
                && own.piece > 0
                && own.size > own.piece
                && own.size.checked_rem(own.piece) == Some(0)
        });
        self.streams.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
        tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
        let line = Line::new(if is_sound { 0 } else { DEEP });
        let track_number = Some(tracks.len());
        self.streams.push(Stream {
            id,
            track: track_number,
            is_sound,
            strewn,
            line,
            ..Stream::default()
        });
        tracks.push(track);
        Ok(())
    }

    /// The languages, by their numbers.
    fn tongues(&mut self, own: &[u8]) -> Result<(), Error> {
        if !self.languages.is_empty() {
            return Ok(());
        }
        let mut own = Front(own);
        let count = own.take(2).and_then(|own| low_two(own, 0)).unwrap_or(0);
        for _ in 0..count.min(256) {
            let Some(own) = own.one().and_then(|long| own.take(long.into())) else { break };
            let name = crate::note::text(own, Letters::WideLow)?.0;
            self.languages.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            self.languages.push(language(&name).unwrap_or(*b"und"));
        }
        Ok(())
    }

    /// More of a stream. Its description can be in here instead of before: then, where that begins.
    fn more(&mut self, own: &[u8]) -> Option<usize> {
        let id = low_two(own, 48)?;
        if let Some(told) = self.told(id) {
            told.language = low_two(own, 50);
        }
        let mut rest = Front(own.get(64..)?);
        for _ in 0..low_two(own, 60)? {
            let long = low_two(rest.take(4)?, 2)?;
            rest.take(long.into())?;
        }
        for _ in 0..low_two(own, 62)? {
            let long = low_four(rest.take(22)?, 18)?;
            rest.take(place(long))?;
        }
        (!rest.0.is_empty()).then(|| own.len().saturating_sub(rest.0.len()))
    }

    /// Five texts, whose lengths come first.
    fn content(&mut self, own: &[u8]) -> Result<(), Error> {
        let mut rest = Front(own.get(10..).unwrap_or_default());
        for (name, at) in ["title", "author", "copyright", "description", "rating"]
            .into_iter()
            .zip([0usize, 2, 4, 6, 8])
        {
            let long = usize::from(low_two(own, at).unwrap_or(0));
            let own = rest.take(long).unwrap_or_default();
            self.notes.text(&Head::new(About::Film, name), own, Letters::WideLow)?;
        }
        Ok(())
    }

    /// Something with a name, or no more of them.
    fn name(&mut self, own: &[u8], (how, left, end): (Named, u16, u64)) -> Result<(), Error> {
        let here = self.at;
        let mut own = Front(
            own.get(..usize::try_from(end.saturating_sub(here)).unwrap_or(usize::MAX))
                .unwrap_or(own),
        );
        let all = own.0.len();
        let mut head = || {
            Some(match how {
                Named::Content => {
                    let long = low_two(own.take(2)?, 0)?;
                    let name = own.take(long.into())?;
                    let more = own.take(4)?;
                    (0, name, low_two(more, 0)?, u32::from(low_two(more, 2)?))
                }
                Named::Library => {
                    let more = own.take(12)?;
                    let name = own.take(low_two(more, 4)?.into())?;
                    (low_two(more, 2)?, name, low_two(more, 6)?, low_four(more, 8)?)
                }
            })
        };
        let Some((stream, name, kind, size)) = left.checked_sub(1).and_then(|_| head()) else {
            (self.at, self.stage) = (end, Stage::Objects);
            return Ok(());
        };
        let at = here.saturating_add(wide(all.saturating_sub(own.0.len())));
        self.at = at.saturating_add(size.into()).min(end);
        self.stage = Stage::Names { how, left: left.wrapping_sub(1), end };
        let value = own.0.get(..place(size)).unwrap_or(own.0);
        let name = crate::note::text(name, Letters::WideLow)?.0;
        if DULL.contains(&name.as_str()) {
            return Ok(());
        }
        let head = Head::new(if stream == 0 { About::Film } else { About::Other }, &name);
        if let (3, "AspectRatioX" | "AspectRatioY", Some(own)) =
            (kind, name.as_str(), low_four(value, 0).filter(|own| *own > 0))
            && let Some(told) = self.told(stream)
        {
            let is_wide = name.ends_with('X');
            *(if is_wide { &mut told.pixel.0 } else { &mut told.pixel.1 }) = own;
        }
        let number = self.notes.count();
        self.value((at, size), (kind, value), &head)?;
        if stream > 0 && self.notes.count() > number {
            self.of_streams.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            self.of_streams.push((number, stream));
        }
        Ok(())
    }

    /// Adds what has a name to the notes.
    fn value(
        &mut self,
        (at, size): (u64, u32),
        (kind, value): (u16, &[u8]),
        head: &Head<'_>,
    ) -> Result<(), Error> {
        let whole = |own: u64| Value::Whole(i64::try_from(own).unwrap_or(i64::MAX));
        match (kind, value.len()) {
            (0, _) => self.notes.text(head, value, Letters::WideLow),
            (1, _) if head.name == "WM/Picture" => self.cover((at, size), value),
            // (Yes or no: of 4 bytes, or of 2 where there may be larger ones.)
            (2 | 5, 2..) => self.notes.add(head, whole(low_two(value, 0).unwrap_or(0).into())),
            (3, 4..) => self.notes.add(head, whole(low_four(value, 0).unwrap_or(0).into())),
            (4, 8..) => self.notes.add(head, whole(low_eight(value, 0).unwrap_or(0))),
            _ => self.notes.add(head, Value::Data { at, size: size.into() }),
        }
    }

    /// A picture: which kind, how large, two texts that end with zeros, and itself.
    fn cover(&mut self, (at, size): (u64, u32), own: &[u8]) -> Result<(), Error> {
        let long = low_four(own, 1).unwrap_or(0);
        let ended = |own: &[u8]| own.as_chunks::<2>().0.iter().position(|own| *own == [0, 0]);
        let kind = own.get(5..).unwrap_or_default();
        let Some(letters) = ended(kind) else { return Ok(()) };
        let letters = letters.saturating_mul(2);
        let rest = kind.get(letters.saturating_add(2)..).unwrap_or_default();
        let Some(said) = ended(rest) else { return Ok(()) };
        let before = letters.saturating_add(said.saturating_mul(2)).saturating_add(9);
        let (kind, _) =
            crate::note::text(kind.get(..letters).unwrap_or_default(), Letters::WideLow)?;
        let is_there = wide(before).saturating_add(long.into()) <= u64::from(size);
        if !is_there {
            return Ok(());
        }
        // (3 is the front of its cover, and 0 what has no kind.)
        let is_cover = matches!(own.first(), Some(0 | 3));
        let at = at.saturating_add(wide(before));
        self.notes.file("WM/Picture", is_cover, Value::File { kind, at, size: long.into() })
    }

    /// All is known that comes before the packets.
    fn packets(
        &mut self,
        here: u64,
        (size, length): (u64, u64),
        tracks: &mut [Track],
    ) -> Result<(), Error> {
        if tracks.is_empty() {
            return Err(Error::Invalid("a film without tracks"));
        }
        if self.packet == 0 {
            return Err(Error::Invalid("packets of many sizes"));
        }
        for own in tracks.iter_mut() {
            own.long = self.long;
            let Some(told) = self.told.iter().find(|told| u32::from(told.id) == own.id) else {
                continue;
            };
            let language = told.language.and_then(|own| self.languages.get(usize::from(own)));
            own.language = language.copied();
            if told.pixel.0 > 0 && told.pixel.1 > 0 {
                own.pixel = told.pixel;
            }
        }
        for (note, stream) in &self.of_streams {
            let own = self.streams.iter().find(|own| u16::from(own.id) == *stream);
            if let Some(track) = own.and_then(|own| own.track) {
                self.notes.of(*note, About::Track(track));
            }
        }
        self.first = here.saturating_add(wide(BEFORE));
        // (Nothing is said of the size while a film is sent.)
        let end = here.saturating_add(size);
        self.end = if size > wide(BEFORE) { end.min(length) } else { length };
        self.at = self.first;
        self.stage = Stage::Packets;
        Ok(())
    }

    /// What is said of a stream: a new one, if it was not named before. `None` if there can be no such stream, or no memory is left.
    fn told(&mut self, id: u16) -> Option<&mut Told> {
        if usize::from(id) > STREAMS || id == 0 {
            return None;
        }
        let known = self.told.iter().position(|own| own.id == id);
        let at = known.unwrap_or(self.told.len());
        if known.is_none() {
            self.told.try_reserve(1).ok()?;
            self.told.push(Told { id, language: None, pixel: (0, 0) });
        }
        self.told.get_mut(at)
    }

    /// The same film from another place on, to be found: that of a time of a track. Also what it wants first. `None` if its packets are not
    /// known yet, or nothing is there.
    pub(crate) fn near(
        &self,
        (track, time): (usize, i64),
        room: usize,
    ) -> Option<(Self, (u64, usize))> {
        let of = self.of(track)?;
        if self.first == 0 || self.packet == 0 || self.end <= self.first {
            return None;
        }
        let mut streams = Vec::new();
        streams.try_reserve_exact(self.streams.len()).ok()?;
        for own in &self.streams {
            streams.push(own.again());
        }
        let way =
            Way { stream: of.id, goal: time, low: self.first, high: self.end, tried: self.first };
        let mut own = Self {
            streams,
            first: self.first,
            end: self.end,
            packet: self.packet,
            preroll: self.preroll,
            long: self.long,
            goal: Some(Goal { track, time, from: self.first, back: SMALL }),
            is_near: true,
            ..Self::new(room)
        };
        own.halve(way);
        let is_way = matches!(own.stage, Stage::Way(_));
        let least = if is_way { TASTE } else { place_of(SMALL) };
        let least = least.max(place(self.packet));
        let at = own.at;
        Some((own, (at, least)))
    }

    /// Tries the packet in the middle, or begins where it is not later, if that is close.
    fn halve(&mut self, way: Way) {
        let left = way.high.saturating_sub(way.low);
        if left <= SMALL.max(self.packet.into()) {
            self.stage = Stage::Packets;
            self.at = way.low;
            if let Some(goal) = &mut self.goal {
                goal.from = way.low;
            }
            return;
        }
        let packet = u64::from(self.packet).max(1);
        let count = way.low.saturating_add(left.wrapping_shr(1)).saturating_sub(self.first);
        let count = count.checked_div(packet).unwrap_or(0);
        self.at = self.first.saturating_add(count.saturating_mul(packet)).max(way.low);
        self.stage = Stage::Way(Way { tried: self.at, ..way });
    }

    /// Looks for a time of the stream in some packets.
    fn way(&mut self, own: &[u8], way: Way) -> Result<(), Error> {
        let mut time = None;
        let packet = place(self.packet).max(1);
        let mut size = 0u64;
        for own in own.chunks_exact(packet) {
            let _damaged = pieces(own, |own| {
                if own.stream == way.stream {
                    time.get_or_insert(own.time);
                }
                Ok(())
            })?;
            size = size.saturating_add(self.packet.into());
            if time.is_some() {
                break;
            }
        }
        let next = self.at.saturating_add(size);
        match time.map(|own| i64::from(own).saturating_sub(self.preroll)) {
            Some(time) if time <= way.goal && way.tried > way.low => {
                self.halve(Way { low: way.tried, ..way });
            }
            // (Nothing of it up to there is as good as too late.)
            None if size > 0 && next < way.high => self.at = next,
            Some(_) | None => self.halve(Way { high: way.tried, ..way }),
        }
        Ok(())
    }

    /// Whether a picture to begin with is only there after what is looked for.
    fn is_late(&self, is_whole: bool) -> bool {
        let Some(goal) = self.goal else { return false };
        self.at(goal.track, goal.time, is_whole) == Shown::Nothing
            || self.of(goal.track).is_some_and(|own| own.passed.is_some_and(|own| own > goal.time))
    }

    /// After each packet: whether what is looked for is there, or was missed.
    fn arrived(&mut self) {
        let Some(goal) = self.goal else { return };
        if goal.from > self.first && self.is_late(false) {
            self.back();
        } else if matches!(self.at(goal.track, goal.time, false), Shown::Sample(_)) {
            self.goal = None;
        }
    }

    /// Reads from an earlier packet on.
    fn back(&mut self) {
        let Some(goal) = &mut self.goal else { return };
        let packet = u64::from(self.packet).max(1);
        let count = goal.back.div_ceil(packet).saturating_mul(packet);
        goal.from = goal.from.saturating_sub(count).max(self.first);
        goal.back = goal.back.saturating_mul(2);
        self.at = goal.from;
        for own in &mut self.streams {
            own.line.clear();
            own.objects.clear();
            (own.open, own.passed) = (None, None);
        }
    }

    /// Reads a packet.
    fn packet(&mut self, own: &[u8]) -> Result<(), Error> {
        let (at, size, preroll) = (self.at, self.packet, self.preroll);
        let is_near = self.is_near;
        let Self { streams, room, .. } = self;
        let _damaged = pieces(own, |own| {
            let Some(stream) = streams.iter_mut().find(|all| all.id == own.stream) else {
                return Ok(());
            };
            stream.piece(&own, (at, size, preroll), (is_near, &mut *room))
        })?;
        Ok(())
    }

    fn of(&self, track: usize) -> Option<&Stream> {
        self.streams.iter().find(|own| own.track == Some(track))
    }

    pub(crate) fn count(&self, track: usize) -> usize {
        self.of(track).map_or(0, |own| own.line.count())
    }

    pub(crate) fn sample(&self, track: usize, number: usize, is_whole: bool) -> Option<Sample> {
        let line = &self.of(track)?.line;
        let own = line.get(number)?;
        let until = line.until(own, is_whole);
        let begins = Some(own.begins);
        Some(Sample { at: own.at, size: own.size, form: 0, shown: own.shown, until, begins })
    }

    pub(crate) fn begin(&self, track: usize, number: usize) -> Option<usize> {
        self.of(track)?.line.begin(number)
    }

    pub(crate) fn at(&self, track: usize, time: i64, is_whole: bool) -> Shown {
        self.of(track).map_or(Shown::Nothing, |own| own.line.at(time, is_whole))
    }

    /// Adds a sample's own bytes to `to`, out of the packets that it lies in.
    pub(crate) fn unpack(
        &self,
        (track, number): (usize, usize),
        bytes: &[u8],
        to: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let stream = self.of(track).ok_or(Error::Invalid("no such track"))?;
        let own = stream.objects.get(number).ok_or(Error::Invalid("no such sample"))?;
        let (object, size) = (own.0, place(own.1));
        let from = to.len();
        let mut is_over = false;
        for packet in bytes.chunks(place(self.packet).max(1)) {
            let _damaged = pieces(packet, |own| {
                let had = to.len().saturating_sub(from);
                let is_next =
                    own.stream == stream.id && own.object == object && place(own.from) == had;
                if is_over || !is_next || place(own.size) != size {
                    return Ok(());
                }
                let own = own.own.get(..size.saturating_sub(had)).unwrap_or(own.own);
                to.try_reserve(own.len()).map_err(|_unavailable| Error::OutOfMemory)?;
                to.extend_from_slice(own);
                is_over = had.saturating_add(own.len()) >= size;
                Ok(())
            })?;
        }
        if let Some(own) = stream.strewn {
            own.gather(to, from)?;
        }
        if is_over { Ok(()) } else { Err(Error::Truncated) }
    }
}

impl Strewn {
    /// Puts the bytes from some place on back where they were.
    fn gather(self, to: &mut [u8], from: usize) -> Result<(), Error> {
        let Self { span, size, piece } = self;
        let all = to.get_mut(from..).unwrap_or_default();
        if all.len() != span.saturating_mul(size) {
            return Ok(());
        }
        let mut old = Vec::new();
        old.try_reserve_exact(all.len()).map_err(|_unavailable| Error::OutOfMemory)?;
        old.extend_from_slice(all);
        // Of each sample the first pieces were stored first, then all the second ones.
        let each = size.checked_div(piece).unwrap_or(0);
        for (to, at) in all.chunks_mut(piece.max(1)).zip(0..usize::MAX) {
            let (row, column) = (at.checked_div(span), at.checked_rem(span));
            let (Some(row), Some(column)) = (row, column) else { break };
            let at = row.saturating_add(column.saturating_mul(each)).saturating_mul(piece);
            for (to, own) in to.iter_mut().zip(old.get(at..).unwrap_or_default()) {
                *to = *own;
            }
        }
        Ok(())
    }
}

impl Stream {
    /// The same without samples.
    fn again(&self) -> Self {
        let line = Line::new(if self.is_sound { 0 } else { DEEP });
        let Self { id, track, is_sound, strewn, .. } = *self;
        Self { id, track, is_sound, strewn, line, ..Self::default() }
    }

    /// Adds a piece of the stream, that lies in this packet.
    fn piece(
        &mut self,
        own: &Piece<'_>,
        (at, packet, preroll): (u64, u32, i64),
        (is_near, room): (bool, &mut usize),
    ) -> Result<(), Error> {
        let long = u32::try_from(own.own.len()).unwrap_or(u32::MAX);
        let mut open = match self.open.take() {
            Some(open)
                if open.object == own.object && open.had == own.from && open.size == own.size =>
            {
                open
            }
            // (What goes on with something that was lost is of no use.)
            _ if own.from > 0 => return Ok(()),
            _ => Open {
                at,
                object: own.object,
                size: own.size,
                had: 0,
                shown: i64::from(own.time).saturating_sub(preroll),
                begins: own.begins || self.is_sound,
            },
        };
        open.had = open.had.saturating_add(long);
        if open.had < open.size {
            self.open = Some(open);
            return Ok(());
        }
        if open.size == 0 {
            return Ok(());
        }
        // (Who begins within a film can do nothing with pictures before one that is whole.)
        if is_near && !open.begins && self.line.count() == 0 {
            self.passed = Some(open.shown);
            return Ok(());
        }
        let size = at.saturating_add(packet.into()).saturating_sub(open.at);
        let Ok(size) = u32::try_from(size) else { return Ok(()) };
        // (Two numbers for each, which take 8 bytes.)
        let count = self.objects.len();
        if count == self.objects.capacity() {
            let more = count.max(64);
            *room = room.checked_sub(more.saturating_mul(8)).ok_or(Error::TooLarge)?;
            self.objects.try_reserve_exact(more).map_err(|_unavailable| Error::OutOfMemory)?;
        }
        let own = One { at: open.at, size, shown: open.shown, long: 0, begins: open.begins };
        self.line.push(own, room)?;
        self.objects.push((open.object, open.size));
        Ok(())
    }
}

fn place_of(own: u64) -> usize {
    usize::try_from(own).unwrap_or(usize::MAX)
}

fn place(own: u32) -> usize {
    usize::try_from(own).unwrap_or(usize::MAX)
}

/// What a stream of pictures is: how large they are, and the head that Windows has of them.
fn pictures(own: &[u8]) -> Result<Option<Track>, Error> {
    let size = usize::from(low_two(own, 9).unwrap_or(0));
    let rest = own.get(11..).unwrap_or_default();
    let mut track = crate::avi::picture(rest.get(..size).unwrap_or(rest), (1000, 1))?;
    if let Some(own) = &mut track {
        // (The times are those of decoding where Windows Media Video has pictures out of order. All others are written by programs that tell when
        // each is shown.)
        own.is_counted = matches!(&own.codec, b"WMV3" | b"vc-1");
    }
    Ok(track)
}
