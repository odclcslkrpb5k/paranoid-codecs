//! Drawing: the walk through the elements.

use crate::Sources;
use crate::blend::Blend;
use crate::canvas::{Area, Canvas, How, Mask};
use crate::colour::colour;
use crate::css::{Given, Sheet, read_work};
use crate::document::{Document, Tag};
use crate::fonts::Fonts;
use crate::image::NoPictures;
use crate::keys::{ByKey, Key};
use crate::missing::Missing;
use crate::paint::Ink;
use crate::shapes::shape;
use crate::style::{Paint, Stage, Style, is_spoken};
use crate::text::Faces;
use crate::values::{Measure, Of, Values, ViewBox, transform};
use crate::{Channels, Error, Image, Info, Limits, Raster, Size, push};
use paranoid_vector::{Meter, Outline, Path, Point, Rule, Stroke, Transform, fill};
use std::collections::VecDeque;

/// The shortest turn of a pattern of dashes, in pixels. (No eye and no edge tells shorter ones apart.)
const FINEST_DASHES: f64 = 1.0 / 16.0;
/// How far, in pixels, lines may be from the curves they stand for.
pub(crate) const TOLERANCE: f64 = 0.05;
/// Units of work an element come to.
const VISIT_WORK: u64 = 512;
/// A drawing's side when nothing says what it is.
const DEFAULT_SIDE: f64 = 100.0;

/// What holds for an element from those around it.
#[derive(Clone, Copy)]
pub(crate) struct Place<'s, 'c> {
    pub(crate) style: Style<'s>,
    /// From the element's space to pixels.
    pub(crate) to_pixels: Transform,
    /// What percentages are of.
    pub(crate) view: (f64, f64),
    pub(crate) clip: Option<&'c Mask>,
    /// The size a `use` gives the `svg` or `symbol` it brings in.
    pub(crate) size: (Option<&'s str>, Option<&'s str>),
    pub(crate) depth: usize,
    pub(crate) around: Option<&'c Around<'s, 'c>>,
}

/// What `context-fill` and `context-stroke` are taken from: the shape a marker is on, or a `use`.
#[derive(Clone, Copy)]
pub(crate) struct Around<'s, 'c> {
    pub(crate) style: Style<'s>,
    /// What its box is around, if that is known.
    pub(crate) boxed: Option<&'c Path>,
    pub(crate) to_pixels: Transform,
    pub(crate) outer: Option<&'c Around<'s, 'c>>,
}

impl Place<'_, '_> {
    pub(crate) fn measure(&self) -> Measure {
        Measure {
            width: self.view.0,
            height: self.view.1,
            font_size: self.style.font_size,
            root_font_size: self.style.root_font_size,
        }
    }
}

/// The least and greatest corner of what was found so far.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bounds(pub(crate) Option<(Point, Point)>);

pub(crate) struct Drawing<'s> {
    /// When set, nothing is painted: the box around all that would be is found.
    pub(crate) measured: Option<Bounds>,
    /// The clip paths and masks being worked out, one within the other.
    pub(crate) within: Vec<usize>,
    pub(crate) document: &'s Document<'s>,
    pub(crate) given: Given<'s>,
    pub(crate) limits: Limits,
    pub(crate) sources: Sources<'s>,
    pub(crate) faces: Faces<'s>,
    pub(crate) meter: Meter,
    pub(crate) side: (usize, usize),
    /// The side of the picture asked for, whatever is being painted on now: what bounds all others.
    pub(crate) picture: (usize, usize),
    /// The layers being painted, the last on top.
    pub(crate) layers: Vec<Canvas>,
    /// The elements `use` is bringing in, one within the other.
    used: Vec<usize>,
    pub(crate) missing: Missing,
    /// Pictures that filters keep while others within them are done.
    pub(crate) held: usize,
    /// Pictures read, to be drawn again.
    pub(crate) pictures: VecDeque<crate::image::Kept>,
}

