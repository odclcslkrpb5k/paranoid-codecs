//! What a fill or stroke is painted with: a colour, or what an element elsewhere says.

use crate::canvas::Source;
use crate::colour::{Colour, byte, colour};
use crate::document::Tag;
use crate::draw::{Drawing, Place, TOLERANCE};
use crate::gradient::{Gradient, Shape, Spread, Stop, add_stop};
use crate::keys::{ByKey, Key};
use crate::style::{Fallback, Paint, opacity};
use crate::values::{Measure, Of, Values, transform};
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
}

impl Ink {
    pub(crate) fn source(&self) -> Source<'_> {
        match self {
            Self::Solid(colour) => Source::Solid(*colour),
            Self::Gradient(gradient, opacity) => Source::Gradient(gradient, *opacity),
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
        let paint = match paint {
            Paint::Server(id, fallback) => {
                let server = self.document.find(id);
                let tag = server.and_then(|i| self.document.elements.get(i)).map(|e| e.tag);
                match (server, tag) {
                    (Some(i), Some(Tag::LinearGradient | Tag::RadialGradient)) => {
                        let made = self.gradient(i, opacity, path, place)?;
                        if made.is_some() {
                            return Ok(made);
                        }
                    }
                    (_, Some(Tag::Pattern)) => {
                        // Not drawn yet.
                        self.complete = false;
                    }
                    _ => {}
                }
                match fallback {
                    Some(Fallback::Colour(colour)) => Paint::Colour(colour),
                    Some(Fallback::Current) => Paint::Current,
                    Some(Fallback::None) | None => Paint::None,
                }
            }
            Paint::None | Paint::Colour(_) | Paint::Current => paint,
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
            let gradient = matches!(tag, Some(Tag::LinearGradient | Tag::RadialGradient));
            if !gradient || links.len() >= MAX_LINKS || links.iter().any(|link| link.element == i) {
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
            let tolerance = TOLERANCE / to_pixels.stretch();
            let outline = path.flatten(&Transform::IDENTITY, tolerance, &mut self.meter)?;
            let Some((low, high)) = outline.bounds() else { return Ok(None) };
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
