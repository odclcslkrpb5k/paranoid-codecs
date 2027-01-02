//! OpenType layout (`GDEF`, `GSUB`, `GPOS`, and the older `kern`): which glyphs a run of characters of
//! one script and direction becomes, and where each stands. What each lookup does is in apply.rs.

use crate::apply::{Buffer, Item, STOPS_AT_JOINERS, Which};
use crate::indic::Script;
use crate::reader::Reader;
use crate::{Error, Fuel, push};
use paranoid_unicode::{
    Joining, combining_class, compose, decompose, is_ignorable, is_mark, joining, mirrored, sort,
};

/// The most lookups all features together may ask for.
const MAX_LOOKUPS: usize = 4096;
/// The most glyphs a run may become, for each of its characters, and some.
const GROWTH: usize = 16;
/// The most scripts of a font that are looked at: `OpenType` names under 200.
const MAX_SCRIPTS: usize = 512;
/// The farthest a glyph moves the next or stands from its place, in font units: 32 times the largest square a glyph is designed in. A
/// thousand of them still add up to less than an `i32` holds.
const FARTHEST: i32 = 1 << 21;

/// A character to be set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Char {
    pub c: char,
    /// Its number, which its glyphs carry.
    pub cluster: usize,
    /// It may not be joined into one glyph with the one before it.
    pub apart: bool,
}

/// How a run is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "each a choice by itself")]
pub struct Shaping {
    /// OpenType's tag for the script: `latn`, `arab`.
    pub script: [u8; 4],
    /// From right to left: glyphs come out the way they are seen, the last character's first.
    pub backward: bool,
    pub ligatures: bool,
    pub kerning: bool,
    pub small_capitals: bool,
    /// Upright, one under the other: with the forms the font has for that, and no kerning.
    pub vertical: bool,
}

/// A glyph in its place, in font units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyph {
    pub id: u16,
    /// Which character it stands for: the first, when it stands for several.
    pub cluster: usize,
    /// How far it moves the next.
    pub advance: i32,
    /// How far from its place it stands, across and up.
    pub offset: (i32, i32),
    /// It stands on or under another.
    pub mark: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Layout<'a> {
    pub(crate) gdef: &'a [u8],
    pub(crate) gsub: &'a [u8],
    pub(crate) gpos: &'a [u8],
    pub(crate) kern: &'a [u8],
    /// Where a font of many forms stands on its axes; none for any other.
    pub(crate) place: &'a [f64],
}

/// Reads a word at `at`.
pub(crate) fn word(table: &[u8], at: usize) -> Option<u16> {
    Reader::at(table, at).ok()?.u16_be().ok()
}

/// What the offset at `at`, from the table's beginning, leads to.
pub(crate) fn follow(table: &[u8], at: usize) -> Option<&[u8]> {
    let offset = usize::from(word(table, at)?);
    if offset == 0 { None } else { table.get(offset..) }
}

/// Where the `i`th of things of `size` bytes from `from` on is.
pub(crate) fn nth(from: usize, i: usize, size: usize) -> usize {
    from.saturating_add(i.saturating_mul(size))
}

