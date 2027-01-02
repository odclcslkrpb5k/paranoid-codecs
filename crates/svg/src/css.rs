//! Style sheets, as far as SVG files have them (CSS 2.1): types, classes, identifiers, attributes,
//! `:first-child`, `:root`, and elements within and right within others. What is not known matches nothing.

use crate::document::{Document, Tag};
use crate::keys::{ByKey, Key, key};
use crate::style::is_valid;
use crate::values::{Values, find};
use crate::{Error, push};
use paranoid_vector::Meter;

/// Units of work a selector tried on an element, and each part of it.
const SELECTOR_WORK: u64 = 16;
/// Units a named value an element is given.
const NAMED_WORK: u64 = 64;
/// The most values, with names of their own and without, that all elements are given together: 80 MB and
/// 100 MB of them. (There may be a million elements, and a style that gives each of them everything.)
const MAX_NAMED_VALUES: usize = 1 << 20;
const MAX_VALUES: usize = 1 << 22;

/// Values with names of their own (CSS Custom Properties 1), as elements say them.
#[derive(Debug, Default)]
struct Named<'s> {
    /// By element, in their order.
    all: Vec<(usize, &'s str, Weight, &'s str)>,
}

/// The most values named by each other in a row.
const MAX_NAMED: usize = 16;

impl<'s> Named<'s> {
    fn offer(
        &mut self,
        element: usize,
        d: &Declaration<'s>,
        weight: Weight,
        meter: &mut Meter,
    ) -> Result<(), Error> {
        meter.spend(NAMED_WORK)?;
        if self.all.len() >= MAX_NAMED_VALUES {
            return Err(Error::WorkLimit);
        }
        push(&mut self.all, (element, d.name, weight, d.value))
    }

    /// What an element or the nearest around it says a name is, and which that is.
    fn find(
        &self,
        document: &Document<'_>,
        element: usize,
        name: &str,
        meter: &mut Meter,
    ) -> Result<Option<(usize, &'s str)>, Error> {
        let mut at = if self.all.is_empty() { None } else { Some(element) };
        while let Some(i) = at {
            meter.spend(SELECTOR_WORK)?;
            let from = self.all.partition_point(|row| row.0 < i);
            let mut best: Option<(Weight, &'s str)> = None;
            for row in self.all.iter().skip(from).take_while(|row| row.0 == i) {
                meter.spend(SELECTOR_WORK)?;
                if row.1 == name && best.is_none_or(|best| best.0 <= row.2) {
                    best = Some((row.2, row.3));
                }
            }
            if let Some((_, value)) = best {
                return Ok(Some((i, value)));
            }
            at = document.elements.get(i).and_then(|element| element.parent);
        }
        Ok(None)
    }

    /// A value, or what it names: `var(--name, or this)`. `None` when that is nothing, and for one that is
    /// only partly a name, which is not put together here.
    fn resolve(
        &self,
        document: &Document<'_>,
        element: usize,
        value: &'s str,
        meter: &mut Meter,
    ) -> Result<Option<&'s str>, Error> {
        if !has_name(value) {
            return Ok(Some(value));
        }
        // (A name in what a name stands for is looked up where that was said.)
        let (mut element, mut value) = (element, value);
        for _ in 0..MAX_NAMED {
            if !has_name(value) {
                // (These say it is what it would be by itself.)
                return Ok(Some(value).filter(|v| !matches!(v.trim(), "unset" | "revert" | "")));
            }
            meter.spend(u64::try_from(value.len()).unwrap_or(u64::MAX).saturating_mul(8))?;
            let inside = value.trim().strip_prefix("var(").and_then(|v| v.strip_suffix(')'));
            let Some(inside) = inside else { return Ok(None) };
            let (name, other) = match inside.split_once(',') {
                Some((name, other)) => (name, Some(other)),
                None => (inside, None),
            };
            match (self.find(document, element, name.trim(), meter)?, other) {
                (Some(found), _) => (element, value) = found,
                (None, Some(other)) => value = other,
                (None, None) => return Ok(None),
            }
        }
        Ok(None)
    }
}

/// Whether there is a name in a value: `var(` in it.
pub(crate) fn has_name(value: &str) -> bool {
    value.as_bytes().windows(4).any(|part| part == b"var(")
}

