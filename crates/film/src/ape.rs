//! `APEv2`, what files of music say of themselves after their sound: <https://wiki.hydrogenaud.io/index.php?title=APEv2_specification>. Monkey's Audio
//! had it first; `WavPack`, Musepack and others took it over.

use crate::note::{About, Head, Letters, Notes, Value};
use crate::{Error, wide};

/// What it ends with, and may begin with: eight letters and six numbers.
const HEAD: usize = 32;
/// What the first ID3 has, which may come after it.
const OLD: usize = 128;
/// So much of the end of a file is wanted to find both.
pub(crate) const TAIL: usize = HEAD + OLD;
/// The most of a text that is read.
const MOST: usize = 1 << 15;
/// The longest name there may be, with the zero after it, and the two numbers before that.
const LEAD: usize = 8 + 256;
/// So much is enough for an entry.
pub(crate) const WANTS: usize = MOST + LEAD;

/// A tag, as far as it is read: how many entries are left, and where the last one ends.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tag {
    left: u32,
    pub(crate) end: u64,
}

fn four(own: &[u8], at: usize) -> Option<u32> {
    own.get(at..)?.first_chunk().map(|own| u32::from_le_bytes(*own))
}

impl Tag {
    /// The tag of a file that ends in these bytes, and has so many; where its entries begin, and where it does itself.
    pub(crate) fn new(own: &[u8], length: u64) -> Option<(Self, u64, u64)> {
        let old = own
            .len()
            .checked_sub(OLD)
            .filter(|at| own.get(*at..).is_some_and(|own| own.starts_with(b"TAG")));
        let own = own.get(..old.unwrap_or(own.len()))?;
        let length = length.saturating_sub(if old.is_some() { wide(OLD) } else { 0 });
        let foot = own.get(own.len().checked_sub(HEAD)?..)?.strip_prefix(b"APETAGEX")?;
        // (Its version, how long it is with this but not with the same before it, how many entries it has, and whether there is that.)
        let (size, left, flags) = (four(foot, 4)?, four(foot, 8)?, four(foot, 12)?);
        let inside = size.checked_sub(u32::try_from(HEAD).ok()?)?;
        let from = length.checked_sub(size.into())?;
        let begin = if flags >> 31 == 1 { from.checked_sub(wide(HEAD))? } else { from };
        Some((Self { left, end: from.checked_add(inside.into())? }, from, begin))
    }

    /// Reads the entry that begins at `at` with these bytes: where the next one does. `None` if there are no more.
    pub(crate) fn read(
        &mut self,
        at: u64,
        own: &[u8],
        to: &mut Notes,
    ) -> Result<Option<u64>, Error> {
        let Some(left) = self.left.checked_sub(1) else { return Ok(None) };
        self.left = left;
        let (Some(size), Some(flags)) = (four(own, 0), four(own, 4)) else { return Ok(None) };
        let rest = own.get(8..LEAD.min(own.len())).unwrap_or_default();
        let Some(long) = rest.iter().position(|own| *own == 0) else { return Ok(None) };
        let name = rest.get(..long).and_then(|own| std::str::from_utf8(own).ok());
        let Some(name) = name.filter(|own| !own.is_empty()) else { return Ok(None) };
        let skip = long.saturating_add(9);
        let from = at.saturating_add(wide(skip));
        let next = from.saturating_add(size.into());
        if next > self.end {
            return Ok(None);
        }
        let inside = own.get(skip..).unwrap_or_default();
        let is_long = usize::try_from(size).map_or(true, |own| own > MOST);
        let inside = usize::try_from(size).ok().and_then(|own| inside.get(..own)).unwrap_or(inside);
        let head = Head::new(About::Film, name);
        // (Text; something else; or where such a thing lies.)
        if flags & 6 == 2 {
            // A picture has the name of its file before it.
            let is_picture = name.get(..9).is_some_and(|own| own.eq_ignore_ascii_case("Cover Art"));
            let before = inside.get(..LEAD.min(inside.len())).unwrap_or_default();
            let lead = before.iter().position(|own| *own == 0);
            if let Some(lead) = lead.filter(|_| is_picture) {
                let lead = lead.saturating_add(1);
                let file = inside.get(lead..).unwrap_or_default();
                let kind = if file.starts_with(b"\x89PNG") {
                    "image/png"
                } else if file.starts_with(&[0xFF, 0xD8]) {
                    "image/jpeg"
                } else {
                    ""
                };
                let mut own = String::new();
                crate::note::push(&mut own, kind)?;
                let at = from.saturating_add(wide(lead));
                let value = Value::File { kind: own, at, size: next.saturating_sub(at) };
                to.file(name, name.eq_ignore_ascii_case("Cover Art (Front)"), value)?;
            } else {
                to.add(&head, Value::Data { at: from, size: size.into() })?;
            }
        } else if is_long {
            to.add(&head, Value::Data { at: from, size: size.into() })?;
        } else {
            // (There can be several, with a zero between them.)
            for own in inside.split(|own| *own == 0) {
                to.text(&head, own, Letters::Utf8)?;
            }
        }
        Ok(Some(next))
    }
}
