//! ID3, what MP3s say of themselves before their sound: <https://id3.org/id3v2.4.0-structure>, and the two versions before that.

use crate::boxes::four;
use crate::note::{About, Head, Letters, Notes, Value, push, text};
use crate::{Error, wide};

/// Its own head, and that of each entry but in the first version.
pub(crate) const HEAD: usize = 10;
/// The most of an entry that is read: texts are no longer, and pictures are passed over but for their name.
const MOST: usize = 1 << 15;
/// So much is enough for an entry and its head.
pub(crate) const WANTS: usize = MOST + HEAD;
/// What ID3 had before that: so many bytes at the very end.
const OLD: usize = 128;

/// A tag, as far as it is read.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tag {
    version: u8,
    /// Zeros were put after each byte of ones, so that nothing looks like a frame of sound.
    is_spread: bool,
    /// Something comes before the entries.
    has_more: bool,
    end: u64,
    /// It has something after it: nearly none has.
    after: u64,
}

/// A number with 7 bits a byte.
fn seven(own: u32) -> Option<u32> {
    let [a, b, c, d] = own.to_be_bytes();
    (own & 0x8080_8080 == 0)
        .then(|| [a, b, c, d].iter().fold(0u32, |all, own| all.wrapping_shl(7) | u32::from(*own)))
}

/// How the text of a kind is stored that comes first in an entry, and that without what tells its order.
fn letters(kind: u8, own: &[u8]) -> (Letters, &[u8]) {
    match (kind, own) {
        (1, [0xFE, 0xFF, rest @ ..]) => (Letters::Wide, rest),
        (1, [0xFF, 0xFE, rest @ ..]) => (Letters::WideLow, rest),
        (1, own) => (Letters::WideLow, own),
        (2, own) => (Letters::Wide, own),
        (3, own) => (Letters::Utf8, own),
        (_, own) => (Letters::Latin, own),
    }
}

/// A text up to the zero that ends it, and what comes after that.
fn cut(kind: u8, own: &[u8]) -> (&[u8], &[u8]) {
    let (at, long) = if matches!(kind, 1 | 2) {
        let at = own.as_chunks::<2>().0.iter().position(|own| *own == [0, 0]);
        (at.map(|own| own.saturating_mul(2)), 2)
    } else {
        (own.iter().position(|own| *own == 0), 1)
    };
    let Some(at) = at else { return (own, &[]) };
    let after = own.get(at.saturating_add(long)..).unwrap_or_default();
    (own.get(..at).unwrap_or(own), after)
}

/// Without the zeros that were put in: so many bytes, or all. Also how many bytes those were with them.
fn joined(own: &[u8], most: usize) -> Result<(Vec<u8>, usize), Error> {
    let mut to = Vec::new();
    to.try_reserve_exact(own.len().min(most)).map_err(|_unavailable| Error::OutOfMemory)?;
    let (mut read, mut is_ones) = (0usize, false);
    for own in own {
        let is_put = is_ones && *own == 0;
        if to.len() >= most && !is_put {
            break;
        }
        if !is_put {
            to.push(*own);
        }
        is_ones = *own == 0xFF;
        read = read.saturating_add(1);
    }
    Ok((to, read))
}

impl Tag {
    /// The tag that begins here, at this place of the file, and where its entries do.
    pub(crate) fn new(own: &[u8], at: u64) -> Option<(Self, u64)> {
        // (Sony has it with another name.)
        let [b'I' | b'e', b'D' | b'a', b'3', version @ 2..=4, _, flags, ..] = *own else {
            return None;
        };
        let size = seven(four(own, 6)?)?;
        let from = at.saturating_add(wide(HEAD));
        let own = Self {
            version,
            is_spread: flags & 0x80 > 0,
            // (Of the first version this is that all is made smaller, in a way that nobody ever told.)
            has_more: flags & 0x40 > 0,
            end: from.saturating_add(size.into()),
            after: if version == 4 && flags & 0x10 > 0 { wide(HEAD) } else { 0 },
        };
        Some((own, from))
    }

    /// Where its entries end, of a tag at the beginning.
    pub(crate) fn end(&self) -> u64 {
        self.end
    }

