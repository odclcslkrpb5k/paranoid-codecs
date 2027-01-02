//! The drawing as a tree of elements, built from the XML's events.

use crate::keys::{Key, key};
use crate::missing::Missing;
use crate::{Error, Limits, push};
use paranoid_vector::Meter;
use paranoid_xml::{Kind, Namespace, Options, Reader};
use std::borrow::Cow;

/// The namespace whose elements are drawn.
pub(crate) const SVG: &str = "http://www.w3.org/2000/svg";
/// That of the older `href`.
const XLINK: &str = "http://www.w3.org/1999/xlink";
/// Units of work an element made, besides what its XML costs.
const ELEMENT_WORK: u64 = 64;

macro_rules! tags {
    ($($tag:ident $name:literal)*) => {
        /// The elements told apart.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Tag {
            $($tag,)*
            /// Characters, which are no element.
            Characters,
            /// Not known, or in another namespace: nothing in it is drawn.
            Other,
        }

        impl Tag {
            fn of(name: &str) -> Self {
                match name {
                    $($name => Self::$tag,)*
                    _ => Self::Other,
                }
            }
        }
    };
}

tags! {
    A "a"
    Circle "circle"
    ClipPath "clipPath"
    Defs "defs"
    Ellipse "ellipse"
    FeBlend "feBlend"
    FeColorMatrix "feColorMatrix"
    FeComponentTransfer "feComponentTransfer"
    FeComposite "feComposite"
    FeConvolveMatrix "feConvolveMatrix"
    FeDiffuseLighting "feDiffuseLighting"
    FeDisplacementMap "feDisplacementMap"
    FeDistantLight "feDistantLight"
    FeDropShadow "feDropShadow"
    FeFlood "feFlood"
    FeFuncA "feFuncA"
    FeFuncB "feFuncB"
    FeFuncG "feFuncG"
    FeFuncR "feFuncR"
    FeGaussianBlur "feGaussianBlur"
    FeImage "feImage"
    FeMerge "feMerge"
    FeMergeNode "feMergeNode"
    FeMorphology "feMorphology"
    FeOffset "feOffset"
    FePointLight "fePointLight"
    FeSpecularLighting "feSpecularLighting"
    FeSpotLight "feSpotLight"
    FeTile "feTile"
    FeTurbulence "feTurbulence"
    Filter "filter"
    G "g"
    Image "image"
    Line "line"
    LinearGradient "linearGradient"
    Marker "marker"
    Mask "mask"
    Path "path"
    Pattern "pattern"
    Polygon "polygon"
    Polyline "polyline"
    RadialGradient "radialGradient"
    Rect "rect"
    Stop "stop"
    Style "style"
    Svg "svg"
    SweepGradient "sweepGradient"
    Switch "switch"
    Symbol "symbol"
    Text "text"
    TextPath "textPath"
    Tref "tref"
    Tspan "tspan"
    Use "use"
}

impl Tag {
    /// Whether it is a step of a filter.
    pub(crate) fn is_primitive(self) -> bool {
        matches!(
            self,
            Self::FeBlend
                | Self::FeColorMatrix
                | Self::FeComponentTransfer
                | Self::FeComposite
                | Self::FeConvolveMatrix
                | Self::FeDiffuseLighting
                | Self::FeDisplacementMap
                | Self::FeDropShadow
                | Self::FeFlood
                | Self::FeGaussianBlur
                | Self::FeImage
                | Self::FeMerge
                | Self::FeMorphology
                | Self::FeOffset
                | Self::FeSpecularLighting
                | Self::FeTile
                | Self::FeTurbulence
        )
    }
}

/// An attribute's namespace, or that it has none; `None` if that is not known.
pub(crate) type Space<'x> = Option<Option<&'x str>>;

/// An attribute as the file has it.
#[derive(Debug)]
pub(crate) struct Attribute<'a> {
    pub(crate) name: &'a str,
    pub(crate) value: Cow<'a, str>,
    pub(crate) key: Option<Key>,
}