/// Units a byte of the values an element is given, each time they are read.
const VALUE_BYTE_WORK: u64 = 8;
/// The most parts, each of an element, a selector may have.
const MAX_PARTS: usize = 16;

#[derive(Debug, Clone, Copy)]
enum Simple<'s> {
    Type(&'s str),
    Id(&'s str),
    Class(&'s str),
    /// The attribute is there, and its value as the test has it.
    Attribute(&'s str, Test, &'s str),
    FirstChild,
    /// The outermost element.
    Root,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Test {
    There,
    Is,
    /// Is one of the words.
    Word,
    /// Is this, or begins with this and a hyphen.
    Language,
    Begins,
    Ends,
    Holds,
}

/// What must be true of one element, and whether the part before is its parent or any around it.
#[derive(Debug, Clone, Copy)]
struct Part {
    simples: (usize, usize),
    parent: bool,
}

#[derive(Debug, Clone, Copy)]
struct Rule {
    parts: (usize, usize),
    declarations: (usize, usize),
    specificity: u32,
}

/// `property: value`
#[derive(Debug, Clone, Copy)]
struct Declaration<'s> {
    /// The property; none for a value that has a name of its own (`--name`).
    key: Option<Key>,
    name: &'s str,
    value: &'s str,
    important: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Sheet<'s> {
    simples: Vec<Simple<'s>>,
    parts: Vec<Part>,
    rules: Vec<Rule>,
    declarations: Vec<Declaration<'s>>,
}

/// Moves past white space and comments.
fn gap(css: &mut Values<'_>) {
    loop {
        css.space();
        if css.take("/*") {
            css.past("*/");
        } else if !(css.take("<!--") || css.take("-->")) {
            return;
        }
    }
}

impl<'s> Values<'s> {
    /// Moves past the next `end`, or to the end of all; what came before it.
    fn past(&mut self, end: &str) -> &'s str {
        let rest = self.rest();
        let at = find(rest, end).unwrap_or(rest.len());
        let (before, after) = rest.split_at_checked(at).unwrap_or((rest, ""));
        let after = after.strip_prefix(end).unwrap_or(after);
        *self = Values::new(after);
        before
    }

    /// Everything to the first of `ends` that is in no quotes, brackets or comment, which is not
    /// passed.
    fn to(&mut self, ends: &[u8]) -> &'s str {
        let rest = self.rest();
        let mut deep = 0usize;
        let mut quote = None;
        let mut before = 0u8;
        let mut comment = false;
        let mut end = 0usize;
        for b in rest.bytes() {
            if comment {
                comment = !(before == b'*' && b == b'/');
            } else if let Some(open) = quote {
                if b == open && before != b'\\' {
                    quote = None;
                }
            } else if deep == 0 && ends.contains(&b) {
                break;
            } else {
                match b {
                    b'"' | b'\'' => quote = Some(b),
                    b'(' | b'[' | b'{' => deep = deep.saturating_add(1),
                    b')' | b']' | b'}' => deep = deep.saturating_sub(1),
                    b'*' if before == b'/' => comment = true,
                    _ => {}
                }
            }
            before = b;
            end = end.wrapping_add(1);
        }
        let (taken, rest) = rest.split_at_checked(end).unwrap_or((rest, ""));
        *self = Values::new(rest);
        taken
    }
}

impl<'s> Sheet<'s> {
    /// Adds the rules of `css`, which go before those there already.
    pub(crate) fn add(&mut self, css: &'s str, meter: &mut Meter) -> Result<(), Error> {
        // (Each part of the text is looked at three times at most.)
        meter.spend(u64::try_from(css.len()).unwrap_or(u64::MAX).saturating_mul(8))?;
        let mut css = Values::new(css);
        loop {
            gap(&mut css);
            if css.peek().is_none() {
                return Ok(());
            }
            if css.peek() == Some(b'@') {
                css.to(b";{");
                if css.take("{") {
                    css.to(b"}");
                }
                css.next_char();
                continue;
            }
            let selectors = css.to(b"{");
            css.next_char();
            let body = css.to(b"}");
            css.next_char();
            let from = self.declarations.len();
            for declaration in declarations(body) {
                push(&mut self.declarations, declaration)?;
            }
            let to = self.declarations.len();
            if from == to {
                continue;
            }
            let mut selectors = Values::new(selectors);
            while selectors.peek().is_some() {
                self.rule(selectors.to(b","), (from, to))?;
                selectors.next_char();
            }
        }
    }