/// Finds among `count` things in order by `compare`.
pub(crate) fn search(
    count: usize,
    compare: impl Fn(usize) -> Option<std::cmp::Ordering>,
) -> Option<usize> {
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
pub(crate) fn in_range(table: &[u8], at: usize, glyph: u16) -> Option<std::cmp::Ordering> {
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
pub(crate) fn coverage(table: &[u8], glyph: u16) -> Option<usize> {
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
pub(crate) fn class(table: &[u8], glyph: u16) -> usize {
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

/// Which glyphs a lookup is for: all, or those whose character stands so among those it joins.
pub(crate) const ALL: u16 = 1;
pub(crate) const ALONE: u16 = 2;
pub(crate) const LAST: u16 = 4;
pub(crate) const BETWEEN: u16 = 8;
pub(crate) const FIRST: u16 = 16;

/// Features, each with the glyphs it is for.
pub(crate) type Features = [([u8; 4], u16)];

/// The lookups `features` ask for in a table, in the font's order, each once, with the glyphs it is for.
pub(crate) fn lookups(
    (table, place): (&[u8], &[f64]),
    script: [u8; 4],
    features: &Features,
    fuel: &mut Fuel,
) -> Result<Vec<(u16, u16)>, Error> {
    let mut all: Vec<(u16, u16)> = Vec::new();
    let (Some(language), Some(list)) = (language(table, script, fuel)?, follow(table, 6)) else {
        return Ok(all);
    };
    let others = others(table, place, fuel)?;
    let mut add = |number: u16, only: Option<u16>, fuel: &mut Fuel| -> Result<(), Error> {
        let at = nth(2, usize::from(number), 6);
        let tag = list.get(at..).and_then(|one| one.first_chunk::<4>());
        let found =
            features.iter().find(|feature| Some(&feature.0) == tag).map(|feature| feature.1);
        let Some(mask) = only.or(found) else { return Ok(()) };
        let other = other(others, number, fuel)?;
        let Some(feature) = other.or_else(|| follow(list, at.saturating_add(4))) else {
            return Ok(());
        };
        for j in 0..usize::from(word(feature, 2).unwrap_or(0)) {
            fuel.spend(4)?;
            let Some(lookup) = word(feature, nth(4, j, 2)) else { break };
            if all.len() < MAX_LOOKUPS {
                push(&mut all, (lookup, mask))?;
            }
        }
        Ok(())
    };
    // (One that a script cannot do without is asked for by no name, and is done before all others.)
    if let Some(needed) = word(language, 2).filter(|&needed| needed != 0xFFFF)
        && features.iter().any(|feature| &feature.0 == b"rvrn" || &feature.0 == b"mark")
    {
        add(needed, Some(ALL), fuel)?;
    }
    for i in 0..usize::from(word(language, 4).unwrap_or(0)) {
        fuel.spend(1)?;
        let Some(number) = word(language, nth(6, i, 2)) else { break };
        add(number, None, fuel)?;
    }
    sort(&mut all, |a, b| a <= b);
    all.dedup_by(|again, kept| {
        let same = again.0 == kept.0;
        if same {
            kept.1 |= again.1;
        }
        same
    });
    Ok(all)
}

/// What an offset of 32 bits at `at` leads to.
fn far(table: &[u8], at: usize) -> Option<&[u8]> {
    let offset = Reader::at(table, at).ok()?.offset().ok()?;
    if offset == 0 { None } else { table.get(offset..) }
}

/// The features that stand in for others where a font of many forms is on its axes: the first list whose
/// conditions all hold.
fn others<'t>(table: &'t [u8], place: &[f64], fuel: &mut Fuel) -> Result<Option<&'t [u8]>, Error> {
    // (Of version 1.1 and on.)
    if word(table, 2).is_none_or(|minor| minor == 0) {
        return Ok(None);
    }
    let Some(all) = far(table, 10) else { return Ok(None) };
    let count = Reader::at(all, 4).and_then(|mut r| r.offset()).unwrap_or(0);
    for i in 0..count {
        fuel.spend(4)?;
        let at = nth(8, i, 8);
        if at >= all.len() {
            break;
        }
        // (Without conditions it holds everywhere.)
        let conditions = far(all, at).unwrap_or_default();
        let mut holds = true;
        for k in 0..usize::from(word(conditions, 0).unwrap_or(0)) {
            fuel.spend(4)?;
            holds = far(conditions, nth(2, k, 4)).is_some_and(|one| is_there(one, place));
            if !holds {
                break;
            }
        }
        if holds {
            return Ok(far(all, at.saturating_add(4)));
        }
    }
    Ok(None)
}

/// Whether the font stands on an axis from one place to another.
fn is_there(condition: &[u8], place: &[f64]) -> bool {
    let number = |at| word(condition, at).map(|v| f64::from(v.cast_signed()) / 16384.0);
    let (Some(1), Some(axis), Some(least), Some(most)) =
        (word(condition, 0), word(condition, 2), number(4), number(6))
    else {
        return false;
    };
    // (Where the font is as it is by itself, that is 0 on each axis.)
    let at = place.get(usize::from(axis)).copied().unwrap_or(0.0);
    least <= at && at <= most
}

/// The feature that stands in for one, by its number.
fn other<'t>(
    others: Option<&'t [u8]>,
    number: u16,
    fuel: &mut Fuel,
) -> Result<Option<&'t [u8]>, Error> {
    let Some(others) = others else { return Ok(None) };
    let count = usize::from(word(others, 4).unwrap_or(0));
    fuel.spend_usize(count / 4)?;
    let found = (0..count).map(|i| nth(6, i, 6)).find(|&at| word(others, at) == Some(number));
    Ok(found.and_then(|at| far(others, at.saturating_add(2))))
}