fn read<'t>(data: &'t [u8], meter: &mut Meter) -> Result<paranoid_xml::Text<'t>, Error> {
    meter.spend(u64::try_from(data.len()).unwrap_or(u64::MAX))?;
    paranoid_xml::text(data).map_err(|e| {
        if e == paranoid_xml::Error::OutOfMemory { Error::OutOfMemory } else { Error::Encoding }
    })
}

pub(crate) fn probe(data: &[u8], limits: Limits, work: &mut u64) -> Result<Info, Error> {
    let mut meter = Meter::new(limits.max_work);
    let result = (|| {
        let text = read(data, &mut meter)?;
        info(&Document::read(&text.text, limits, &mut meter)?, &mut meter)
    })();
    *work = work.saturating_add(meter.spent);
    result
}

/// A document's own size.
pub(crate) fn info(document: &Document<'_>, meter: &mut Meter) -> Result<Info, Error> {
    let given = Given::new(document, &Sheet::default(), meter)?;
    size(&given.of(0, meter)?).map(|(width, height)| Info { width, height })
}

/// The outermost element's size.
fn size(given: &ByKey<&str>) -> Result<(f64, f64), Error> {
    let own = given.get(Key::ViewBox).and_then(ViewBox::read);
    let (w, h) = own.map_or((DEFAULT_SIDE, DEFAULT_SIDE), |own| (own.width, own.height));
    let measure = Measure { width: w, height: h, font_size: 12.0, root_font_size: 12.0 };
    let length = |key, of| given.get(key).and_then(|v| measure.length(v.trim(), of));
    let (width, height) = (length(Key::Width, Of::Width), length(Key::Height, Of::Height));
    // One side alone gives the other, by the box's shape.
    let size = match (width, height, own) {
        (Some(width), None, Some(own)) => (width, width * own.height / own.width),
        (None, Some(height), Some(own)) => (height * own.width / own.height, height),
        _ => (width.unwrap_or(w), height.unwrap_or(h)),
    };
    let good = |v: f64| v > 0.0 && v.is_finite();
    if good(size.0) && good(size.1) { Ok(size) } else { Err(Error::NoSize) }
}

/// An element of a document that is a font's letter.
pub(crate) struct Letter<'l> {
    pub(crate) name: &'l str,
    /// The font's units a side of its square; the origin is at the letter's foot.
    pub(crate) em: f64,
    /// What is drawn: left, top, right and bottom in those units, down.
    pub(crate) frame: [f64; 4],
}

/// Draws a font's letter as a picture of `size`.
pub(crate) fn render_letter(
    data: &[u8],
    letter: &Letter<'_>,
    size: Size,
    fonts: &dyn Fonts,
    limits: Limits,
    work: &mut u64,
) -> Result<Image, Error> {
    let mut meter = Meter::new(limits.max_work);
    let result = render_metered(
        data,
        size,
        Sources { fonts, pictures: &NoPictures },
        limits,
        &mut meter,
        Some(letter),
    );
    *work = work.saturating_add(meter.spent);
    result
}

pub(crate) fn render(
    data: &[u8],
    size: Size,
    sources: Sources<'_>,
    limits: Limits,
    work: &mut u64,
) -> Result<Image, Error> {
    fits(size, limits)?;
    let mut meter = Meter::new(limits.max_work);
    let result = render_metered(data, size, sources, limits, &mut meter, None);
    *work = work.saturating_add(meter.spent);
    result
}

/// Whether a picture may be so large.
pub(crate) fn fits(size: Size, limits: Limits) -> Result<(), Error> {
    let (width, height) = (size.width(), size.height());
    if width.max(height) > limits.max_side || size.pixels() > limits.max_pixels {
        return Err(Error::TooLarge { width, height });
    }
    Ok(())
}

fn render_metered(
    data: &[u8],
    picture: Size,
    sources: Sources<'_>,
    limits: Limits,
    meter: &mut Meter,
    letter: Option<&Letter<'_>>,
) -> Result<Image, Error> {
    let text = read(data, meter)?;
    let mut document = Document::read(&text.text, limits, meter)?;
    document.missing.add(Missing::DAMAGED.when(text.problem.is_some()));
    paint(&document, picture, sources, limits, meter, letter)
}

