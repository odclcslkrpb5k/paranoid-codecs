//! What a fill or stroke is painted with: a colour, or what an element elsewhere says.

use crate::canvas::{Pattern, Source};
use crate::colour::{Colour, byte, colour};
use crate::document::Tag;
use crate::draw::{Drawing, Place, TOLERANCE};
use crate::gradient::{Gradient, Shape, Spread, Stop, add_stop};
use crate::keys::{ByKey, Key};
use crate::missing::Missing;
use crate::style::{Fallback, Paint, opacity};
use crate::values::{Measure, Of, Values, ViewBox, transform};
use crate::{Error, push};
use paranoid_vector::{Path, Point, Transform};

/// The most elements a gradient may take its parts from, one linking to the next.
const MAX_LINKS: usize = 32;
/// Units of work a link followed, and a stop.
const LINK_WORK: u64 = 256;

/// A paint ready to be used.
#[derive(Debug)]
pub(crate) enum Ink {
    Solid(Colour),
    Gradient(Gradient, u8),
    Pattern(Pattern, u8),
}

impl Ink {
    pub(crate) fn source(&self) -> Source<'_> {
        match self {
            Self::Solid(colour) => Source::Solid(*colour),
            Self::Gradient(gradient, opacity) => Source::Gradient(gradient, *opacity),
            Self::Pattern(pattern, opacity) => Source::Pattern(pattern, *opacity),
        }
    }
}

/// A gradient, or one it links to.
struct Link<'s> {
    element: usize,
    tag: Option<Tag>,
    given: ByKey<&'s str>,
}

impl<'s> Drawing<'s> {
    /// What `paint` comes to for the shape of `path`, or nothing to paint with.
    pub(crate) fn ink(
        &mut self,
        paint: Paint<'s>,
        opacity: f64,
        path: &Path,
        place: &Place<'s, '_>,
    ) -> Result<Option<Ink>, Error> {
        if let Paint::AroundFill | Paint::AroundStroke = paint {
            let Some(around) = place.around else { return Ok(None) };
            let own = Place {
                style: around.style,
                to_pixels: around.to_pixels,
                around: around.outer,
                ..*place
            };
            let fill = paint == Paint::AroundFill;
            let paint = if fill { around.style.fill } else { around.style.stroke };
            return self.ink(paint, opacity, around.boxed.unwrap_or(path), &own);
        }
        let paint = match paint {
            Paint::Server(id, fallback) => {
                let server = self.document.find(id);
                let tag = server.and_then(|i| self.document.elements.get(i)).map(|e| e.tag);
                match (server, tag) {
                    (
                        Some(i),
                        Some(Tag::LinearGradient | Tag::RadialGradient | Tag::SweepGradient),
                    ) => {
                        let made = self.gradient(i, opacity, path, place)?;
                        if made.is_some() {
                            return Ok(made);
                        }
                    }
                    (Some(i), Some(Tag::Pattern)) => {
                        // One that would be painted with itself is painted with nothing there.
                        if self.within.contains(&i) {
                            return Ok(None);
                        }
                        let made = self.pattern(i, opacity, path, place)?;
                        if made.is_some() {
                            return Ok(made);
                        }
                    }
                    _ => {}
                }
                match fallback {
                    Some(Fallback::Colour(colour)) => Paint::Colour(colour),
                    Some(Fallback::Current) => Paint::Current,
                    Some(Fallback::None) | None => Paint::None,
                }
            }
            Paint::None
            | Paint::Colour(_)
            | Paint::Current
            | Paint::AroundFill
            | Paint::AroundStroke => paint,
        };
        Ok(place.style.solid(paint, opacity).map(Ink::Solid))
    }