/// The table's list of features for text of a script in no language of note.
fn language<'t>(
    table: &'t [u8],
    script: [u8; 4],
    fuel: &mut Fuel,
) -> Result<Option<&'t [u8]>, Error> {
    let Some(scripts) = follow(table, 4) else { return Ok(None) };
    let count = usize::from(word(scripts, 0).unwrap_or(0));
    fuel.spend_usize(count)?;
    let named = |tag: [u8; 4]| {
        let mut all = (0..count).map(|i| nth(2, i, 6));
        let at = all.find(|&at| scripts.get(at..).is_some_and(|one| one.starts_with(&tag)))?;
        follow(scripts, at.saturating_add(4))
    };
    let newer = Rules::newer(script);
    let mut tags = [newer, script, *b"DFLT", *b"dflt", *b"latn"].into_iter();
    Ok(tags.find_map(named).and_then(|script| follow(script, 0)))
}

/// The order of marks on a letter, which in fonts is not quite that of Unicode's classes.
pub(crate) fn order_of(c: char) -> u8 {
    match (c, combining_class(c)) {
        // Tai Tham's sign for a letter below goes after tones, and so does a Tibetan sign; another before all.
        ('\u{1A60}' | '\u{FC6}', _) => 254,
        ('\u{F39}', _) => 127,
        // Arabic's for a doubled letter goes before vowels.
        (_, class @ 27..=32) => class.saturating_add(1),
        (_, 33) => 27,
        // Telugu's marks of length go before all others, and so do Thai's vowels below.
        (_, 84) => 4,
        (_, 91) => 5,
        (_, 103) => 3,
        // Tibetan's signs below go before those above.
        (_, 130) => 132,
        (_, 132) => 131,
        (_, class) => class,
    }
}

/// A mark, and what it is sorted by: its order among others, and its place.
type Mark = (u8, usize, Char);

/// Puts marks in their order. Those of class 0 stay where they are, and others do not pass them.
fn sort_marks(marks: &mut [Mark], arabic: bool) {
    let mut from = 0usize;
    while from < marks.len() {
        let rest = marks.get_mut(from..).unwrap_or_default();
        let len = rest.iter().position(|mark| mark.0 == 0).unwrap_or(rest.len());
        let part = rest.get_mut(..len).unwrap_or_default();
        sort(part, |a, b| (a.0, a.1) <= (b.0, b.1));
        if arabic && small_ones(part) {
            sort(part, |a, b| (a.0, a.1) <= (b.0, b.1));
        }
        from = from.saturating_add(len).saturating_add(1);
    }
}

/// Arabic marks that are part of their letter go before all others, those below first (UTR 53): gives
/// them that order, and says whether there are any.
fn small_ones(marks: &mut [Mark]) -> bool {
    // Hamzas and the like: UTR 53's modifier combining marks.
    const PARTS: &[u32] = &[
        0x654, 0x655, 0x658, 0x6DC, 0x6E3, 0x6E7, 0x6E8, 0x8CA, 0x8CB, 0x8CD, 0x8CE, 0x8CF, 0x8D3,
        0x8F3,
    ];
    let mut any = false;
    for (class, order) in [(220, 1), (230, 2)] {
        // (Only those that come first of their class.)
        let own = marks.iter_mut().skip_while(|mark| mark.0 != class);
        for mark in own.take_while(|m| m.0 == class && PARTS.contains(&u32::from(m.2.c))) {
            mark.0 = order;
            any = true;
        }
    }
    any
}

/// Rules of its own that a script has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rules {
    Indic(&'static Script),
    Khmer,
    Myanmar,
    Universal,
}

impl Rules {
    fn of(script: [u8; 4]) -> Option<Self> {
        match &script {
            b"khmr" => Some(Self::Khmer),
            b"mymr" => Some(Self::Myanmar),
            _ if crate::universal::is_for(script) => Some(Self::Universal),
            _ => Script::of(script).map(Self::Indic),
        }
    }

    /// The tag of a script in fonts of the rules it has now.
    fn newer(script: [u8; 4]) -> [u8; 4] {
        if &script == b"mymr" {
            return *b"mym2";
        }
        Script::of(script).map_or(script, |script| script.new_tag)
    }
}

