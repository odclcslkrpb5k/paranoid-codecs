//! The drawing as a tree of elements, built from the XML's events.

use crate::keys::{Key, key};
use crate::{Error, Limits, push};
use paranoid_vector::Meter;
use paranoid_xml::{Kind, Namespace, Options, Reader, Start};
use std::borrow::Cow;

/// The namespace whose elements are drawn.
const SVG: &str = "http://www.w3.org/2000/svg";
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
    /// Identifiers in order, each with its element.
    ids: Vec<(&'a str, usize)>,
    /// The characters in elements that may be text.
    pub(crate) texts: Vec<Cow<'a, str>>,
    /// The text of each style sheet.
    pub(crate) sheets: Vec<Cow<'a, str>>,
    /// Whether the file was read to its end without an error.
    pub(crate) complete: bool,
}

impl<'a> Document<'a> {
    pub(crate) fn read(text: &'a str, limits: Limits, meter: &mut Meter) -> Result<Self, Error> {
        let mut document = Self {
            elements: Vec::new(),
            attributes: Vec::new(),
            ids: Vec::new(),
            texts: Vec::new(),
            sheets: Vec::new(),
            complete: true,
        };
        let options = Options {
            limits: paranoid_xml::Limits {
                max_work: meter.max.saturating_sub(meter.spent),
                ..paranoid_xml::Limits::default()
            },
            // Drawing programs declare their namespaces so.
            internal_entities: true,
            ..Options::default()
        };
        let mut reader = Reader::new(text, options);
        let result = document.events(&mut reader, limits, meter);
        meter.spend(reader.work())?;
        result?;
        if document.elements.first().is_none_or(|root| root.tag != Tag::Svg) {
            return Err(Error::NotSvg);
        }
        document.find_ids(meter)?;
        Ok(document)
    }

    fn events(
        &mut self,
        reader: &mut Reader<'a>,
        limits: Limits,
        meter: &mut Meter,
    ) -> Result<(), Error> {
        let mut open: Option<usize> = None;
        loop {
            let event = match reader.next_event() {
                Ok(Some(event)) => event,
                Ok(None) => return Ok(()),
                Err(paranoid_xml::Error::OutOfMemory) => return Err(Error::OutOfMemory),
                Err(paranoid_xml::Error::WorkLimit) => return Err(Error::WorkLimit),
                Err(_) => {
                    self.complete = false;
                    return Ok(());
                }
            };
            match event.kind {
                Kind::Start(start) => {
                    meter.spend(ELEMENT_WORK)?;
                    if self.elements.len() >= limits.max_elements {
                        self.complete = false;
                        return Ok(());
                    }
                    open = Some(self.element(&start, open)?);
                }
                Kind::End(_) => {
                    open = open.and_then(|i| self.elements.get(i)?.parent);
                }
                Kind::Text(text) => {
                    if open.is_some_and(|i| self.is_sheet(i)) {
                        push(&mut self.sheets, text)?;
                    } else if let Some(parent) = open.filter(|&i| self.may_hold_text(i)) {
                        meter.spend(ELEMENT_WORK)?;
                        if self.elements.len() >= limits.max_elements {
                            self.complete = false;
                            return Ok(());
                        }
                        push(&mut self.texts, text)?;
                        let which = self.texts.len().checked_sub(1);
                        let from = self.attributes.len();
                        self.append(Tag::Characters, "", Some(parent), from, which)?;
                    }
                }
                Kind::Comment(_) | Kind::Instruction { .. } | Kind::Doctype(_) => {}
            }
        }
    }

    fn element(&mut self, start: &Start<'_, 'a>, parent: Option<usize>) -> Result<usize, Error> {
        let name = start.name();
        let known = matches!(name.namespace, Namespace::None | Namespace::Uri(SVG));
        let from = self.attributes.len();
        for attribute in start.attributes() {
            let href = attribute.name.local == "href"
                && match attribute.name.namespace {
                    Namespace::Uri(uri) => uri == XLINK,
                    Namespace::Undeclared => attribute.name.prefix == "xlink",
                    Namespace::None => false,
                };
            // (`xml:space` is the one of its kind that is used.)
            let space = attribute.name.is(paranoid_xml::XML, "space");
            if attribute.name.namespace != Namespace::None && !href && !space {
                continue;
            }
            // A plain `href` goes before the older one.
            if href && start.attribute(None, "href").is_some() {
                continue;
            }
            let name = attribute.name.local;
            let found = key(name);
            push(
                &mut self.attributes,
                Attribute {
                    name,
                    value: borrow(attribute.value)?,
                    key: found.map(|(key, _)| key).filter(|&key| space || key != Key::Space),
                },
            )?;
        }
        let tag = if known { Tag::of(name.local) } else { Tag::Other };
        self.append(tag, name.local, parent, from, None)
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
            // (One that had to be changed as it was read, by a reference in it, is not found.)
            if let Some(Attribute { value: Cow::Borrowed(id), .. }) =
                own.iter().find(|a| a.key == Some(Key::Id))
            {
                push(&mut self.ids, (*id, i))?;
            }
        }
        let count = u64::try_from(self.ids.len()).unwrap_or(u64::MAX);
        let deep = u64::from(count.checked_ilog2().unwrap_or(0)).saturating_add(1);
        meter.spend(count.saturating_mul(deep).saturating_mul(32))?;
        sort(&mut self.ids);
        Ok(())
    }

    /// The element named `id`.
    pub(crate) fn find(&self, id: &str) -> Option<usize> {
        let i = self.ids.partition_point(|known| known.0 < id);
        self.ids.get(i).filter(|known| known.0 == id).map(|known| known.1)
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

/// Sorts by name, then by place: a heap, in place, whatever the order it begins in.
fn sort(ids: &mut [(&str, usize)]) {
    let sink = |ids: &mut [(&str, usize)], from: usize, len: usize| {
        let mut at = from;
        loop {
            let left = at.saturating_mul(2).saturating_add(1);
            let right = left.saturating_add(1);
            let larger = if right < len && ids.get(right) > ids.get(left) { right } else { left };
            if larger >= len || ids.get(larger) <= ids.get(at) {
                return;
            }
            exchange(ids, at, larger);
            at = larger;
        }
    };
    let len = ids.len();
    for from in (0..len / 2).rev() {
        sink(ids, from, len);
    }
    for end in (1..len).rev() {
        exchange(ids, 0, end);
        sink(ids, 0, end);
    }
}

fn exchange<T: Copy>(of: &mut [T], i: usize, j: usize) {
    if let (Some(&a), Some(&b)) = (of.get(i), of.get(j)) {
        if let Some(slot) = of.get_mut(i) {
            *slot = b;
        }
        if let Some(slot) = of.get_mut(j) {
            *slot = a;
        }
    }
}