/// Draws a document, or a font's letter in it.
pub(crate) fn paint(
    document: &Document<'_>,
    picture: Size,
    sources: Sources<'_>,
    limits: Limits,
    meter: &mut Meter,
    letter: Option<&Letter<'_>>,
) -> Result<Image, Error> {
    let mut sheet = Sheet::default();
    for css in &document.sheets {
        sheet.add(css, meter)?;
    }
    let given = Given::new(document, &sheet, meter)?;
    let root = given.of(0, meter)?;
    // (A font's letters are in its own units, whatever size its document says it has.)
    let (own_width, own_height) = match letter {
        Some(letter) => (letter.em, letter.em),
        None => size(&root)?,
    };
    let whole = |v: u32| usize::try_from(v).map_err(|_e| Error::OutOfMemory);
    let side = (whole(picture.width())?, whole(picture.height())?);
    let canvas = Canvas::new(Area::new(side), meter)?;
    let mut drawing = Drawing {
        document,
        given,
        limits,
        sources,
        faces: Faces::default(),
        meter: *meter,
        side,
        picture: side,
        layers: Vec::new(),
        used: Vec::new(),
        measured: None,
        within: Vec::new(),
        held: 0,
        pictures: VecDeque::new(),
        missing: document.missing,
    };
    push(&mut drawing.layers, canvas)?;
    let [left, top, right, bottom] =
        letter.map_or([0.0, 0.0, own_width, own_height], |letter| letter.frame);
    let to_pixels = Transform::scale(
        f64::from(picture.width()) / (right - left),
        f64::from(picture.height()) / (bottom - top),
    )
    .after(&Transform::translate(-left, -top));
    let place = Place {
        style: Style::default(),
        to_pixels,
        view: (own_width, own_height),
        clip: None,
        size: (None, None),
        depth: 0,
        around: None,
    };
    let result = match letter {
        Some(letter) => drawing.letter(&place, letter),
        None => drawing.root(&place, (own_width, own_height)),
    };
    *meter = drawing.meter;
    match result {
        Ok(()) => {}
        // What was drawn before is shown.
        Err(Error::WorkLimit) => drawing.missing.add(Missing::LIMITED),
        Err(error) => return Err(error),
    }
    // (Layers left open by an error are put down as they are.)
    let mut layers = drawing.layers.into_iter();
    let mut canvas = layers.next().ok_or(Error::OutOfMemory)?;
    let mut last = Meter::new(u64::MAX);
    let how = How { opacity: 255, blend: Blend::Normal, through: [None; 3] };
    for layer in layers {
        canvas.put(&layer, &how, &mut last)?;
    }
    let samples = canvas.straight(&mut last)?;
    meter.spent = meter.spent.saturating_add(last.spent);
    let raster = Raster::new(picture, Channels::RGBA, samples).map_err(|_e| Error::OutOfMemory)?;
    let missing = drawing.missing;
    Ok(Image { raster, complete: missing.is_nothing(), missing })
}

impl<'s> Drawing<'s> {
    /// Draws one element alone, where it stands in the document.
    fn letter(&mut self, place: &Place<'s, '_>, letter: &Letter<'_>) -> Result<(), Error> {
        let Some(element) = self.document.find(letter.name) else {
            self.missing.add(Missing::LEFT_OUT);
            return Ok(());
        };
        let mut inner = *place;
        let given = self.given.of(0, &mut self.meter)?;
        if let Some(own) = given.get(Key::ViewBox).and_then(ViewBox::read) {
            inner.to_pixels = inner.to_pixels.after(&own.fit(
                letter.em,
                letter.em,
                given.get(Key::PreserveAspectRatio),
            ));
            inner.view = (own.width, own.height);
        }
        // What the elements around it say of how it looks and where it stands.
        let mut around = Vec::new();
        let mut at = self.document.elements.get(element).and_then(|e| e.parent);
        while let Some(i) = at {
            self.meter.spend(VISIT_WORK)?;
            push(&mut around, i)?;
            at = self.document.elements.get(i).and_then(|e| e.parent);
        }
        for &i in around.iter().rev().filter(|&&i| i != 0) {
            let given = self.given.of(i, &mut self.meter)?;
            if !Self::turn(&given, &mut inner) {
                return Ok(());
            }
        }
        if let Some(&parent) = around.first() {
            inner.style = self.style_of(parent, inner.view)?;
        }
        // (Often it is the outermost itself, which here cuts nothing off.)
        if element == 0 {
            inner.style = self.style_of(0, inner.view)?;
            inner.depth = 1;
            return self.children(0, &inner);
        }
        self.element(element, &inner)
    }

