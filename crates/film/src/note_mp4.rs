//! Where MP4 and MOV say something about the film: in `udta`, as `QuickTime` and as telephones (3GPP TS 26.244, 8) write it, and in `meta`, as
//! iTunes and as Apple's cameras do.

use crate::boxes::{Span, boxes, eight, first, four, two};
use crate::ebml::{signed, whole};
use crate::mp4::letters;
use crate::note::{About, Head, Letters, Notes, Value, push, text};
use crate::{Error, wide};

/// The most keys that are looked up by their number: as many as notes are kept.
const MOST_KEYS: usize = 4096;

/// What the notes are read from: `moov`, and where in the file it lies.
#[derive(Debug, Clone, Copy)]
pub(crate) struct From<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) at: u64,
}

impl From<'_> {
    fn place(&self, own: Span) -> (u64, u64) {
        (self.at.saturating_add(wide(own.from)), wide(own.of(self.data).len()))
    }

    fn unknown(&self, own: Span) -> Value {
        let (at, size) = self.place(own);
        Value::Data { at, size }
    }
}

/// When something was made and changed, in seconds since 1904: what `mvhd` and `tkhd` begin with.
pub(crate) fn times(own: &[u8]) -> (u64, u64) {
    let short = |at| four(own, at).map(u64::from);
    let own = if own.first() == Some(&1) {
        (eight(own, 4), eight(own, 12))
    } else {
        (short(4), short(8))
    };
    (own.0.unwrap_or(0), own.1.unwrap_or(0))
}

/// Reads what `moov` or a `trak` says of itself. `others` are times that are known already.
pub(crate) fn read(
    to: &mut Notes,
    from: From<'_>,
    own: Span,
    (about, others): (About, (u64, u64)),
) -> Result<(), Error> {
    let data = from.data;
    let head = if about == About::Film { *b"mvhd" } else { *b"tkhd" };
    let (made, changed) = first(data, own, head).map(|own| times(own.of(data))).unwrap_or_default();
    if made != others.0 {
        to.since_1904(&Head::new(about, "created"), made)?;
    }
    if changed != others.1 && changed != made {
        to.since_1904(&Head::new(about, "modified"), changed)?;
    }
    if about != About::Film
        && let Some(own) = first(data, own, *b"mdia").and_then(|own| first(data, own, *b"hdlr"))
        && let Some(name) = own.of(data).get(24..)
    {
        // (QuickTime has its length before it.)
        let long = name.first().map(|own| usize::from(*own));
        let is_counted = long == name.len().checked_sub(1) && long > Some(0);
        let name = if is_counted { name.get(1..).unwrap_or_default() } else { name };
        to.text(&Head::new(about, "hdlr"), name, Letters::Mac)?;
    }
    for (kind, own) in boxes(data, own) {
        match &kind {
            b"udta" => user(to, from, own, about)?,
            b"meta" => meta(to, from, own, about)?,
            _ => {}
        }
    }
    Ok(())
}

/// The name of a box, as text: `©` is a byte of its own there.
fn named(kind: [u8; 4]) -> Result<String, Error> {
    let mut to = String::new();
    for own in kind {
        push(&mut to, char::from(own).encode_utf8(&mut [0; 4]))?;
    }
    Ok(to)
}

/// Reads `udta`.
fn user(to: &mut Notes, from: From<'_>, own: Span, about: About) -> Result<(), Error> {
    for (kind, own) in boxes(from.data, own) {
        if to.is_full() {
            to.left_out = to.left_out.saturating_add(1);
            continue;
        }
        let name = named(kind)?;
        let mut head = Head::new(about, &name);
        let data = own.of(from.data);
        match &kind {
            b"meta" => meta(to, from, own, about)?,
            // (Room for more.)
            b"free" | b"skip" | b"\0\0\0\0" => {}
            [0xA9, ..] if is_international(data) => international(to, &mut head, data)?,
            b"name" => to.text(&head, data, Letters::Mac)?,
            b"titl" | b"dscp" | b"cprt" | b"perf" | b"auth" | b"gnre" | b"albm" => {
                let text = data.get(6..).unwrap_or_default();
                head.language = letters(two(data, 4).unwrap_or(0));
                // (After an album's name may come the number of its track.)
                let (text, how) = telephone(text);
                to.text(&head, text, how)?;
            }
            b"yrrc" => {
                if let Some(own) = two(data, 4) {
                    to.add(&head, Value::Whole(own.into()))?;
                }
            }
            b"loci" => location(to, &mut head, data)?,
            _ => to.add(&head, from.unknown(own))?,
        }
    }
    Ok(())
}

/// Whether these are `QuickTime`'s texts: the length of each, its language, and the text.
fn is_international(data: &[u8]) -> bool {
    two(data, 0).is_some_and(|own| usize::from(own) <= data.len().saturating_sub(4))
}

fn international(to: &mut Notes, head: &mut Head<'_>, data: &[u8]) -> Result<(), Error> {
    let mut rest = data;
    while let (Some(long), Some(language)) = (two(rest, 0), two(rest, 2)) {
        let own = rest.get(4..).unwrap_or_default();
        let (own, after) = own.split_at_checked(long.into()).unwrap_or((own, &[]));
        rest = after;
        head.language = letters(language);
        // (Numbers below 1024 are Macintosh's own for languages, whose texts are in its letters; many write UTF-8 all the same.)
        to.text(head, own, Letters::Mac)?;
    }
    Ok(())
}

