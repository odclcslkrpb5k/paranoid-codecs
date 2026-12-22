//! Paths as a drawing gives them: lines and curves.

use crate::geometry::Point;
use crate::outline::Outline;
use crate::{Error, Meter, Transform, push};
use std::f64::consts::{FRAC_PI_2, TAU};

/// The most lines a curve is made of.
const MAX_LINES: f64 = 1024.0;
/// Units of work a point made.
pub(crate) const POINT_WORK: u64 = 24;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Segment {
    Move(Point),
    Line(Point),
    Cubic(Point, Point, Point),
    Close,
}

/// Subpaths of lines and cubic curves. One that does not begin with a move begins where the last
/// one did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Path {
    segments: Vec<Segment>,
    start: Point,
    last: Point,
}

impl Path {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    /// Where the next segment begins.
    #[must_use]
    pub fn last(&self) -> Point {
        self.last
    }

    /// # Errors
    /// [`Error::OutOfMemory`], as for every segment.
    pub fn move_to(&mut self, p: Point) -> Result<(), Error> {
        (self.start, self.last) = (p, p);
        push(&mut self.segments, Segment::Move(p))
    }

    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn line_to(&mut self, p: Point) -> Result<(), Error> {
        self.last = p;
        push(&mut self.segments, Segment::Line(p))
    }

    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn cubic_to(&mut self, a: Point, b: Point, p: Point) -> Result<(), Error> {
        self.last = p;
        push(&mut self.segments, Segment::Cubic(a, b, p))
    }

    /// A quadratic curve, as the cubic it is.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn quad_to(&mut self, a: Point, p: Point) -> Result<(), Error> {
        let third = 2.0 / 3.0;
        self.cubic_to(self.last.toward(a, third), p.toward(a, third), p)
    }

    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn close(&mut self) -> Result<(), Error> {
        self.last = self.start;
        push(&mut self.segments, Segment::Close)
    }

    /// An arc of an ellipse of radii `rx` and `ry` turned by `turned` degrees, to `p`: the longer way
    /// round if `large`, clockwise (with y down) if `sweep`. As SVG has it (2, appendix B.2): radii too
    /// small are made to reach, and without any it is a line.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn arc_to(
        &mut self,
        (rx, ry): (f64, f64),
        turned: f64,
        large: bool,
        sweep: bool,
        p: Point,
    ) -> Result<(), Error> {
        let from = self.last;
        let (rx, ry) = (rx.abs(), ry.abs());
        if from == p {
            return Ok(());
        }
        let turn = Transform::rotate(turned);
        let back = Transform::rotate(-turned);
        // Halfway between the ends, in the ellipse's own directions.
        let half = back.apply(from.minus(p).times(0.5));
        let reach = (half.x / rx).powi(2) + (half.y / ry).powi(2);
        if !(rx > 0.0 && ry > 0.0 && reach.is_finite()) {
            return self.line_to(p);
        }
        let grown = reach.sqrt().max(1.0);
        let (rx, ry) = (rx * grown, ry * grown);
        let reach = reach.min(1.0);
        let side = if large == sweep { -1.0 } else { 1.0 };
        let away = side * ((1.0 - reach) / reach).max(0.0).sqrt();
        let centre = Point::new(away * rx * half.y / ry, -away * ry * half.x / rx);
        // On the unit circle, from its centre.
        let on = |v: Point| Point::new((v.x - centre.x) / rx, (v.y - centre.y) / ry);
        let (begin, end) = (on(half), on(half.times(-1.0)));
        let first = begin.y.atan2(begin.x);
        let mut angle = begin.cross(end).atan2(begin.dot(end));
        if sweep && angle < 0.0 {
            angle += TAU;
        } else if !sweep && angle > 0.0 {
            angle -= TAU;
        }
        let middle = from.toward(p, 0.5).plus(turn.apply(centre));
        let place = |v: Point| turn.apply(Point::new(v.x * rx, v.y * ry)).plus(middle);
        // A curve for each quarter, or less.
        let parts = (angle.abs() / FRAC_PI_2 - 1e-9).ceil().clamp(1.0, 4.0);
        let step = angle / parts;
        let handle = 4.0 / 3.0 * (step / 4.0).tan();
        let mut at = 0.0;
        while at < parts {
            let (s0, c0) = (first + step * at).sin_cos();
            at += 1.0;
            let (s1, c1) = (first + step * at).sin_cos();
            let a = place(Point::new(c0 - handle * s0, s0 + handle * c0));
            let b = place(Point::new(c1 + handle * s1, s1 - handle * c1));
            self.cubic_to(a, b, if at < parts { place(Point::new(c1, s1)) } else { p })?;
        }
        Ok(())
    }

    /// The path in straight lines, transformed by `transform`; no farther from the curves than
    /// `tolerance`, there.
    ///
    /// # Errors
    /// [`Error::WorkLimit`], [`Error::OutOfMemory`].
    pub fn flatten(
        &self,
        transform: &Transform,
        tolerance: f64,
        meter: &mut Meter,
    ) -> Result<Outline, Error> {
        let mut out = Outline::default();
        let (mut start, mut last) = (Point::default(), Point::default());
        let mut open = false;
        for &segment in &self.segments {
            meter.spend(POINT_WORK)?;
            if !matches!(segment, Segment::Move(_) | Segment::Close) && !open {
                out.push(start)?;
                (last, open) = (start, true);
            }
            match segment {
                Segment::Move(p) => {
                    if open {
                        out.end(false)?;
                    }
                    start = transform.apply(p).tamed();
                    last = start;
                    out.push(start)?;
                    open = true;
                }
                Segment::Line(p) => {
                    last = transform.apply(p).tamed();
                    out.push(last)?;
                }
                Segment::Cubic(a, b, p) => {
                    let [a, b, p] = [a, b, p].map(|p| transform.apply(p).tamed());
                    // How far the curve bends from its chord bounds how many lines it needs.
                    let bend =
                        |a: Point, b: Point, c: Point| a.minus(b.times(2.0)).plus(c).length();
                    let most = bend(last, a, b).max(bend(a, b, p));
                    let lines = (0.75 * most / tolerance).sqrt().ceil().clamp(1.0, MAX_LINES);
                    let mut at = 1.0;
                    while at < lines {
                        meter.spend(POINT_WORK)?;
                        out.push(on_curve([last, a, b, p], at / lines))?;
                        at += 1.0;
                    }
                    out.push(p)?;
                    last = p;
                }
                Segment::Close => {
                    if open {
                        out.end(true)?;
                    }
                    last = start;
                    open = false;
                }
            }
        }
        if open {
            out.end(false)?;
        }
        Ok(out)
    }
}

fn on_curve([p0, p1, p2, p3]: [Point; 4], t: f64) -> Point {
    let (a, b, c) = (p0.toward(p1, t), p1.toward(p2, t), p2.toward(p3, t));
    a.toward(b, t).toward(b.toward(c, t), t)
}