/// Thai's and Lao's `am` is two: a ring that goes under the tones before it, and a vowel after them.
fn thai_parted(text: &[Char], fuel: &mut Fuel) -> Result<Vec<Char>, Error> {
    let mut out: Vec<Char> = Vec::new();
    fuel.spend_usize(text.len())?;
    for &char in text {
        let (ring, vowel) = match char.c {
            '\u{E33}' => ('\u{E4D}', '\u{E32}'),
            '\u{EB3}' => ('\u{ECD}', '\u{EB2}'),
            _ => {
                push(&mut out, char)?;
                continue;
            }
        };
        let above =
            |c: char| matches!(u32::from(c) & !0x80, 0xE31 | 0xE34..=0xE37 | 0xE3B | 0xE47..=0xE4E);
        push(&mut out, Char { c: ring, ..char })?;
        // (Each it passes is one more on the same letter.)
        let mut at = out.len().saturating_sub(1);
        while let Some(before) = at.checked_sub(1)
            && let Some(&other) = out.get(before).filter(|other| above(other.c))
        {
            fuel.spend(1)?;
            for (i, own) in [(before, Char { c: ring, ..other }), (at, other)] {
                if let Some(slot) = out.get_mut(i) {
                    *slot = own;
                }
            }
            at = before;
        }
        push(&mut out, Char { c: vowel, ..char })?;
    }
    Ok(out)
}

impl<'a> Layout<'a> {
    /// Whether the table of forms has rules for a script by this tag.
    pub(crate) fn has_script(&self, tag: [u8; 4]) -> bool {
        let scripts = follow(self.gsub, 4).unwrap_or_default();
        let count = usize::from(word(scripts, 0).unwrap_or(0)).min(MAX_SCRIPTS);
        let mut all = (0..count).map(|i| scripts.get(nth(2, i, 6)..).unwrap_or_default());
        all.any(|one| one.starts_with(&tag))
    }

    /// The rules of its own a script is set by, unless the font has only such as are for any.
    fn rules_of(&self, script: [u8; 4]) -> Option<Rules> {
        let rules = Rules::of(script)?;
        let any = [b"DFLT", b"latn"].iter().any(|&&tag| self.has_script(tag));
        if self.has_script(Rules::newer(script)) {
            return Some(rules);
        }
        let old = self.has_script(script);
        // (Fonts of the first rules for Burmese do all by themselves.)
        (if old { rules != Rules::Myanmar } else { !any }).then_some(rules)
    }

    /// The class `GDEF` gives a glyph: 1 is a letter, 2 a ligature, 3 a mark, 4 a part.
    pub(crate) fn class_of(&self, id: u16) -> Option<usize> {
        follow(self.gdef, 4).map(|table| class(table, id))
    }

    /// Characters as glyphs: marks in their order, and letters with marks as one where the font has
    /// that, or apart where it has not.
    fn characters(
        text: &[Char],
        how: Shaping,
        glyph: &impl Fn(char) -> Option<u16>,
        fuel: &mut Fuel,
    ) -> Result<Vec<(Char, u16)>, Error> {
        let mut out: Vec<(Char, u16)> = Vec::new();
        let mut marks: Vec<Mark> = Vec::new();
        let mut own_marks: Vec<Char> = Vec::new();
        let mut rest = text;
        while let Some((&own, after)) = rest.split_first() {
            fuel.spend(8)?;
            // A letter, and the marks on it; or marks on nothing.
            let bare = is_mark(own.c);
            let count = after.iter().position(|char| !is_mark(char.c)).unwrap_or(after.len());
            let (on, after) = after.split_at_checked(count).unwrap_or_default();
            rest = after;
            fuel.spend_usize(count.saturating_mul(8))?;
            // What it has on it already is sorted with the others.
            let mut own = own;
            own_marks.clear();
            if bare {
                push(&mut own_marks, own)?;
            } else if count > 0 {
                while let Some((first, Some(last))) = decompose(own.c)
                    && is_mark(last)
                {
                    push(&mut own_marks, Char { c: last, ..own })?;
                    own.c = first;
                }
            }
            marks.clear();
            for &mark in own_marks.iter().rev().chain(on) {
                let place = marks.len();
                push(&mut marks, (order_of(mark.c), place, mark))?;
            }
            sort_marks(&mut marks, how.script == *b"arab");
            if bare {
                for &(_, _, mark) in &marks {
                    Self::letter(mark, glyph, &mut out, 0)?;
                }
                continue;
            }
            let mut first = own;
            if how.backward {
                first.c = Some(mirrored(own.c)).filter(|&c| glyph(c).is_some()).unwrap_or(own.c);
            }
            let from = out.len();
            Self::letter(first, glyph, &mut out, 0)?;
            for &(_, _, mark) in &marks {
                // Put together with the letter, if it stands right on it, or past marks of a lower class.
                let last = out.last().map_or(0, |(char, _)| order_of(char.c));
                let near =
                    out.len() == from.saturating_add(1) || (last != 0 && last < order_of(mark.c));
                let whole = out
                    .get(from)
                    .filter(|_| near && !mark.apart)
                    .and_then(|(letter, _)| compose(letter.c, mark.c))
                    .and_then(|c| Some((c, glyph(c)?)));
                if let (Some((c, id)), Some(letter)) = (whole, out.get_mut(from)) {
                    letter.0.c = c;
                    letter.1 = id;
                } else {
                    Self::letter(mark, glyph, &mut out, 0)?;
                }
            }
        }
        Ok(out)
    }