/// Text as telephones write it, up to the zero after it, and how it is stored.
fn telephone(own: &[u8]) -> (&[u8], Letters) {
    if let Some(own) = own.strip_prefix(&[0xFE, 0xFF]) {
        let units = own.as_chunks::<2>().0;
        let end = units.iter().position(|own| *own == [0, 0]).unwrap_or(units.len());
        return (units.get(..end).unwrap_or(units).as_flattened(), Letters::Wide);
    }
    (own.split(|own| *own == 0).next().unwrap_or_default(), Letters::Utf8)
}

/// Reads `loci`: the name of a place, where it is, and more words on it.
fn location(to: &mut Notes, head: &mut Head<'_>, data: &[u8]) -> Result<(), Error> {
    head.language = letters(two(data, 4).unwrap_or(0));
    let rest = data.get(6..).unwrap_or_default();
    let (name, how) = telephone(rest);
    let place = Head { name: "loci/name", ..*head };
    to.text(&place, name, how)?;
    // (Two bytes come before wide letters, and two zeros after them.)
    let more = if how == Letters::Wide { 4 } else { 1 };
    let rest = rest.get(name.len().saturating_add(more)..).unwrap_or_default();
    // After its role: numbers with 16 bits after the point.
    let number = |at| four(rest, at).map(|own| f64::from(own.cast_signed()) / 65536.0);
    let (Some(longitude), Some(latitude), Some(altitude)) = (number(1), number(5), number(9))
    else {
        return Ok(());
    };
    let altitude = Some(altitude);
    to.add(head, Value::Place { latitude, longitude, altitude })?;
    let rest = rest.get(13..).unwrap_or_default();
    let (globe, how) = telephone(rest);
    let more = if how == Letters::Wide { 4 } else { 1 };
    let (words, how) = telephone(rest.get(globe.len().saturating_add(more)..).unwrap_or_default());
    to.text(&Head { name: "loci/notes", ..*head }, words, how)
}

/// Reads `meta`: a list of values, whose keys are their boxes' kinds, or numbers of names in another list.
fn meta(to: &mut Notes, from: From<'_>, own: Span, about: About) -> Result<(), Error> {
    let data = from.data;
    // (QuickTime has no version before the first box.)
    let is_plain = own.of(data).get(4..8) == Some(b"hdlr");
    let Some(own) = (if is_plain { Some(own) } else { own.past(4) }) else { return Ok(()) };
    let Some(list) = first(data, own, *b"ilst") else { return Ok(()) };
    let keys = first(data, own, *b"keys").and_then(|own| own.past(8));
    for (kind, own) in boxes(data, list) {
        if to.is_full() {
            to.left_out = to.left_out.saturating_add(1);
            continue;
        }
        let number = usize::try_from(u32::from_be_bytes(kind)).unwrap_or(usize::MAX);
        // (A key looks like a box: its length, `mdta`, and the name.)
        let key = keys.filter(|_| number <= MOST_KEYS).and_then(|keys| {
            boxes(data, keys).nth(number.checked_sub(1)?).map(|own| own.1.of(data))
        });
        let word = |kind| {
            let own = first(data, own, kind).and_then(|own| own.past(4));
            text(own.map(|own| own.of(data)).unwrap_or_default(), Letters::Utf8).map(|own| own.0)
        };
        let name = if let Some(key) = key {
            text(key, Letters::Utf8)?.0
        } else if &kind == b"----" {
            // (Anyone's own: who says so, and what it is.)
            let mut own = word(*b"mean")?;
            push(&mut own, ":")?;
            push(&mut own, &word(*b"name")?)?;
            own
        } else {
            named(kind)?
        };
        for (_, own) in boxes(data, own).filter(|own| &own.0 == b"data") {
            value(to, &mut Head::new(about, &name), from, own)?;
        }
    }
    Ok(())
}

/// Reads a value of `ilst`: what kind it is, its language, and what it is.
fn value(to: &mut Notes, head: &mut Head<'_>, from: From<'_>, own: Span) -> Result<(), Error> {
    let data = from.data;
    let (Some(kind), Some(inside)) = (four(own.of(data), 0), own.past(8)) else { return Ok(()) };
    head.language = letters(two(own.of(data), 6).unwrap_or(0));
    let own = inside.of(data);
    let file = |kind: &str| {
        let (at, size) = from.place(inside);
        let mut name = String::new();
        push(&mut name, kind).map(|()| Value::File { kind: name, at, size })
    };
    let value = match kind {
        1 => return to.text(head, own, Letters::Utf8),
        2 => return to.text(head, own, Letters::Wide),
        _ if own.starts_with(b"\xFF\xD8\xFF") => file("image/jpeg")?,
        _ if own.starts_with(b"\x89PNG") => file("image/png")?,
        27 if own.starts_with(b"BM") => file("image/bmp")?,
        21 | 65 | 66 | 67 | 74 if !own.is_empty() => {
            signed(own).map_or(from.unknown(inside), Value::Whole)
        }
        22 | 75..=78 if !own.is_empty() => {
            let own = whole(own).and_then(|own| i64::try_from(own).ok());
            own.map_or(from.unknown(inside), Value::Whole)
        }
        23 | 24 => match own.len() {
            4 | 8 => crate::ebml::broken(own).map_or(from.unknown(inside), Value::Real),
            _ => from.unknown(inside),
        },
        0 if matches!(head.name, "trkn" | "disk") && own.len() >= 6 => {
            let number = |at| two(own, at).map_or(0, u32::from);
            Value::Part { number: number(2), of: number(4) }
        }
        // (By its number in a list of old: 1 more than there.)
        0 if head.name == "gnre" && own.len() == 2 => {
            two(own, 0).map_or(from.unknown(inside), |own| Value::Whole(own.into()))
        }
        _ => from.unknown(inside),
    };
    to.add(head, value)
}