    fn root(&mut self, place: &Place<'s, '_>, size: (f64, f64)) -> Result<(), Error> {
        let given = self.given.of(0, &mut self.meter)?;
        let mut inner = *place;
        inner.style = place.style.within(&given, place.view);
        inner.depth = 1;
        if !inner.style.shown {
            return Ok(());
        }
        inner.style.root_font_size = inner.style.font_size;
        if let Some(own) = given.get(Key::Transform).and_then(transform) {
            // About the middle, unless it says otherwise.
            let origin = given.get(Key::TransformOrigin).or(Some("50% 50%"));
            inner.to_pixels = inner.to_pixels.after(&Self::about(origin, &own, &inner.measure()));
        }
        if let Some(ground) =
            given.get(Key::BackgroundColor).and_then(|v| colour(&mut Values::new(v)))
            && let Some(canvas) = self.layers.last_mut()
        {
            canvas.ground(ground, &mut self.meter)?;
        }
        if let Some(own) = given.get(Key::ViewBox).and_then(ViewBox::read) {
            let fit = own.fit(size.0, size.1, given.get(Key::PreserveAspectRatio));
            inner.to_pixels = inner.to_pixels.after(&fit);
            inner.view = (own.width, own.height);
        }
        self.apart(&given, &inner, false, &|this, inner| this.children(0, inner))
    }

    pub(crate) fn children(&mut self, element: usize, place: &Place<'s, '_>) -> Result<(), Error> {
        let mut child = self.document.elements.get(element).and_then(|e| e.first_child);
        while let Some(i) = child {
            self.element(i, place)?;
            child = self.document.elements.get(i).and_then(|e| e.next);
        }
        Ok(())
    }

    pub(crate) fn element(&mut self, i: usize, around: &Place<'s, '_>) -> Result<(), Error> {
        self.meter.spend(VISIT_WORK)?;
        let Some(tag) = self.document.elements.get(i).map(|element| element.tag) else {
            return Ok(());
        };
        if around.depth >= self.limits.max_depth {
            self.missing.add(Missing::LIMITED);
            return Ok(());
        }
        let given = self.given.of(i, &mut self.meter)?;
        let mut place = *around;
        place.size = (None, None);
        place.depth = around.depth.saturating_add(1);
        place.style = around.style.within(&given, around.view);
        if !place.style.shown {
            return Ok(());
        }
        // (A transform that is wrong is as none.)
        if !Self::turn(&given, &mut place) {
            return Ok(());
        }
        match tag {
            Tag::G | Tag::A => {
                self.apart(&given, &place, false, &|this, place| this.children(i, place))
            }
            Tag::Switch => self.apart(&given, &place, false, &|this, place| this.switch(i, place)),
            Tag::Svg => self.apart(&given, &place, false, &|this, place| {
                this.svg(i, &given, place, around.size)
            }),
            Tag::Use => {
                self.apart(&given, &place, false, &|this, place| this.use_(i, &given, place))
            }
            Tag::Text => self.text(i, &given, &place),
            Tag::Image => self.image(i, &given, &place),
            Tag::Circle
            | Tag::Ellipse
            | Tag::Line
            | Tag::Path
            | Tag::Polygon
            | Tag::Polyline
            | Tag::Rect => self.shape(tag, &given, &place),
            // Drawn only where something names them, or not at all.
            Tag::ClipPath
            | Tag::Defs
            | Tag::Filter
            | Tag::FeBlend
            | Tag::FeColorMatrix
            | Tag::FeComponentTransfer
            | Tag::FeComposite
            | Tag::FeConvolveMatrix
            | Tag::FeDiffuseLighting
            | Tag::FeDisplacementMap
            | Tag::FeDistantLight
            | Tag::FeDropShadow
            | Tag::FeFlood
            | Tag::FeFuncA
            | Tag::FeFuncB
            | Tag::FeFuncG
            | Tag::FeFuncR
            | Tag::FeGaussianBlur
            | Tag::FeImage
            | Tag::FeMerge
            | Tag::FeMergeNode
            | Tag::FeMorphology
            | Tag::FeOffset
            | Tag::FePointLight
            | Tag::FeSpecularLighting
            | Tag::FeSpotLight
            | Tag::FeTile
            | Tag::FeTurbulence
            | Tag::LinearGradient
            | Tag::Marker
            | Tag::Mask
            | Tag::Pattern
            | Tag::RadialGradient
            | Tag::Stop
            | Tag::Style
            | Tag::SweepGradient
            | Tag::Symbol
            | Tag::TextPath
            | Tag::Tref
            | Tag::Tspan
            | Tag::Characters
            | Tag::Other => Ok(()),
        }
    }

