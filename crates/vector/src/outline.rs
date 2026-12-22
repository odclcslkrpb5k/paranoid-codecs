//! Straight lines in contours: what curves become, and what is filled.

use crate::path::POINT_WORK;
use crate::{Error, Meter, Point, Transform, push};

/// Contours of straight lines.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outline {
    points: Vec<Point>,
    /// Where each contour ends among the points, and whether it is closed.
    ends: Vec<(usize, bool)>,
}

impl Outline {
    pub(crate) fn push(&mut self, p: Point) -> Result<(), Error> {
        push(&mut self.points, p)
    }

    /// Ends the contour of the points pushed since the last end, if there are any.
    pub(crate) fn end(&mut self, closed: bool) -> Result<(), Error> {
        let len = self.points.len();
        if self.ends.last().map_or(0, |end| end.0) == len {
            return Ok(());
        }
        push(&mut self.ends, (len, closed))
    }

    /// Each contour's points, and whether it is closed.
    pub fn contours(&self) -> impl Iterator<Item = (&[Point], bool)> {
        let mut from = 0;
        self.ends.iter().map(move |&(to, closed)| {
            let points = self.points.get(from..to).unwrap_or_default();
            from = to;
            (points, closed)
        })
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// The least and greatest corner of all points; `None` without any.
    #[must_use]
    pub fn bounds(&self) -> Option<(Point, Point)> {
        let first = *self.points.first()?;
        Some(self.points.iter().fold((first, first), |(low, high), p| {
            (
                Point::new(low.x.min(p.x), low.y.min(p.y)),
                Point::new(high.x.max(p.x), high.y.max(p.y)),
            )
        }))
    }

    /// How long all contours are together, each closed one all the way round.
    #[must_use]
    pub fn length(&self) -> f64 {
        let contour = |(points, closed): (&[Point], bool)| -> f64 {
            let ends = points.first().filter(|_| closed).zip(points.last());
            let last = ends.map_or(0.0, |(first, last)| first.minus(*last).length());
            points.windows(2).fold(last, |sum, line| match line {
                [a, b] => sum + b.minus(*a).length(),
                _ => sum,
            })
        };
        self.contours().map(contour).sum()
    }

    pub fn transform(&mut self, by: &Transform) {
        for p in &mut self.points {
            *p = by.apply(*p).tamed();
        }
    }

    /// The outline cut into dashes: the `pattern`'s lengths are drawn and left out by turns, beginning
    /// `offset` into it. As it is when the pattern has no length, or one that is no number.
    ///
    /// # Errors
    /// [`Error::WorkLimit`], [`Error::OutOfMemory`].
    pub fn dashed(self, pattern: &[f64], offset: f64, meter: &mut Meter) -> Result<Self, Error> {
        let whole: f64 = pattern.iter().sum();
        let good = whole.is_finite() && whole > 0.0 && pattern.iter().all(|&dash| dash >= 0.0);
        if !good {
            return Ok(self);
        }
        // An odd pattern is one twice as long.
        let turns = if pattern.len() % 2 == 1 { 2 } else { 1 };
        let dashes = || std::iter::repeat_n(pattern, turns).flatten().copied();
        let around = whole * if turns == 2 { 2.0 } else { 1.0 };
        let mut into = if offset.is_finite() { offset.rem_euclid(around) } else { 0.0 };
        meter.spend_each(pattern.len(), 2)?;
        let (mut drawn, mut skipped) = (true, 0usize);
        for dash in dashes() {
            // (One without length is a dot, if it is just here.)
            if into < dash || (into <= 0.0 && dash <= 0.0) {
                break;
            }
            into -= dash;
            drawn = !drawn;
            skipped = skipped.saturating_add(1);
        }
        let mut out = Self::default();
        for (points, closed) in self.contours() {
            let mut lengths = dashes().cycle().skip(skipped);
            let mut left = lengths.next().unwrap_or(around) - into;
            let mut on = drawn;
            let Some(&first) = points.first() else { continue };
            let mut last = first;
            if on {
                out.push(first)?;
            }
            for &p in points.iter().skip(1).chain(closed.then_some(&first)) {
                meter.spend(POINT_WORK)?;
                let mut length = p.minus(last).length();
                while left < length {
                    meter.spend(POINT_WORK)?;
                    last = last.toward(p, left / length);
                    length -= left;
                    out.push(last)?;
                    if on {
                        out.end(false)?;
                    }
                    on = !on;
                    left = lengths.next().unwrap_or(around);
                }
                left -= length;
                last = p;
                if on {
                    out.push(p)?;
                }
            }
            if on {
                out.end(false)?;
            }
        }
        Ok(out)
    }
}
