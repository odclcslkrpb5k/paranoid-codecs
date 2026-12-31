//! What a film says about itself: who made it, when, where, with what.

use crate::Error;

/// The most notes that are kept: more than the largest collections of tags have, by far.
const MOST_NOTES: usize = 4096;
/// The most bytes of a text: longer than any description, and than most books' chapters.
const MOST_TEXT: usize = 1 << 16;
/// The most bytes of all of them together.
const ROOM: usize = 1 << 20;
/// What the names of covers begin with that are attached to a Matroska (`cover.jpg`, `cover_land.png`).
const COVER: &str = "cover";
/// Seconds from the beginning of 1904, which MP4 counts from, to that of 1970.
const FROM_1904: i64 = 2_082_844_800;
/// Seconds from the beginning of 1970 to that of 2001, which Matroska counts from.
const TO_2001: i64 = 978_307_200;

/// What a [`Note`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum About {
    Film,
    /// The track of this number.
    Track(usize),
    /// A chapter, an attached file, or a track that is not among those told.
    Other,
}

/// What a [`Note`] says, as far as that is known here. The film's own name for it is [`Note::name`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Key {
    Title,
    Subtitle,
    Show,
    Season,
    Episode,
    Artist,
    AlbumArtist,
    Album,
    Composer,
    Director,
    Producer,
    Writer,
    Actor,
    Publisher,
    Genre,
    /// When it came out, or was recorded, as someone wrote it.
    Date,
    /// When the file was made, as a clock had it.
    Created,
    Modified,
    /// Who made the camera, and which one it is.
    Make,
    Model,
    /// What wrote the film.
    Software,
    /// What encoded it, or who.
    Encoder,
    Comment,
    Description,
    Synopsis,
    Keywords,
    Copyright,
    Lyrics,
    Rating,
    /// Where it was recorded: [`Value::Place`], or text if that makes no sense.
    Location,
    /// The name of that place.
    Place,
    /// How far the place may be off, in metres.
    Accuracy,
    /// Which one of an album's tracks it is, and of its discs.
    Number,
    Disc,
    Cover,
    /// A file that is in the film, such as a font of its subtitles. Its name is [`Note::name`].
    Attachment,
    /// What a track's samples are to be handled by. Most films have the name of a program or a kind here.
    Handler,
    /// Not known here.
    Other,
}

/// What a [`Note`] has.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Value {
    /// As it is, but for zeros at its end: it may have line breaks, and characters that nobody sees or that turn the direction of writing.
    Text(String),
    Whole(i64),
    Real(f64),
    /// One of so many; 0 for what is not said.
    Part {
        number: u32,
        of: u32,
    },
    /// Since the beginning of 1970, in UTC. (Some cameras write what their clock shows.)
    Time {
        seconds: i64,
        nanoseconds: u32,
    },
    /// In degrees, north and east of 0, and metres above the sea.
    Place {
        latitude: f64,
        longitude: f64,
        altitude: Option<f64>,
    },
    /// A file within the film, such as a picture: its kind (`image/jpeg`), which may be empty, and where in the film it lies.
    File {
        kind: String,
        at: u64,
        size: u64,
    },
    /// Something that is not known here, and where in the film it lies.
    Data {
        at: u64,
        size: u64,
    },
}

/// One thing that a film says about itself.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Note {
    pub about: About,
    pub key: Key,
    /// What the film calls it: `©nam`, `com.apple.quicktime.make`, `DATE_RELEASED`. What is within something else has a `/` before it.
    pub name: String,
    /// Three letters of ISO 639-2, where the film says.
    pub language: Option<[u8; 3]>,
    /// Matroska's level of what it is about: 70 for a collection, 60 for a season, 50 for a film or an album, 30 for a chapter or a track.
    pub level: Option<u32>,
    pub value: Value,
    /// The text goes on in the film.
    pub is_cut: bool,
    /// The text was not whole: what could not be read is U+FFFD.
    pub is_damaged: bool,
}

/// How text is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Letters {
    Utf8,
    /// UTF-8 if it is that, and else what Macintosh computers had.
    Mac,
    /// Two bytes each, or twice that, the highest first; and the lowest first.
    Wide,
    WideLow,
    /// The first 256 of Unicode, or UTF-8 if it is that: many programs wrote it where only the others were allowed.
    Latin,
}

/// All notes of a film.
#[derive(Debug)]
pub(crate) struct Notes {
    pub(crate) all: Vec<Note>,
    /// How many there are besides.
    pub(crate) left_out: usize,
    room: usize,
}