    fn rule(&mut self, selector: &'s str, declarations: (usize, usize)) -> Result<(), Error> {
        let mut css = Values::new(selector);
        let from = self.parts.len();
        let mut specificity = 0u32;
        let mut parent = false;
        loop {
            gap(&mut css);
            if css.take(">") {
                parent = true;
                gap(&mut css);
            }
            if css.peek().is_none() {
                break;
            }
            let simples = self.simples.len();
            while let Some(simple) = simple(&mut css) {
                specificity = specificity.saturating_add(match simple {
                    Simple::Type("*") => 0,
                    Simple::Type(_) => 1,
                    Simple::Id(_) => 1 << 16,
                    Simple::Class(_)
                    | Simple::Attribute(..)
                    | Simple::FirstChild
                    | Simple::Root
                    | Simple::Never => 1 << 8,
                });
                push(&mut self.simples, simple)?;
            }
            if simples == self.simples.len() {
                // Something not known: the whole selector matches nothing.
                push(&mut self.simples, Simple::Never)?;
                css = Values::new("");
            }
            push(&mut self.parts, Part { simples: (simples, self.simples.len()), parent })?;
            parent = false;
        }
        let parts = (from, self.parts.len());
        if from < parts.1 && parts.1.saturating_sub(from) <= MAX_PARTS {
            push(&mut self.rules, Rule { parts, declarations, specificity })?;
        }
        Ok(())
    }

    fn matches(
        &self,
        document: &Document<'_>,
        element: usize,
        parts: &[Part],
        meter: &mut Meter,
    ) -> Result<bool, Error> {
        meter.spend(SELECTOR_WORK)?;
        let Some((part, before)) = parts.split_last() else { return Ok(true) };
        let simples = self.simples.get(part.simples.0..part.simples.1).unwrap_or_default();
        for simple in simples {
            meter.spend(SELECTOR_WORK)?;
            if !is(document, element, simple, meter)? {
                return Ok(false);
            }
        }
        let around = |i: usize| document.elements.get(i).and_then(|element| element.parent);
        let mut above = around(element);
        if before.is_empty() {
            return Ok(true);
        }
        while let Some(i) = above {
            if self.matches(document, i, before, meter)? {
                return Ok(true);
            }
            if part.parent {
                return Ok(false);
            }
            above = around(i);
        }
        Ok(false)
    }
}

/// The declarations in a rule's body, or a `style` attribute.
fn declarations(body: &str) -> impl Iterator<Item = Declaration<'_>> {
    let mut css = Values::new(body);
    std::iter::from_fn(move || {
        while css.peek().is_some() {
            gap(&mut css);
            let name = css.word();
            gap(&mut css);
            let has_value = css.take(":");
            let mut value = css.to(b";").trim();
            // (One after the value; within it, it makes a value that is not known.)
            if value.ends_with("*/") {
                value =
                    find(value, "/*").and_then(|at| value.get(..at)).unwrap_or(value).trim_end();
            }
            css.next_char();
            let (value, important) = match value.rsplit_once('!') {
                Some((value, word)) if word.trim().eq_ignore_ascii_case("important") => {
                    (value.trim_end(), true)
                }
                _ => (value, false),
            };
            if !has_value || value.is_empty() {
                continue;
            }
            // (One that is not known is as if it were not there, so that it hides none before it.)
            match key(name) {
                Some((key, true)) if is_valid(key, value) => {
                    return Some(Declaration { key: Some(key), name, value, important });
                }
                None if name.starts_with("--") => {
                    return Some(Declaration { key: None, name, value, important });
                }
                _ => {}
            }
        }
        None
    })
}

