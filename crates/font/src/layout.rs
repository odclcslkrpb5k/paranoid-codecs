//! OpenType layout, as far as simple scripts need it: glyphs put in the place of others (`GSUB`:
//! single and ligature substitutions) and pairs moved together or apart (`GPOS`, or the older
//! `kern`).

use crate::reader::Reader;
use crate::{Error, Fuel};

/// The most lookups one feature list may ask for.
const MAX_LOOKUPS: usize = 64;

/// A glyph on its way to be placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyph {
    pub id: u16,
    /// Which character it stands for: the first, when it stands for several.
    pub cluster: usize,
    /// How far it moves the next, in font units.
    pub advance: i32,
    /// It may not be joined with the one before it.
    pub apart: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Layout<'a> {
    gsub: &'a [u8],
    gpos: &'a [u8],
    kern: &'a [u8],
}

/// Reads a word at `at`.
fn word(table: &[u8], at: usize) -> Option<u16> {
    Reader::at(table, at).ok()?.u16_be().ok()
}

/// What the offset at `at`, from the table's beginning, leads to.
fn follow(table: &[u8], at: usize) -> Option<&[u8]> {
    let offset = usize::from(word(table, at)?);
    if offset == 0 { None } else { table.get(offset..) }
}

/// Where the `i`th of things of `size` bytes from `from` on is.
fn nth(from: usize, i: usize, size: usize) -> usize {
    from.saturating_add(i.saturating_mul(size))
}

/// Finds among `count` things in order by `compare`.
fn search(count: usize, compare: impl Fn(usize) -> Option<std::cmp::Ordering>) -> Option<usize> {
    let (mut low, mut high) = (0usize, count);
    while low < high {
        let mid = low.midpoint(high);
        match compare(mid)? {
            std::cmp::Ordering::Less => low = mid.saturating_add(1),
            std::cmp::Ordering::Greater => high = mid,
            std::cmp::Ordering::Equal => return Some(mid),
        }
    }
    None
}

/// Whether `glyph` is in the range that begins at `at`: its first and last glyph.
fn in_range(table: &[u8], at: usize, glyph: u16) -> Option<std::cmp::Ordering> {
    let (first, last) = (word(table, at)?, word(table, at.saturating_add(2))?);
    Some(if last < glyph {
        std::cmp::Ordering::Less
    } else if first > glyph {
        std::cmp::Ordering::Greater
    } else {
        std::cmp::Ordering::Equal
    })
}

/// The number of `glyph` in a coverage table, if it is there.
fn coverage(table: &[u8], glyph: u16) -> Option<usize> {
    let count = usize::from(word(table, 2)?);
    match word(table, 0)? {
        1 => search(count, |i| Some(word(table, nth(4, i, 2))?.cmp(&glyph))),
        2 => {
            let at = nth(4, search(count, |i| in_range(table, nth(4, i, 6), glyph))?, 6);
            let first = word(table, at)?;
            let number = usize::from(word(table, at.saturating_add(4))?);
            Some(number.saturating_add(usize::from(glyph.checked_sub(first)?)))
        }
        _ => None,
    }
}

/// The class of `glyph` in a class table: 0 when it is not there.
fn class(table: &[u8], glyph: u16) -> usize {
    let read = || -> Option<u16> {
        match word(table, 0)? {
            1 => {
                let i = usize::from(glyph.checked_sub(word(table, 2)?)?);
                (i < usize::from(word(table, 4)?)).then(|| word(table, nth(6, i, 2)))?
            }
            2 => {
                let count = usize::from(word(table, 2)?);
                let at = nth(4, search(count, |i| in_range(table, nth(4, i, 6), glyph))?, 6);
                word(table, at.saturating_add(4))
            }
            _ => None,
        }
    };
    usize::from(read().unwrap_or(0))
}

/// The lookups some features ask for, in order.
struct Lookups {
    all: [u16; MAX_LOOKUPS],
    len: usize,
}

impl Lookups {
    /// Those `features` ask for, for the Latin script or whatever there is; none when a table is wrong.
    fn new(table: &[u8], features: &[[u8; 4]], fuel: &mut Fuel) -> Result<Self, Error> {
        let mut this = Self { all: [0; MAX_LOOKUPS], len: 0 };
        let (Some(language), Some(list)) = (language(table, fuel)?, follow(table, 6)) else {
            return Ok(this);
        };
        for i in 0..usize::from(word(language, 4).unwrap_or(0)) {
            fuel.spend(1)?;
            let Some(number) = word(language, nth(6, i, 2)) else { break };
            let at = nth(2, usize::from(number), 6);
            let tag = list.get(at..).and_then(|one| one.first_chunk::<4>());
            if tag.is_none_or(|tag| !features.contains(tag)) {
                continue;
            }
            let Some(feature) = follow(list, at.saturating_add(4)) else { continue };
            for j in 0..usize::from(word(feature, 2).unwrap_or(0)) {
                fuel.spend(4)?;
                let Some(lookup) = word(feature, nth(4, j, 2)) else { break };
                this.add(lookup);
            }
        }
        Ok(this)
    }

