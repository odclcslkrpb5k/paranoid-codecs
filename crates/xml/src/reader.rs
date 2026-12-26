//! The reader: markup, names and namespaces, text and references.

use crate::chars::{self, Stops};
use crate::doctype::Doctype;
use crate::encoding::push;
use crate::{Error, Options, XML, XMLNS};
use std::borrow::Cow;

/// How deep one entity may stand within another.
const ENTITY_DEPTH: u32 = 8;
/// What a use of an entity counts besides its text, so that empty ones are not free.
const ENTITY_USE: usize = 16;
/// Text that had to be copied is given out about this much at a time.
const PIECE: usize = 1 << 16;
/// Units of work an event, whatever its length.
const EVENT_WORK: u64 = 64;
/// Units of work an attribute, besides its text.
const ATTRIBUTE_WORK: u64 = 32;
/// Units of work a character that is looked at by itself: it could end what is read, or has to be
/// changed.
const STOP_WORK: u64 = 6;
/// Units of work a reference, besides what it stands for.
const REFERENCE_WORK: u64 = 12;
/// Units of work a comparison of two names, besides their length.
const NAME_WORK: u64 = 4;

/// What a prefix stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Namespace<'r> {
    /// In no namespace.
    None,
    /// In this one.
    Uri(&'r str),
    /// The prefix was never declared: an error in Namespaces in XML, left to the caller, since real
    /// documents have it.
    Undeclared,
}

/// The name of an element or an attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Name<'r, 'a> {
    /// As written before the colon; empty without one. (Both parts are the document's own, and
    /// outlive the event.)
    pub prefix: &'a str,
    pub local: &'a str,
    pub namespace: Namespace<'r>,
}

impl Name<'_, '_> {
    /// Whether this is `local` in the namespace `uri`.
    #[must_use]
    pub fn is(&self, uri: &str, local: &str) -> bool {
        self.local == local && self.namespace == Namespace::Uri(uri)
    }
}

/// An attribute; namespace declarations are not given as such.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attribute<'r, 'a> {
    pub name: Name<'r, 'a>,
    /// Its value, normalised; borrowed from the document when nothing in it had to change.
    pub value: &'r Cow<'a, str>,
}

/// What the reader came upon, and where it begins.
#[derive(Debug, Clone)]
pub struct Event<'r, 'a> {
    /// The byte offset into the text of its first character; for the end of an empty element, that
    /// of its tag.
    pub at: usize,
    pub kind: Kind<'r, 'a>,
}

#[derive(Debug, Clone)]
pub enum Kind<'r, 'a> {
    /// An element begins. An empty one (`<a/>`) ends with the next event, like any other.
    Start(Start<'r, 'a>),
    /// The element begun last, of those not ended, ends.
    End(Name<'r, 'a>),
    /// Text, or `CDATA`. **A stretch of text may come as any number of these.** Never outside
    /// the document's element.
    Text(Cow<'a, str>),
    /// As it is written, its line ends too.
    Comment(&'a str),
    /// A processing instruction; its data as it is written, its line ends too.
    Instruction { target: &'a str, data: &'a str },
    /// The document type declaration; at most one, before the first element.
    Doctype(Doctype<'a>),
}

/// The beginning of an element.
#[derive(Debug, Clone, Copy)]
pub struct Start<'r, 'a> {
    name: RawName<'a>,
    attributes: &'r [Raw<'a>],
    bindings: &'r [Binding<'a>],
}

impl<'r, 'a> Start<'r, 'a> {
    #[must_use]
    pub fn name(&self) -> Name<'r, 'a> {
        self.name.given(self.bindings)
    }

    /// The attributes in the document's order, without namespace declarations.
    pub fn attributes(&self) -> impl Iterator<Item = Attribute<'r, 'a>> + use<'r, 'a> {
        let bindings = self.bindings;
        self.attributes
            .iter()
            .map(move |raw| Attribute { name: raw.name.given(bindings), value: &raw.value })
    }

    /// The value of the attribute `local` in the namespace `uri`, or in none.
    #[must_use]
    pub fn attribute(&self, uri: Option<&str>, local: &str) -> Option<&'r str> {
        let wanted = |name: Name<'_, '_>| match name.namespace {
            Namespace::None => uri.is_none(),
            Namespace::Uri(found) => uri == Some(found),
            Namespace::Undeclared => false,
        };
        self.attributes()
            .find(|attribute| attribute.name.local == local && wanted(attribute.name))
            .map(|attribute| attribute.value.as_ref())
    }

