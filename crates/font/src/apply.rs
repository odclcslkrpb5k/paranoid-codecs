//! What each kind of lookup does to a row of glyphs (OpenType, chapters `GSUB` and `GPOS`).
//!
//! A lookup may call on others where it finds what it looks for, six deep at most; each step is paid
//! for, and a row grows to no more than its text allows.

use crate::layout::{Features, Layout, Shaping, class, coverage, follow, lookups, nth, word};
use crate::reader::Reader;
use crate::{Error, Fuel, push, vary};

/// The most lookups within lookups.
const MAX_DEPTH: u8 = 6;
/// The most glyphs one rule looks at.
const MAX_MATCH: usize = 64;

/// With a lookup's glyphs: it does not pass over a joiner.
pub(crate) const STOPS_AT_JOINERS: u16 = 1 << 15;
/// Nor over what divides, wherever it looks.
pub(crate) const STOPS_AT_DIVIDERS: u16 = 1 << 14;
/// Nor does it see past the end of the syllable it is in.
pub(crate) const IN_SYLLABLE: u16 = 1 << 13;

/// Which table lookups are of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Which {
    /// `GSUB`: one glyph for another.
    Forms,
    /// `GPOS`: where they stand.
    Places,
}

/// A glyph being worked on.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::struct_excessive_bools, reason = "each a fact by itself")]
pub(crate) struct Item {
    pub(crate) id: u16,
    pub(crate) cluster: usize,
    /// As `GDEF` has it: 1 a letter, 2 a ligature, 3 a mark.
    pub(crate) class: usize,
    /// The features it is for.
    pub(crate) mask: u16,
    pub(crate) advance: i32,
    pub(crate) offset: (i32, i32),
    /// It shows nothing, and rules pass over it.
    pub(crate) ignorable: bool,
    /// It keeps those on either side from being joined.
    pub(crate) divides: bool,
    /// It makes those on either side look joined.
    pub(crate) joins: bool,
    pub(crate) apart: bool,
    /// The ligature it is, or whose mark it is, by number; and which part of that it is on, from 1.
    pub(crate) ligature: usize,
    pub(crate) part: usize,
    /// How many parts it has, if it is one.
    pub(crate) parts: usize,
    /// What it stands on, as so many further on, and whether as letters written in one go do.
    pub(crate) on: isize,
    pub(crate) linked: bool,
    /// Which of several made of one glyph it is, from 1; 0 for any other.
    pub(crate) piece: usize,
    /// What it is in its syllable, where that is one of a script that needs it, and where it stands there.
    pub(crate) kind: u8,
    pub(crate) place: u8,
    pub(crate) syllable: usize,
    /// It is made of several, or several are made of it: what was done last.
    pub(crate) made: Made,
    /// Something was put in its place.
    pub(crate) changed: bool,
    /// Its number among those it is sorted with, which decides between equals.
    pub(crate) turn: usize,
    /// A word goes on after it.
    pub(crate) in_word: bool,
    /// Its character is a mark.
    pub(crate) is_sign: bool,
}

/// How a glyph came to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Made {
    Given,
    OfSeveral,
    /// One of several made of one; and whether that was made of several itself.
    Several {
        joined: bool,
    },
}

impl Item {
    pub(crate) fn new(id: u16, cluster: usize, class: usize) -> Self {
        Self {
            id,
            cluster,
            class,
            mask: 1,
            advance: 0,
            offset: (0, 0),
            ignorable: false,
            divides: false,
            joins: false,
            apart: false,
            ligature: 0,
            part: 0,
            parts: 0,
            on: 0,
            linked: false,
            piece: 0,
            kind: 0,
            place: 0,
            syllable: 0,
            made: Made::Given,
            changed: false,
            in_word: false,
            is_sign: false,
            turn: 0,
        }
    }

    /// Whether it was ever made of several.
    pub(crate) fn is_joined(&self) -> bool {
        matches!(self.made, Made::OfSeveral | Made::Several { joined: true })
    }

    /// Whether that is the last that was done to it.
    pub(crate) fn is_one_of_several(&self) -> bool {
        self.made == Made::OfSeveral
    }

    pub(crate) fn came_apart_again(&self) -> bool {
        self.made == (Made::Several { joined: true })
    }

    /// Which part of a ligature, or of what was one glyph, it is on; 0 for none, and the first piece.
    fn on_part(&self) -> usize {
        if self.part > 0 { self.part } else { self.piece.saturating_sub(1) }
    }
}

pub(crate) struct Buffer<'a> {
    layout: Layout<'a>,
    pub(crate) items: Vec<Item>,
    /// The most there may be.
    most: usize,
    pub(crate) backward: bool,
    ligatures: usize,
}

/// A lookup being done.
#[derive(Clone, Copy)]
struct Lookup<'a> {
    which: Which,
    table: &'a [u8],
    kind: u16,
    flags: u16,
    /// It is done from the end of the row to its beginning: as its first part says for all.
    is_backward: bool,
    /// Which marks it sees, when not all.
    marks: Option<u16>,
    mask: u16,
}

/// What a rule wants of a glyph.
#[derive(Clone, Copy)]
enum Want<'a> {
    Glyph,
    Class(&'a [u8]),
    /// One of a coverage table, by its offset from here.
    Of(&'a [u8]),
}

impl Want<'_> {
    fn fits(self, id: u16, wanted: u16) -> bool {
        match self {
            Self::Glyph => id == wanted,
            Self::Class(table) => class(table, id) == usize::from(wanted),
            Self::Of(table) => {
                table.get(usize::from(wanted)..).and_then(|table| coverage(table, id)).is_some()
            }
        }
    }
}

/// Where the glyphs a rule wants are.
#[derive(Clone, Copy)]
struct Matched {
    at: [usize; MAX_MATCH],
    count: usize,
}

/// Words of a table, one after the other.
#[derive(Clone, Copy)]
struct Words<'a> {
    table: &'a [u8],
    at: usize,
}

impl Words<'_> {
    fn next(&mut self) -> Option<u16> {
        let word = word(self.table, self.at)?;
        self.at = self.at.saturating_add(2);
        Some(word)
    }

    /// Where a list of `count` words begins, which is passed.
    fn list(&mut self, count: usize) -> usize {
        let from = self.at;
        self.at = nth(from, count, 2);
        from
    }

    fn count(&mut self) -> Option<usize> {
        self.next().map(usize::from)
    }
}

