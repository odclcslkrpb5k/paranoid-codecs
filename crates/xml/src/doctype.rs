//! The document type declaration (XML 1.0 §2.8, §4.2): passed over, but for the entities it declares
//! when the caller wants them. Its declarations of elements, attributes and notations are not
//! checked, and give attributes no defaults.

use crate::Error;
use crate::chars;
use crate::encoding::push;
use crate::reader::{Entity, Reader, Reference};
use std::borrow::Cow;

/// Units of work an entity's declaration, besides its text.
const DECLARATION_WORK: u64 = 32;

/// `<!DOCTYPE name PUBLIC "public" "system" [...]>`. Nothing it names is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Doctype<'a> {
    pub name: &'a str,
    pub public: Option<&'a str>,
    pub system: Option<&'a str>,
}

impl<'a> Reader<'a> {
    /// What follows `<!DOCTYPE`.
    pub(crate) fn doctype(&mut self) -> Result<Doctype<'a>, Error> {
        self.must_space()?;
        let from = self.pos;
        self.qualified("a document type without its name")?;
        let name = self.text.get(from..self.pos).unwrap_or_default();
        let spaced = self.space()?;
        let (public, system) = if spaced { self.external(false)? } else { (None, None) };
        self.space()?;
        if self.take("[")? {
            self.subset()?;
            self.space()?;
        }
        self.expect(">", "a document type that does not end")?;
        Ok(Doctype { name, public, system })
    }

    fn must_space(&mut self) -> Result<(), Error> {
        if self.space()? { Ok(()) } else { Err(self.wrong("no space where one must be")) }
    }

    /// `SYSTEM "..."` or `PUBLIC "..." "..."`, if there; for one that must be, `needed`.
    fn external(&mut self, needed: bool) -> Result<(Option<&'a str>, Option<&'a str>), Error> {
        if self.take("SYSTEM")? {
            self.must_space()?;
            return Ok((None, Some(self.literal()?)));
        }
        if self.take("PUBLIC")? {
            self.must_space()?;
            let at = self.pos;
            let public = self.literal()?;
            let good =
                |b: u8| b.is_ascii_alphanumeric() || b" \r\n-'()+,./:=?;!*#@$_%".contains(&b);
            if !public.bytes().all(good) {
                return Err(Error::Syntax {
                    at,
                    what: "a public identifier with other characters",
                });
            }
            self.must_space()?;
            return Ok((Some(public), Some(self.literal()?)));
        }
        if needed { Err(self.wrong("an entity without its value")) } else { Ok((None, None)) }
    }

    /// The declarations in brackets, and the closing one.
    fn subset(&mut self) -> Result<(), Error> {
        loop {
            self.space()?;
            let rest = self.rest();
            if self.take("]")? {
                return Ok(());
            }
            if rest.starts_with("<!--") {
                self.comment()?;
            } else if rest.starts_with("<?") {
                self.instruction()?;
            } else if self.take("<!ENTITY")? {
                self.entity()?;
            } else if self.take("<!ELEMENT")?
                || self.take("<!ATTLIST")?
                || self.take("<!NOTATION")?
            {
                self.must_space()?;
                self.pass_declaration()?;
            } else if self.take("%")? {
                // A parameter entity: what it stands for is not read.
                self.name("% that begins no reference")?;
                self.expect(";", "a reference that does not end")?;
            } else if ["<!ENTITY", "<!ELEMENT", "<!ATTLIST", "<!NOTATION", "<!--"]
                .iter()
                .any(|word| word.starts_with(rest))
            {
                return Err(Error::Unfinished);
            } else {
                return Err(self.wrong("something other than a declaration"));
            }
        }
    }

    /// The rest of a declaration: everything up to the `>` that is in no quotes.
    fn pass_declaration(&mut self) -> Result<(), Error> {
        loop {
            match self.run(&chars::DECLARATION)? {
                None => return Err(Error::Unfinished),
                Some(b'>') => return self.advance(1),
                Some(b'<') => return Err(self.wrong("< in a declaration")),
                Some(_) => {
                    self.literal()?;
                }
            }
        }
    }

    /// What follows `<!ENTITY`.
    fn entity(&mut self) -> Result<(), Error> {
        self.spend(DECLARATION_WORK)?;
        self.must_space()?;
        let at = self.pos;
        let parameter = self.take("%")?;
        if parameter {
            self.must_space()?;
        }
        let name = self.name("an entity without its name")?;
        if name.contains(':') {
            return Err(Error::Syntax { at, what: "a colon in an entity's name" });
        }
        self.must_space()?;
        if matches!(self.peek(), Some(b'"' | b'\'')) {
            let from = self.pos.saturating_add(1);
            let value = self.literal()?;
            let text = self.replacement(value, from)?;
            self.declare(name, text, parameter, at)?;
        } else {
            self.external(true)?;
            if self.space()? && !parameter && self.take("NDATA")? {
                self.must_space()?;
                self.name("a notation without its name")?;
            }
        }
        self.space()?;
        self.expect(">", "an entity that does not end")
    }

    /// Keeps an entity, if wanted, unless its name is taken: the first declaration counts (§4.2).
    fn declare(
        &mut self,
        name: &'a str,
        text: Cow<'a, str>,
        parameter: bool,
        at: usize,
    ) -> Result<(), Error> {
        if parameter || !self.options.internal_entities {
            return Ok(());
        }
        self.spend_bytes(self.entities.len())?;
        if self.entities.iter().any(|entity| entity.name == name) {
            return Ok(());
        }
        if self.entities.len() >= self.options.limits.max_entities {
            return Err(Error::Limit { at, what: "entities declared" });
        }
        self.entities.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.entities.push(Entity { name, text });
        Ok(())
    }

    /// The text an entity stands for (§4.5): references to characters and line ends in its `value`
    /// taken for what they are, those to other entities left until it is used. `from` is where the
    /// value begins.
    fn replacement(&mut self, value: &'a str, from: usize) -> Result<Cow<'a, str>, Error> {
        if !value.contains(['&', '%', '\r']) {
            return Ok(Cow::Borrowed(value));
        }
        self.spend_bytes(value.len())?;
        let mut text = String::new();
        text.try_reserve(value.len()).map_err(|_e| Error::OutOfMemory)?;
        let mut rest = value;
        while let Some(c) = rest.chars().next() {
            let at = from.saturating_add(value.len().saturating_sub(rest.len()));
            let mut len = c.len_utf8();
            match c {
                '%' => {
                    return Err(Error::Syntax { at, what: "% in an entity's value" });
                }
                '&' => {
                    let (reference, whole) = Reference::read(rest, at).map_err(|e| {
                        // It ends in the value or not at all.
                        if e == Error::Unfinished {
                            Error::Syntax { at, what: "a reference that does not end" }
                        } else {
                            e
                        }
                    })?;
                    len = whole;
                    match reference {
                        Reference::Character(c) => push(&mut text, c)?,
                        Reference::Entity(_) => {
                            for c in rest.get(..len).unwrap_or_default().chars() {
                                push(&mut text, c)?;
                            }
                        }
                    }
                }
                '\r' => {
                    if rest.starts_with("\r\n") {
                        len = 2;
                    }
                    push(&mut text, '\n')?;
                }
                c => push(&mut text, c)?,
            }
            rest = rest.get(len..).unwrap_or_default();
        }
        Ok(Cow::Owned(text))
    }
}
