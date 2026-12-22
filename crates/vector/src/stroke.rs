//! Strokes: the outline of a line drawn with a pen.

use crate::path::POINT_WORK;
use crate::{Error, Meter, Outline, Point};
use std::f64::consts::PI;

/// The most lines half a circle is made of.
const MAX_STEPS: f64 = 256.0;

/// How a line that is not closed ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cap {
    #[default]
    Butt,
    Round,
    Square,
}

/// How two lines meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Join {
    #[default]
    Miter,
    /// A miter that is cut off square where it reaches the limit, not at the corner.
    MiterClip,
    Round,
    Bevel,
}

/// A pen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stroke {
    pub width: f64,
    pub cap: Cap,
    pub join: Join,
    /// How far a miter may reach, in widths; one past it is a bevel.
    pub miter_limit: f64,
}

impl Default for Stroke {
    fn default() -> Self {
        Self { width: 1.0, cap: Cap::Butt, join: Join::Miter, miter_limit: 4.0 }
    }
}

struct Pen<'m> {
    stroke: Stroke,
    half: f64,
    /// The angle one line of a round join or cap turns by.
    step: f64,
    out: Outline,
    meter: &'m mut Meter,
}

impl Outline {
    /// The outline of this one drawn with a pen, to be filled by [`crate::Rule::NonZero`]. Round
    /// joins and caps are no farther than `tolerance` from circles. Empty for a pen without a width.
    ///
    /// # Errors
    /// [`Error::WorkLimit`], [`Error::OutOfMemory`].
    pub fn stroked(
        &self,
        stroke: &Stroke,
        tolerance: f64,
        meter: &mut Meter,
    ) -> Result<Self, Error> {
        let half = stroke.width / 2.0;
        if !(half.is_finite() && half > 0.0) {
            return Ok(Self::default());
        }
        let step = 2.0 * (1.0 - (tolerance / half).min(1.0)).acos();
        let step = step.max(PI / MAX_STEPS);
        let mut pen = Pen { stroke: *stroke, half, step, out: Self::default(), meter };
        let mut points = Vec::new();
        for (contour, closed) in self.contours() {
            pen.meter.spend_each(contour.len(), POINT_WORK)?;
            points.clear();
            points.try_reserve(contour.len()).map_err(|_e| Error::OutOfMemory)?;
            for &p in contour {
                // Points that are one have no direction between them.
                if points.last() != Some(&p) {
                    points.push(p);
                }
            }
            if closed && points.len() > 1 && points.first() == points.last() {
                points.pop();
            }
            pen.contour(&points, closed)?;
        }
        Ok(pen.out)
    }
}

/// The direction from one point to the next, of length 1. (They are not the same.)
fn direction(from: Point, to: Point) -> Point {
    let way = to.minus(from);
    way.times(1.0 / way.length())
}

/// `direction` turned a quarter: to the side the outline goes along.
fn beside(direction: Point) -> Point {
    Point::new(direction.y, -direction.x)
}