    /// Adds a character's glyph, or those of its parts when the font has only them.
    fn letter(
        char: Char,
        glyph: &impl Fn(char) -> Option<u16>,
        out: &mut Vec<(Char, u16)>,
        depth: u8,
    ) -> Result<(), Error> {
        if let Some(id) = glyph(char.c) {
            return push(out, (char, id));
        }
        // (No character comes apart in more than four steps.)
        if depth < 4
            && let Some((first, last)) = decompose(char.c)
            && last.is_none_or(|last| glyph(last).is_some())
        {
            let before = out.len();
            Self::letter(Char { c: first, ..char }, glyph, out, depth.saturating_add(1))?;
            if out.get(before).is_some_and(|(_, id)| *id != 0) {
                if let Some((last, id)) = last.and_then(|last| Some((last, glyph(last)?))) {
                    push(out, (Char { c: last, ..char }, id))?;
                }
                return Ok(());
            }
            out.truncate(before);
        }
        push(out, (char, 0))
    }

    /// Sets a run of characters.
    pub(crate) fn shape(
        &self,
        text: &[Char],
        how: Shaping,
        glyph: &impl Fn(char) -> Option<u16>,
        advance: &impl Fn(u16, &mut Fuel) -> Result<u16, Error>,
        fuel: &mut Fuel,
    ) -> Result<Vec<Glyph>, Error> {
        let most = text.len().saturating_mul(GROWTH).saturating_add(256);
        if let Some(rules) = self.rules_of(how.script).filter(|_| !how.backward) {
            let given = (text, how, most);
            let mut buffer = match rules {
                Rules::Indic(script) => {
                    crate::indic::substitute(*self, script, given, glyph, fuel)?
                }
                Rules::Khmer => crate::khmer::substitute(*self, given, glyph, fuel)?,
                Rules::Myanmar => crate::myanmar::substitute(*self, given, glyph, fuel)?,
                Rules::Universal => crate::universal::substitute(*self, given, glyph, fuel)?,
            };
            let marks_are_wide = matches!(rules, Rules::Indic(_) | Rules::Khmer);
            for item in &mut buffer.items {
                let wide = marks_are_wide || item.class != 3;
                let own = i32::from(advance(item.id, fuel)?);
                item.advance = if wide { own } else { 0 };
                // (In a font that says of no place marks are drawn as letters are, after what they are on.)
                if !wide && self.gpos.is_empty() {
                    item.offset.0 = item.offset.0.saturating_sub(own);
                }
            }
            self.place(&mut buffer, how, false, fuel)?;
            return Self::finish_syllables(buffer, how, fuel);
        }
        let thai = matches!(&how.script, b"thai" | b"lao ");
        let parted = if thai { Some(thai_parted(text, fuel)?) } else { None };
        let text = parted.as_deref().unwrap_or(text);
        let characters = Self::characters(text, how, glyph, fuel)?;
        let mut buffer = Buffer::new(*self, most);
        for &(char, id) in &characters {
            let known = self.class_of(id);
            // (Without `GDEF`, characters say which are marks.)
            let class = known.unwrap_or(if is_mark(char.c) { 3 } else { 1 });
            push(
                &mut buffer.items,
                Item {
                    ignorable: is_ignorable(char.c),
                    divides: char.c == '\u{200C}',
                    joins: char.c == '\u{200D}',
                    apart: char.apart,
                    ..Item::new(id, char.cluster, class)
                },
            )?;
        }
        let joins = characters.iter().any(|(char, _)| {
            !matches!(joining(char.c), Joining::None | Joining::Transparent | Joining::Causing)
        });
        if joins {
            Self::join(&characters, &mut buffer.items);
        }
        self.substitute(&mut buffer, how, joins, fuel)?;
        for item in &mut buffer.items {
            item.advance = i32::from(advance(item.id, fuel)?);
        }
        self.place(&mut buffer, how, joins, fuel)?;
        self.finish(buffer, how, fuel)
    }