    /// Reads the entries in these bytes, which are those from `at` on; `is_all` that the file has. Whether more are wanted: from `at` then,
    /// and otherwise the tag ends there.
    pub(crate) fn read(
        &mut self,
        at: &mut u64,
        own: &[u8],
        is_all: bool,
        to: &mut Notes,
    ) -> Result<bool, Error> {
        let mut rest = own;
        loop {
            let left = self.end.saturating_sub(*at);
            if self.has_more {
                if rest.len() < 4 && !is_all {
                    return Ok(true);
                }
                self.has_more = false;
                let size = four(rest, 0).unwrap_or(0);
                let size = match self.version {
                    3 => size.saturating_add(4),
                    4 => seven(size).unwrap_or(u32::MAX),
                    _ => u32::MAX,
                };
                *at = at.saturating_add(u64::from(size).min(left));
                rest = usize::try_from(size).ok().and_then(|own| rest.get(own..)).unwrap_or(&[]);
                continue;
            }
            if rest.len() < WANTS.min(usize::try_from(left).unwrap_or(usize::MAX)) && !is_all {
                return Ok(true);
            }
            let most = usize::try_from(left).unwrap_or(usize::MAX);
            let inside = rest.get(..most).unwrap_or(rest);
            let Some(long) = self.entry(*at, inside, to)?.filter(|own| wide(*own) <= left) else {
                *at = self.end.saturating_add(self.after);
                return Ok(false);
            };
            *at = at.saturating_add(wide(long));
            rest = rest.get(long..).unwrap_or_default();
        }
    }

    /// Reads one: how long it is, or `None` if there are no more.
    fn entry(&self, at: u64, own: &[u8], to: &mut Notes) -> Result<Option<usize>, Error> {
        let (name, size, flags, head) = if self.version == 2 {
            let (Some([a, b, c]), Some(size)) = (own.first_chunk::<3>(), four(own, 2)) else {
                return Ok(None);
            };
            // (A name of three letters, and three bytes.)
            ([*a, *b, *c, b' '], size & 0x00FF_FFFF, 0, 6)
        } else {
            let (Some(name), Some(size)) = (own.first_chunk::<4>(), four(own, 4)) else {
                return Ok(None);
            };
            // (Some programs wrote the last version's sizes as those of the one before.)
            let size = if self.version == 4 { seven(size).unwrap_or(size) } else { size };
            (*name, size, own.get(9).copied().unwrap_or(0), HEAD)
        };
        let is_name = |own: &u8| own.is_ascii_uppercase() || own.is_ascii_digit() || *own == b' ';
        let (Ok(size), true) = (usize::try_from(size), name.iter().all(is_name)) else {
            return Ok(None);
        };
        let Some(inside) = own.get(head..) else { return Ok(None) };
        let is_long = size > MOST;
        let read = inside.get(..size.min(MOST)).unwrap_or(inside);
        // Made smaller or secret; and what comes before it, and whether zeros were put in here.
        let (is_closed, skip, is_spread) = match self.version {
            3 => (flags & 0xC0 > 0, usize::from(flags & 0x20 > 0), false),
            4 => {
                let long = if flags & 1 > 0 { 4 } else { 0 };
                let skip = usize::from(flags & 0x40 > 0).saturating_add(long);
                (flags & 0x0C > 0, skip, flags & 2 > 0)
            }
            _ => (false, 0, false),
        };
        let mut long = size;
        let kept;
        let read = if self.is_spread && self.version < 4 {
            // (Its size does not count the zeros.)
            if is_long {
                to.left_out = to.left_out.saturating_add(1);
                return Ok(None);
            }
            (kept, long) = joined(inside, size)?;
            &kept
        } else if is_spread {
            kept = joined(read, MOST)?.0;
            &kept
        } else {
            read
        };
        let name = std::str::from_utf8(&name).unwrap_or("").trim_end();
        let place = at.saturating_add(wide(head));
        let whole = Value::Data { at: place, size: wide(long) };
        let body = read.get(skip..).unwrap_or_default();
        let is_picture = matches!(name, "APIC" | "PIC");
        if is_closed || is_picture && (is_spread || self.is_spread && self.version < 4) {
            to.add(&Head::new(About::Film, name), whole)?;
        } else if is_picture {
            let end = place.saturating_add(wide(size));
            self.picture((name, place.saturating_add(wide(skip)), end), body, to)?;
        } else if is_long || !said(name, body, to)? {
            to.add(&Head::new(About::Film, name), whole)?;
        }
        Ok(Some(head.saturating_add(long)))
    }