    /// `own`, done about a `transform-origin`.
    pub(crate) fn about(origin: Option<&str>, own: &Transform, measure: &Measure) -> Transform {
        let Point { x, y } = Self::origin(origin, measure);
        Transform::translate(x, y).after(own).after(&Transform::translate(-x, -y))
    }

    pub(crate) fn origin(text: Option<&str>, measure: &Measure) -> Point {
        let Some(text) = text else { return Point::default() };
        let (mut x, mut y) = (None, None);
        let half = |v: f64| v / 2.0;
        let mut values = Values::new(text);
        let mut words = 0u32;
        while !values.is_done() && words < 2 {
            let mut one = values.clone();
            match one.word() {
                "left" => x = Some(0.0),
                "right" => x = Some(measure.width),
                "top" => y = Some(0.0),
                "bottom" => y = Some(measure.height),
                // (Of the side the other word is not.)
                "center" if x.is_none() => {
                    x = Some(half(measure.width));
                }
                "center" => y = Some(half(measure.height)),
                _ => {
                    one = values.clone();
                    let of = if words == 0 { Of::Width } else { Of::Height };
                    let Some(v) = measure.read(&mut one, of) else { return Point::default() };
                    if words == 0 { x = Some(v) } else { y = Some(v) }
                }
            }
            values = one;
            words = words.saturating_add(1);
        }
        Point::new(x.unwrap_or(half(measure.width)), y.unwrap_or(half(measure.height)))
    }

    /// The first child whose conditions hold, and only it.
    fn switch(&mut self, i: usize, place: &Place<'s, '_>) -> Result<(), Error> {
        let mut child = self.document.elements.get(i).and_then(|e| e.first_child);
        while let Some(c) = child {
            self.meter.spend(VISIT_WORK)?;
            let given = self.given.of(c, &mut self.meter)?;
            let known =
                self.document.elements.get(c).is_some_and(|element| element.tag != Tag::Other);
            let spoken = given.get(Key::SystemLanguage).is_none_or(is_spoken);
            if known && spoken && given.get(Key::RequiredExtensions).is_none() {
                return self.element(c, place);
            }
            child = self.document.elements.get(c).and_then(|e| e.next);
        }
        Ok(())
    }