    /// Puts one where it belongs: they are done in the order of the font's list, whatever feature asks
    /// for them, and once.
    fn add(&mut self, lookup: u16) {
        let known = self.all.get(..self.len).unwrap_or_default();
        let at = known.partition_point(|&other| other < lookup);
        if known.get(at) == Some(&lookup) || self.len >= MAX_LOOKUPS {
            return;
        }
        self.len = self.len.saturating_add(1);
        // All from there on move up by one.
        let mut moved = lookup;
        for slot in self.all.iter_mut().take(self.len).skip(at) {
            std::mem::swap(slot, &mut moved);
        }
    }

    fn iter(&self) -> impl Iterator<Item = u16> {
        self.all.into_iter().take(self.len)
    }
}

/// The table's list of features for text in no language of note.
fn language<'t>(table: &'t [u8], fuel: &mut Fuel) -> Result<Option<&'t [u8]>, Error> {
    let Some(scripts) = follow(table, 4) else { return Ok(None) };
    let count = usize::from(word(scripts, 0).unwrap_or(0));
    fuel.spend_usize(count)?;
    let named = |tag: &[u8; 4]| {
        let mut all = (0..count).map(|i| nth(2, i, 6));
        let at = all.find(|&at| scripts.get(at..).is_some_and(|one| one.starts_with(tag)))?;
        follow(scripts, at.saturating_add(4))
    };
    Ok(named(b"latn").or_else(|| named(b"DFLT")).and_then(|script| follow(script, 0)))
}

/// The kind of the lookup numbered `i`, and its parts.
fn lookup(table: &[u8], i: u16) -> Option<(&[u8], u16)> {
    let list = follow(table, 8)?;
    let count = word(list, 0)?;
    let lookup = follow(list, nth(2, usize::from(i.min(count)), 2))?;
    (i < count).then_some((lookup, word(lookup, 0)?))
}

/// A part of a lookup, with its kind; one in an extension is looked through to.
fn part(lookup: &[u8], kind: u16, i: usize, extension: u16) -> Option<(&[u8], u16)> {
    let part = follow(lookup, nth(6, i, 2))?;
    if kind != extension {
        return Some((part, kind));
    }
    let mut r = Reader::at(part, 4).ok()?;
    Some((part.get(r.offset().ok()?..)?, word(part, 2)?))
}

impl<'a> Layout<'a> {
    pub(crate) fn new(gsub: &'a [u8], gpos: &'a [u8], kern: &'a [u8]) -> Self {
        Self { gsub, gpos, kern }
    }

    pub(crate) fn shape(
        &self,
        glyphs: &mut Vec<Glyph>,
        ligatures: bool,
        kerning: bool,
        advance: impl Fn(u16) -> u16,
        fuel: &mut Fuel,
    ) -> Result<(), Error> {
        // What every text has, and what letters set apart do not.
        let features: &[[u8; 4]] = if ligatures {
            &[*b"ccmp", *b"locl", *b"rlig", *b"liga", *b"clig"]
        } else {
            &[*b"ccmp", *b"locl", *b"rlig"]
        };
        for i in Lookups::new(self.gsub, features, fuel)?.iter() {
            if let Some((lookup, kind)) = lookup(self.gsub, i) {
                substitute(lookup, kind, glyphs, &advance, fuel)?;
            }
        }
        if !kerning {
            return Ok(());
        }
        let pairs = Lookups::new(self.gpos, &[*b"kern"], fuel)?;
        if pairs.len == 0 {
            return self.old_kerning(glyphs, fuel);
        }
        for i in pairs.iter() {
            if let Some((lookup, kind)) = lookup(self.gpos, i) {
                for first in 0..glyphs.len() {
                    fuel.spend(4)?;
                    let next = glyphs.get(first.saturating_add(1)).map(|g| g.id);
                    if let (Some(next), Some(glyph)) = (next, glyphs.get_mut(first)) {
                        let moved = pair(lookup, kind, glyph.id, next, fuel)?;
                        glyph.advance = glyph.advance.saturating_add(i32::from(moved));
                    }
                }
            }
        }
        Ok(())
    }

    /// The `kern` table, of the one form in use: pairs in order.
    fn old_kerning(&self, glyphs: &mut [Glyph], fuel: &mut Fuel) -> Result<(), Error> {
        let table = self.kern;
        // (Version 0; the first table is across, of format 0.)
        if word(table, 0) != Some(0) || word(table, 8).is_none_or(|how| how & 0xFF07 != 1) {
            return Ok(());
        }
        let Some(count) = word(table, 10).map(usize::from) else { return Ok(()) };
        for first in 0..glyphs.len() {
            fuel.spend(4)?;
            let next = glyphs.get(first.saturating_add(1)).map(|g| g.id);
            let (Some(next), Some(glyph)) = (next, glyphs.get_mut(first)) else { continue };
            let wanted = (glyph.id, next);
            let at = |i| nth(18, i, 6);
            let found = search(count, |i| {
                Some((word(table, at(i))?, word(table, at(i).saturating_add(2))?).cmp(&wanted))
            });
            let moved = found.and_then(|i| word(table, at(i).saturating_add(4)));
            glyph.advance =
                glyph.advance.saturating_add(i32::from(moved.unwrap_or(0).cast_signed()));
        }
        Ok(())
    }
}