    /// A picture: how its description is stored, its kind, what it shows, the description, and then it itself.
    fn picture(
        &self,
        (name, at, end): (&str, u64, u64),
        own: &[u8],
        to: &mut Notes,
    ) -> Result<(), Error> {
        let Some((letters, rest)) = own.split_first() else { return Ok(()) };
        let mut kind = String::new();
        let rest = if self.version == 2 {
            let (own, rest) = rest.split_at_checked(3).unwrap_or((rest, &[]));
            push(&mut kind, if own == b"PNG" { "image/png" } else { "image/jpeg" })?;
            rest
        } else {
            let (own, rest) = cut(0, rest);
            kind = text(own, Letters::Latin)?.0;
            rest
        };
        let Some((shows, rest)) = rest.split_first() else { return Ok(()) };
        let rest = cut(*letters, rest).1;
        let at = at.saturating_add(wide(own.len().saturating_sub(rest.len())));
        // (3 is the front of what was sold, and 0 what nobody said; others are who plays, and where, and what was on the back.)
        let is_cover = matches!(shows, 0 | 3);
        to.file(name, is_cover, Value::File { kind, at, size: end.saturating_sub(at) })
    }
}

/// Reads what is text: whether it was.
fn said(name: &str, own: &[u8], to: &mut Notes) -> Result<bool, Error> {
    let Some((kind, rest)) = own.split_first() else { return Ok(true) };
    let mut head = Head::new(About::Film, name);
    match name {
        "TXXX" | "TXX" => {
            let (what, rest) = cut(*kind, rest);
            let (how, what) = letters(*kind, what);
            let what = text(what, how)?.0;
            if !what.is_empty() {
                head.name = &what;
            }
            let (how, own) = letters(*kind, rest);
            to.text(&head, own, how)?;
        }
        "COMM" | "COM" | "USLT" | "ULT" => {
            let Some((language, rest)) = rest.split_first_chunk::<3>() else { return Ok(true) };
            head.language = Some(*language).filter(|own| own.iter().all(u8::is_ascii_lowercase));
            let (what, rest) = cut(*kind, rest);
            let (how, what) = letters(*kind, what);
            let what = text(what, how)?.0;
            let mut both = String::new();
            if !what.is_empty() {
                // (Some programs hide numbers of theirs in comments, with a name before them.)
                for own in [name, "/", &what] {
                    push(&mut both, own)?;
                }
                head.name = &both;
            }
            let (how, own) = letters(*kind, rest);
            to.text(&head, own, how)?;
        }
        _ if name.starts_with('T') => {
            // (The last version can have several, with a zero between them.)
            let mut rest = rest;
            while !rest.is_empty() {
                let (own, after) = cut(*kind, rest);
                let (how, own) = letters(*kind, own);
                to.text(&head, own, how)?;
                rest = after;
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// What the end of a file says, as the first ID3 had it, if these bytes are its end.
pub(crate) fn old(own: &[u8], to: &mut Notes) -> Result<(), Error> {
    let from = own.len().checked_sub(OLD).and_then(|from| own.get(from..));
    let Some(own) = from.and_then(|own| own.strip_prefix(b"TAG")) else { return Ok(()) };
    for (name, from, long) in [
        ("title", 0, 30),
        ("artist", 30, 30),
        ("album", 60, 30),
        ("date", 90, 4),
        ("comment", 94, 30),
    ] {
        let own = own.get(from..).and_then(|own| own.get(..long)).unwrap_or_default();
        let own = cut(0, own).0.trim_ascii_end();
        to.text(&Head::new(About::Film, name), own, Letters::Latin)?;
    }
    Ok(())
}