fn simple<'s>(css: &mut Values<'s>) -> Option<Simple<'s>> {
    let named = |css: &mut Values<'s>| {
        // Letters past ASCII are names too.
        let rest = css.rest();
        let ends = |c: char| c.is_ascii() && !(c.is_ascii_alphanumeric() || c == '-' || c == '_');
        let name = rest.split(ends).next().unwrap_or_default();
        *css = Values::new(rest.get(name.len()..).unwrap_or_default());
        Some(name).filter(|name| !name.is_empty())
    };
    match css.peek()? {
        b'*' => {
            css.next_char();
            Some(Simple::Type("*"))
        }
        b'#' => {
            css.next_char();
            named(css).map(Simple::Id)
        }
        b'.' => {
            css.next_char();
            named(css).map(Simple::Class)
        }
        b':' if css.take(":root") => Some(Simple::Root),
        b':' => css.take(":first-child").then_some(Simple::FirstChild),
        b'[' => {
            css.next_char();
            css.space();
            let name = named(css)?;
            css.space();
            let tests = [
                ("=", Test::Is),
                ("~=", Test::Word),
                ("|=", Test::Language),
                ("^=", Test::Begins),
                ("$=", Test::Ends),
                ("*=", Test::Holds),
            ];
            let test = tests.iter().find(|(sign, _)| css.take(sign)).map(|&(_, test)| test);
            let mut value = "";
            if test.is_some() {
                css.space();
                value = if css.take("\"") {
                    css.past("\"")
                } else if css.take("'") {
                    css.past("'")
                } else {
                    named(css)?
                };
                css.space();
            }
            css.take("]").then_some(Simple::Attribute(name, test.unwrap_or(Test::There), value))
        }
        _ => named(css).map(Simple::Type),
    }
}

fn is(
    document: &Document<'_>,
    element: usize,
    simple: &Simple<'_>,
    meter: &mut Meter,
) -> Result<bool, Error> {
    let Some(this) = document.elements.get(element) else { return Ok(false) };
    let own = document.attributes(element);
    let (name, test, wanted) = match *simple {
        Simple::Type(name) => return Ok(name == "*" || name == this.name),
        Simple::Root => return Ok(this.parent.is_none()),
        Simple::FirstChild => {
            // (Characters are no children.)
            let mut before = this.previous.and_then(|i| document.elements.get(i));
            while let Some(element) = before.filter(|element| element.tag == Tag::Characters) {
                meter.spend(1)?;
                before = element.previous.and_then(|i| document.elements.get(i));
            }
            return Ok(before.is_none());
        }
        Simple::Never => return Ok(false),
        Simple::Id(id) => ("id", Test::Is, id),
        Simple::Class(class) => ("class", Test::Word, class),
        Simple::Attribute(name, test, value) => (name, test, value),
    };
    meter.spend(u64::try_from(own.len()).unwrap_or(u64::MAX))?;
    let Some(value) = own.iter().find(|a| a.name == name).map(|a| a.value.as_ref()) else {
        return Ok(false);
    };
    let each = (wanted.len() / 16).saturating_add(1);
    let compared = value.len().saturating_mul(each).saturating_mul(2);
    meter.spend(u64::try_from(compared).unwrap_or(u64::MAX))?;
    Ok(match test {
        Test::There => true,
        Test::Is => value == wanted,
        Test::Word => value.split_ascii_whitespace().any(|word| word == wanted),
        Test::Language => {
            value.strip_prefix(wanted).is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        }
        Test::Begins => !wanted.is_empty() && value.starts_with(wanted),
        Test::Ends => !wanted.is_empty() && value.ends_with(wanted),
        Test::Holds => !wanted.is_empty() && find(value, wanted).is_some(),
    })
}

/// What every element's attributes and properties come to, after all styles.
#[derive(Debug)]
pub(crate) struct Given<'s> {
    all: Vec<(Key, &'s str)>,
    ranges: Vec<(usize, usize)>,
    /// Whether anything is painted with `context-fill` or `context-stroke`.
    pub(crate) asks_around: bool,
}

/// How a declaration stands against others: the greatest counts, the last of equals.
type Weight = (bool, u8, u32);