impl Default for Notes {
    fn default() -> Self {
        Self { all: Vec::new(), left_out: 0, room: ROOM }
    }
}

/// What a note is of, before it is read.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Head<'a> {
    pub(crate) about: About,
    pub(crate) name: &'a str,
    pub(crate) language: Option<[u8; 3]>,
    pub(crate) level: Option<u32>,
}

impl<'a> Head<'a> {
    pub(crate) fn new(about: About, name: &'a str) -> Self {
        Self { about, name, language: None, level: None }
    }
}

impl Notes {
    pub(crate) fn count(&self) -> usize {
        self.all.len()
    }

    /// What a note is about, once that is known.
    pub(crate) fn of(&mut self, number: usize, about: About) {
        if let Some(own) = self.all.get_mut(number) {
            own.about = about;
        }
    }

    /// Whether there is no more room: what comes next only counts.
    pub(crate) fn is_full(&self) -> bool {
        self.all.len() >= MOST_NOTES || self.room == 0
    }

    /// Adds a file that is attached: a cover, if it is a picture whose name begins so, or anything else.
    pub(crate) fn attached(&mut self, name: &str, value: Value) -> Result<(), Error> {
        let is_picture = matches!(&value, Value::File { kind, .. } if kind.starts_with("image/"));
        let is_cover = name.get(..COVER.len()).is_some_and(|own| own.eq_ignore_ascii_case(COVER));
        self.file(name, is_picture && is_cover, value)
    }

    /// Adds a file: a cover, or any other.
    pub(crate) fn file(&mut self, name: &str, is_cover: bool, value: Value) -> Result<(), Error> {
        let count = self.all.len();
        self.add(&Head::new(About::Film, name), value)?;
        for own in self.all.iter_mut().skip(count) {
            own.key = if is_cover { Key::Cover } else { Key::Attachment };
        }
        Ok(())
    }

    pub(crate) fn add(&mut self, head: &Head<'_>, value: Value) -> Result<(), Error> {
        self.put(head, value, (false, false))
    }

    fn put(&mut self, head: &Head<'_>, value: Value, marks: (bool, bool)) -> Result<(), Error> {
        let long = match &value {
            Value::Text(own) | Value::File { kind: own, .. } => own.len(),
            Value::Whole(_)
            | Value::Real(_)
            | Value::Part { .. }
            | Value::Time { .. }
            | Value::Place { .. }
            | Value::Data { .. } => 0,
        };
        let long = long.saturating_add(head.name.len());
        let Some(room) = self.room.checked_sub(long).filter(|_| !self.is_full()) else {
            self.left_out = self.left_out.saturating_add(1);
            return Ok(());
        };
        self.room = room;
        let mut name = String::new();
        push(&mut name, head.name)?;
        self.all.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
        self.all.push(Note {
            about: head.about,
            key: key(head.name),
            name,
            language: head.language,
            level: head.level,
            value,
            is_cut: marks.0,
            is_damaged: marks.1,
        });
        Ok(())
    }

    /// Adds a text, unless it is empty; of a place, where that is.
    pub(crate) fn text(&mut self, head: &Head<'_>, own: &[u8], how: Letters) -> Result<(), Error> {
        let (text, marks) = text(own, how)?;
        if text.is_empty() {
            return Ok(());
        }
        let place = if key(head.name) == Key::Location { place(&text) } else { None };
        self.put(head, place.unwrap_or(Value::Text(text)), marks)
    }

    /// Adds a time that MP4 has, unless it is 0, which is what is written where nobody knows.
    pub(crate) fn since_1904(&mut self, head: &Head<'_>, own: u64) -> Result<(), Error> {
        if own == 0 {
            return Ok(());
        }
        let seconds = i64::try_from(own).unwrap_or(i64::MAX).saturating_sub(FROM_1904);
        self.add(head, Value::Time { seconds, nanoseconds: 0 })
    }

    /// Adds a time that Matroska has, in nanoseconds.
    pub(crate) fn since_2001(&mut self, head: &Head<'_>, own: i64) -> Result<(), Error> {
        let seconds = own.div_euclid(1_000_000_000).saturating_add(TO_2001);
        let nanoseconds = u32::try_from(own.rem_euclid(1_000_000_000)).unwrap_or(0);
        self.add(head, Value::Time { seconds, nanoseconds })
    }
}