impl<'a> Buffer<'a> {
    pub(crate) fn new(layout: Layout<'a>, most: usize) -> Self {
        Self { layout, items: Vec::new(), most, backward: false, ligatures: 0 }
    }

    /// An empty row for the same font.
    pub(crate) fn like(&self) -> Self {
        Self::new(self.layout, self.most)
    }

    fn item(&self, i: usize) -> Option<&Item> {
        self.items.get(i)
    }

    fn lookup(&self, which: Which, number: u16, mask: u16) -> Option<Lookup<'a>> {
        let table = match which {
            Which::Forms => self.layout.gsub,
            Which::Places => self.layout.gpos,
        };
        let list = follow(table, 8)?;
        if number >= word(list, 0)? {
            return None;
        }
        let table = follow(list, nth(2, number.into(), 2))?;
        let (kind, flags) = (word(table, 0)?, word(table, 2)?);
        let marks = if flags & 0x10 != 0 {
            word(table, nth(6, usize::from(word(table, 4)?), 2))
        } else {
            None
        };
        let first = (which == Which::Forms).then(|| part(table, kind, 0, 7)).flatten();
        let is_backward = first.is_some_and(|(_, kind)| kind == 8);
        Some(Lookup { which, table, kind, flags, is_backward, marks, mask })
    }

    /// The class the font gives a glyph.
    pub(crate) fn class_of(&self, id: u16) -> Option<usize> {
        self.layout.class_of(id)
    }

    /// Does the lookups of some features.
    pub(crate) fn stage(
        &mut self,
        how: Shaping,
        features: &Features,
        fuel: &mut Fuel,
    ) -> Result<(), Error> {
        for (lookup, mask) in
            lookups((self.layout.gsub, self.layout.place), how.script, features, fuel)?
        {
            if mask != 0 {
                self.run(Which::Forms, lookup, mask, fuel)?;
            }
        }
        Ok(())
    }

    /// Does a lookup all along the row.
    pub(crate) fn run(
        &mut self,
        which: Which,
        number: u16,
        mask: u16,
        fuel: &mut Fuel,
    ) -> Result<(), Error> {
        let Some(lookup) = self.lookup(which, number, mask) else { return Ok(()) };
        if lookup.is_backward {
            for i in (0..self.items.len()).rev() {
                self.apply(&lookup, i, 0, fuel)?;
            }
            return Ok(());
        }
        let mut i = 0usize;
        while i < self.items.len() {
            let next = self.apply(&lookup, i, 0, fuel)?;
            // (The same place again when what was there is gone: the row is then shorter.)
            i = next.unwrap_or(i.saturating_add(1)).max(i);
        }
        Ok(())
    }

    /// Whether a lookup passes over a glyph.
    fn passes(&self, lookup: &Lookup<'_>, item: &Item) -> bool {
        let flags = lookup.flags;
        match item.class {
            1 => flags & 2 != 0,
            2 => flags & 4 != 0,
            3 => {
                if flags & 8 != 0 {
                    return true;
                }
                if let Some(set) = lookup.marks {
                    return !self.in_set(set, item.id);
                }
                let wanted = flags.wrapping_shr(8);
                wanted != 0
                    && follow(self.layout.gdef, 10).map_or(0, |table| class(table, item.id))
                        != usize::from(wanted)
            }
            _ => false,
        }
    }

    /// Whether a mark is in one of `GDEF`'s sets.
    fn in_set(&self, set: u16, id: u16) -> bool {
        let Some(sets) = follow(self.layout.gdef, 12) else { return false };
        let at = nth(4, set.into(), 4);
        let offset = Reader::at(sets, at).and_then(|mut r| r.offset()).ok();
        word(sets, 2).is_some_and(|count| set < count)
            && offset.and_then(|at| sets.get(at..)).and_then(|table| coverage(table, id)).is_some()
    }

    /// The next glyph a lookup sees from `i` on, one way or the other; `fits` says whether one that is
    /// mostly passed over is wanted all the same.
    fn beside(
        &self,
        lookup: &Lookup<'_>,
        i: usize,
        back: bool,
        around: bool,
        fuel: &mut Fuel,
        fits: impl Fn(u16) -> bool,
    ) -> Result<Option<usize>, Error> {
        let mut at = i;
        loop {
            let next = if back { at.checked_sub(1) } else { at.checked_add(1) };
            let Some((next, item)) = next.and_then(|next| Some((next, self.item(next)?))) else {
                return Ok(None);
            };
            fuel.spend(1)?;
            at = next;
            if lookup.mask & IN_SYLLABLE != 0
                && self.item(i).is_some_and(|own| own.syllable != item.syllable)
            {
                return Ok(None);
            }
            if self.passes(lookup, item) {
                continue;
            }
            // What shows nothing is passed, unless it is asked for; but what divides, not by glyphs that
            // are to become one.
            let divides = item.divides
                && ((!around && lookup.which == Which::Forms)
                    || lookup.mask & STOPS_AT_DIVIDERS != 0);
            // (Nor what joins, by lookups that say so.)
            let joins = item.joins && !around && lookup.mask & STOPS_AT_JOINERS != 0;
            if item.ignorable && !divides && !joins && !fits(item.id) {
                continue;
            }
            return Ok(Some(next));
        }
    }

    /// Matches `count` more glyphs after the one at `i`, by the words from `from` on.
    fn input(
        &self,
        lookup: &Lookup<'_>,
        i: usize,
        (table, from, count): (&[u8], usize, usize),
        want: Want<'_>,
        fuel: &mut Fuel,
    ) -> Result<Option<Matched>, Error> {
        let mut matched = Matched { at: [i; MAX_MATCH], count: 1 };
        if count >= MAX_MATCH {
            return Ok(None);
        }
        let mut at = i;
        // Whether marks on other parts of a ligature may match with this one: known when first asked.
        let mut apart: Option<bool> = None;
        for k in 0..count {
            let Some(wanted) = word(table, nth(from, k, 2)) else { return Ok(None) };
            let fits = |id: u16| want.fits(id, wanted);
            fuel.spend(2)?;
            let Some(next) = self.beside(lookup, at, false, false, fuel, fits)? else {
                return Ok(None);
            };
            let good =
                self.item(next).is_some_and(|item| item.mask & lookup.mask != 0 && fits(item.id));
            if !good || !self.go_together(lookup, i, next, &mut apart, fuel)? {
                return Ok(None);
            }
            at = next;
            if let Some(slot) = matched.at.get_mut(matched.count) {
                *slot = next;
            }
            matched.count = matched.count.saturating_add(1);
        }
        Ok(Some(matched))
    }

    /// Whether two glyphs may be of one match: not marks that are on different parts of a ligature, or
    /// one that is on a part and one that is not; unless the ligature is one the lookup passes over.
    fn go_together(
        &self,
        lookup: &Lookup<'_>,
        first: usize,
        other: usize,
        apart: &mut Option<bool>,
        fuel: &mut Fuel,
    ) -> Result<bool, Error> {
        let of = |i: usize| self.item(i).map_or((0, 0), |item| (item.ligature, item.on_part()));
        let (one, two) = (of(first), of(other));
        if one.0 == 0 || one.1 == 0 {
            return Ok(two.0 == 0 || two.1 == 0 || one.0 == two.0);
        }
        if one == two {
            return Ok(true);
        }
        if let Some(known) = *apart {
            return Ok(known);
        }
        let mut passed = false;
        // (Where glyphs stand is asked of all alike.)
        let end = if lookup.which == Which::Forms { first } else { 0 };
        for i in (0..end).rev() {
            fuel.spend(1)?;
            let Some(item) = self.item(i).filter(|item| item.ligature == one.0) else { break };
            if item.on_part() == 0 {
                passed = self.passes(lookup, item);
                break;
            }
        }
        *apart = Some(passed);
        Ok(passed)
    }

    /// Whether what lies on one side of a match is as the words from `from` on say.
    fn around(
        &self,
        lookup: &Lookup<'_>,
        i: usize,
        back: bool,
        (table, from, count): (&[u8], usize, usize),
        want: Want<'_>,
        fuel: &mut Fuel,
    ) -> Result<bool, Error> {
        let mut at = i;
        for k in 0..count {
            let Some(wanted) = word(table, nth(from, k, 2)) else { return Ok(false) };
            let fits = |id: u16| want.fits(id, wanted);
            fuel.spend(2)?;
            let Some(next) = self.beside(lookup, at, back, true, fuel, fits)? else {
                return Ok(false);
            };
            if !self.item(next).is_some_and(|item| fits(item.id)) {
                return Ok(false);
            }
            at = next;
        }
        Ok(true)
    }

    /// Does a lookup at one place: where to go on from, if it did anything.
    fn apply(
        &mut self,
        lookup: &Lookup<'a>,
        i: usize,
        depth: u8,
        fuel: &mut Fuel,
    ) -> Result<Option<usize>, Error> {
        let Some(&item) = self.item(i) else { return Ok(None) };
        fuel.spend(1)?;
        // (One that a rule asks for does not ask again whether it would have passed over the glyph.)
        if item.mask & lookup.mask == 0 || (depth == 0 && self.passes(lookup, &item)) {
            return Ok(None);
        }
        let extension = if lookup.which == Which::Forms { 7 } else { 9 };
        for k in 0..usize::from(word(lookup.table, 4).unwrap_or(0)) {
            fuel.spend(4)?;
            let Some((table, kind)) = part(lookup.table, lookup.kind, k, extension) else {
                continue;
            };
            let done = match (lookup.which, kind) {
                (Which::Forms, 1) => self.single(table, i),
                (Which::Forms, 2) => self.several(table, i, fuel)?,
                (Which::Forms, 3) => self.other(table, i),
                (Which::Forms, 4) => self.ligature(lookup, table, i, fuel)?,
                (Which::Forms, 5) | (Which::Places, 7) => {
                    self.context(lookup, table, i, false, depth, fuel)?
                }
                (Which::Forms, 6) | (Which::Places, 8) => {
                    self.context(lookup, table, i, true, depth, fuel)?
                }
                // (Its way is backward along the whole row, so no other can ask for it, and it is no part of one that goes forward.)
                (Which::Forms, 8) if depth == 0 && lookup.is_backward => {
                    self.reverse(lookup, table, i, fuel)?
                }
                (Which::Places, 1) => self.adjust(table, i, fuel),
                (Which::Places, 2) => self.pair(lookup, table, i, fuel)?,
                (Which::Places, 3) => self.link(lookup, table, i, fuel)?,
                (Which::Places, 4..=6) => self.mark(lookup, table, kind, i, fuel)?,
                _ => None,
            };
            if done.is_some() {
                return Ok(done);
            }
        }
        Ok(None)
    }

    /// Whether a lookup would do something to exactly these glyphs, one after the other; one that asks what is
    /// around them does not, if they are to be `alone`.
    pub(crate) fn would(
        &self,
        number: u16,
        glyphs: &[u16],
        alone: bool,
        fuel: &mut Fuel,
    ) -> Result<bool, Error> {
        let Some(lookup) = self.lookup(Which::Forms, number, 0) else { return Ok(false) };
        let Some((&first, more)) = glyphs.split_first() else { return Ok(false) };
        for k in 0..usize::from(word(lookup.table, 4).unwrap_or(0)) {
            fuel.spend(4)?;
            let Some((table, kind)) = part(lookup.table, lookup.kind, k, 7) else { continue };
            let covered = || coverage(follow(table, 2)?, first);
            let done = match kind {
                1 | 2 | 3 | 8 => more.is_empty() && covered().is_some(),
                4 => {
                    let row = covered().and_then(|i| {
                        (i < usize::from(word(table, 4)?)).then(|| follow(table, nth(6, i, 2)))?
                    });
                    let row = row.unwrap_or_default();
                    let count = usize::from(word(row, 0).unwrap_or(0));
                    fuel.spend_usize(count)?;
                    (0..count).any(|k| {
                        let one = follow(row, nth(2, k, 2)).unwrap_or_default();
                        word(one, 2).map(usize::from) == Some(glyphs.len())
                            && (0..).zip(more).all(|(j, &id)| word(one, nth(4, j, 2)) == Some(id))
                    })
                }
                5 | 6 => Self::would_match(table, kind == 6, glyphs, alone, fuel)?,
                _ => false,
            };
            if done {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn would_match(
        table: &[u8],
        chained: bool,
        glyphs: &[u16],
        alone: bool,
        fuel: &mut Fuel,
    ) -> Result<bool, Error> {
        let Some((&first, more)) = glyphs.split_first() else { return Ok(false) };
        let fits = |table: &[u8], rule: &Rule, from: usize, want: Want<'_>, ids: &[u16]| {
            let known = |(k, &id): (usize, &u16)| {
                word(table, nth(from, k, 2)).is_some_and(|wanted| want.fits(id, wanted))
            };
            rule.input.1 == more.len()
                && !(alone && (rule.before.1 > 0 || rule.after.1 > 0))
                && (0..).zip(ids).all(known)
        };
        let format = word(table, 0).unwrap_or(0);
        if format == 3 {
            let rule = Rule::read(&mut Words { table, at: 2 }, chained, true);
            return Ok(
                rule.is_some_and(|rule| fits(table, &rule, rule.input.0, Want::Of(table), glyphs))
            );
        }
        let Some(covered) = follow(table, 2).and_then(|table| coverage(table, first)) else {
            return Ok(false);
        };
        let classes = |at: usize| follow(table, at).unwrap_or_default();
        let (want, row, list) = match (format, chained) {
            (1, _) => (Want::Glyph, covered, 4),
            (2, false) => (Want::Class(classes(4)), class(classes(4), first), 6),
            (2, true) => (Want::Class(classes(6)), class(classes(6), first), 10),
            _ => return Ok(false),
        };
        if word(table, list).is_none_or(|count| row >= usize::from(count)) {
            return Ok(false);
        }
        let rules = follow(table, nth(list.saturating_add(2), row, 2)).unwrap_or_default();
        for k in 0..usize::from(word(rules, 0).unwrap_or(0)) {
            fuel.spend(4)?;
            let Some(one) = follow(rules, nth(2, k, 2)) else { continue };
            let rule = Rule::read(&mut Words { table: one, at: 0 }, chained, false);
            if rule.is_some_and(|rule| fits(one, &rule, rule.input.0, want, more)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // Forms.

    /// Puts another glyph in a place.
    fn put(&mut self, i: usize, id: u16) {
        let class = self.layout.class_of(id);
        if let Some(item) = self.items.get_mut(i) {
            item.id = id;
            item.changed = true;
            item.ignorable = false;
            item.divides = false;
            item.joins = false;
            if let Some(class) = class {
                item.class = class;
            }
        }
    }

    fn covered(&self, table: &[u8], at: usize, i: usize) -> Option<usize> {
        coverage(follow(table, at)?, self.item(i)?.id)
    }

    fn single(&mut self, table: &[u8], i: usize) -> Option<usize> {
        let covered = self.covered(table, 2, i)?;
        let id = match word(table, 0)? {
            1 => self.item(i)?.id.wrapping_add(word(table, 4)?),
            2 if covered < usize::from(word(table, 4)?) => word(table, nth(6, covered, 2))?,
            _ => return None,
        };
        self.put(i, id);
        i.checked_add(1)
    }

    /// The list of a glyph among those of a table's.
    fn row<'t>(&self, table: &'t [u8], i: usize) -> Option<&'t [u8]> {
        let covered = self.covered(table, 2, i)?;
        (covered < usize::from(word(table, 4)?)).then(|| follow(table, nth(6, covered, 2)))?
    }

    /// Charges for moving all from `i` on, which is a memory's work: eight for the price of a step.
    fn pay_to_move(&self, i: usize, fuel: &mut Fuel) -> Result<(), Error> {
        fuel.spend_usize(self.items.len().saturating_sub(i) / 8)
    }

    fn copy(&mut self, from: usize, to: usize) {
        if let (Some(item), Some(slot)) = (self.items.get(from).copied(), self.items.get_mut(to)) {
            *slot = item;
        }
    }

    /// Several glyphs for one, or none.
    fn several(&mut self, table: &[u8], i: usize, fuel: &mut Fuel) -> Result<Option<usize>, Error> {
        let Some(row) = self.row(table, i) else { return Ok(None) };
        let Some(count) = word(row, 0).map(usize::from) else { return Ok(None) };
        let Some(&own) = self.item(i) else { return Ok(None) };
        self.pay_to_move(i, fuel)?;
        fuel.spend_usize(count)?;
        let len = self.items.len();
        if count == 0 {
            for to in i..len {
                self.copy(to.saturating_add(1), to);
            }
            self.items.truncate(len.saturating_sub(1));
            return Ok(Some(i));
        }
        let more = count.saturating_sub(1);
        if len.saturating_add(more) > self.most {
            return Err(Error::Exhausted);
        }
        self.items.try_reserve(more).map_err(|_e| Error::OutOfMemory)?;
        self.items.resize(len.saturating_add(more), own);
        for from in (i.saturating_add(1)..len).rev() {
            self.copy(from, from.saturating_add(more));
        }
        for to in i..i.saturating_add(count) {
            if let Some(slot) = self.items.get_mut(to) {
                *slot = own;
            }
        }
        for k in 0..count {
            if let Some(id) = word(row, nth(2, k, 2)) {
                self.put(i.saturating_add(k), id);
            }
            if count > 1
                && let Some(item) = self.items.get_mut(i.saturating_add(k))
                && item.ligature == 0
            {
                item.piece = k.saturating_add(1);
            }
            if count > 1
                && let Some(item) = self.items.get_mut(i.saturating_add(k))
            {
                item.made = Made::Several { joined: own.is_joined() };
            }
        }
        Ok(Some(i.saturating_add(count)))
    }

    /// The first of several to choose from.
    fn other(&mut self, table: &[u8], i: usize) -> Option<usize> {
        let id = word(self.row(table, i)?, 2)?;
        self.put(i, id);
        i.checked_add(1)
    }

    fn ligature(
        &mut self,
        lookup: &Lookup<'a>,
        table: &[u8],
        i: usize,
        fuel: &mut Fuel,
    ) -> Result<Option<usize>, Error> {
        let Some(row) = self.row(table, i) else { return Ok(None) };
        for k in 0..usize::from(word(row, 0).unwrap_or(0)) {
            fuel.spend(2)?;
            let Some(one) = follow(row, nth(2, k, 2)) else { continue };
            let (Some(id), Some(count)) = (word(one, 0), word(one, 2).map(usize::from)) else {
                continue;
            };
            let more = (one, 4, count.saturating_sub(1));
            let Some(matched) = self.input(lookup, i, more, Want::Glyph, fuel)? else { continue };
            let all = matched.at.get(..matched.count).unwrap_or_default();
            let last = all.last().copied().unwrap_or(i);
            let between = self.items.get(i.saturating_add(1)..=last).unwrap_or_default();
            if between.iter().any(|item| item.apart) {
                continue;
            }
            let whole = count > 1 && self.join(i, all, fuel)?;
            self.put(i, id);
            if count > 1
                && let Some(item) = self.items.get_mut(i)
            {
                item.made = Made::OfSeveral;
            }
            if whole
                && self.layout.class_of(id).is_none()
                && let Some(item) = self.items.get_mut(i)
            {
                item.class = 2;
            }
            return Ok(Some(i.saturating_add(1)));
        }
        Ok(None)
    }

    /// Makes one of the glyphs at `all`; those between them are kept after it, and told what part they
    /// are on. Says whether it is a ligature now: marks made one are not, nor a letter with its marks.
    fn join(&mut self, i: usize, all: &[usize], fuel: &mut Fuel) -> Result<bool, Error> {
        self.pay_to_move(i, fuel)?;
        let class = |at: &usize| self.item(*at).map_or(0, |item| item.class);
        let mut classes = all.iter().map(class);
        let first = classes.next();
        let plain = matches!(first, Some(1 | 3)) && classes.all(|class| class == 3);
        let number = if plain {
            0
        } else {
            self.ligatures = self.ligatures.saturating_add(1);
            self.ligatures
        };
        // Parts so far, and those of the last one joined, which may have been of several itself; and the
        // number it had, by which its own marks are known.
        let (mut parts, mut own_parts, mut own_number) = (0usize, 0usize, 0usize);
        let mut kept = i;
        let mut wanted = all.iter().copied().peekable();
        // Those right after it that were on the last one joined are on its part now.
        let mut following = !(plain && first == Some(3));
        for at in i..self.items.len() {
            let Some(mut item) = self.item(at).copied() else { break };
            if wanted.next_if_eq(&at).is_some() {
                own_parts = if item.class == 2 { item.parts.max(1) } else { 1 };
                own_number = item.ligature;
                parts = parts.saturating_add(own_parts);
                if at != i {
                    continue;
                }
            } else {
                let part = item.on_part();
                let on_it = if wanted.peek().is_some() {
                    !plain
                } else {
                    following &= own_number != 0 && item.ligature == own_number && part != 0;
                    if !following {
                        // All the others only move up.
                        for from in at..self.items.len() {
                            self.copy(from, kept);
                            kept = kept.saturating_add(1);
                        }
                        break;
                    }
                    true
                };
                if on_it {
                    let part = if part == 0 { own_parts } else { part.min(own_parts) };
                    item.ligature = number;
                    item.part = parts.saturating_sub(own_parts).saturating_add(part);
                    (item.piece, item.parts) = (0, 0);
                }
            }
            if let Some(slot) = self.items.get_mut(kept) {
                *slot = item;
            }
            kept = kept.saturating_add(1);
        }
        self.items.truncate(kept);
        if !plain && let Some(item) = self.items.get_mut(i) {
            (item.ligature, item.part, item.piece, item.parts) = (number, 0, 0, parts);
        }
        Ok(!plain)
    }

    /// One for another by what is around it, from the end of the row to its beginning.
    fn reverse(
        &mut self,
        lookup: &Lookup<'a>,
        table: &'a [u8],
        i: usize,
        fuel: &mut Fuel,
    ) -> Result<Option<usize>, Error> {
        let Some(covered) = self.covered(table, 2, i) else { return Ok(None) };
        let mut words = Words { table, at: 4 };
        let Some(back) = words.count() else { return Ok(None) };
        let before = (table, words.list(back), back);
        let Some(ahead) = words.count() else { return Ok(None) };
        let after = (table, words.list(ahead), ahead);
        let Some(count) = words.count() else { return Ok(None) };
        let Some(id) = word(table, nth(words.at, covered, 2)).filter(|_| covered < count) else {
            return Ok(None);
        };
        let want = Want::Of(table);
        if self.around(lookup, i, true, before, want, fuel)?
            && self.around(lookup, i, false, after, want, fuel)?
        {
            self.put(i, id);
            return Ok(Some(i));
        }
        Ok(None)
    }

    // What is around.

    /// Does other lookups where glyphs stand as a rule says, with what is before and after them when
    /// `chained`.
    fn context(
        &mut self,
        lookup: &Lookup<'a>,
        table: &'a [u8],
        i: usize,
        chained: bool,
        depth: u8,
        fuel: &mut Fuel,
    ) -> Result<Option<usize>, Error> {
        let Some(id) = self.item(i).map(|item| item.id) else { return Ok(None) };
        let format = word(table, 0).unwrap_or(0);
        if format == 3 {
            let mut words = Words { table, at: 2 };
            let of = Want::Of(table);
            let Some(rule) = Rule::read(&mut words, chained, true) else { return Ok(None) };
            let first = word(table, rule.input.0).is_some_and(|wanted| of.fits(id, wanted));
            let rule = Rule { input: (rule.input.0.saturating_add(2), rule.input.1), ..rule };
            return if first {
                self.follow_rule(lookup, table, &rule, [of; 3], i, depth, fuel)
            } else {
                Ok(None)
            };
        }
        let Some(covered) = self.covered(table, 2, i) else { return Ok(None) };
        let classes = |at: usize| follow(table, at).unwrap_or_default();
        let (wants, row, list) = match (format, chained) {
            (1, _) => ([Want::Glyph; 3], covered, 4),
            (2, false) => ([Want::Class(classes(4)); 3], class(classes(4), id), 6),
            (2, true) => {
                let wants = [4, 6, 8].map(|at| Want::Class(classes(at)));
                (wants, class(classes(6), id), 10)
            }
            _ => return Ok(None),
        };
        if word(table, list).is_none_or(|count| row >= usize::from(count)) {
            return Ok(None);
        }
        let Some(rules) = follow(table, nth(list.saturating_add(2), row, 2)) else {
            return Ok(None);
        };
        for k in 0..usize::from(word(rules, 0).unwrap_or(0)) {
            fuel.spend(2)?;
            let Some(one) = follow(rules, nth(2, k, 2)) else { continue };
            let mut words = Words { table: one, at: 0 };
            let Some(rule) = Rule::read(&mut words, chained, false) else { continue };
            let done = self.follow_rule(lookup, one, &rule, wants, i, depth, fuel)?;
            if done.is_some() {
                return Ok(done);
            }
        }
        Ok(None)
    }

    #[expect(clippy::too_many_arguments, reason = "a rule, where it is, and what it is done with")]
    fn follow_rule(
        &mut self,
        lookup: &Lookup<'a>,
        table: &'a [u8],
        rule: &Rule,
        [before, input, after]: [Want<'a>; 3],
        i: usize,
        depth: u8,
        fuel: &mut Fuel,
    ) -> Result<Option<usize>, Error> {
        let more = (table, rule.input.0, rule.input.1);
        let Some(matched) = self.input(lookup, i, more, input, fuel)? else { return Ok(None) };
        let last = matched.at.get(..matched.count).and_then(<[usize]>::last).copied().unwrap_or(i);
        let back = (table, rule.before.0, rule.before.1);
        let ahead = (table, rule.after.0, rule.after.1);
        if !self.around(lookup, i, true, back, before, fuel)?
            || !self.around(lookup, last, false, ahead, after, fuel)?
        {
            return Ok(None);
        }
        self.call(lookup, table, rule.calls, matched, last.saturating_add(1), depth, fuel).map(Some)
    }

    /// Does the lookups a rule names, each at one of the places matched: where the match then ends.
    #[expect(clippy::too_many_arguments, reason = "a rule's lookups, and what they are done to")]
    fn call(
        &mut self,
        lookup: &Lookup<'a>,
        table: &[u8],
        (from, count): (usize, usize),
        mut matched: Matched,
        mut end: usize,
        depth: u8,
        fuel: &mut Fuel,
    ) -> Result<usize, Error> {
        for k in 0..count {
            fuel.spend(2)?;
            let at = nth(from, k, 4);
            let (Some(which), Some(number)) =
                (word(table, at).map(usize::from), word(table, at.saturating_add(2)))
            else {
                break;
            };
            if which >= matched.count || depth >= MAX_DEPTH {
                continue;
            }
            let Some(&place) = matched.at.get(which) else { continue };
            let Some(other) = self.lookup(lookup.which, number, lookup.mask) else { continue };
            let before = self.items.len();
            // (Glyphs it makes have the features its own has.)
            self.apply(&other, place, depth.saturating_add(1), fuel)?;
            let now = self.items.len();
            if now == before {
                continue;
            }
            // The places after it are moved; those it took in are gone, and those it made are there.
            let mut places = Matched { at: [0; MAX_MATCH], count: 0 };
            let mut add = |at: usize| {
                if let Some(slot) = places.at.get_mut(places.count) {
                    *slot = at;
                    places.count = places.count.saturating_add(1);
                }
            };
            let all = matched.at.get(..matched.count).unwrap_or_default();
            let (first, rest) = all.split_at_checked(which.saturating_add(1)).unwrap_or_default();
            for &at in first {
                add(at);
            }
            if now > before {
                let more = now.saturating_sub(before);
                for step in 1..=more {
                    add(place.saturating_add(step));
                }
                for &at in rest {
                    add(at.saturating_add(more));
                }
                end = end.saturating_add(more);
            } else {
                // (It may have taken in some past the match, which are not of these places.)
                let less = before.saturating_sub(now).min(end.saturating_sub(place));
                end = end.saturating_sub(less);
                let less = less.min(rest.len());
                for &at in rest.iter().skip(less) {
                    add(at.saturating_sub(less));
                }
            }
            matched = places;
        }
        Ok(end)
    }

    // Places.

    /// How much more a number is where the font stands on its axes, by what the word at `at` leads to
    /// from the beginning of `table`. (Changes for sizes in pixels, which it may be too, are nothing here.)
    /// (When the fuel runs out it is nothing; there is then none left, and the run fails at its next step.)
    fn varied(&self, table: &[u8], at: usize, fuel: &mut Fuel) -> i32 {
        if self.layout.place.is_empty() {
            return 0;
        }
        let mut find = || {
            let device = follow(table, at)?;
            if word(device, 4)? != 0x8000 {
                return None;
            }
            let row = (usize::from(word(device, 0)?), usize::from(word(device, 2)?));
            let store =
                vary::far(self.layout.gdef, 14).filter(|_| word(self.layout.gdef, 2) >= Some(3))?;
            vary::from_store(store, row, self.layout.place, fuel)
        };
        find().map_or(0, to_units)
    }

    /// Adds what a value record says to a glyph.
    fn value(&mut self, (table, at): (&[u8], usize), format: u16, i: usize, fuel: &mut Fuel) {
        let mut words = Words { table, at };
        let mut found = [0i32; 4];
        for (slot, bit) in found.iter_mut().zip([1u16, 2, 4, 8]) {
            if format & bit != 0 {
                *slot = words.next().map_or(0, |v| i32::from(v.cast_signed()));
            }
        }
        for (slot, bit) in found.iter_mut().zip([0x10u16, 0x20, 0x40, 0x80]) {
            if format & bit != 0 {
                *slot = slot.saturating_add(self.varied(table, words.at, fuel));
                words.at = words.at.saturating_add(2);
            }
        }
        let [x, y, advance, _] = found;
        if let Some(item) = self.items.get_mut(i) {
            item.offset = (item.offset.0.saturating_add(x), item.offset.1.saturating_add(y));
            item.advance = item.advance.saturating_add(advance);
        }
    }

    /// A point of a glyph, at an offset of `table`.
    fn anchor(&self, table: &[u8], at: usize, fuel: &mut Fuel) -> Option<(i32, i32)> {
        let anchor = follow(table, at)?;
        let of = |at| word(anchor, at).map(|v| i32::from(v.cast_signed()));
        let (x, y) = (of(2)?, of(4)?);
        if word(anchor, 0)? != 3 {
            return Some((x, y));
        }
        let (right, up) = (self.varied(anchor, 6, fuel), self.varied(anchor, 8, fuel));
        Some((x.saturating_add(right), y.saturating_add(up)))
    }

    fn adjust(&mut self, table: &[u8], i: usize, fuel: &mut Fuel) -> Option<usize> {
        let covered = self.covered(table, 2, i)?;
        let format = word(table, 4)?;
        let at = match word(table, 0)? {
            1 => 6,
            2 if covered < usize::from(word(table, 6)?) => nth(8, covered, size_of_value(format)),
            _ => return None,
        };
        self.value((table, at), format, i, fuel);
        i.checked_add(1)
    }

    fn pair(
        &mut self,
        lookup: &Lookup<'a>,
        table: &[u8],
        i: usize,
        fuel: &mut Fuel,
    ) -> Result<Option<usize>, Error> {
        let Some(covered) = self.covered(table, 2, i) else { return Ok(None) };
        let Some(next) = self.beside(lookup, i, false, false, fuel, |_| false)? else {
            return Ok(None);
        };
        let find = || -> Option<(&[u8], usize, u16, u16)> {
            let (first, second) = (self.item(i)?.id, self.item(next)?.id);
            let (one, two) = (word(table, 4)?, word(table, 6)?);
            let values = size_of_value(one).saturating_add(size_of_value(two));
            match word(table, 0)? {
                1 => {
                    if covered >= usize::from(word(table, 8)?) {
                        return None;
                    }
                    let set = follow(table, nth(10, covered, 2))?;
                    let each = values.saturating_add(2);
                    let count = usize::from(word(set, 0)?);
                    let k = crate::layout::search(count, |k| {
                        Some(word(set, nth(2, k, each))?.cmp(&second))
                    })?;
                    Some((set, nth(4, k, each), one, two))
                }
                2 => {
                    let counts = (usize::from(word(table, 12)?), usize::from(word(table, 14)?));
                    let a = class(follow(table, 8)?, first);
                    let b = follow(table, 10).map_or(0, |table| class(table, second));
                    if a >= counts.0 || b >= counts.1 {
                        return None;
                    }
                    let row = nth(16, a, counts.1.saturating_mul(values));
                    Some((table, nth(row, b, values), one, two))
                }
                _ => None,
            }
        };
        let Some((table, at, one, two)) = find() else { return Ok(None) };
        self.value((table, at), one, i, fuel);
        self.value((table, at.saturating_add(size_of_value(one))), two, next, fuel);
        // (One that is moved itself is not the first of the next pair.)
        Ok(Some(if two == 0 { next } else { next.saturating_add(1) }))
    }

    /// Letters written in one go: where the one before ends, this one begins.
    fn link(
        &mut self,
        lookup: &Lookup<'a>,
        table: &[u8],
        i: usize,
        fuel: &mut Fuel,
    ) -> Result<Option<usize>, Error> {
        let point = |at: usize, which: usize, fuel: &mut Fuel| -> Option<(i32, i32)> {
            let covered = self
                .covered(table, 2, at)
                .filter(|&c| word(table, 4).is_some_and(|count| c < usize::from(count)))?;
            self.anchor(table, nth(nth(6, covered, 4), which, 2), fuel)
        };
        let Some(entry) = point(i, 0, fuel) else { return Ok(None) };
        let Some(before) = self.beside(lookup, i, true, false, fuel, |_| false)? else {
            return Ok(None);
        };
        let Some(exit) = point(before, 1, fuel) else { return Ok(None) };
        let backward = self.backward;
        if let Some(first) = self.items.get_mut(before) {
            if backward {
                let less = exit.0.saturating_add(first.offset.0);
                first.advance = first.advance.saturating_sub(less);
                first.offset.0 = first.offset.0.saturating_sub(less);
            } else {
                first.advance = exit.0.saturating_add(first.offset.0);
            }
        }
        if let Some(own) = self.items.get_mut(i) {
            if backward {
                own.advance = entry.0.saturating_add(own.offset.0);
            } else {
                let less = entry.0.saturating_add(own.offset.0);
                own.advance = own.advance.saturating_sub(less);
                own.offset.0 = own.offset.0.saturating_sub(less);
            }
        }
        // Which of the two stands by the other: the last on the line, or the first.
        let up = entry.1.saturating_sub(exit.1);
        let (child, parent, up) =
            if lookup.flags & 1 != 0 { (before, i, up) } else { (i, before, up.saturating_neg()) };
        self.turn(child, parent, fuel)?;
        let on = parent.checked_signed_diff(child).unwrap_or(0);
        if let Some(item) = self.items.get_mut(child) {
            (item.on, item.linked) = (on, true);
            item.offset.1 = up;
        }
        if let Some(item) = self.items.get_mut(parent)
            && item.on == on.saturating_neg()
        {
            item.on = 0;
            item.offset.1 = 0;
        }
        Ok(Some(i.saturating_add(1)))
    }

    /// Turns round what a letter stands by already, so that no two stand by each other in a ring.
    fn turn(&mut self, child: usize, parent: usize, fuel: &mut Fuel) -> Result<(), Error> {
        let mut chain: Vec<(usize, usize, isize)> = Vec::new();
        let mut at = child;
        while let Some(item) = self.items.get_mut(at).filter(|item| item.on != 0 && item.linked) {
            fuel.spend(2)?;
            let on = std::mem::take(&mut item.on);
            let Some(next) = at.checked_add_signed(on).filter(|&next| next != parent) else {
                break;
            };
            push(&mut chain, (at, next, on))?;
            at = next;
        }
        // (From the far end back: in a ring one is met twice.)
        while let Some((at, next, on)) = chain.pop() {
            let up = self.item(at).map_or(0, |item| item.offset.1);
            if let Some(item) = self.items.get_mut(next) {
                (item.on, item.linked) = (on.saturating_neg(), true);
                item.offset.1 = up.saturating_neg();
            }
        }
        Ok(())
    }

    /// Puts a mark on a letter (4), on a part of a ligature (5) or on another mark (6).
    fn mark(
        &mut self,
        lookup: &Lookup<'a>,
        table: &[u8],
        kind: u16,
        i: usize,
        fuel: &mut Fuel,
    ) -> Result<Option<usize>, Error> {
        let Some(covered) = self.covered(table, 2, i) else { return Ok(None) };
        let Some(&own) = self.item(i) else { return Ok(None) };
        // Another mark is one this lookup sees; a letter is the last that is no mark.
        let see = if kind == 6 {
            Lookup { flags: lookup.flags & !0xE, ..*lookup }
        } else {
            Lookup { flags: 8, marks: None, ..*lookup }
        };
        let mut from = i;
        let base = loop {
            let Some(base) = self.beside(&see, from, true, false, fuel, |_| false)? else {
                return Ok(None);
            };
            // A later piece of what was one glyph is passed for the first, if it can hold no mark.
            let known = |i: usize| self.item(i).copied().unwrap_or(Item::new(0, 0, 0));
            let (own, before) = (known(base), known(base.saturating_sub(1)));
            let later = own.piece > 1
                && before.class != 3
                && before.ligature == own.ligature
                && before.piece.saturating_add(1) == own.piece;
            if kind != 4 || !later || self.covered(table, 4, base).is_some() {
                break base;
            }
            from = base;
        };
        let Some(&under) = self.item(base) else { return Ok(None) };
        if kind == 6 {
            let same =
                own.ligature == under.ligature && (own.ligature == 0 || own.part == under.part);
            let whole =
                (own.ligature > 0 && own.part == 0) || (under.ligature > 0 && under.part == 0);
            if under.class != 3 || !(same || (own.ligature != under.ligature && whole)) {
                return Ok(None);
            }
        }
        let mut find = || -> Option<((i32, i32), (i32, i32))> {
            let on = self.covered(table, 4, base)?;
            let classes = usize::from(word(table, 6)?);
            let (marks, bases) = (follow(table, 8)?, follow(table, 10)?);
            if covered >= usize::from(word(marks, 0)?) || on >= usize::from(word(bases, 0)?) {
                return None;
            }
            let record = nth(2, covered, 4);
            let class = usize::from(word(marks, record)?);
            if class >= classes {
                return None;
            }
            let from = self.anchor(marks, record.saturating_add(2), fuel)?;
            let to = if kind == 5 {
                let ligature = follow(bases, nth(2, on, 2))?;
                let parts = usize::from(word(ligature, 0)?);
                // The part it was on when they were joined; or the last.
                let known = own.ligature > 0 && own.ligature == under.ligature && own.part > 0;
                let part = if known { own.part.min(parts) } else { parts }.checked_sub(1)?;
                let row = nth(2, part, classes.saturating_mul(2));
                self.anchor(ligature, nth(row, class, 2), fuel)?
            } else {
                let row = nth(2, on, classes.saturating_mul(2));
                self.anchor(bases, nth(row, class, 2), fuel)?
            };
            Some((from, to))
        };
        let Some((from, to)) = find() else { return Ok(None) };
        let on = base.checked_signed_diff(i).unwrap_or(0);
        if let Some(item) = self.items.get_mut(i) {
            item.offset = (to.0.saturating_sub(from.0), to.1.saturating_sub(from.1));
            (item.on, item.linked) = (on, false);
        }
        Ok(Some(i.saturating_add(1)))
    }
}

/// A rule: where its words are, and how many: before, of the match after its first, after, and the
/// lookups to do.
#[derive(Clone, Copy)]
struct Rule {
    before: (usize, usize),
    input: (usize, usize),
    after: (usize, usize),
    calls: (usize, usize),
}

impl Rule {
    /// Reads one; with the first of the match among its words when `whole`.
    fn read(words: &mut Words<'_>, chained: bool, whole: bool) -> Option<Self> {
        let first = |count: usize| if whole { count } else { count.saturating_sub(1) };
        if !chained {
            let (count, calls) = (words.count()?, words.count()?);
            let input = (words.list(first(count)), count.checked_sub(1)?);
            return Some(Self { before: (0, 0), input, after: (0, 0), calls: (words.at, calls) });
        }
        let count = words.count()?;
        let before = (words.list(count), count);
        let count = words.count()?;
        let input = (words.list(first(count)), count.checked_sub(1)?);
        let count = words.count()?;
        let after = (words.list(count), count);
        let calls = words.count()?;
        Some(Self { before, input, after, calls: (words.at, calls) })
    }
}

/// Bytes of a value record: a word for each bit of its format.
fn size_of_value(format: u16) -> usize {
    usize::try_from(format.count_ones()).unwrap_or(0).saturating_mul(2)
}

/// The nearest whole number of units.
fn to_units(v: f64) -> i32 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "`as` takes what is too large or no number for the nearest there is"
    )]
    let units = v.round() as i32;
    units
}