    /// What `prefix` stands for in this element; the empty one, for elements without a prefix.
    #[must_use]
    pub fn resolve(&self, prefix: &str) -> Namespace<'r> {
        let bindings = self.bindings;
        look_up(bindings, prefix).0.given(bindings)
    }
}

/// A prefix (or none, the default) bound to a namespace; an empty URI unbinds.
#[derive(Debug, Clone)]
struct Binding<'a> {
    prefix: &'a str,
    uri: Cow<'a, str>,
}

/// A namespace, as a place among the bindings in scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bound {
    None,
    At(usize),
    Undeclared,
}

impl Bound {
    fn given<'r>(self, bindings: &'r [Binding<'_>]) -> Namespace<'r> {
        match self {
            Self::None => Namespace::None,
            Self::At(i) => bindings.get(i).map_or(Namespace::None, |b| Namespace::Uri(&b.uri)),
            Self::Undeclared => Namespace::Undeclared,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct RawName<'a> {
    prefix: &'a str,
    local: &'a str,
    bound: Bound,
}

impl<'a> RawName<'a> {
    fn given<'r>(self, bindings: &'r [Binding<'a>]) -> Name<'r, 'a> {
        Name { prefix: self.prefix, local: self.local, namespace: self.bound.given(bindings) }
    }
}

#[derive(Debug, Clone)]
struct Raw<'a> {
    name: RawName<'a>,
    value: Cow<'a, str>,
    at: usize,
}

/// An element begun and not ended.
#[derive(Debug)]
struct Open<'a> {
    name: RawName<'a>,
    /// How many bindings were in scope outside it.
    outside: usize,
}

/// An entity the document declares, and the text it stands for.
#[derive(Debug)]
pub(crate) struct Entity<'a> {
    pub(crate) name: &'a str,
    pub(crate) text: Cow<'a, str>,
}

/// An event before it borrows from the reader.
enum Step<'a> {
    Start,
    End,
    Text(Cow<'a, str>),
    Comment(&'a str),
    Instruction { target: &'a str, data: &'a str },
    Doctype(Doctype<'a>),
}

/// Where in a document the reader is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Before the document's element, and its type not declared.
    Beginning,
    /// Before the element, after the type.
    Declared,
    /// In the element, or after it.
    Element,
}

/// Reads a document, an event at a time. The document may be cut short or damaged: the events
/// before that are given, then the error, and the same error from then on.
#[derive(Debug)]
pub struct Reader<'a> {
    pub(crate) text: &'a str,
    pub(crate) pos: usize,
    pub(crate) options: Options<'a>,
    place: Place,
    open: Vec<Open<'a>>,
    bindings: Vec<Binding<'a>>,
    /// Those of the element begun last.
    attributes: Vec<Raw<'a>>,
    pub(crate) entities: Vec<Entity<'a>>,
    /// Where the last event began.
    at: usize,
    /// The element begun last is empty, and its end is the next event.
    empty: bool,
    /// The last event was an element's end: it goes out of scope before the next.
    ended: bool,
    expanded: usize,
    work: u64,
    failed: Option<Error>,
}

impl<'a> Reader<'a> {
    #[must_use]
    pub fn new(text: &'a str, options: Options<'a>) -> Self {
        Self {
            text,
            // A byte order mark is no part of the document.
            pos: if text.starts_with('\u{feff}') { '\u{feff}'.len_utf8() } else { 0 },
            options,
            place: Place::Beginning,
            open: Vec::new(),
            bindings: Vec::new(),
            attributes: Vec::new(),
            entities: Vec::new(),
            at: 0,
            empty: false,
            ended: false,
            expanded: 0,
            work: 0,
            failed: None,
        }
    }

    /// The work done so far, after an error too.
    #[must_use]
    pub fn work(&self) -> u64 {
        self.work
    }