impl<'s> Given<'s> {
    pub(crate) fn new(
        document: &'s Document<'_>,
        sheet: &Sheet<'s>,
        meter: &mut Meter,
    ) -> Result<Self, Error> {
        let mut named = Named::default();
        let mut this = Self { all: Vec::new(), ranges: Vec::new(), asks_around: false };
        for i in 0..document.elements.len() {
            if document.elements.get(i).is_some_and(|element| element.tag == Tag::Characters) {
                push(&mut this.ranges, (this.all.len(), this.all.len()))?;
                continue;
            }
            let mut found: ByKey<(Weight, &'s str)> = ByKey::new();
            let mut offer = |key: Key, weight: Weight, value: &'s str| {
                if found.get(key).is_none_or(|(known, _)| known <= weight) {
                    found.set(key, (weight, value));
                }
            };
            let own = document.attributes(i);
            for attribute in own {
                // (Some properties are no attributes.)
                if let Some(key) = attribute.key.filter(|key| !key.is_style_only()) {
                    offer(key, (false, 0, 0), attribute.value.as_ref());
                }
            }
            for rule in &sheet.rules {
                let parts = sheet.parts.get(rule.parts.0..rule.parts.1).unwrap_or_default();
                if sheet.matches(document, i, parts, meter)? {
                    let (from, to) = rule.declarations;
                    for d in sheet.declarations.get(from..to).unwrap_or_default() {
                        meter.spend(SELECTOR_WORK)?;
                        let weight = (d.important, 1, rule.specificity);
                        match d.key {
                            Some(key) => offer(key, weight, d.value),
                            None => named.offer(i, d, weight, meter)?,
                        }
                    }
                }
            }
            if let Some(style) = own.iter().find(|a| a.key == Some(Key::Style)) {
                let style = style.value.as_ref();
                meter.spend(u64::try_from(style.len()).unwrap_or(u64::MAX).saturating_mul(8))?;
                for d in declarations(style) {
                    let weight = (d.important, 2, 0);
                    match d.key {
                        Some(key) => offer(key, weight, d.value),
                        None => named.offer(i, &d, weight, meter)?,
                    }
                }
            }
            let from = this.all.len();
            for (key, (_, value)) in found.iter() {
                // (One that comes to nothing is as if nothing had been said.)
                let Some(value) = named.resolve(document, i, value, meter)? else { continue };
                this.asks_around |= value.trim_start().starts_with("context-");
                if this.all.len() >= MAX_VALUES {
                    return Err(Error::WorkLimit);
                }
                push(&mut this.all, (key, value))?;
            }
            push(&mut this.ranges, (from, this.all.len()))?;
        }
        Ok(this)
    }

    /// What an element is given, whose reading is paid for here by its length: an element may be drawn
    /// any number of times, and is then read as often. (Shapes, which may be long, are paid for where
    /// they are read.)
    pub(crate) fn of(&self, element: usize, meter: &mut Meter) -> Result<ByKey<&'s str>, Error> {
        let mut found = ByKey::new();
        let mut length = 0usize;
        for &(key, value) in self.values(element) {
            found.set(key, value);
            // (What an address holds is paid for where it is decoded.)
            let picture = key == Key::Href && value.starts_with("data:");
            let shape = matches!(key, Key::D | Key::Points | Key::Style | Key::Class | Key::Id);
            if !picture && !shape {
                length = length.saturating_add(value.len());
            }
        }
        Self::pay(length, meter)?;
        Ok(found)
    }

    /// One value alone, paid for as in [`Self::of`].
    pub(crate) fn one(
        &self,
        element: usize,
        key: Key,
        meter: &mut Meter,
    ) -> Result<Option<&'s str>, Error> {
        let found = self.values(element).iter().find(|value| value.0 == key).map(|value| value.1);
        Self::pay(found.map_or(0, str::len), meter)?;
        Ok(found)
    }

    fn values(&self, element: usize) -> &[(Key, &'s str)] {
        let range = self.ranges.get(element).copied().unwrap_or_default();
        self.all.get(range.0..range.1).unwrap_or_default()
    }

    fn pay(length: usize, meter: &mut Meter) -> Result<(), Error> {
        let length = u64::try_from(length).unwrap_or(u64::MAX);
        Ok(meter.spend(length.saturating_mul(VALUE_BYTE_WORK))?)
    }
}

/// Units of work for reading a value again that a [`Style`](crate::style::Style) holds as text. [`Given::of`] is paid
/// where it is said; what is inherited is read wherever it is used.
pub(crate) fn read_work(value: &str) -> u64 {
    u64::try_from(value.len()).unwrap_or(u64::MAX).saturating_mul(VALUE_BYTE_WORK)
}
