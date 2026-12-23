//! Fonts, which a drawing only names: the caller has them.

use crate::Error;
use paranoid_font::Face;

/// A family as CSS names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family<'q> {
    Name(&'q str),
    Serif,
    SansSerif,
    Cursive,
    Fantasy,
    Monospace,
}

/// The font a drawing asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Query<'q> {
    /// The first that is there is meant.
    pub families: &'q [Family<'q>],
    /// 1 to 1000; 400 is regular, 700 bold.
    pub weight: u16,
    /// 1 (condensed most) to 9; 5 is normal.
    pub width: u16,
    pub italic: bool,
}

/// A font file, and which of its fonts, 0 but in a collection. The same font is to be the same bytes
/// at the same place each time: it is then read once a drawing.
#[derive(Debug, Clone, Copy)]
pub struct Font<'f> {
    pub data: &'f [u8],
    pub index: u32,
}

/// Where fonts come from.
///
/// What these do is outside the drawing's work: [`render`](crate::render) charges a fixed sum for a question,
/// and cannot know or end what one takes. Each is asked once a drawing for the same thing, but a small
/// file may still ask for thousands of characters no font has. If `with` looks through hundreds of
/// files for each, that is a minute, whatever the limits say. So remember which characters each font
/// has, or stop looking after so many questions of one drawing.
pub trait Fonts {
    /// The font that comes nearest to `query`; `None` when no family of it is there, nor another to
    /// use instead.
    fn find(&self, query: &Query<'_>) -> Option<Font<'_>>;

    /// A font with the character `c`, as near to `query` as may be. (`find` gave one without it.)
    fn with(&self, c: char, query: &Query<'_>) -> Option<Font<'_>>;
}

/// No fonts: text is left out.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoFonts;

impl Fonts for NoFonts {
    fn find(&self, _query: &Query<'_>) -> Option<Font<'_>> {
        None
    }

    fn with(&self, _c: char, _query: &Query<'_>) -> Option<Font<'_>> {
        None
    }
}

#[derive(Debug)]
struct Entry<'f> {
    font: Font<'f>,
    families: Vec<String>,
    style: paranoid_font::Style,
}

/// Fonts from files the caller has read, matched as CSS says (CSS Fonts 3, 5.2).
#[derive(Debug, Default)]
pub struct Library<'f> {
    entries: Vec<Entry<'f>>,
    /// The names of the generic families, and of the one for a drawing that names none: serif,
    /// sans-serif, cursive, fantasy, monospace, and that one.
    generic: [String; 6],
}

impl<'f> Library<'f> {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds every font of a file.
    ///
    /// # Errors
    /// [`Error::NoFont`] when there is none in it that can be read, [`Error::OutOfMemory`].
    pub fn add(&mut self, data: &'f [u8]) -> Result<(), Error> {
        let before = self.entries.len();
        for index in 0..=u32::from(u8::MAX) {
            let Ok(face) = Face::parse(data, index) else { break };
            let mut families: Vec<String> = Vec::new();
            let mut full = false;
            face.families(|name| {
                let mut own = String::new();
                for c in name.take(128) {
                    full |= crate::values::push_char(&mut own, c).is_err();
                }
                full |= crate::push(&mut families, own).is_err();
            });
            if full {
                return Err(Error::OutOfMemory);
            }
            let entry = Entry { font: Font { data, index }, families, style: face.style() };
            crate::push(&mut self.entries, entry)?;
        }
        if self.entries.len() == before { Err(Error::NoFont) } else { Ok(()) }
    }

    /// Says which family a generic one is.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn set_generic(&mut self, family: Family<'_>, name: &str) -> Result<(), Error> {
        if let Some(slot) = generic(family).and_then(|i| self.generic.get_mut(i)) {
            *slot = owned(name)?;
        }
        Ok(())
    }

    /// Says which family is used when none asked for is there.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn set_default(&mut self, name: &str) -> Result<(), Error> {
        if let Some(slot) = self.generic.last_mut() {
            *slot = owned(name)?;
        }
        Ok(())
    }

    fn named(&self, name: &str, query: &Query<'_>) -> Option<&Entry<'f>> {
        let alike = |entry: &&Entry<'f>| {
            entry.families.iter().any(|known| known.eq_ignore_ascii_case(name))
        };
        Self::nearest(self.entries.iter().filter(alike), query)
    }

    /// The nearest of some fonts: by width, then slant, then weight.
    fn nearest<'e>(
        among: impl Iterator<Item = &'e Entry<'f>>,
        query: &Query<'_>,
    ) -> Option<&'e Entry<'f>>
    where
        'f: 'e,
    {
        among.min_by_key(|entry| distance(entry.style, query))
    }
}

fn owned(name: &str) -> Result<String, Error> {
    let mut own = String::new();
    own.try_reserve_exact(name.len()).map_err(|_e| Error::OutOfMemory)?;
    own.push_str(name);
    Ok(own)
}

fn generic(family: Family<'_>) -> Option<usize> {
    match family {
        Family::Name(_) => None,
        Family::Serif => Some(0),
        Family::SansSerif => Some(1),
        Family::Cursive => Some(2),
        Family::Fantasy => Some(3),
        Family::Monospace => Some(4),
    }
}

/// How far a font is from what is asked: less is nearer, the first number before the next.
fn distance(style: paranoid_font::Style, query: &Query<'_>) -> (u16, bool, u16) {
    // Narrower ones first for narrow and normal, wider ones for wide.
    let (width, wanted) = (style.width, query.width);
    let wrong_way = if wanted <= 5 { width > wanted } else { width < wanted };
    let width = width.abs_diff(wanted).saturating_add(if wrong_way { 100 } else { 0 });
    // Lighter ones first below 400, bolder above 500, and between the two up to 500 first.
    let (weight, wanted) = (style.weight, query.weight);
    let away = weight.abs_diff(wanted);
    let weight = if weight == wanted
        || ((400..=500).contains(&wanted) && (wanted..=500).contains(&weight))
    {
        away
    } else {
        let right_way = if wanted <= 500 { weight < wanted } else { weight > wanted };
        away.saturating_add(if right_way { 1000 } else { 3000 })
    };
    (width, style.italic != query.italic, weight)
}

impl Fonts for Library<'_> {
    fn find(&self, query: &Query<'_>) -> Option<Font<'_>> {
        let asked = query.families.iter().filter_map(|&family| match family {
            Family::Name(name) => Some(name),
            Family::Serif
            | Family::SansSerif
            | Family::Cursive
            | Family::Fantasy
            | Family::Monospace => self.generic.get(generic(family)?).map(String::as_str),
        });
        let default = self.generic.last().map(String::as_str);
        asked.chain(default).find_map(|name| self.named(name, query)).map(|entry| entry.font)
    }

    fn with(&self, c: char, query: &Query<'_>) -> Option<Font<'_>> {
        let has = |entry: &&Entry<'_>| {
            Face::parse(entry.font.data, entry.font.index).is_ok_and(|face| face.glyph(c).is_some())
        };
        Self::nearest(self.entries.iter().filter(has), query).map(|entry| entry.font)
    }
}