/// Does a substitution to every glyph it is for.
fn substitute(
    lookup: &[u8],
    kind: u16,
    glyphs: &mut Vec<Glyph>,
    advance: &impl Fn(u16) -> u16,
    fuel: &mut Fuel,
) -> Result<(), Error> {
    let parts = usize::from(word(lookup, 4).unwrap_or(0));
    let mut at = 0usize;
    while let Some(&glyph) = glyphs.get(at) {
        for i in 0..parts {
            fuel.spend(4)?;
            let Some((part, kind)) = part(lookup, kind, i, 7) else { continue };
            let Some(covered) = follow(part, 2).and_then(|table| coverage(table, glyph.id)) else {
                continue;
            };
            let made = match kind {
                1 => single(part, glyph.id, covered).map(|id| (id, 1)),
                4 => ligature(part, covered, glyphs.get(at..).unwrap_or_default(), fuel)?,
                _ => None,
            };
            if let Some((id, taken)) = made {
                if let Some(slot) = glyphs.get_mut(at) {
                    *slot = Glyph { id, advance: i32::from(advance(id)), ..glyph };
                }
                let from = at.saturating_add(1);
                let to = at.saturating_add(taken).min(glyphs.len());
                if from < to {
                    fuel.spend_usize(glyphs.len().saturating_sub(at))?;
                    glyphs.drain(from..to);
                }
                break;
            }
        }
        at = at.saturating_add(1);
    }
    Ok(())
}

fn single(part: &[u8], glyph: u16, covered: usize) -> Option<u16> {
    match word(part, 0)? {
        1 => Some(glyph.wrapping_add(word(part, 4)?)),
        2 => (covered < usize::from(word(part, 4)?)).then(|| word(part, nth(6, covered, 2)))?,
        _ => None,
    }
}

/// The ligature that `glyphs` begin with, and how many of them it takes.
fn ligature(
    part: &[u8],
    covered: usize,
    glyphs: &[Glyph],
    fuel: &mut Fuel,
) -> Result<Option<(u16, usize)>, Error> {
    let Some(set) = follow(part, nth(6, covered, 2)) else { return Ok(None) };
    if word(part, 4).is_none_or(|count| covered >= usize::from(count)) {
        return Ok(None);
    }
    // Those that take the most come first.
    for i in 0..usize::from(word(set, 0).unwrap_or(0)) {
        fuel.spend(4)?;
        let Some(one) = follow(set, nth(2, i, 2)) else { continue };
        let (Some(id), Some(count)) = (word(one, 0), word(one, 2).map(usize::from)) else {
            continue;
        };
        let Some(rest) = glyphs.get(1..count) else { continue };
        fuel.spend_usize(count)?;
        let alike =
            |(i, glyph): (usize, &Glyph)| !glyph.apart && word(one, nth(4, i, 2)) == Some(glyph.id);
        if (0..count).zip(rest).all(alike) {
            return Ok(Some((id, count)));
        }
    }
    Ok(None)
}

/// How much more `first` moves `next`.
fn pair(lookup: &[u8], kind: u16, first: u16, next: u16, fuel: &mut Fuel) -> Result<i16, Error> {
    for i in 0..usize::from(word(lookup, 4).unwrap_or(0)) {
        fuel.spend(4)?;
        let Some((part, 2)) = part(lookup, kind, i, 9) else { continue };
        if let Some(moved) = pair_in(part, first, next) {
            return Ok(moved);
        }
    }
    Ok(0)
}

/// The same in one part; `None` when it does not have the pair.
fn pair_in(part: &[u8], first: u16, next: u16) -> Option<i16> {
    let covered = coverage(follow(part, 2)?, first)?;
    let (one, two) = (word(part, 4)?, word(part, 6)?);
    // Each value is as many words as its format has bits; the advance is the third.
    let size = |format: u16| usize::try_from(format.count_ones()).unwrap_or(0).saturating_mul(2);
    let before = size(one & 3);
    let values = size(one).saturating_add(size(two));
    let advance = |table: &[u8], at: usize| {
        let moved = if one & 4 == 0 { 0 } else { word(table, at.saturating_add(before))? };
        Some(moved.cast_signed())
    };
    match word(part, 0)? {
        1 => {
            if covered >= usize::from(word(part, 8)?) {
                return None;
            }
            let set = follow(part, nth(10, covered, 2))?;
            let each = values.saturating_add(2);
            let count = usize::from(word(set, 0)?);
            let i = search(count, |i| Some(word(set, nth(2, i, each))?.cmp(&next)))?;
            advance(set, nth(4, i, each))
        }
        2 => {
            let classes = (usize::from(word(part, 12)?), usize::from(word(part, 14)?));
            let (a, b) =
                (class(follow(part, 8)?, first), follow(part, 10).map_or(0, |t| class(t, next)));
            if a >= classes.0 || b >= classes.1 {
                return None;
            }
            let row = classes.1.saturating_mul(values);
            advance(part, nth(nth(16, a, row), b, values))
        }
        _ => None,
    }
}