/// A part of a lookup, with its kind; one in an extension is looked through to.
fn part(lookup: &[u8], kind: u16, i: usize, extension: u16) -> Option<(&[u8], u16)> {
    let part = follow(lookup, nth(6, i, 2))?;
    if kind != extension {
        return Some((part, kind));
    }
    let mut r = Reader::at(part, 4).ok()?;
    let inner = word(part, 2)?;
    (inner != extension).then_some((part.get(r.offset().ok()?..)?, inner))
}

/// Moves what stands on others to where those are, along each chain from its beginning.
pub(crate) fn attach(items: &mut [Item], backward: bool, fuel: &mut Fuel) -> Result<(), Error> {
    // How far each is from the beginning of the row.
    let mut starts: Vec<i32> = Vec::new();
    starts.try_reserve_exact(items.len().saturating_add(1)).map_err(|_e| Error::OutOfMemory)?;
    let mut at = 0i32;
    starts.push(at);
    for item in items.iter() {
        at = at.saturating_add(item.advance);
        starts.push(at);
    }
    let start = |i: usize| starts.get(i).copied().unwrap_or(0);
    let mut chain: Vec<(usize, isize)> = Vec::new();
    for k in 0..items.len() {
        // (From the end that is read last; which matters only to those that stand on each other.)
        let first = if backward { items.len().saturating_sub(k).saturating_sub(1) } else { k };
        // Down to one that stands by itself, and back. (What is passed is so from then on, which ends a
        // ring too.)
        chain.clear();
        let mut i = first;
        while let Some(item) = items.get_mut(i).filter(|item| item.on != 0) {
            fuel.spend(1)?;
            let on = std::mem::take(&mut item.on);
            push(&mut chain, (i, on))?;
            let Some(next) = i.checked_add_signed(on) else { break };
            i = next;
        }
        while let Some((i, on)) = chain.pop() {
            let Some(&item) = items.get(i) else { continue };
            let Some(base) = i.checked_add_signed(on) else { continue };
            let Some(&under) = items.get(base) else { continue };
            let Some(slot) = items.get_mut(i) else { continue };
            slot.offset.1 = slot.offset.1.saturating_add(under.offset.1);
            if !item.linked {
                slot.offset.0 = slot.offset.0.saturating_add(under.offset.0);
                // Back over all that lies between, as it is seen.
                let between = if backward {
                    start(i.saturating_add(1)).saturating_sub(start(base.saturating_add(1)))
                } else {
                    start(base).saturating_sub(start(i))
                };
                slot.offset.0 = slot.offset.0.saturating_add(between);
            }
        }
    }
    Ok(())
}