    /// A drawing within the drawing, or what a `use` makes of a symbol.
    fn svg(
        &mut self,
        i: usize,
        given: &ByKey<&'s str>,
        place: &Place<'s, '_>,
        size: (Option<&'s str>, Option<&'s str>),
    ) -> Result<(), Error> {
        let measure = place.measure();
        let length = |own: Option<&str>, of| own.and_then(|v| measure.length(v.trim(), of));
        let x = length(given.get(Key::X), Of::Width).unwrap_or(0.0);
        let y = length(given.get(Key::Y), Of::Height).unwrap_or(0.0);
        let width = length(size.0.or(given.get(Key::Width)), Of::Width).unwrap_or(measure.width);
        let height =
            length(size.1.or(given.get(Key::Height)), Of::Height).unwrap_or(measure.height);
        if !(width > 0.0 && height > 0.0) {
            return Ok(());
        }
        let mut inner = *place;
        inner.to_pixels = inner.to_pixels.after(&Transform::translate(x, y));
        let at = inner.to_pixels;
        inner.view = (width, height);
        if let Some(own) = given.get(Key::ViewBox).and_then(ViewBox::read) {
            let fit = own.fit(width, height, given.get(Key::PreserveAspectRatio));
            inner.to_pixels = inner.to_pixels.after(&fit);
            inner.view = (own.width, own.height);
        }
        if matches!(given.get(Key::Overflow).map(str::trim), Some("visible" | "auto")) {
            return self.children(i, &inner);
        }
        if self.measured.is_some() {
            return self.children(i, &inner);
        }
        // What lies outside its frame is cut off.
        self.within_frame((width, height), &at, &inner, i)
    }