impl Pen<'_> {
    fn push(&mut self, p: Point) -> Result<(), Error> {
        self.meter.spend(POINT_WORK)?;
        self.out.push(p)
    }

    fn contour(&mut self, points: &[Point], closed: bool) -> Result<(), Error> {
        let (Some(&first), Some(&last)) = (points.first(), points.last()) else { return Ok(()) };
        if points.len() == 1 {
            return self.dot(first);
        }
        if closed {
            self.side(points.iter().copied().cycle().take(points.len().saturating_add(2)), true)?;
            self.out.end(true)?;
            if points.len() == 2 {
                // There and back: one side is both.
                return Ok(());
            }
            let back = points.iter().rev().copied().cycle().take(points.len().saturating_add(2));
            self.side(back, true)?;
            return self.out.end(true);
        }
        self.side(points.iter().copied(), false)?;
        if let Some(&before) = points.iter().rev().nth(1) {
            self.cap(last, direction(before, last))?;
        }
        self.side(points.iter().rev().copied(), false)?;
        if let Some(&after) = points.get(1) {
            self.cap(first, direction(after, first))?;
        }
        self.out.end(true)
    }

    /// One side of the lines through `points`, with its joins; around a closed contour, whose first
    /// two points come again at the end, only joins.
    fn side(&mut self, mut points: impl Iterator<Item = Point>, around: bool) -> Result<(), Error> {
        let (Some(first), Some(mut at)) = (points.next(), points.next()) else { return Ok(()) };
        let mut along = direction(first, at);
        if !around {
            self.push(first.plus(beside(along).times(self.half)))?;
        }
        for next in points {
            let on = direction(at, next);
            self.join(at, along, on)?;
            (at, along) = (next, on);
        }
        if !around {
            self.push(at.plus(beside(along).times(self.half)))?;
        }
        Ok(())
    }

    /// The corner at `p`, from direction `u` to `v`, on the outline's side.
    fn join(&mut self, p: Point, u: Point, v: Point) -> Result<(), Error> {
        let (from, to) = (beside(u).times(self.half), beside(v).times(self.half));
        let (cross, dot) = (u.cross(v), u.dot(v));
        if dot > 0.0 && cross.abs() < 1e-9 {
            return self.push(p.plus(to));
        }
        self.push(p.plus(from))?;
        if cross < 0.0 {
            // The inner side: by way of the corner itself, so that the outline covers all it should
            // however short the lines are.
            self.push(p)?;
        } else if self.stroke.join == Join::Round {
            self.arc(p, from, cross.abs().atan2(dot))?;
        } else if matches!(self.stroke.join, Join::Miter | Join::MiterClip) {
            // The miter's length over the width is 1 / sin of half the angle between the lines.
            let (reach, limit) = ((2.0 / (1.0 + dot)).sqrt(), self.stroke.miter_limit);
            let tip = from.plus(to).times(1.0 / (1.0 + dot));
            if reach <= limit {
                self.push(p.plus(tip))?;
            } else if self.stroke.join == Join::MiterClip {
                // How far along the miter's sides the limit is; those of a line going straight back
                // never meet.
                let part = (limit - 1.0 / reach) / (reach - 1.0 / reach);
                let along = |side: Point, way: Point| {
                    if reach.is_finite() { side.toward(tip, part) } else { side.plus(way) }
                };
                if part > 0.0 || !reach.is_finite() {
                    let way = u.times(limit * self.half);
                    self.push(p.plus(along(from, way)))?;
                    self.push(p.plus(along(to, way)))?;
                }
            }
        }
        self.push(p.plus(to))
    }

    /// The end at `p` of a line that came in direction `u`; both sides' last points are the caller's.
    fn cap(&mut self, p: Point, u: Point) -> Result<(), Error> {
        let from = beside(u).times(self.half);
        match self.stroke.cap {
            Cap::Butt => Ok(()),
            Cap::Round => self.arc(p, from, PI),
            Cap::Square => {
                let on = u.times(self.half);
                self.push(p.plus(from).plus(on))?;
                self.push(p.minus(from).plus(on))
            }
        }
    }

    /// Points between, on the circle around `p`, from `p + from` on by `angle`.
    fn arc(&mut self, p: Point, from: Point, angle: f64) -> Result<(), Error> {
        let steps = (angle / self.step).ceil().clamp(1.0, MAX_STEPS);
        let mut at = 1.0;
        while at < steps {
            let (sin, cos) = (angle * at / steps).sin_cos();
            let turned = Point::new(from.x * cos - from.y * sin, from.x * sin + from.y * cos);
            self.push(p.plus(turned))?;
            at += 1.0;
        }
        Ok(())
    }

    /// A line of no length: what its caps make of it (SVG 2, 13.5.4).
    fn dot(&mut self, p: Point) -> Result<(), Error> {
        let right = Point::new(1.0, 0.0);
        if self.stroke.cap == Cap::Butt {
            return Ok(());
        }
        for u in [right, right.times(-1.0)] {
            let from = beside(u).times(self.half);
            self.push(p.plus(from))?;
            self.cap(p, u)?;
            self.push(p.minus(from))?;
        }
        self.out.end(true)
    }
}
