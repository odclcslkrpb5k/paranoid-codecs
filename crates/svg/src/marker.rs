//! Markers: small drawings put on the corners of a shape (SVG 2, 13.7).

use crate::apart::frame;
use crate::document::Tag;
use crate::draw::{Drawing, Place, TOLERANCE};
use crate::keys::Key;
use crate::missing::Missing;
use crate::style::url;
use crate::values::{Of, Values, ViewBox};
use crate::{Error, push};
use paranoid_vector::{Path, Point, Rule, Segment, Transform};

/// Units of work a corner.
const CORNER_WORK: u64 = 64;

/// A corner of a path, and the ways it is come to and left by, as angles.
#[derive(Debug, Clone, Copy)]
struct Corner {
    at: Point,
    /// The segments that end and begin here, and those of its subpath, by number.
    before: Option<usize>,
    after: Option<usize>,
    part: usize,
}

/// A segment's ways at its beginning and end; none when it goes nowhere.
#[derive(Debug, Clone, Copy)]
struct Way {
    part: usize,
    ways: Option<(f64, f64)>,
}

/// How a marker is turned.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Turn {
    By(f64),
    Along,
    /// As `Along`, but the other way about on the first corner.
    Away,
}

fn way(from: Point, to: Point) -> Option<f64> {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    (dx.hypot(dy) > 1e-9).then(|| dy.atan2(dx))
}

/// An angle as CSS writes them, in degrees.
pub(crate) fn angle(text: &str) -> Option<f64> {
    let mut values = Values::new(text.trim());
    let v = values.number()?;
    let by = match values.word() {
        "" | "deg" => 1.0,
        "grad" => 0.9,
        "rad" => 1.0f64.to_degrees(),
        "turn" => 360.0,
        _ => return None,
    };
    values.is_done().then_some(v * by)
}

/// Half way between two ways, on the side they are nearer to each other.
fn between(a: f64, b: f64) -> f64 {
    let half = f64::midpoint(a, b);
    if (a - b).abs() > std::f64::consts::PI { half + std::f64::consts::PI } else { half }
}

/// A path's corners in order, and its segments' ways.
struct Corners {
    corners: Vec<Corner>,
    ways: Vec<Way>,
}

impl Corners {
    fn new(path: &Path) -> Result<Self, Error> {
        let mut this = Self { corners: Vec::new(), ways: Vec::new() };
        let (mut at, mut start) = (Point::default(), Point::default());
        let mut part = 0usize;
        for &segment in path.segments() {
            let (to, ways) = match segment {
                Segment::Move(p) => {
                    part = part.saturating_add(1);
                    (at, start) = (p, p);
                    push(&mut this.corners, Corner { at, before: None, after: None, part })?;
                    continue;
                }
                Segment::Line(p) => (p, way(at, p).map(|way| (way, way))),
                Segment::Close => (start, way(at, start).map(|way| (way, way))),
                Segment::Cubic(a, b, p) => {
                    let first = way(at, a).or_else(|| way(at, b)).or_else(|| way(at, p));
                    let last = way(b, p).or_else(|| way(a, p)).or_else(|| way(at, p));
                    (p, first.zip(last))
                }
            };
            let number = this.ways.len();
            // (One that goes nowhere after a close is left out of what is joined.)
            if let Some(corner) = this.corners.last_mut()
                && (corner.after.is_none() || ways.is_some())
            {
                corner.after = Some(number);
            }
            push(&mut this.ways, Way { part, ways })?;
            at = to;
            let corner = Corner { at, before: Some(number), after: None, part };
            push(&mut this.corners, corner)?;
            if segment == Segment::Close {
                this.join(part, number);
            }
        }
        Ok(this)
    }

