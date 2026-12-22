//! The basic shapes as paths (SVG 2, chapter 10).

use crate::Error;
use crate::document::Tag;
use crate::keys::{ByKey, Key};
use crate::values::{Measure, Of, Values, path};
use paranoid_vector::{Path, Point};

/// The path of a shape; `None` when it is not drawn.
pub(crate) fn shape(
    tag: Tag,
    given: &ByKey<&str>,
    measure: &Measure,
) -> Result<Option<Path>, Error> {
    let length = |key, of| given.get(key).and_then(|v| measure.length(v, of));
    let or_zero = |key, of| length(key, of).unwrap_or(0.0);
    #[expect(clippy::wildcard_enum_match_arm, reason = "the shapes among many elements")]
    match tag {
        Tag::Path => {
            let data = given.get(Key::D).unwrap_or_default();
            path(data).map(Some)
        }
        Tag::Rect => {
            let from = Point::new(or_zero(Key::X, Of::Width), or_zero(Key::Y, Of::Height));
            let size = (or_zero(Key::Width, Of::Width), or_zero(Key::Height, Of::Height));
            if size.0 <= 0.0 || size.1 <= 0.0 {
                return Ok(None);
            }
            // One radius left out is as the other.
            let radius = |key, of| length(key, of).filter(|&r| r >= 0.0);
            let (rx, ry) = (radius(Key::Rx, Of::Width), radius(Key::Ry, Of::Height));
            rectangle(from, size, (rx.or(ry).unwrap_or(0.0), ry.or(rx).unwrap_or(0.0))).map(Some)
        }
        Tag::Circle | Tag::Ellipse => {
            let (cx, cy) = (or_zero(Key::Cx, Of::Width), or_zero(Key::Cy, Of::Height));
            let (rx, ry) = if tag == Tag::Circle {
                let r = or_zero(Key::R, Of::Both);
                (r, r)
            } else {
                let radius = |key, of| length(key, of).filter(|&r| r >= 0.0);
                let (rx, ry) = (radius(Key::Rx, Of::Width), radius(Key::Ry, Of::Height));
                (rx.or(ry).unwrap_or(0.0), ry.or(rx).unwrap_or(0.0))
            };
            if rx <= 0.0 || ry <= 0.0 {
                return Ok(None);
            }
            let mut out = Path::new();
            let r = (rx, ry);
            out.move_to(Point::new(cx + rx, cy))?;
            out.arc_to(r, 0.0, false, true, Point::new(cx, cy + ry))?;
            out.arc_to(r, 0.0, false, true, Point::new(cx - rx, cy))?;
            out.arc_to(r, 0.0, false, true, Point::new(cx, cy - ry))?;
            out.arc_to(r, 0.0, false, true, Point::new(cx + rx, cy))?;
            out.close()?;
            Ok(Some(out))
        }
        Tag::Line => {
            let mut out = Path::new();
            out.move_to(Point::new(or_zero(Key::X1, Of::Width), or_zero(Key::Y1, Of::Height)))?;
            out.line_to(Point::new(or_zero(Key::X2, Of::Width), or_zero(Key::Y2, Of::Height)))?;
            Ok(Some(out))
        }
        Tag::Polyline | Tag::Polygon => {
            let mut values = Values::new(given.get(Key::Points).unwrap_or_default());
            let mut out = Path::new();
            // (A number left over at the end is left out.)
            while let Some([x, y]) = values.numbers() {
                let p = Point::new(x, y);
                if out.is_empty() { out.move_to(p)? } else { out.line_to(p)? }
            }
            if out.segments().len() < 2 {
                return Ok(None);
            }
            if tag == Tag::Polygon {
                out.close()?;
            }
            Ok(Some(out))
        }
        // Nothing else is a shape.
        _ => Ok(None),
    }
}

fn rectangle(from: Point, size: (f64, f64), radii: (f64, f64)) -> Result<Path, Error> {
    let (width, height) = size;
    let at = |x: f64, y: f64| Point::new(from.x + x, from.y + y);
    let (rx, ry) = (radii.0.min(width / 2.0), radii.1.min(height / 2.0));
    let mut out = Path::new();
    if rx > 0.0 && ry > 0.0 {
        let radii = (rx, ry);
        out.move_to(at(rx, 0.0))?;
        out.line_to(at(width - rx, 0.0))?;
        out.arc_to(radii, 0.0, false, true, at(width, ry))?;
        out.line_to(at(width, height - ry))?;
        out.arc_to(radii, 0.0, false, true, at(width - rx, height))?;
        out.line_to(at(rx, height))?;
        out.arc_to(radii, 0.0, false, true, at(0.0, height - ry))?;
        out.line_to(at(0.0, ry))?;
        out.arc_to(radii, 0.0, false, true, at(rx, 0.0))?;
    } else {
        out.move_to(at(0.0, 0.0))?;
        out.line_to(at(width, 0.0))?;
        out.line_to(at(width, height))?;
        out.line_to(at(0.0, height))?;
    }
    out.close()?;
    Ok(out)
}
