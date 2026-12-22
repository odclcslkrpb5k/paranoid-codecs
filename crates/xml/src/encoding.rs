//! From a document's bytes to its text (XML 1.0 §4.3.3 and appendix F).

use crate::Error;
use std::borrow::Cow;

/// A document's text, as far as its bytes are text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text<'d> {
    /// The document's own bytes when they are UTF-8; converted otherwise. Offsets in events and
    /// errors are into this.
    pub text: Cow<'d, str>,
    /// What ended it early, at which byte of the document; `None` for all of it.
    pub problem: Option<Error>,
}

/// The text of a document in UTF-8, UTF-16 (by its byte order mark, or its first character), or
/// ISO-8859-1 when it says so. Its cost is in proportion to the document's length.
///
/// # Errors
/// [`Error::Unsupported`] for another encoding, [`Error::OutOfMemory`].
pub fn text(data: &[u8]) -> Result<Text<'_>, Error> {
    match data {
        [0xFE, 0xFF, rest @ ..] => utf16(rest, 2, u16::from_be_bytes),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, 2, u16::from_le_bytes),
        [0, b'<', ..] => utf16(data, 0, u16::from_be_bytes),
        [b'<', 0, ..] => utf16(data, 0, u16::from_le_bytes),
        _ => {
            // (After a byte order mark no declaration is looked for: it is UTF-8.)
            let Some(name) = declared(data) else { return Ok(utf8(data)) };
            let is = |known: &[&[u8]]| known.iter().any(|k| name.eq_ignore_ascii_case(k));
            // One that says UTF-16 and can be read as far as that is not in it.
            if is(&[b"utf-8", b"utf8", b"us-ascii", b"ascii", b"utf-16"]) {
                Ok(utf8(data))
            } else if is(&[b"iso-8859-1", b"iso_8859-1", b"latin1", b"latin-1"]) {
                latin1(data)
            } else {
                Err(Error::Unsupported("an encoding other than UTF-8, UTF-16 and ISO-8859-1"))
            }
        }
    }
}

fn utf8(data: &[u8]) -> Text<'_> {
    match str::from_utf8(data) {
        Ok(text) => Text { text: Cow::Borrowed(text), problem: None },
        Err(e) => {
            let at = e.valid_up_to();
            let good = data.get(..at).and_then(|good| str::from_utf8(good).ok());
            Text {
                text: Cow::Borrowed(good.unwrap_or_default()),
                problem: Some(Error::Syntax { at, what: "bytes that are not UTF-8" }),
            }
        }
    }
}

/// `skipped`: the bytes before `data`, for the place of a problem.
fn utf16(
    data: &[u8],
    skipped: usize,
    read: impl Fn([u8; 2]) -> u16,
) -> Result<Text<'static>, Error> {
    let (units, rest) = data.as_chunks::<2>();
    let mut text = String::new();
    let mut at = skipped;
    let mut problem = None;
    for c in char::decode_utf16(units.iter().map(|&unit| read(unit))) {
        let Ok(c) = c else {
            problem = Some(Error::Syntax { at, what: "half a character of UTF-16" });
            break;
        };
        push(&mut text, c)?;
        at = at.saturating_add(c.len_utf16().saturating_mul(2));
    }
    if problem.is_none() && !rest.is_empty() {
        problem = Some(Error::Syntax { at, what: "half a unit of UTF-16" });
    }
    Ok(Text { text: Cow::Owned(text), problem })
}

fn latin1(data: &[u8]) -> Result<Text<'static>, Error> {
    let mut text = String::new();
    for &byte in data {
        push(&mut text, char::from(byte))?;
    }
    Ok(Text { text: Cow::Owned(text), problem: None })
}

pub(crate) fn push(text: &mut String, c: char) -> Result<(), Error> {
    text.try_reserve(c.len_utf8()).map_err(|_e| Error::OutOfMemory)?;
    text.push(c);
    Ok(())
}

/// The encoding an XML declaration names. (Whether the declaration is right in full is the reader's
/// to say.)
fn declared(data: &[u8]) -> Option<&[u8]> {
    // Nothing a declaration holds is long.
    let rest = data.get(..data.len().min(256))?.strip_prefix(b"<?xml")?;
    let end = rest.windows(2).position(|pair| pair == b"?>")?;
    let rest = rest.get(..end)?;
    let at = rest.windows(8).position(|word| word == b"encoding")?;
    let rest = rest.get(at.saturating_add(8)..)?.trim_ascii_start();
    let rest = rest.strip_prefix(b"=")?.trim_ascii_start();
    let (quote, rest) = rest.split_first().filter(|(q, _)| matches!(q, b'"' | b'\''))?;
    rest.get(..rest.iter().position(|b| b == quote)?)
}