    /// Joins the ends of a closed subpath, whose last segment is `last`.
    fn join(&mut self, part: usize, last: usize) {
        // (What follows a close without a move is of the same subpath, and joined already.)
        let first = self.ways.partition_point(|way| way.part < part);
        if let Some(corner) = self.corners.last_mut() {
            corner.after = Some(first);
        }
        let begins = self.corners.partition_point(|corner| corner.part < part);
        if let Some(corner) = self.corners.get_mut(begins)
            && corner.before.is_none()
        {
            corner.before = Some(last);
        }
    }

    /// The way of the segment numbered `i`, or of the nearest of its subpath that goes anywhere:
    /// first on one side of it, then on the other. `steps` counts those looked at.
    fn way(&self, i: usize, back: bool, steps: &mut u64) -> Option<f64> {
        let part = self.ways.get(i)?.part;
        let mut look = |forth: bool| {
            let mut at = Some(i);
            while let Some(way) = at.and_then(|i| self.ways.get(i)).filter(|w| w.part == part) {
                *steps = steps.saturating_add(1);
                if way.ways.is_some() {
                    return way.ways.map(|ways| (ways, forth));
                }
                at = at.and_then(|i| if forth { i.checked_add(1) } else { i.checked_sub(1) });
            }
            None
        };
        let ((first, last), forth) = look(!back).or_else(|| look(back))?;
        Some(if forth { first } else { last })
    }

    /// The way a marker on a corner lies, in degrees.
    fn turned(&self, corner: &Corner, steps: &mut u64) -> f64 {
        let come = corner.before.and_then(|i| {
            // (The end of the segment itself, if it goes anywhere.)
            let own = self.ways.get(i).and_then(|way| way.ways).map(|ways| ways.1);
            own.or_else(|| self.way(i, true, steps))
        });
        let go = corner.after.and_then(|i| self.way(i, false, steps));
        match (come, go) {
            (Some(come), Some(go)) => between(come, go).to_degrees(),
            (one, other) => one.or(other).unwrap_or(0.0).to_degrees(),
        }
    }
}

impl<'s> Drawing<'s> {
    /// Draws the markers of a shape on its corners.
    pub(crate) fn markers(&mut self, path: &Path, place: &Place<'s, '_>) -> Result<(), Error> {
        let mut named = [None; 3];
        for (slot, text) in named.iter_mut().zip(place.style.markers) {
            let id = text.and_then(|text| url(&mut Values::new(text)));
            let found = id.and_then(|id| self.document.find(id));
            *slot = found
                .filter(|&i| self.document.elements.get(i).is_some_and(|e| e.tag == Tag::Marker));
        }
        if named.iter().all(Option::is_none) {
            return Ok(());
        }
        let length = u64::try_from(path.segments().len()).unwrap_or(u64::MAX);
        self.meter.spend(length.saturating_mul(CORNER_WORK))?;
        let corners = Corners::new(path)?;
        let last = corners.corners.len().saturating_sub(1);
        let [start, middle, end] = named;
        if let (Some(marker), Some(corner)) = (start, corners.corners.first()) {
            self.marker(marker, &corners, std::slice::from_ref(corner), true, place)?;
        }
        if let (Some(marker), Some(all)) = (middle, corners.corners.get(1..last)) {
            self.marker(marker, &corners, all, false, place)?;
        }
        if let (Some(marker), Some(corner)) = (end, corners.corners.last()) {
            self.marker(marker, &corners, std::slice::from_ref(corner), false, place)?;
        }
        Ok(())
    }