pub(crate) fn push(to: &mut String, own: &str) -> Result<(), Error> {
    to.try_reserve(own.len()).map_err(|_unavailable| Error::OutOfMemory)?;
    to.push_str(own);
    Ok(())
}

/// Without zeros at the end, of which wide letters have two each.
fn trimmed(mut own: &[u8], how: Letters) -> &[u8] {
    if matches!(how, Letters::Wide | Letters::WideLow) {
        while let Some(rest) = own.strip_suffix(&[0, 0]).filter(|own| own.len() % 2 == 0) {
            own = rest;
        }
        return own;
    }
    while let Some(rest) = own.strip_suffix(&[0]) {
        own = rest;
    }
    own
}

/// A text, whether it was cut off, and whether it was damaged.
pub(crate) fn text(own: &[u8], how: Letters) -> Result<(String, (bool, bool)), Error> {
    let own = trimmed(own, how);
    let is_cut = own.len() > MOST_TEXT;
    let mut own = own.get(..MOST_TEXT).unwrap_or(own);
    let mut to = String::new();
    let mut is_damaged = false;
    if matches!(how, Letters::Wide | Letters::WideLow) {
        let units = own.as_chunks::<2>();
        is_damaged = !units.1.is_empty();
        let units = units.0.iter().map(|own| {
            if how == Letters::Wide { u16::from_be_bytes(*own) } else { u16::from_le_bytes(*own) }
        });
        for own in char::decode_utf16(units) {
            is_damaged |= own.is_err();
            let own = own.unwrap_or(char::REPLACEMENT_CHARACTER);
            push(&mut to, own.encode_utf8(&mut [0; 4]))?;
        }
        return Ok((to, (is_cut, is_damaged)));
    }
    if is_cut {
        // (Not in the middle of a letter, whose later bytes all begin with the bits 10.)
        let is_later = |own: &u8| *own & 0xC0 == 0x80;
        let end = own.iter().rposition(|own| !is_later(own)).unwrap_or(own.len());
        own = own.get(..end).unwrap_or(own);
    }
    if how == Letters::Latin && std::str::from_utf8(own).is_err() {
        for own in own {
            push(&mut to, char::from(*own).encode_utf8(&mut [0; 4]))?;
        }
        return Ok((to, (is_cut, false)));
    }
    if how == Letters::Mac && std::str::from_utf8(own).is_err() {
        for own in own {
            let at = usize::from(*own).checked_sub(128);
            let letter = at.and_then(|at| MAC.chars().nth(at)).unwrap_or(char::from(*own));
            push(&mut to, letter.encode_utf8(&mut [0; 4]))?;
        }
        return Ok((to, (is_cut, false)));
    }
    for part in own.utf8_chunks() {
        push(&mut to, part.valid())?;
        if !part.invalid().is_empty() {
            is_damaged = true;
            push(&mut to, "\u{FFFD}")?;
        }
    }
    Ok((to, (is_cut, is_damaged)))
}

/// The letters that Macintosh computers had from 128 on ("Mac OS Roman", as Unicode's table ROMAN.TXT has it).
const MAC: &str = "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø¿¡¬√ƒ≈∆«»…\u{A0}ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄€‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ\u{F8FF}ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";

/// Where something is, as ISO 6709 writes it: `+48.8577+002.295/`, with metres above the sea before the `/`, and perhaps with minutes and
/// seconds after the degrees.
fn place(own: &str) -> Option<Value> {
    let own = own.trim();
    let (one, rest) = part(own)?;
    let (two, rest) = part(rest)?;
    let latitude = degrees(one, 2).filter(|own| own.abs() <= 90.0)?;
    let longitude = degrees(two, 3).filter(|own| own.abs() <= 180.0)?;
    // (What comes after is which globe it is on.)
    let is_end = |own: &str| own.is_empty() || own.starts_with('/') || own.starts_with("CRS");
    let altitude = match part(rest) {
        Some((own, rest)) if is_end(rest) => Some(own.parse().ok()?),
        None if is_end(rest) => None,
        _ => return None,
    };
    Some(Value::Place { latitude, longitude, altitude })
}

/// The number that a text begins with, which has a sign and only digits and a point; and what comes after.
fn part(own: &str) -> Option<(&str, &str)> {
    let digits = own.strip_prefix(['+', '-'])?;
    let long = digits.find(|own: char| !own.is_ascii_digit() && own != '.');
    let long = long.unwrap_or(digits.len());
    (long > 0).then(|| own.split_at_checked(long.checked_add(1)?)).flatten()
}

