//! Where Matroska and `WebM` say something about the film: in `Info`, in what is said of each track, in `Tags`, and in attached files.

use crate::boxes::Span;
use crate::ebml::{elements, first, signed, whole};
use crate::note::{About, Head, Letters, Notes, Value, push, text};
use crate::{Error, id, wide};

/// How deep tags may lie in each other. The specification has no more than two.
const DEEPEST: usize = 4;

/// Three letters of a language.
fn language(own: &[u8]) -> Option<[u8; 3]> {
    let own = own.strip_suffix(&[0]).unwrap_or(own);
    own.try_into().ok().filter(|own: &[u8; 3]| own.iter().all(u8::is_ascii_lowercase))
}

/// Reads `Info`.
pub(crate) fn info(to: &mut Notes, data: &[u8], all: Span) -> Result<(), Error> {
    for (id, name) in [(id::TITLE, "Title"), (id::MUXER, "MuxingApp"), (id::WRITER, "WritingApp")] {
        if let Some(own) = first(data, all, id) {
            to.text(&Head::new(About::Film, name), own.of(data), Letters::Utf8)?;
        }
    }
    if let Some(own) = first(data, all, id::DATE).filter(|own| own.of(data).len() == 8)
        && let Some(own) = signed(own.of(data))
    {
        to.since_2001(&Head::new(About::Film, "DateUTC"), own)?;
    }
    Ok(())
}

/// Reads what a track says of itself.
pub(crate) fn track(to: &mut Notes, data: &[u8], own: Span, number: usize) -> Result<(), Error> {
    for (id, name) in [(id::NAME, "TrackName"), (id::CODEC_NAME, "CodecName")] {
        if let Some(own) = first(data, own, id) {
            to.text(&Head::new(About::Track(number), name), own.of(data), Letters::Utf8)?;
        }
    }
    Ok(())
}

/// Reads `Tags`, which lies at `at` in the film. `track` finds a track by its number for life.
pub(crate) fn tags(
    to: &mut Notes,
    (data, at): (&[u8], u64),
    track: impl Fn(u64) -> Option<usize>,
) -> Result<(), Error> {
    let all = Span { from: 0, to: data.len() };
    for (_, own) in elements(data, all).filter(|own| own.0 == id::TAG) {
        let target = first(data, own, id::TARGETS).unwrap_or_default();
        let read = |id| first(data, target, id).and_then(|own| whole(own.of(data)));
        // (0 is for all of them.)
        let is_told = |id| read(id).is_some_and(|own| own > 0);
        let about = match read(id::TAG_TRACK) {
            Some(own) if own > 0 => track(own).map_or(About::Other, About::Track),
            _ if [id::TAG_EDITION, id::TAG_CHAPTER, id::TAG_FILE].into_iter().any(is_told) => {
                About::Other
            }
            _ => About::Film,
        };
        let level = read(id::TAG_LEVEL).and_then(|own| u32::try_from(own).ok()).or(Some(50));
        let head = Head { level, ..Head::new(about, "") };
        simple(to, (data, at), own, &head, DEEPEST)?;
    }
    Ok(())
}

/// Reads the tags that lie in something, and those in each of them.
fn simple(
    to: &mut Notes,
    (data, at): (&[u8], u64),
    own: Span,
    around: &Head<'_>,
    deep: usize,
) -> Result<(), Error> {
    for (_, own) in elements(data, own).filter(|own| own.0 == id::SIMPLE_TAG) {
        let Some(deeper) = deep.checked_sub(1).filter(|_| !to.is_full()) else {
            to.left_out = to.left_out.saturating_add(1);
            continue;
        };
        let find = |id| first(data, own, id);
        let (own_name, _) = text(find(id::TAG_NAME).unwrap_or_default().of(data), Letters::Utf8)?;
        let mut name = String::new();
        if !around.name.is_empty() {
            push(&mut name, around.name)?;
            push(&mut name, "/")?;
        }
        push(&mut name, &own_name)?;
        let head = Head {
            name: &name,
            language: find(id::TAG_LANGUAGE).and_then(|own| language(own.of(data))),
            ..*around
        };
        if let Some(own) = find(id::TAG_TEXT) {
            to.text(&head, own.of(data), Letters::Utf8)?;
        }
        if let Some(own) = find(id::TAG_DATA) {
            let (at, size) = (at.saturating_add(wide(own.from)), wide(own.of(data).len()));
            to.add(&head, Value::Data { at, size })?;
        }
        simple(to, (data, at), own, &head, deeper)?;
    }
    Ok(())
}

/// A file that is attached, as far as it was read: where it ends, what it is called, its kind, and where it lies.
#[derive(Debug, Default)]
pub(crate) struct Attached {
    pub(crate) end: u64,
    pub(crate) name: Vec<u8>,
    pub(crate) kind: Vec<u8>,
    pub(crate) place: Option<(u64, u64)>,
}

impl Attached {
    /// Tells of it. Covers have names of their own; what else there is, is an attachment, whatever it is called.
    pub(crate) fn tell(&self, to: &mut Notes) -> Result<(), Error> {
        let Some((at, size)) = self.place else { return Ok(()) };
        let (name, _) = text(&self.name, Letters::Utf8)?;
        let (kind, _) = text(&self.kind, Letters::Utf8)?;
        to.attached(&name, Value::File { kind, at, size })
    }
}