    /// Says of each letter which form it has, by those it joins on either side.
    fn join(characters: &[(Char, u16)], items: &mut [Item]) {
        let kind = |i: usize| characters.get(i).map_or(Joining::None, |(char, _)| joining(char.c));
        // The last that is no mark, and whether it joins what follows it.
        let mut last: Option<(usize, bool)> = None;
        for i in 0..characters.len() {
            let own = kind(i);
            if own == Joining::Transparent {
                continue;
            }
            let back = matches!(own, Joining::Dual | Joining::Right | Joining::Causing);
            let on = matches!(own, Joining::Dual | Joining::Left | Joining::Causing);
            let joined = back && last.is_some_and(|(_, on)| on);
            if joined && let Some(before) = last.and_then(|(at, _)| items.get_mut(at)) {
                before.mask = match before.mask {
                    mask if mask & ALONE != 0 => ALL | FIRST,
                    mask if mask & LAST != 0 => ALL | BETWEEN,
                    mask => mask,
                };
            }
            if let Some(item) = items.get_mut(i)
                && !matches!(own, Joining::None | Joining::Causing)
            {
                item.mask = ALL | if joined { LAST } else { ALONE };
            }
            last = Some((i, on));
        }
    }

    fn substitute(
        &self,
        buffer: &mut Buffer<'a>,
        how: Shaping,
        joins: bool,
        fuel: &mut Fuel,
    ) -> Result<(), Error> {
        let ligatures = |tag: [u8; 4]| (tag, if how.ligatures { ALL } else { 0 });
        let upright = |tag: [u8; 4]| (tag, if how.vertical { ALL } else { 0 });
        let capitals = (*b"smcp", if how.small_capitals { ALL } else { 0 });
        let side: [[u8; 4]; 2] =
            if how.backward { [*b"rtla", *b"rtlm"] } else { [*b"ltra", *b"ltrm"] };
        // Joined scripts are done step by step, each seeing what the one before has made.
        let joined: [&Features; 9] = [
            &[(*b"rvrn", ALL)],
            &[(side[0], ALL), (side[1], ALL), (*b"ccmp", ALL), (*b"locl", ALL)],
            &[(*b"isol", ALONE)],
            &[(*b"fina", LAST)],
            &[(*b"medi", BETWEEN)],
            &[(*b"init", FIRST)],
            &[(*b"rlig", ALL)],
            &[(*b"calt", ALL)],
            &[ligatures(*b"liga"), ligatures(*b"clig"), (*b"rclt", ALL), (*b"mset", ALL), capitals],
        ];
        let plain: [&Features; 2] = [
            &[(*b"rvrn", ALL)],
            &[
                (side[0], ALL),
                (side[1], ALL),
                (*b"ccmp", ALL),
                (*b"locl", ALL),
                (*b"rlig", ALL),
                (*b"rclt", ALL),
                (*b"calt", ALL),
                ligatures(*b"liga"),
                ligatures(*b"clig"),
                capitals,
                upright(*b"vert"),
                upright(*b"vrt2"),
            ],
        ];
        for features in if joins { &joined[..] } else { &plain[..] } {
            for (lookup, mask) in lookups((self.gsub, self.place), how.script, features, fuel)? {
                if mask != 0 {
                    // (Joined scripts say by joiners which form a letter has, not which are one.)
                    let mask = if joins { mask | STOPS_AT_JOINERS } else { mask };
                    buffer.run(Which::Forms, lookup, mask, fuel)?;
                }
            }
        }
        Ok(())
    }