/// Degrees with at most so many digits before the point, or that many with two more for minutes, and two for seconds.
fn degrees(own: &str, most: usize) -> Option<f64> {
    let digits = own.get(1..)?;
    let long = digits.find('.').unwrap_or(digits.len());
    let number = |own: &str| own.parse::<f64>().ok();
    let size = match long.checked_sub(most) {
        None | Some(0) => number(digits)?,
        Some(2) => number(digits.get(..most)?)? + number(digits.get(most..)?)? / 60.0,
        Some(4) => {
            let (minutes, seconds) = digits.get(most..)?.split_at_checked(2)?;
            number(digits.get(..most)?)? + number(minutes)? / 60.0 + number(seconds)? / 3600.0
        }
        Some(_) => return None,
    };
    Some(if own.starts_with('-') { -size } else { size })
}

/// What Apple's names begin with.
const APPLE: &str = "com.apple.quicktime.";
/// What Android's names begin with.
const ANDROID: &str = "com.android.";
/// And those of Windows Media.
const WINDOWS: &str = "WM/";

/// What a name means. Large and small letters are alike, as programs that copy notes from one kind of film to another change them.
fn key(name: &str) -> Key {
    let begins = |with: &str| {
        let (first, rest) = name.split_at_checked(with.len())?;
        first.eq_ignore_ascii_case(with).then_some(rest)
    };
    let own = begins(APPLE).or_else(|| begins(ANDROID)).or_else(|| begins(WINDOWS)).unwrap_or(name);
    let mut all = KEYS.iter();
    all.find(|all| all.1.iter().any(|name| name.eq_ignore_ascii_case(own)))
        .map_or(Key::Other, |own| own.0)
}