    fn use_(
        &mut self,
        i: usize,
        given: &ByKey<&'s str>,
        place: &Place<'s, '_>,
    ) -> Result<(), Error> {
        let Some(id) = given.get(Key::Href).and_then(|href| href.trim().strip_prefix('#')) else {
            return Ok(());
        };
        let Some(target) = self.document.find(id) else { return Ok(()) };
        // One that brings itself in, straight or by way of others, brings nothing in.
        let mut above = Some(i);
        while let Some(a) = above {
            self.meter.spend(1)?;
            if a == target {
                return Ok(());
            }
            above = self.document.elements.get(a).and_then(|e| e.parent);
        }
        if self.used.contains(&target) {
            return Ok(());
        }
        let measure = place.measure();
        let length = |key, of| given.get(key).and_then(|v| measure.length(v.trim(), of));
        let (x, y) =
            (length(Key::X, Of::Width).unwrap_or(0.0), length(Key::Y, Of::Height).unwrap_or(0.0));
        let mut inner = *place;
        inner.to_pixels = inner.to_pixels.after(&Transform::translate(x, y));
        inner.size = (given.get(Key::Width), given.get(Key::Height));
        // Its fill and stroke, for those in it that ask for them. The box around it is found once for all
        // within it: not again while one is being found.
        let mut boxed = None;
        if self.given.asks_around && self.measured.is_none() {
            let paint: crate::apart::Paint<'_, 's> =
                &|this, place| this.brought(target, &Place { size: inner.size, ..*place });
            push(&mut self.used, target)?;
            let found = self.bounds(&inner, paint);
            self.used.pop();
            let mut path = Path::new();
            if let Some(found) = found? {
                for (x, y) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                    let p = found.apply(Point::new(x, y));
                    if path.is_empty() { path.move_to(p)? } else { path.line_to(p)? }
                }
                path.close()?;
            }
            boxed = Some(path);
        }
        let around = Around {
            style: place.style,
            boxed: boxed.as_ref(),
            to_pixels: inner.to_pixels,
            outer: place.around,
        };
        inner.around = Some(&around);
        push(&mut self.used, target)?;
        let result = self.brought(target, &inner);
        self.used.pop();
        result
    }

    /// Draws what a `use` brings in.
    fn brought(&mut self, target: usize, place: &Place<'s, '_>) -> Result<(), Error> {
        let tag = self.document.elements.get(target).map(|e| e.tag);
        if tag == Some(Tag::Symbol) {
            self.symbol(target, place)
        } else {
            self.element(target, place)
        }
    }

    fn symbol(&mut self, i: usize, around: &Place<'s, '_>) -> Result<(), Error> {
        if around.depth >= self.limits.max_depth {
            self.missing.add(Missing::LIMITED);
            return Ok(());
        }
        let given = self.given.of(i, &mut self.meter)?;
        let mut place = *around;
        place.size = (None, None);
        place.depth = around.depth.saturating_add(1);
        place.style = around.style.within(&given, around.view);
        if !place.style.shown {
            return Ok(());
        }
        // (Its own transform is SVG 2's, and resvg draws without it.)
        self.apart(&given, &place, false, &|this, place| this.svg(i, &given, place, around.size))
    }

    fn shape(
        &mut self,
        tag: Tag,
        given: &ByKey<&'s str>,
        place: &Place<'s, '_>,
    ) -> Result<(), Error> {
        // (One not seen is still in the box around what it is in.)
        if !place.style.visible && self.measured.is_none() {
            return Ok(());
        }
        self.spend_shape(given)?;
        let Some(path) = shape(tag, given, &place.measure())? else { return Ok(()) };
        let length = given.get(Key::PathLength).and_then(|v| Values::new(v.trim()).number());
        let length = length.filter(|&length| length >= 0.0);
        let style = &place.style;
        let none = |paint| paint == Paint::None;
        let marked = style.markers.iter().any(Option::is_some);
        let simple = (none(style.fill) || none(style.stroke)) && !marked;
        self.apart(given, place, simple, &|this, place| {
            if this.measured.is_some() {
                return this.measure(&path, place);
            }
            for stage in place.style.order {
                match stage {
                    Stage::Fill => this.fill(&path, &path, place)?,
                    Stage::Stroke => this.stroke(&path, &path, length, place)?,
                    Stage::Markers if marked => {
                        let around = Around {
                            style: place.style,
                            boxed: Some(&path),
                            to_pixels: place.to_pixels,
                            outer: place.around,
                        };
                        this.markers(&path, &Place { around: Some(&around), ..*place })?;
                    }
                    Stage::Markers => {}
                }
            }
            Ok(())
        })
    }

    /// Charges a shape for what it is written with.
    pub(crate) fn spend_shape(&mut self, given: &ByKey<&'s str>) -> Result<(), Error> {
        let bytes = given.get(Key::D).or(given.get(Key::Points)).map_or(0, str::len);
        Ok(self.meter.spend(u64::try_from(bytes).unwrap_or(u64::MAX).saturating_mul(16))?)
    }

    /// Takes a shape into the box being found. (A stroke is no part of it.)
    pub(crate) fn measure(&mut self, path: &Path, place: &Place<'s, '_>) -> Result<(), Error> {
        let tolerance = TOLERANCE.min(0.01 * place.to_pixels.stretch());
        let outline = path.flatten(&place.to_pixels, tolerance, &mut self.meter)?;
        if let (Some(found), Some((low, high))) = (&mut self.measured, outline.bounds()) {
            found.0 = Some(found.0.map_or((low, high), |(a, b)| {
                let low = Point::new(low.x.min(a.x), low.y.min(a.y));
                (low, Point::new(high.x.max(b.x), high.y.max(b.y)))
            }));
        }
        Ok(())
    }

    /// Fills `path`; `boxed` is what its box is around.
    pub(crate) fn fill(
        &mut self,
        path: &Path,
        boxed: &Path,
        place: &Place<'s, '_>,
    ) -> Result<(), Error> {
        let style = &place.style;
        let Some(ink) = self.ink(style.fill, style.fill_opacity, boxed, place)? else {
            return Ok(());
        };
        let flat = path.flatten(&place.to_pixels, TOLERANCE, &mut self.meter);
        let Some(outline) = self.held(flat)? else { return Ok(()) };
        self.cover(&outline, style.fill_rule, &ink, place)
    }

    /// An outline; none if it would have too many points, and the drawing is then not whole.
    pub(crate) fn held(
        &mut self,
        outline: Result<Outline, paranoid_vector::Error>,
    ) -> Result<Option<Outline>, Error> {
        match outline {
            Ok(outline) => Ok(Some(outline)),
            Err(paranoid_vector::Error::TooLarge) => {
                self.missing.add(Missing::LIMITED);
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// The box around the picture, and `reach` more, in the space `to_pixels` is from.
    fn seen(&self, to_pixels: &Transform, reach: f64) -> Option<(Point, Point)> {
        let back = to_pixels.inverse()?;
        let side = |v: usize| f64::from(u32::try_from(v).unwrap_or(u32::MAX));
        let (width, height) = (side(self.side.0), side(self.side.1));
        let corners = [(0.0, 0.0), (width, 0.0), (0.0, height), (width, height)]
            .map(|(x, y)| back.apply(Point::new(x, y)));
        let least = |of: fn(&Point) -> f64| corners.iter().map(of).fold(f64::MAX, f64::min) - reach;
        let most = |of: fn(&Point) -> f64| corners.iter().map(of).fold(f64::MIN, f64::max) + reach;
        Some((Point::new(least(|p| p.x), least(|p| p.y)), Point::new(most(|p| p.x), most(|p| p.y))))
    }

    pub(crate) fn stroke(
        &mut self,
        path: &Path,
        boxed: &Path,
        length: Option<f64>,
        place: &Place<'s, '_>,
    ) -> Result<(), Error> {
        let style = &place.style;
        if style.stroke_width <= 0.0 {
            return Ok(());
        }
        let Some(ink) = self.ink(style.stroke, style.stroke_opacity, boxed, place)? else {
            return Ok(());
        };
        let scale = place.to_pixels.stretch();
        let tolerance = TOLERANCE / scale;
        let flat = path.flatten(&Transform::IDENTITY, tolerance, &mut self.meter);
        let Some(mut outline) = self.held(flat)? else { return Ok(()) };
        if let Some(list) = style.dashes {
            // (It may have been said once, far around, and is read for each line.)
            self.meter.spend(read_work(list))?;
            let measure = place.measure();
            let mut dashes = Vec::new();
            let mut values = Values::new(list);
            while !values.is_done() {
                self.meter.spend(32)?;
                let Some(dash) = measure.read(&mut values, Of::Both) else {
                    dashes.clear();
                    break;
                };
                push(&mut dashes, dash)?;
                values.comma();
            }
            // `pathLength` says how long the path is to be taken for.
            let mut by = 1.0;
            if let Some(length) = length {
                // (Taken for nothing, it is stretched beyond any path.)
                by = if length > 0.0 { outline.length() / length } else { 1e12 };
                for dash in &mut dashes {
                    *dash *= by;
                }
            }
            if by.is_finite() {
                // Those much finer than a pixel are no more than a shade of grey: as many times longer
                // each as makes them just fine enough, they are the same one.
                let turn: f64 = dashes.iter().sum();
                let finer = (FINEST_DASHES / (turn * scale)).ceil();
                if finer > 1.0 && finer.is_finite() {
                    for dash in &mut dashes {
                        *dash *= finer;
                    }
                }
                let reach = style.stroke_width * style.miter_limit.max(2.0);
                let seen = self.seen(&place.to_pixels, reach);
                let offset = style.dash_offset * by;
                let cut = outline.dashed(&dashes, offset, seen, &mut self.meter);
                let Some(cut) = self.held(cut)? else { return Ok(()) };
                outline = cut;
            }
        }
        let stroke = Stroke {
            width: style.stroke_width,
            cap: style.cap,
            join: style.join,
            miter_limit: style.miter_limit,
        };
        let stroked = outline.stroked(&stroke, tolerance, &mut self.meter);
        let Some(mut outline) = self.held(stroked)? else { return Ok(()) };
        outline.transform(&place.to_pixels);
        self.cover(&outline, Rule::NonZero, &ink, place)
    }

    pub(crate) fn cover(
        &mut self,
        outline: &Outline,
        rule: Rule,
        ink: &Ink,
        place: &Place<'s, '_>,
    ) -> Result<(), Error> {
        let source = ink.source();
        let Some(canvas) = self.layers.last_mut() else { return Ok(()) };
        let crisp = place.style.crisp;
        let mut sharp = Vec::new();
        if crisp {
            sharp.try_reserve_exact(self.side.0).map_err(|_e| Error::OutOfMemory)?;
        }
        fill(outline, rule, self.side, &mut self.meter, |y, x, row, meter| {
            if crisp {
                sharp.clear();
                sharp.extend(row.iter().map(|&share| if share > 127 { 255 } else { 0 }));
                return canvas.paint((x, y), &sharp, &source, place.clip, meter);
            }
            canvas.paint((x, y), row, &source, place.clip, meter)
        })?;
        Ok(())
    }
}