    fn place(
        &self,
        buffer: &mut Buffer<'a>,
        how: Shaping,
        joins: bool,
        fuel: &mut Fuel,
    ) -> Result<(), Error> {
        buffer.backward = how.backward;
        let kerns = how.kerning && !how.vertical;
        let kerning = if kerns { ALL } else { 0 };
        let features: [([u8; 4], u16); 7] = [
            (*b"kern", kerning),
            (*b"mark", ALL | STOPS_AT_JOINERS),
            (*b"mkmk", ALL | STOPS_AT_JOINERS),
            (*b"abvm", ALL),
            (*b"blwm", ALL),
            (*b"curs", ALL),
            (*b"dist", ALL),
        ];
        let all = lookups((self.gpos, self.place), how.script, &features, fuel)?;
        for &(lookup, mask) in &all {
            if mask != 0 {
                buffer.run(Which::Places, lookup, mask, fuel)?;
            }
        }
        let own = lookups((self.gpos, self.place), how.script, &[(*b"kern", ALL)], fuel)?;
        if kerns && own.is_empty() && !joins {
            self.old_kerning(&mut buffer.items, how.backward, fuel)?;
        }
        Ok(())
    }

    /// The glyphs as they are seen, marks at their places on others.
    fn finish(
        &self,
        buffer: Buffer<'a>,
        how: Shaping,
        fuel: &mut Fuel,
    ) -> Result<Vec<Glyph>, Error> {
        let mut items = buffer.items;
        fuel.spend_usize(items.len())?;
        for item in &mut items {
            // Marks move nothing on.
            if item.class == 3 {
                // (In a font that says of no place they are drawn as letters are, after what they are on.)
                if self.gpos.is_empty() && !how.backward {
                    item.offset.0 = item.offset.0.saturating_sub(item.advance);
                }
                item.advance = 0;
            }
        }
        Self::seen(items, how, fuel)
    }

    /// The same where a mark is as wide as the font has it.
    fn finish_syllables(
        buffer: Buffer<'a>,
        how: Shaping,
        fuel: &mut Fuel,
    ) -> Result<Vec<Glyph>, Error> {
        fuel.spend_usize(buffer.items.len())?;
        Self::seen(buffer.items, how, fuel)
    }

    fn seen(mut items: Vec<Item>, how: Shaping, fuel: &mut Fuel) -> Result<Vec<Glyph>, Error> {
        crate::apply::attach(&mut items, how.backward, fuel)?;
        let mut out: Vec<Glyph> = Vec::new();
        out.try_reserve_exact(items.len()).map_err(|_e| Error::OutOfMemory)?;
        // (What shows nothing is left out, unless it has become something.)
        let shown = items.iter().filter(|item| !item.ignorable);
        let near = |own: i32| own.clamp(-FARTHEST, FARTHEST);
        out.extend(shown.map(|item| Glyph {
            id: item.id,
            cluster: item.cluster,
            advance: near(item.advance),
            offset: (near(item.offset.0), near(item.offset.1)),
            mark: item.class == 3,
        }));
        if how.backward {
            out.reverse();
        }
        Ok(out)
    }

    /// The `kern` table, of the one form in use: pairs in order.
    fn old_kerning(
        &self,
        items: &mut [Item],
        backward: bool,
        fuel: &mut Fuel,
    ) -> Result<(), Error> {
        let table = self.kern;
        // (Version 0; the first table is across, of format 0.)
        if word(table, 0) != Some(0) || word(table, 8).is_none_or(|how| how & 0xFF07 != 1) {
            return Ok(());
        }
        let Some(count) = word(table, 10).map(usize::from) else { return Ok(()) };
        // From each letter to the next, marks passed over.
        let mut last: Option<usize> = None;
        for i in 0..items.len() {
            fuel.spend(4)?;
            let Some(&item) = items.get(i) else { break };
            if item.class == 3 {
                continue;
            }
            let before = last.replace(i);
            let Some(first) = before.and_then(|i| items.get(i)).copied() else { continue };
            // (The table has them as they are seen.)
            let wanted = if backward { (item.id, first.id) } else { (first.id, item.id) };
            let at = |i| nth(18, i, 6);
            let found = search(count, |i| {
                Some((word(table, at(i))?, word(table, at(i).saturating_add(2))?).cmp(&wanted))
            });
            let moved = found.and_then(|i| word(table, at(i).saturating_add(4)));
            if let Some(first) = before.and_then(|i| items.get_mut(i)) {
                let moved = i32::from(moved.unwrap_or(0).cast_signed());
                first.advance = first.advance.saturating_add(moved);
            }
        }
        Ok(())
    }
}