    /// Draws one marker on some corners.
    fn marker(
        &mut self,
        marker: usize,
        corners: &Corners,
        all: &[Corner],
        first: bool,
        place: &Place<'s, '_>,
    ) -> Result<(), Error> {
        // One that leads back to itself is passed over there.
        if self.within.contains(&marker) {
            return Ok(());
        }
        if self.within.len() >= self.limits.max_depth || place.depth >= self.limits.max_depth {
            self.missing.add(Missing::LIMITED);
            return Ok(());
        }
        let given = self.given.of(marker, &mut self.meter)?;
        let measure = place.measure();
        let length = |key, of, or: f64| {
            given.get(key).and_then(|v| measure.length(v.trim(), of)).unwrap_or(or)
        };
        let width = length(Key::MarkerWidth, Of::Width, 3.0);
        let height = length(Key::MarkerHeight, Of::Height, 3.0);
        let own = given.get(Key::ViewBox).map(ViewBox::read);
        if !(width > 0.0 && height > 0.0) || matches!(own, Some(None)) {
            return Ok(());
        }
        let own = own.flatten();
        let fit = own.map_or(Transform::IDENTITY, |own| {
            own.fit(width, height, given.get(Key::PreserveAspectRatio))
        });
        let by = if given.get(Key::MarkerUnits).map(str::trim) == Some("userSpaceOnUse") {
            1.0
        } else {
            place.style.stroke_width
        };
        let turn = match given.get(Key::Orient).map(str::trim) {
            Some("auto") => Turn::Along,
            Some("auto-start-reverse") => Turn::Away,
            other => Turn::By(other.and_then(angle).unwrap_or(0.0)),
        };
        let refer =
            Point::new(length(Key::RefX, Of::Width, 0.0), length(Key::RefY, Of::Height, 0.0));
        let refer = fit.apply(refer);
        // (Inherited it is that of the element around, which by itself cuts nothing off.)
        let mut overflow = given.get(Key::Overflow).map(str::trim);
        let mut at = Some(marker);
        while let (Some("inherit"), Some(i)) = (overflow, at) {
            self.meter.spend(CORNER_WORK)?;
            at = self.document.elements.get(i).and_then(|e| e.parent);
            let around = match at {
                Some(i) => self.given.one(i, Key::Overflow, &mut self.meter)?,
                None => None,
            };
            overflow = around.map(str::trim).or(Some("visible"));
        }
        let shown = matches!(overflow, Some("visible" | "auto"));
        let mut inner = *place;
        inner.style = self.style_of(marker, place.view)?;
        inner.depth = place.depth.saturating_add(1);
        inner.size = (None, None);
        if let Some(own) = own {
            inner.view = (own.width, own.height);
        }
        push(&mut self.within, marker)?;
        let mut result = Ok(());
        for corner in all {
            let mut steps = 0;
            let degrees = match turn {
                Turn::By(degrees) => degrees,
                Turn::Along => corners.turned(corner, &mut steps),
                Turn::Away => {
                    let own = corners.turned(corner, &mut steps);
                    if first { own + 180.0 } else { own }
                }
            };
            result = self
                .meter
                .spend(CORNER_WORK.saturating_add(steps.saturating_mul(4)))
                .map_err(Error::from);
            if result.is_err() {
                break;
            }
            let at = place
                .to_pixels
                .after(&Transform::translate(corner.at.x, corner.at.y))
                .after(&Transform::rotate(degrees))
                .after(&Transform::scale(by, by))
                .after(&Transform::translate(-refer.x, -refer.y));
            if at.inverse().is_none() {
                continue;
            }
            inner.to_pixels = at.after(&fit);
            result = if shown {
                self.children(marker, &inner)
            } else {
                self.within_frame((width, height), &at, &inner, marker)
            };
            if result.is_err() {
                break;
            }
        }
        self.within.pop();
        result
    }

    /// Draws an element's children, and nothing outside a frame at `at`.
    pub(crate) fn within_frame(
        &mut self,
        size: (f64, f64),
        at: &Transform,
        place: &Place<'s, '_>,
        element: usize,
    ) -> Result<(), Error> {
        let outline = frame(size)?.flatten(at, TOLERANCE, &mut self.meter)?;
        let Some(mut mask) = self.open(&outline, Rule::NonZero)? else { return Ok(()) };
        if let Some(around) = place.clip {
            mask.narrow(around, &mut self.meter)?;
        }
        self.children(element, &Place { clip: Some(&mask), ..*place })
    }
}
