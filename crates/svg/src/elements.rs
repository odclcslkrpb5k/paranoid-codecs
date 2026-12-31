//! A drawing that is part of another document, given element by element by who reads that.

use crate::document::{Document, SVG};
use crate::missing::Missing;
use crate::{Error, Image, Info, Limits, Size, Sources, draw};
use paranoid_vector::Meter;
use std::borrow::Cow;

/// Takes the elements of a drawing, from its `svg` on, in their order.
///
/// Each is begun, and ended after all that is in it; characters are given where they stand. What the document around it says of the
/// drawing is the caller's to hand in: an inherited colour or font as attributes of the `svg` (`color`, `font-family`), if it has
/// none itself, and a style sheet as a `style` element. No XML is read here, so that there are no entities.
///
/// ```
/// use paranoid_svg::{Elements, Limits, NoFonts, NoPictures, Size, Sources};
/// use std::borrow::Cow;
///
/// # fn main() -> Result<(), paranoid_svg::Error> {
/// let svg = Some("http://www.w3.org/2000/svg");
/// let mut all = Elements::new(Limits::default());
/// all.begin(svg, "svg", [(None, "viewBox", Cow::Borrowed("0 0 2 1"))])?;
/// all.begin(svg, "path", [(None, "d", Cow::Borrowed("M0 0h1v1h-1z"))])?;
/// all.end(); // the path
/// all.end(); // the drawing
/// let drawing = all.finish()?;
/// let size = Size::new(2, 1).ok_or(paranoid_svg::Error::NoSize)?;
/// let sources = Sources { fonts: &NoFonts, pictures: &NoPictures };
/// let image = drawing.render(size, sources, &mut 0)?;
/// assert_eq!(image.raster.samples(), [0, 0, 0, 255, 0, 0, 0, 0]);
/// # Ok(()) }
/// ```
#[derive(Debug)]
pub struct Elements<'a> {
    document: Document<'a>,
    limits: Limits,
    meter: Meter,
}

/// A drawing whose elements are all there.
#[derive(Debug)]
pub struct Drawing<'a> {
    document: Document<'a>,
    limits: Limits,
    spent: u64,
}

impl<'a> Elements<'a> {
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self { document: Document::new(), limits, meter: Meter::new(limits.max_work) }
    }

    /// An element begins: its namespace, its name without a prefix, and its attributes, each with its namespace, name and value.
    /// Those that declare namespaces are left out. (An `id` whose value is not borrowed is not found.)
    ///
    /// Of more elements than [`Limits::max_elements`], and of those after the drawing's end, no notice is taken.
    ///
    /// # Errors
    /// [`Error::WorkLimit`] and [`Error::OutOfMemory`].
    pub fn begin<'x>(
        &mut self,
        namespace: Option<&str>,
        name: &'a str,
        attributes: impl IntoIterator<Item = (Option<&'x str>, &'a str, Cow<'a, str>)>,
    ) -> Result<(), Error> {
        let known = namespace.is_none_or(|own| own == SVG);
        let mut bytes = 0u64;
        let all = attributes.into_iter().map(|(space, name, value)| {
            bytes = bytes.saturating_add(ATTRIBUTE_WORK).saturating_add(long(&value));
            Ok((Some(space), name, value))
        });
        self.document.begin((known, name), all, self.limits, &mut self.meter)?;
        Ok(self.meter.spend(bytes)?)
    }

    /// Characters, where they stand. A stretch of them may come in any number of parts.
    ///
    /// # Errors
    /// As [`Self::begin`].
    pub fn text(&mut self, text: Cow<'a, str>) -> Result<(), Error> {
        self.meter.spend(long(&text))?;
        self.document.text(text, self.limits, &mut self.meter)
    }

    /// The element that was begun last, of those that have not ended, ends.
    pub fn end(&mut self) {
        self.document.end();
    }

    /// The drawing. One whose elements did not all end is damaged, and shown.
    ///
    /// # Errors
    /// [`Error::NotSvg`] if the first element is not `svg`; and as [`Self::begin`].
    pub fn finish(mut self) -> Result<Drawing<'a>, Error> {
        self.document.missing.add(Missing::DAMAGED.when(self.document.is_open()));
        self.document.finish(&mut self.meter)?;
        Ok(Drawing { document: self.document, limits: self.limits, spent: self.meter.spent })
    }

    /// The work done so far, of [`Limits::max_work`].
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.meter.spent
    }
}

/// Units of work an attribute, besides a byte each of its value.
const ATTRIBUTE_WORK: u64 = 32;

fn long(text: &str) -> u64 {
    u64::try_from(text.len()).unwrap_or(u64::MAX)
}

impl Drawing<'_> {
    /// Its own size. The work is added to `work`.
    ///
    /// # Errors
    /// [`Error::NoSize`], and as [`Elements::begin`].
    pub fn probe(&self, work: &mut u64) -> Result<Info, Error> {
        let mut meter = Meter::new(self.limits.max_work);
        let result = draw::info(&self.document, &mut meter);
        *work = work.saturating_add(meter.spent);
        result
    }

    /// Draws it, as [`render_with`](crate::render_with) does a file.
    ///
    /// # Errors
    /// [`Error`], when there is nothing to show.
    pub fn render(&self, size: Size, sources: Sources<'_>, work: &mut u64) -> Result<Image, Error> {
        draw::fits(size, self.limits)?;
        let mut meter = Meter::new(self.limits.max_work);
        let result = draw::paint(&self.document, size, sources, self.limits, &mut meter, None);
        *work = work.saturating_add(meter.spent);
        result
    }

    /// The work it took to take its elements in.
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.spent
    }
}