#[derive(Debug)]
pub(crate) struct Element<'a> {
    pub(crate) tag: Tag,
    pub(crate) name: &'a str,
    pub(crate) parent: Option<usize>,
    pub(crate) first_child: Option<usize>,
    last_child: Option<usize>,
    pub(crate) next: Option<usize>,
    pub(crate) previous: Option<usize>,
    attributes: (usize, usize),
    /// For characters: which, of the document's.
    pub(crate) text: Option<usize>,
}

/// The elements in the file's order: the first is the outermost, and an element comes after its
/// parent.
#[derive(Debug)]
pub(crate) struct Document<'a> {
    pub(crate) elements: Vec<Element<'a>>,
    attributes: Vec<Attribute<'a>>,
    /// The elements that have an identifier, in its order, each with the place of that attribute.
    ids: Vec<(usize, usize)>,
    /// The characters in elements that may be text.
    pub(crate) texts: Vec<Cow<'a, str>>,
    /// The text of each style sheet.
    pub(crate) sheets: Vec<Cow<'a, str>>,
    /// Why the file was not read to its end.
    pub(crate) missing: Missing,
    /// The element that was begun last, of those that have not ended.
    open: Option<usize>,
    /// Nothing more is taken: there were too many elements, or the outermost has ended.
    is_full: bool,
}

impl<'a> Document<'a> {
    pub(crate) fn new() -> Self {
        Self {
            elements: Vec::new(),
            attributes: Vec::new(),
            ids: Vec::new(),
            texts: Vec::new(),
            sheets: Vec::new(),
            missing: Missing::NOTHING,
            open: None,
            is_full: false,
        }
    }

    pub(crate) fn read(text: &'a str, limits: Limits, meter: &mut Meter) -> Result<Self, Error> {
        let mut document = Self::new();
        let options = Options {
            limits: paranoid_xml::Limits {
                max_work: meter.max.saturating_sub(meter.spent),
                max_entities: limits.max_entities,
                ..paranoid_xml::Limits::default()
            },
            // Drawing programs declare their namespaces so.
            internal_entities: limits.max_entities > 0,
            ..Options::default()
        };
        let mut reader = Reader::new(text, options);
        let result = document.events(&mut reader, limits, meter);
        meter.spend(reader.work())?;
        result?;
        document.finish(meter)?;
        Ok(document)
    }

    /// When all elements are there.
    pub(crate) fn finish(&mut self, meter: &mut Meter) -> Result<(), Error> {
        if self.elements.first().is_none_or(|root| root.tag != Tag::Svg) {
            return Err(Error::NotSvg);
        }
        self.find_ids(meter)
    }

    fn events(
        &mut self,
        reader: &mut Reader<'a>,
        limits: Limits,
        meter: &mut Meter,
    ) -> Result<(), Error> {
        while !self.is_full {
            let event = match reader.next_event() {
                Ok(Some(event)) => event,
                Ok(None) => return Ok(()),
                Err(error) => {
                    self.missing.add(match error {
                        paranoid_xml::Error::Limit { .. } => Missing::LIMITED,
                        paranoid_xml::Error::Unsupported(_) => Missing::LEFT_OUT,
                        paranoid_xml::Error::Syntax { .. }
                        | paranoid_xml::Error::Unfinished
                        | paranoid_xml::Error::UnknownEntity { .. } => Missing::DAMAGED,
                        paranoid_xml::Error::OutOfMemory => return Err(Error::OutOfMemory),
                        paranoid_xml::Error::WorkLimit => return Err(Error::WorkLimit),
                    });
                    return Ok(());
                }
            };
            match event.kind {
                Kind::Start(start) => {
                    let name = start.name();
                    let known = matches!(name.namespace, Namespace::None | Namespace::Uri(SVG));
                    let attributes = start.attributes().map(|own| {
                        let space = match own.name.namespace {
                            Namespace::None => Some(None),
                            Namespace::Uri(uri) => Some(Some(uri)),
                            Namespace::Undeclared => {
                                (own.name.prefix == "xlink").then_some(Some(XLINK))
                            }
                        };
                        Ok((space, own.name.local, borrow(own.value)?))
                    });
                    self.begin((known, name.local), attributes, limits, meter)?;
                }
                // (After the outermost there is still what makes the file whole, or not.)
                Kind::End(_) => {
                    self.open = self.open.and_then(|i| self.elements.get(i)?.parent);
                }
                Kind::Text(text) => self.text(text, limits, meter)?,
                Kind::Comment(_) | Kind::Instruction { .. } | Kind::Doctype(_) => {}
            }
        }
        Ok(())
    }