/// The names of what is known: of `udta` and `ilst` in MP4 (four letters), of Apple's and Android's keys without what they begin with, and
/// of Matroska's elements and official tags; and what `FFmpeg` calls them when it copies.
const KEYS: [(Key, &[&str]); 36] = [
    (
        Key::Title,
        &["©nam", "titl", "title", "displayname", "name", "alt", "TrackName", "TIT2", "TT2"],
    ),
    (Key::Subtitle, &["©st3", "SUBTITLE", "TIT3", "TT3"]),
    (Key::Show, &["tvsh", "show"]),
    (Key::Season, &["tvsn", "season_number"]),
    (Key::Episode, &["tves", "episode_sort"]),
    (
        Key::Artist,
        &["©ART", "perf", "artist", "author", "auth", "©aut", "LEAD_PERFORMER", "TPE1", "TP1"],
    ),
    (Key::AlbumArtist, &["aART", "album_artist", "ALBUMARTIST", "ACCOMPANIMENT", "TPE2", "TP2"]),
    (Key::Album, &["©alb", "albm", "album", "TALB", "TAL", "AlbumTitle"]),
    (Key::Composer, &["©wrt", "©com", "composer", "TCOM", "TCM"]),
    (Key::Director, &["©dir", "director"]),
    (Key::Producer, &["©prd", "producer"]),
    (Key::Writer, &["WRITTEN_BY", "SCREENPLAY_BY", "©wri"]),
    (Key::Actor, &["ACTOR", "©prf", "performer"]),
    (Key::Publisher, &["©pub", "publisher", "TPUB", "TPB"]),
    (Key::Genre, &["©gen", "gnre", "genre", "TCON", "TCO"]),
    (
        Key::Date,
        &[
            "©day",
            "yrrc",
            "creationdate",
            "year",
            "date",
            "DATE_RELEASED",
            "DATE_RECORDED",
            "TDRC",
            "TYER",
            "TYE",
            "TDRL",
        ],
    ),
    (Key::Created, &["created", "DateUTC", "creation_time"]),
    (Key::Modified, &["modified"]),
    (Key::Make, &["©mak", "make", "manufacturer"]),
    (Key::Model, &["©mod", "model"]),
    (Key::Software, &["©swr", "software", "version", "MuxingApp", "WritingApp"]),
    (
        Key::Encoder,
        &[
            "©too",
            "©enc",
            "encoder",
            "ENCODED_BY",
            "ENCODER_SETTINGS",
            "EncodingSettings",
            "vendor",
            "TSSE",
            "TSS",
            "TENC",
            "TEN",
        ],
    ),
    (Key::Comment, &["©cmt", "comment", "COMM", "COM"]),
    (Key::Description, &["desc", "dscp", "©des", "©inf", "description", "information"]),
    (Key::Synopsis, &["ldes", "SYNOPSIS", "SUMMARY"]),
    (Key::Keywords, &["keyw", "kywd", "©key", "keywords"]),
    (Key::Copyright, &["cprt", "©cpy", "copyright", "TCOP", "TCR"]),
    (Key::Lyrics, &["©lyr", "lyrics", "USLT", "ULT"]),
    (Key::Rating, &["rate", "RATING", "rating.user", "ParentalRating", "LAW_RATING"]),
    (Key::Location, &["©xyz", "loci", "location.ISO6709", "location"]),
    (Key::Place, &["location.name", "loci/name", "RECORDING_LOCATION", "©loc"]),
    (Key::Accuracy, &["location.accuracy.horizontal"]),
    (Key::Number, &["trkn", "PART_NUMBER", "track", "TRACKNUMBER", "TRCK", "TRK"]),
    (Key::Disc, &["disk", "disc", "DISCNUMBER", "TPOS", "TPA", "PartOfSet"]),
    (Key::Cover, &["covr", "artwork", "Picture"]),
    (Key::Handler, &["hdlr"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn at(own: &str) -> Option<(f64, f64, Option<f64>)> {
        let Value::Place { latitude, longitude, altitude } = place(own)? else { return None };
        Some((latitude, longitude, altitude))
    }

    #[test]
    fn places_are_read_in_all_their_forms() {
        for (own, wanted) in [
            ("+48.8577+002.295/", Some((48.8577, 2.295, None))),
            ("-33.8568+151.2153+004.500/", Some((-33.8568, 151.2153, Some(4.5)))),
            ("+27.5916+086.5640+8850CRSWGS_84/", Some((27.5916, 86.564, Some(8850.0)))),
            ("+00-025-3.5/", Some((0.0, -25.0, Some(-3.5)))),
            // Degrees and minutes; and seconds too.
            ("+4030-07400.6/", Some((40.5, -74.01, None))),
            ("-403000+0740036", Some((-40.5, 74.01, None))),
            ("+5.5-9.25", Some((5.5, -9.25, None))),
            ("+90.1+000", None),
            ("+10+181", None),
            ("+100+010", None),
            ("+10", None),
            ("+10+10+", None),
            ("+1.2.3+10", None),
            ("+10+10 Paris", None),
            ("Paris", None),
            ("++", None),
            ("", None),
        ] {
            assert_eq!(at(own), wanted, "{own}");
        }
    }

    #[test]
    fn text_is_text_whatever_it_was() {
        let read = |own: &[u8], how| {
            let (text, marks) = text(own, how).unwrap();
            (text, marks.0, marks.1)
        };
        assert_eq!(read(b"caf\xC3\xA9\0\0", Letters::Utf8), ("café".into(), false, false));
        assert_eq!(read(b"caf\xE9!", Letters::Utf8), ("caf\u{FFFD}!".into(), false, true));
        assert_eq!(
            read(b"caf\x8E \xF0\xFF", Letters::Mac),
            ("café \u{F8FF}ˇ".into(), false, false)
        );
        assert_eq!(read("café".as_bytes(), Letters::Mac), ("café".into(), false, false));
        assert_eq!(
            read(b"\0a\xD8\x3D\xDE\x00\x01\0\0\0", Letters::Wide),
            ("a😀Ā".into(), false, false)
        );
        assert_eq!(read(b"\0a\xD8\x3Db", Letters::Wide), ("a\u{FFFD}".into(), false, true));
        let mut long = vec![b'a'; MOST_TEXT - 1];
        long.extend("éé".as_bytes());
        let (own, is_cut, is_damaged) = read(&long, Letters::Utf8);
        assert_eq!((own.len(), is_cut, is_damaged), (MOST_TEXT - 1, true, false));
        assert_eq!(MAC.chars().count(), 128);
    }

    #[test]
    fn names_are_known_in_all_films() {
        for (name, wanted) in [
            ("©nam", Key::Title),
            ("com.apple.quicktime.location.ISO6709", Key::Location),
            ("COM.APPLE.QUICKTIME.MAKE", Key::Make),
            ("com.android.manufacturer", Key::Make),
            ("date_released", Key::Date),
            ("com.android.capture.fps", Key::Other),
            ("", Key::Other),
            ("©", Key::Other),
        ] {
            assert_eq!(key(name), wanted, "{name}");
        }
    }
}