    /// A gradient and those it links to, the nearest first.
    fn links(&mut self, first: usize) -> Result<Vec<Link<'s>>, Error> {
        let mut links: Vec<Link<'s>> = Vec::new();
        let mut next = Some(first);
        while let Some(i) = next {
            self.meter.spend(LINK_WORK)?;
            let tag = self.document.elements.get(i).map(|e| e.tag);
            let gradient =
                matches!(tag, Some(Tag::LinearGradient | Tag::RadialGradient | Tag::SweepGradient));
            // (A gradient links to gradients, a pattern to patterns.)
            let first = links.first().map_or(tag, |link| link.tag);
            let alike = if gradient { first != Some(Tag::Pattern) } else { first == tag };
            if !alike
                || (!gradient && tag != Some(Tag::Pattern))
                || links.len() >= MAX_LINKS
                || links.iter().any(|link| link.element == i)
            {
                break;
            }
            let given = self.given.of(i, &mut self.meter)?;
            push(&mut links, Link { element: i, tag, given })?;
            let href = given.get(Key::Href);
            let id = href.and_then(|href| href.trim().strip_prefix('#'));
            next = id.and_then(|id| self.document.find(id));
        }
        Ok(links)
    }

    fn gradient(
        &mut self,
        element: usize,
        opacity: f64,
        path: &Path,
        place: &Place<'s, '_>,
    ) -> Result<Option<Ink>, Error> {
        let links = self.links(element)?;
        // Each part is the nearest element's that says it, of the kinds that have it.
        let tag = links.first().and_then(|link| link.tag);
        let any = |key| links.iter().find_map(|link| link.given.get(key));
        let boxed = any(Key::GradientUnits).map(str::trim) != Some("userSpaceOnUse");
        let measure = if boxed {
            Measure { width: 1.0, height: 1.0, ..place.measure() }
        } else {
            place.measure()
        };
        // (One that is wrong is passed over for the next.)
        let own = |key, of| {
            let mut alike = links.iter().filter(|link| link.tag == tag);
            alike.find_map(|link| measure.length(link.given.get(key)?.trim(), of))
        };
        let length =
            |key, of, or: &str| own(key, of).or_else(|| measure.length(or, of)).unwrap_or(0.0);
        let (shape, to_own) = if tag == Some(Tag::LinearGradient) {
            let from =
                Point::new(length(Key::X1, Of::Width, "0"), length(Key::Y1, Of::Height, "0"));
            let to =
                Point::new(length(Key::X2, Of::Width, "100%"), length(Key::Y2, Of::Height, "0"));
            // The x of its own space goes along the line, the y across it.
            let (dx, dy) = (to.x - from.x, to.y - from.y);
            (Shape::Linear, Transform::new([dx, dy, -dy, dx, from.x, from.y]))
        } else if tag == Some(Tag::SweepGradient) {
            // (Not SVG's: paranoid-font writes it for the letters of coloured fonts.)
            let (from, to) = (length(Key::X1, Of::Both, "0"), length(Key::X2, Of::Both, "1"));
            let (x, y) = (length(Key::Cx, Of::Width, "0"), length(Key::Cy, Of::Height, "0"));
            (Shape::Sweep { from, to }, Transform::translate(x, y))
        } else {
            let centre =
                Point::new(length(Key::Cx, Of::Width, "50%"), length(Key::Cy, Of::Height, "50%"));
            let r = length(Key::R, Of::Both, "50%").max(0.0);
            let fx = own(Key::Fx, Of::Width).unwrap_or(centre.x);
            let fy = own(Key::Fy, Of::Height).unwrap_or(centre.y);
            let fr = length(Key::Fr, Of::Both, "0").max(0.0);
            let focus = Point::new((fx - centre.x) / r, (fy - centre.y) / r);
            let shape = Shape::Radial { focus, radius: fr / r };
            (shape, Transform::new([r, 0.0, 0.0, r, centre.x, centre.y]))
        };
        let spread = match any(Key::SpreadMethod).map(str::trim) {
            Some("reflect") => Spread::Reflect,
            Some("repeat") => Spread::Repeat,
            _ => Spread::Pad,
        };
        let turned = links.iter().find_map(|link| {
            let text = link.given.get(Key::GradientTransform)?.trim();
            // (`none` is for styles, not for this.)
            transform(text).filter(|_| text != "none")
        });
        let turned = turned.filter(|t| t.inverse().is_some()).unwrap_or_default();
        let turned = Self::about(any(Key::TransformOrigin), &turned, &measure);
        // Inherited from the elements around it, not from those it links to.
        let mut light = None;
        let mut at = Some(element);
        while let (Some(i), None) = (at, light) {
            self.meter.spend(LINK_WORK)?;
            let said = self.given.one(i, Key::ColorInterpolation, &mut self.meter)?;
            light = said.map(str::trim);
            at = self.document.elements.get(i).and_then(|e| e.parent);
        }
        let light = light == Some("linearRGB");
        let stops = self.stops(&links)?;
        let opaque = byte(opacity);
        let Some(last) = stops.last() else { return Ok(None) };
        let solid = Colour { alpha: crate::canvas::part(last.colour.alpha, opaque), ..last.colour };
        if stops.len() == 1 || to_own.inverse().is_none() {
            // Of no length: all of it past the end.
            return Ok(Some(Ink::Solid(solid)));
        }
        let mut to_pixels = place.to_pixels;
        if boxed {
            let Some((low, high)) = self.box_of(path, &to_pixels)? else { return Ok(None) };
            to_pixels = to_pixels.after(&Transform::new([
                high.x - low.x,
                0.0,
                0.0,
                high.y - low.y,
                low.x,
                low.y,
            ]));
        }
        let to_pixels = to_pixels.after(&turned).after(&to_own);
        let gradient = Gradient::new(shape, &to_pixels, spread, &stops, light, &mut self.meter)?;
        Ok(gradient.map(|gradient| Ink::Gradient(gradient, opaque)))
    }

    /// The corners of the box around a path.
    fn box_of(
        &mut self,
        path: &Path,
        to_pixels: &Transform,
    ) -> Result<Option<(Point, Point)>, Error> {
        let tolerance = TOLERANCE / to_pixels.stretch();
        let outline = path.flatten(&Transform::IDENTITY, tolerance, &mut self.meter)?;
        Ok(outline.bounds())
    }

    /// A pattern, its tile drawn once in pixels as large as the picture's.
    fn pattern(
        &mut self,
        element: usize,
        opacity: f64,
        path: &Path,
        place: &Place<'s, '_>,
    ) -> Result<Option<Ink>, Error> {
        let links = self.links(element)?;
        let any = |key| links.iter().find_map(|link| link.given.get(key)).map(str::trim);
        let boxed = any(Key::PatternUnits) != Some("userSpaceOnUse");
        let own = any(Key::ViewBox).and_then(ViewBox::read);
        let boxed_content =
            own.is_none() && any(Key::PatternContentUnits) == Some("objectBoundingBox");
        let mut bounds = Transform::IDENTITY;
        if boxed || boxed_content {
            let found = self.box_of(path, &place.to_pixels)?;
            let Some((low, high)) = found else { return Ok(None) };
            let (width, height) = (high.x - low.x, high.y - low.y);
            if !(width > 0.0 && height > 0.0) {
                return Ok(None);
            }
            bounds = Transform::new([width, 0.0, 0.0, height, low.x, low.y]);
        }
        let measure = if boxed {
            Measure { width: 1.0, height: 1.0, ..place.measure() }
        } else {
            place.measure()
        };
        let length = |key, of| any(key).and_then(|v| measure.length(v, of)).unwrap_or(0.0);
        let mut corner = Point::new(length(Key::X, Of::Width), length(Key::Y, Of::Height));
        let mut size = (length(Key::Width, Of::Width), length(Key::Height, Of::Height));
        if boxed {
            corner = bounds.apply(corner);
            size = (size.0 * bounds.a, size.1 * bounds.d);
        }
        if !(size.0 > 0.0 && size.1 > 0.0 && size.0.is_finite() && size.1.is_finite()) {
            return Ok(None);
        }
        // The children of the first that has any.
        let mut holder = None;
        for link in &links {
            let mut child = self.document.elements.get(link.element).and_then(|e| e.first_child);
            while let (Some(i), None) = (child, holder) {
                self.meter.spend(1)?;
                let found = self.document.elements.get(i);
                child = found.and_then(|e| e.next);
                holder = found.filter(|e| e.tag != Tag::Characters).map(|_| link.element);
            }
        }
        let Some(holder) = holder else { return Ok(None) };
        let turned = links.iter().find_map(|link| {
            let text = link.given.get(Key::PatternTransform)?.trim();
            // (`none` is for styles, not for this.)
            transform(text).filter(|_| text != "none")
        });
        let turned = turned.filter(|t| t.inverse().is_some()).unwrap_or_default();
        let mut origin = Self::origin(any(Key::TransformOrigin), &measure);
        if boxed && any(Key::TransformOrigin).is_some() {
            origin = bounds.apply(origin);
        }
        let to_pixels = place
            .to_pixels
            .after(&Transform::translate(origin.x, origin.y))
            .after(&turned)
            .after(&Transform::translate(-origin.x, -origin.y));
        if self.layers.len() > self.limits.max_layers || self.within.len() >= self.limits.max_depth
        {
            self.missing.add(Missing::LIMITED);
            return Ok(None);
        }
        // The tile in whole pixels, no more than twice the picture each way; also of a pattern within another.
        let pixels = |long: f64, scale: f64, most: usize| {
            let most = most.saturating_mul(2);
            let want = (long * scale).round().max(1.0);
            let own = crate::effects::whole(want, most.max(1));
            (own, want > f64::from(u32::try_from(most).unwrap_or(u32::MAX)))
        };
        let (across, wide) = pixels(size.0, to_pixels.a.hypot(to_pixels.b), self.picture.0);
        let (down, high) = pixels(size.1, to_pixels.c.hypot(to_pixels.d), self.picture.1);
        // (Larger, it is drawn coarser than it should be.)
        self.missing.add(Missing::LIMITED.when(wide || high));
        let count = |v: usize| f64::from(u32::try_from(v).unwrap_or(u32::MAX));
        let to_tile = Transform::scale(count(across) / size.0, count(down) / size.1);
        // (What is in it is placed from the tile's corner.)
        let mut content = to_tile;
        let mut inner = Place { clip: None, size: (None, None), ..*place };
        if let Some(own) = own {
            let fit = own.fit(size.0, size.1, any(Key::PreserveAspectRatio));
            content = to_tile.after(&fit);
            inner.view = (own.width, own.height);
        } else if boxed_content {
            content = content.after(&Transform::scale(bounds.a, bounds.d));
        }
        let origin = Transform::translate(corner.x, corner.y);
        let Some(to_own) = to_tile.inverse() else { return Ok(None) };
        let Some(back) = to_pixels.after(&origin).after(&to_own).inverse() else { return Ok(None) };
        inner.to_pixels = content;
        inner.style = self.style_of(holder, place.view)?;
        inner.depth = place.depth.saturating_add(1);
        push(&mut self.within, element)?;
        let around = self.measured.take();
        let tile = self.on_frame((across, down), |this| this.children(holder, &inner));
        self.measured = around;
        self.within.pop();
        Ok(Some(Ink::Pattern(
            Pattern { tile: tile?, back, wraps: true, sharp: false },
            byte(opacity),
        )))
    }

    /// The stops of the first gradient of `links` that has any.
    fn stops(&mut self, links: &[Link<'_>]) -> Result<Vec<Stop>, Error> {
        let mut stops = Vec::new();
        for link in links {
            let mut child = self.document.elements.get(link.element).and_then(|e| e.first_child);
            while let Some(i) = child {
                self.meter.spend(LINK_WORK)?;
                let Some(element) = self.document.elements.get(i) else { break };
                child = element.next;
                if element.tag != Tag::Stop {
                    continue;
                }
                let stop = self.stop(i)?;
                add_stop(&mut stops, stop)?;
            }
            if !stops.is_empty() {
                break;
            }
        }
        Ok(stops)
    }

    fn stop(&mut self, i: usize) -> Result<Stop, Error> {
        let given = self.given.of(i, &mut self.meter)?;
        let offset = given.get(Key::Offset).and_then(opacity).unwrap_or(0.0);
        let colour = self.said_colour(i, Key::StopColor, Key::StopOpacity, Colour::BLACK)?;
        Ok(Stop { offset, colour })
    }

    /// The colour an element says by one property, with the opacity it says by another. Neither is
    /// inherited, unless it says so: then it is what the element around says.
    pub(crate) fn said_colour(
        &mut self,
        i: usize,
        said: Key,
        faintly: Key,
        or: Colour,
    ) -> Result<Colour, Error> {
        let mut text = self.given.one(i, said, &mut self.meter)?.map(str::trim);
        let mut at = Some(i);
        while text == Some("inherit") {
            self.meter.spend(LINK_WORK)?;
            at = at.and_then(|i| self.document.elements.get(i)?.parent);
            text = None;
            if let Some(i) = at {
                text = self.given.one(i, said, &mut self.meter)?.map(str::trim);
            }
        }
        let own = match text {
            Some(v) if v.eq_ignore_ascii_case("currentColor") => self.current(at.unwrap_or(i))?,
            Some(v) => colour(&mut Values::new(v)).unwrap_or(or),
            None => or,
        };
        let mut faint = self.given.one(i, faintly, &mut self.meter)?.map(str::trim);
        if faint == Some("inherit") {
            let around = self.document.elements.get(i).and_then(|e| e.parent);
            faint = None;
            if let Some(i) = around {
                faint = self.given.one(i, faintly, &mut self.meter)?.map(str::trim);
            }
        }
        let alpha = f64::from(own.alpha) / 255.0 * faint.and_then(opacity).unwrap_or(1.0);
        Ok(Colour { alpha: byte(alpha), ..own })
    }

    /// `color` where an element stands: its own, or the nearest around it.
    fn current(&mut self, element: usize) -> Result<Colour, Error> {
        let mut at = Some(element);
        while let Some(i) = at {
            self.meter.spend(LINK_WORK)?;
            let given = self.given.one(i, Key::Color, &mut self.meter)?;
            if let Some(found) = given.and_then(|v| colour(&mut Values::new(v))) {
                return Ok(found);
            }
            at = self.document.elements.get(i).and_then(|e| e.parent);
        }
        Ok(Colour::BLACK)
    }
}