    /// The next event, or `None` after a whole document.
    ///
    /// # Errors
    /// Any [`Error`]; from the first on, always the same.
    pub fn next_event(&mut self) -> Result<Option<Event<'_, 'a>>, Error> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        let step = match self.step() {
            Ok(Some(step)) => step,
            Ok(None) => return Ok(None),
            Err(error) => {
                self.failed = Some(error);
                return Err(error);
            }
        };
        let kind = match step {
            Step::Start | Step::End => {
                // (Both leave their element on `open`.)
                let Some(open) = self.open.last() else { return Err(Error::Unfinished) };
                if matches!(step, Step::Start) {
                    Kind::Start(Start {
                        name: open.name,
                        attributes: &self.attributes,
                        bindings: &self.bindings,
                    })
                } else {
                    Kind::End(open.name.given(&self.bindings))
                }
            }
            Step::Text(text) => Kind::Text(text),
            Step::Comment(text) => Kind::Comment(text),
            Step::Instruction { target, data } => Kind::Instruction { target, data },
            Step::Doctype(doctype) => Kind::Doctype(doctype),
        };
        Ok(Some(Event { at: self.at, kind }))
    }

    /// Passes over the rest of the element begun last, of those not ended, its end included: after
    /// a [`Kind::Start`], over that element. All of it is checked and charged as ever.
    ///
    /// # Errors
    /// As [`Reader::next_event`].
    pub fn skip_element(&mut self) -> Result<(), Error> {
        let inside = self.open.len().saturating_sub(usize::from(self.ended));
        if inside == 0 {
            return Ok(());
        }
        while self.next_event()?.is_some() {
            if self.ended && self.open.len() == inside {
                return Ok(());
            }
        }
        Ok(())
    }

    fn step(&mut self) -> Result<Option<Step<'a>>, Error> {
        self.spend(EVENT_WORK)?;
        if self.bindings.is_empty() {
            self.bind("xml", Cow::Borrowed(XML))?;
            self.declaration()?;
        }
        if std::mem::take(&mut self.ended)
            && let Some(closed) = self.open.pop()
        {
            self.bindings.truncate(closed.outside);
        }
        if std::mem::take(&mut self.empty) {
            self.ended = true;
            return Ok(Some(Step::End));
        }
        if self.open.is_empty() {
            self.space()?;
            self.at = self.pos;
            return match self.peek() {
                None if self.place == Place::Element => Ok(None),
                None => Err(Error::Unfinished),
                Some(b'<') => self.markup().map(Some),
                Some(_) => Err(self.wrong("text outside the document's element")),
            };
        }
        self.at = self.pos;
        match self.peek() {
            None => Err(Error::Unfinished),
            Some(b'<') => self.markup().map(Some),
            Some(_) => self.content().map(|text| Some(Step::Text(text))),
        }
    }

    // Moving through the text.

    pub(crate) fn rest(&self) -> &'a str {
        self.text.get(self.pos..).unwrap_or_default()
    }

    pub(crate) fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    pub(crate) fn wrong(&self, what: &'static str) -> Error {
        if self.pos >= self.text.len() {
            Error::Unfinished
        } else {
            Error::Syntax { at: self.pos, what }
        }
    }

    pub(crate) fn spend(&mut self, units: u64) -> Result<(), Error> {
        self.work = self.work.saturating_add(units);
        if self.work > self.options.limits.max_work { Err(Error::WorkLimit) } else { Ok(()) }
    }

    pub(crate) fn spend_bytes(&mut self, bytes: usize) -> Result<(), Error> {
        self.spend(u64::try_from(bytes).unwrap_or(u64::MAX))
    }

    /// Moves on by `bytes`, which were looked at, and charges them.
    pub(crate) fn advance(&mut self, bytes: usize) -> Result<(), Error> {
        self.pos = self.pos.saturating_add(bytes);
        self.spend_bytes(bytes)
    }

    /// Moves past `wanted` if it is next.
    pub(crate) fn take(&mut self, wanted: &str) -> Result<bool, Error> {
        let there = self.rest().starts_with(wanted);
        if there {
            self.advance(wanted.len())?;
        }
        Ok(there)
    }

    /// Moves past `wanted`, which must be next.
    pub(crate) fn expect(&mut self, wanted: &str, what: &'static str) -> Result<(), Error> {
        if self.take(wanted)? {
            return Ok(());
        }
        // Cut short within it.
        if wanted.starts_with(self.rest()) { Err(Error::Unfinished) } else { Err(self.wrong(what)) }
    }

    /// Moves past white space, and says whether there was any.
    pub(crate) fn space(&mut self) -> Result<bool, Error> {
        let rest = self.rest().as_bytes();
        let n = rest.iter().position(|&b| !chars::is_space(b)).unwrap_or(rest.len());
        self.advance(n)?;
        Ok(n > 0)
    }

    /// Moves to the next byte that `stops` has, past forbidden characters' first bytes when what they
    /// begin is allowed. What was passed over is good text.
    pub(crate) fn run(&mut self, stops: &Stops) -> Result<Option<u8>, Error> {
        loop {
            // (Often there is nothing to pass over.)
            if !self.peek().is_some_and(|b| chars::stops_at(b, stops)) {
                let n = chars::run(self.rest().as_bytes(), stops);
                self.advance(n)?;
            }
            self.spend(STOP_WORK)?;
            match self.peek() {
                Some(0xEF) => {
                    if self.rest().starts_with(['\u{fffe}', '\u{ffff}']) {
                        return Err(self.wrong("a character XML does not allow"));
                    }
                    self.advance(3)?;
                }
                Some(b) if b < 0x20 && !chars::is_space(b) => {
                    return Err(self.wrong("a character XML does not allow"));
                }
                found => return Ok(found),
            }
        }
    }

    /// Moves past everything before `end`, and past `end`; what was before it.
    pub(crate) fn until(&mut self, end: &str, stops: &Stops) -> Result<&'a str, Error> {
        let from = self.pos;
        let first = end.as_bytes().first().copied();
        loop {
            let found = self.run(stops)?;
            if found.is_none() {
                return Err(Error::Unfinished);
            }
            if found == first && self.rest().starts_with(end) {
                let before = self.text.get(from..self.pos).unwrap_or_default();
                self.advance(end.len())?;
                return Ok(before);
            }
            self.advance(1)?;
        }
    }

    /// A name, colons and all.
    pub(crate) fn name(&mut self, what: &'static str) -> Result<&'a str, Error> {
        let rest = self.rest();
        let mut chars = rest.char_indices();
        if !chars.next().is_some_and(|(_, c)| chars::starts_name(c)) {
            return Err(self.wrong(what));
        }
        let end = chars.find(|&(_, c)| !chars::continues_name(c)).map_or(rest.len(), |(i, _)| i);
        self.advance(end)?;
        // (A letter of a name takes twice as long as one of text: it may be one of many kinds, and names are looked through again
        // for a colon.)
        self.spend_bytes(end)?;
        Ok(rest.get(..end).unwrap_or_default())
    }

    /// A name of an element or attribute: its prefix, and the rest.
    pub(crate) fn qualified(&mut self, what: &'static str) -> Result<(&'a str, &'a str), Error> {
        let at = self.pos;
        let name = self.name(what)?;
        let Some((prefix, local)) = name.split_once(':') else { return Ok(("", name)) };
        if prefix.is_empty() || !local.starts_with(chars::starts_name) || local.contains(':') {
            return Err(Error::Syntax { at, what: "a misplaced colon in a name" });
        }
        Ok((prefix, local))
    }

    // Markup.

    fn markup(&mut self) -> Result<Step<'a>, Error> {
        let rest = self.rest();
        if rest.starts_with("</") {
            return self.end();
        }
        if rest.starts_with("<?") {
            let (target, data) = self.instruction()?;
            return Ok(Step::Instruction { target, data });
        }
        if rest.starts_with("<!") {
            if rest.starts_with("<!--") {
                return self.comment().map(Step::Comment);
            }
            if !self.open.is_empty() {
                self.expect("<![CDATA[", "markup of no known kind")?;
                return self.cdata().map(Step::Text);
            }
            if self.place != Place::Beginning && rest.starts_with("<!DOCTYPE") {
                return Err(self.wrong("a document type where none may be"));
            }
            self.expect("<!DOCTYPE", "markup of no known kind")?;
            self.place = Place::Declared;
            return self.doctype().map(Step::Doctype);
        }
        if self.open.is_empty() && self.place == Place::Element {
            return Err(self.wrong("a second element after the document's"));
        }
        self.start()
    }

    /// `<?xml ...?>`, which may stand only at the very beginning.
    fn declaration(&mut self) -> Result<(), Error> {
        let rest = self.rest();
        let after = rest.strip_prefix("<?xml").and_then(|rest| rest.bytes().next());
        if !after.is_some_and(chars::is_space) {
            return Ok(());
        }
        self.advance("<?xml".len())?;
        let mut spaced = self.space()?;
        for name in ["version", "encoding", "standalone"] {
            if !self.rest().starts_with(name) {
                if name == "version" {
                    return Err(self.wrong("an XML declaration without its version"));
                }
                continue;
            }
            if !spaced {
                return Err(self.wrong("no space where one must be"));
            }
            self.advance(name.len())?;
            let at = self.pos;
            let value = self.quoted()?;
            let good = match name {
                // (Any number: nothing here depends on it, and expat takes it so.)
                "version" => {
                    value.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                }
                "encoding" => {
                    value.starts_with(|c: char| c.is_ascii_alphabetic())
                        && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                }
                _ => matches!(value, "yes" | "no"),
            };
            if !good {
                return Err(Error::Syntax { at, what: "a value an XML declaration cannot have" });
            }
            spaced = self.space()?;
        }
        self.expect("?>", "an XML declaration that does not end")
    }

    /// `= "value"` of an XML declaration: the value.
    fn quoted(&mut self) -> Result<&'a str, Error> {
        self.space()?;
        self.expect("=", "no = where one must be")?;
        self.space()?;
        self.literal()
    }

    /// Something in quotes, as it stands.
    pub(crate) fn literal(&mut self) -> Result<&'a str, Error> {
        let Some(quote @ (b'"' | b'\'')) = self.peek() else {
            return Err(self.wrong("no quotes where they must be"));
        };
        self.advance(1)?;
        let from = self.pos;
        loop {
            match self.run(&chars::VALUE)? {
                None => return Err(Error::Unfinished),
                Some(b) if b == quote => break,
                Some(_) => self.advance(1)?,
            }
        }
        let text = self.text.get(from..self.pos).unwrap_or_default();
        self.advance(1)?;
        Ok(text)
    }

    pub(crate) fn comment(&mut self) -> Result<&'a str, Error> {
        self.expect("<!--", "markup of no known kind")?;
        let text = self.until("--", &chars::COMMENT)?;
        self.expect(">", "-- within a comment")?;
        Ok(text)
    }

    /// `<?target data?>`
    pub(crate) fn instruction(&mut self) -> Result<(&'a str, &'a str), Error> {
        self.expect("<?", "markup of no known kind")?;
        let at = self.pos;
        let target = self.name("an instruction without its target")?;
        if target.eq_ignore_ascii_case("xml") {
            return Err(Error::Syntax { at, what: "an XML declaration not at the beginning" });
        }
        if target.contains(':') {
            return Err(Error::Syntax { at, what: "a colon in an instruction's target" });
        }
        if self.take("?>")? {
            return Ok((target, ""));
        }
        if !self.space()? {
            return Err(self.wrong("no space where one must be"));
        }
        let data = self.until("?>", &chars::INSTRUCTION)?;
        Ok((target, data))
    }

    fn end(&mut self) -> Result<Step<'a>, Error> {
        self.advance("</".len())?;
        let at = self.pos;
        let (prefix, local) = self.qualified("an end tag without its name")?;
        self.space()?;
        self.expect(">", "an end tag that does not end")?;
        match self.open.last() {
            Some(open) if open.name.prefix == prefix && open.name.local == local => {
                self.ended = true;
                Ok(Step::End)
            }
            _ => Err(Error::Syntax { at, what: "an end tag of another element" }),
        }
    }

    fn start(&mut self) -> Result<Step<'a>, Error> {
        let limits = self.options.limits;
        if self.open.len() >= limits.max_depth {
            return Err(Error::Limit { at: self.pos, what: "elements within elements" });
        }
        self.advance(1)?;
        let name = self.qualified("a tag without its name")?;
        let outside = self.bindings.len();
        self.attributes.clear();
        let mut count = 0usize;
        loop {
            let spaced = self.space()?;
            if self.take(">")? {
                break;
            }
            if self.peek() == Some(b'/') {
                self.expect("/>", "a / within a tag")?;
                self.empty = true;
                break;
            }
            if !spaced {
                return Err(self.wrong("no space before an attribute"));
            }
            if count >= limits.max_attributes {
                return Err(Error::Limit { at: self.pos, what: "attributes of an element" });
            }
            count = count.saturating_add(1);
            self.attribute(outside)?;
        }
        self.name_attributes()?;
        let name = self.resolved(name, true)?;
        self.open.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.open.push(Open { name, outside });
        self.place = Place::Element;
        Ok(Step::Start)
    }

    /// An attribute or a namespace declaration of an element, outside which there are `outside`
    /// bindings.
    fn attribute(&mut self, outside: usize) -> Result<(), Error> {
        self.spend(ATTRIBUTE_WORK)?;
        let at = self.pos;
        let (prefix, local) = self.qualified("an attribute without its name")?;
        self.space()?;
        self.expect("=", "an attribute without its value")?;
        self.space()?;
        let value = self.value()?;
        let declared = match (prefix, local) {
            ("", "xmlns") => "",
            ("xmlns", declared) => declared,
            _ => {
                self.attributes.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
                let name = RawName { prefix, local, bound: Bound::None };
                self.attributes.push(Raw { name, value, at });
                return Ok(());
            }
        };
        // Namespaces in XML 1.0 §3 and §5: what may be bound to what.
        let good = match declared {
            "xmlns" => false,
            "xml" => value == XML,
            _ => value != XML && value != XMLNS && (declared.is_empty() || !value.is_empty()),
        };
        if !good {
            return Err(Error::Syntax { at, what: "a namespace that may not be declared so" });
        }
        for i in outside..self.bindings.len() {
            let other = self.bindings.get(i).map_or("", |b| b.prefix);
            if self.same(declared, other)? {
                return Err(Error::Syntax { at, what: "an attribute given twice" });
            }
        }
        if self.bindings.len() > self.options.limits.max_namespaces {
            return Err(Error::Limit { at, what: "namespaces in scope" });
        }
        self.bind(declared, value)
    }

    fn bind(&mut self, prefix: &'a str, uri: Cow<'a, str>) -> Result<(), Error> {
        self.bindings.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.bindings.push(Binding { prefix, uri });
        Ok(())
    }

    /// Finds the attributes' namespaces, now that all are declared, and refuses two of a name.
    fn name_attributes(&mut self) -> Result<(), Error> {
        for i in 0..self.attributes.len() {
            let Some(raw) = self.attributes.get(i) else { break };
            let (RawName { prefix, local, .. }, at) = (raw.name, raw.at);
            let name = self.resolved((prefix, local), false)?;
            if let Some(raw) = self.attributes.get_mut(i) {
                raw.name = name;
            }
            for j in 0..i {
                let Some(other) = self.attributes.get(j).map(|raw| raw.name) else { break };
                if self.same(name.local, other.local)? && self.same_space(name, other)? {
                    return Err(Error::Syntax { at, what: "an attribute given twice" });
                }
            }
        }
        Ok(())
    }

    /// Whether two names of the same local part are the same.
    fn same_space(&mut self, a: RawName<'a>, b: RawName<'a>) -> Result<bool, Error> {
        if self.same(a.prefix, b.prefix)? {
            return Ok(true);
        }
        let (Bound::At(i), Bound::At(j)) = (a.bound, b.bound) else { return Ok(false) };
        let len = self.bindings.get(i).map_or(0, |b| b.uri.len());
        self.spend_bytes(len / 16)?;
        Ok(self.bindings.get(i).map(|b| &b.uri) == self.bindings.get(j).map(|b| &b.uri))
    }

    /// Compares two names, and charges it.
    fn same(&mut self, a: &str, b: &str) -> Result<bool, Error> {
        self.spend(NAME_WORK)?;
        if a.len() != b.len() {
            return Ok(false);
        }
        self.spend_bytes(a.len() / 16)?;
        Ok(a == b)
    }

    /// The name with its namespace; without a prefix, an element is in the default one, an attribute
    /// in none.
    fn resolved(
        &mut self,
        (prefix, local): (&'a str, &'a str),
        element: bool,
    ) -> Result<RawName<'a>, Error> {
        let bound = if prefix.is_empty() && !element {
            Bound::None
        } else {
            let (bound, looked_at) = look_up(&self.bindings, prefix);
            let each = (prefix.len() / 16).saturating_add(1);
            self.spend_bytes(looked_at.saturating_mul(each))?;
            bound
        };
        Ok(RawName { prefix, local, bound })
    }

    // Text, values and references.

    /// The text up to the next markup, or a part of it.
    fn content(&mut self) -> Result<Cow<'a, str>, Error> {
        let mut text = Copied::from(self.pos);
        loop {
            match self.run(&chars::TEXT)? {
                None | Some(b'<') => break,
                Some(b']') => {
                    if self.rest().starts_with("]]>") {
                        return Err(self.wrong("]]> in text"));
                    }
                    self.advance(1)?;
                }
                Some(b'\r') => self.line_end(&mut text, '\n')?,
                Some(_) => self.reference(&mut text, false)?,
            }
            if text.copy.as_ref().is_some_and(|copy| copy.len() >= PIECE) {
                break;
            }
        }
        text.finish(self)
    }

    fn cdata(&mut self) -> Result<Cow<'a, str>, Error> {
        let mut text = Copied::from(self.pos);
        loop {
            match self.run(&chars::CDATA)? {
                None => return Err(Error::Unfinished),
                Some(b'\r') => self.line_end(&mut text, '\n')?,
                Some(_) if self.rest().starts_with("]]>") => break,
                Some(_) => self.advance(1)?,
            }
        }
        let text = text.finish(self)?;
        self.advance("]]>".len())?;
        Ok(text)
    }

    /// An attribute's value in its quotes, normalised (§3.3.3).
    fn value(&mut self) -> Result<Cow<'a, str>, Error> {
        let Some(quote @ (b'"' | b'\'')) = self.peek() else {
            return Err(self.wrong("an attribute's value without quotes"));
        };
        self.advance(1)?;
        let mut value = Copied::from(self.pos);
        loop {
            match self.run(&chars::VALUE)? {
                None => return Err(Error::Unfinished),
                Some(b) if b == quote => break,
                Some(b'<') => return Err(self.wrong("< in an attribute's value")),
                Some(b'&') => self.reference(&mut value, true)?,
                Some(b'\r') => self.line_end(&mut value, ' ')?,
                Some(b'\t' | b'\n') => {
                    value.instead(self, 1)?;
                    push(value.copied(), ' ')?;
                }
                // The other quote.
                Some(_) => self.advance(1)?,
            }
        }
        let value = value.finish(self)?;
        self.advance(1)?;
        Ok(value)
    }

    /// A carriage return, and a line feed if one follows, as the one character `with`.
    fn line_end(&mut self, text: &mut Copied, with: char) -> Result<(), Error> {
        let len = if self.rest().starts_with("\r\n") { 2 } else { 1 };
        text.instead(self, len)?;
        push(text.copied(), with)
    }

    /// `&...;`, as what it stands for.
    fn reference(&mut self, text: &mut Copied, in_value: bool) -> Result<(), Error> {
        let at = self.pos;
        let from = self.rest();
        let (reference, len) = Reference::read(from, at)?;
        text.instead(self, len)?;
        // (Taken out while it is read from: only a document type puts entities in.)
        let entities = std::mem::take(&mut self.entities);
        let result = self.expand(reference, &entities, text.copied(), at, in_value, 0);
        self.entities = entities;
        result
    }

    /// Appends what `reference` stands for; `depth` entities stand around it.
    fn expand(
        &mut self,
        reference: Reference<'_>,
        entities: &[Entity<'a>],
        out: &mut String,
        at: usize,
        in_value: bool,
        depth: u32,
    ) -> Result<(), Error> {
        self.spend(REFERENCE_WORK)?;
        let name = match reference {
            Reference::Character(c) => return push(out, c),
            Reference::Entity(name) => name,
        };
        let own = match name {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "apos" => Some('\''),
            "quot" => Some('"'),
            _ => None,
        };
        if let Some(c) = own {
            return push(out, c);
        }
        for &(known, text) in self.options.entities {
            if self.same(known, name)? {
                self.spend_bytes(text.len())?;
                return append(out, text);
            }
        }
        for entity in entities {
            if self.same(entity.name, name)? {
                return self.expand_own(&entity.text, entities, out, at, in_value, depth);
            }
        }
        Err(Error::UnknownEntity { at })
    }

    /// Appends the text of one of the document's own entities, which may hold references to others.
    fn expand_own(
        &mut self,
        text: &str,
        entities: &[Entity<'a>],
        out: &mut String,
        at: usize,
        in_value: bool,
        depth: u32,
    ) -> Result<(), Error> {
        if depth >= ENTITY_DEPTH {
            return Err(Error::Limit { at, what: "entities within entities" });
        }
        let counted = text.len().saturating_add(ENTITY_USE);
        self.expanded = self.expanded.saturating_add(counted);
        if self.expanded > self.options.limits.max_expansion {
            return Err(Error::Limit { at, what: "what entities expand to" });
        }
        self.spend_bytes(counted)?;
        if !in_value && text.contains("]]>") {
            return Err(Error::Syntax { at, what: "]]> in text" });
        }
        let mut rest = text;
        while let Some(i) = rest.find(['<', '&', '\t', '\n', '\r']) {
            let (before, from) = rest.split_at_checked(i).unwrap_or((rest, ""));
            append(out, before)?;
            let len = if from.starts_with('<') {
                return Err(Error::Unsupported("an entity that holds markup"));
            } else if from.starts_with('&') {
                let (reference, len) = Reference::read(from, at)?;
                self.expand(reference, entities, out, at, in_value, depth.saturating_add(1))?;
                len
            } else {
                // White space: line ends were normalised when it was declared.
                let c = if in_value { ' ' } else { from.chars().next().unwrap_or(' ') };
                push(out, c)?;
                1
            };
            rest = from.get(len..).unwrap_or_default();
        }
        append(out, rest)
    }
}

fn append(out: &mut String, text: &str) -> Result<(), Error> {
    out.try_reserve(text.len()).map_err(|_e| Error::OutOfMemory)?;
    out.push_str(text);
    Ok(())
}

/// The innermost binding of `prefix`, and how many were looked at.
fn look_up(bindings: &[Binding<'_>], prefix: &str) -> (Bound, usize) {
    let mut i = bindings.len();
    for binding in bindings.iter().rev() {
        i = i.saturating_sub(1);
        if binding.prefix == prefix {
            let bound = if binding.uri.is_empty() { Bound::None } else { Bound::At(i) };
            return (bound, bindings.len().saturating_sub(i));
        }
    }
    (if prefix.is_empty() { Bound::None } else { Bound::Undeclared }, bindings.len())
}

/// `&...;`
#[derive(Clone, Copy)]
pub(crate) enum Reference<'t> {
    Character(char),
    Entity(&'t str),
}

impl<'t> Reference<'t> {
    /// The reference `text` begins with, and its length. `at` is where to say an error is.
    pub(crate) fn read(text: &'t str, at: usize) -> Result<(Self, usize), Error> {
        let wrong = |what| Error::Syntax { at, what };
        let body = text.strip_prefix('&').unwrap_or_default();
        let digits = body.strip_prefix("#x").map(|d| (d, 16)).or_else(|| {
            let digits = body.strip_prefix('#')?;
            Some((digits, 10))
        });
        if let Some((digits, radix)) = digits {
            let end = digits.find(|c: char| !c.is_digit(radix)).ok_or(Error::Unfinished)?;
            let number = digits.get(..end).unwrap_or_default();
            if number.is_empty() || !digits.get(end..).is_some_and(|rest| rest.starts_with(';')) {
                return Err(wrong("a character reference that is no number"));
            }
            // (Too long a number to hold is no character either.)
            let c = number.chars().fold(0u32, |n, c| {
                n.saturating_mul(radix).saturating_add(c.to_digit(radix).unwrap_or(0))
            });
            let c = char::from_u32(c).filter(|&c| chars::allowed(c));
            let c = c.ok_or(wrong("a reference to a character XML does not allow"))?;
            let hash = body.len().saturating_sub(digits.len());
            return Ok((Self::Character(c), hash.saturating_add(end).saturating_add(2)));
        }
        let mut rest = body.char_indices();
        match rest.next() {
            None => return Err(Error::Unfinished),
            Some((_, c)) if chars::starts_name(c) => {}
            Some(_) => return Err(wrong("& that begins no reference")),
        }
        let (end, next) =
            rest.find(|&(_, c)| !chars::continues_name(c)).ok_or(Error::Unfinished)?;
        if next != ';' {
            return Err(wrong("a reference that does not end"));
        }
        Ok((Self::Entity(body.get(..end).unwrap_or_default()), end.saturating_add(2)))
    }
}

/// Text on its way out: the document's own as long as nothing in it has to change, a copy from then
/// on.
struct Copied {
    /// Where what is not copied yet begins.
    from: usize,
    copy: Option<String>,
}

impl Copied {
    fn from(from: usize) -> Self {
        Self { from, copy: None }
    }

    fn copied(&mut self) -> &mut String {
        self.copy.get_or_insert_default()
    }

    /// Copies what came before the reader's place, and moves both past `len` bytes: something else
    /// goes in their stead.
    fn instead(&mut self, reader: &mut Reader<'_>, len: usize) -> Result<(), Error> {
        let before = reader.text.get(self.from..reader.pos).unwrap_or_default();
        reader.spend_bytes(before.len())?;
        append(self.copied(), before)?;
        reader.advance(len)?;
        self.from = reader.pos;
        Ok(())
    }

    /// The text up to the reader's place.
    fn finish<'a>(mut self, reader: &mut Reader<'a>) -> Result<Cow<'a, str>, Error> {
        if self.copy.is_none() {
            return Ok(Cow::Borrowed(reader.text.get(self.from..reader.pos).unwrap_or_default()));
        }
        self.instead(reader, 0)?;
        Ok(Cow::Owned(self.copy.unwrap_or_default()))
    }
}