    /// An element begins: whether it is of a namespace that is drawn, its name, and its attributes, each with
    /// its namespace, if it has one that is known.
    pub(crate) fn begin<'x>(
        &mut self,
        (known, name): (bool, &'a str),
        attributes: impl Iterator<Item = Result<(Space<'x>, &'a str, Cow<'a, str>), Error>>,
        limits: Limits,
        meter: &mut Meter,
    ) -> Result<(), Error> {
        if self.is_full {
            return Ok(());
        }
        meter.spend(ELEMENT_WORK)?;
        if self.is_over(limits) {
            return Ok(());
        }
        let from = self.attributes.len();
        // Where an older `href` is, or a plain one, which goes before it.
        let (mut older, mut plain) = (None, false);
        for attribute in attributes {
            let (space, name, value) = attribute?;
            let Some(space) = space else { continue };
            let is_older = space == Some(XLINK) && name == "href";
            // (`xml:space` is the one of its kind that is used.)
            let is_space = space == Some(paranoid_xml::XML) && name == "space";
            if (space.is_some() && !is_older && !is_space) || (is_older && plain) {
                continue;
            }
            let key = key(name).map(|(key, _)| key).filter(|&key| is_space || key != Key::Space);
            let own = Attribute { name, value, key };
            if space.is_none() && name == "href" {
                plain = true;
                if let Some(slot) = older.and_then(|i: usize| self.attributes.get_mut(i)) {
                    *slot = own;
                    continue;
                }
            }
            if is_older {
                older = Some(self.attributes.len());
            }
            push(&mut self.attributes, own)?;
        }
        let tag = if known { Tag::of(name) } else { Tag::Other };
        self.open = Some(self.append(tag, name, self.open, from, None)?);
        Ok(())
    }

    /// The element that was begun last ends; with the outermost, the drawing.
    pub(crate) fn end(&mut self) {
        self.open = self.open.and_then(|i| self.elements.get(i)?.parent);
        self.is_full |= self.open.is_none();
    }

    /// Whether an element was begun that has not ended.
    pub(crate) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Characters in the element that was begun last.
    pub(crate) fn text(
        &mut self,
        text: Cow<'a, str>,
        limits: Limits,
        meter: &mut Meter,
    ) -> Result<(), Error> {
        let Some(parent) = self.open.filter(|_| !self.is_full) else { return Ok(()) };
        if self.is_sheet(parent) {
            return push(&mut self.sheets, text);
        }
        if self.may_hold_text(parent) {
            meter.spend(ELEMENT_WORK)?;
            if self.is_over(limits) {
                return Ok(());
            }
            push(&mut self.texts, text)?;
            let which = self.texts.len().checked_sub(1);
            let from = self.attributes.len();
            self.append(Tag::Characters, "", Some(parent), from, which)?;
        }
        Ok(())
    }

    /// Whether there are as many elements as there may be: then nothing more is taken.
    fn is_over(&mut self, limits: Limits) -> bool {
        let is_over = self.elements.len() >= limits.max_elements;
        if is_over {
            self.missing.add(Missing::LIMITED);
            self.is_full = true;
        }
        is_over
    }

    /// Adds an element after all others, the last of its parent's children.
    fn append(
        &mut self,
        tag: Tag,
        name: &'a str,
        parent: Option<usize>,
        attributes: usize,
        text: Option<usize>,
    ) -> Result<usize, Error> {
        let i = self.elements.len();
        let previous = parent.and_then(|p| self.elements.get(p)?.last_child);
        push(
            &mut self.elements,
            Element {
                tag,
                name,
                parent,
                first_child: None,
                last_child: None,
                next: None,
                previous,
                attributes: (attributes, self.attributes.len()),
                text,
            },
        )?;
        if let Some(previous) = previous.and_then(|p| self.elements.get_mut(p)) {
            previous.next = Some(i);
        }
        if let Some(parent) = parent.and_then(|p| self.elements.get_mut(p)) {
            parent.first_child.get_or_insert(i);
            parent.last_child = Some(i);
        }
        Ok(i)
    }

    /// Whether characters in an element may be drawn.
    fn may_hold_text(&self, i: usize) -> bool {
        let tag = self.elements.get(i).map(|element| element.tag);
        matches!(tag, Some(Tag::Text | Tag::Tspan | Tag::TextPath | Tag::Tref | Tag::A))
    }

    /// Whether an element is a style sheet of a kind that is read.
    fn is_sheet(&self, i: usize) -> bool {
        let kind = self.attributes(i).iter().find(|a| a.key == Some(Key::Type));
        let kind = kind.map(|a| a.value.trim());
        self.elements.get(i).is_some_and(|element| element.tag == Tag::Style)
            && kind.is_none_or(|kind| kind.is_empty() || kind.eq_ignore_ascii_case("text/css"))
    }

    /// Puts the identifiers in order. The first element of a name keeps it.
    fn find_ids(&mut self, meter: &mut Meter) -> Result<(), Error> {
        for (i, element) in (0..).zip(&self.elements) {
            let (from, to) = element.attributes;
            let own = self.attributes.get(from..to).unwrap_or_default();
            if let Some((at, _)) = (from..to).zip(own).find(|(_, a)| a.key == Some(Key::Id)) {
                push(&mut self.ids, (i, at))?;
            }
        }
        let count = u64::try_from(self.ids.len()).unwrap_or(u64::MAX);
        let deep = u64::from(count.checked_ilog2().unwrap_or(0)).saturating_add(1);
        meter.spend(count.saturating_mul(deep).saturating_mul(32))?;
        let mut ids = std::mem::take(&mut self.ids);
        paranoid_unicode::sort(&mut ids, |a, b| (self.name(a), a) <= (self.name(b), b));
        self.ids = ids;
        Ok(())
    }

    /// The element named `id`.
    pub(crate) fn find(&self, id: &str) -> Option<usize> {
        let i = self.ids.partition_point(|known| self.name(known) < id);
        self.ids.get(i).filter(|known| self.name(known) == id).map(|known| known.0)
    }

    /// The identifier that stands at a place of `ids`.
    fn name(&self, known: &(usize, usize)) -> &str {
        self.attributes.get(known.1).map_or("", |own| own.value.as_ref())
    }

    pub(crate) fn attributes(&self, element: usize) -> &[Attribute<'a>] {
        let range = self.elements.get(element).map(|element| element.attributes);
        range.and_then(|(from, to)| self.attributes.get(from..to)).unwrap_or_default()
    }
}

/// `text`, borrowed from the document if it is.
fn borrow<'a>(text: &Cow<'a, str>) -> Result<Cow<'a, str>, Error> {
    match text {
        Cow::Borrowed(text) => Ok(Cow::Borrowed(text)),
        Cow::Owned(text) => {
            let mut copy = String::new();
            copy.try_reserve_exact(text.len()).map_err(|_e| Error::OutOfMemory)?;
            copy.push_str(text);
            Ok(Cow::Owned(copy))
        }
    }
}
