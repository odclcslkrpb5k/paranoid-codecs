//! Lighting: alpha taken for the height of a surface, and lit (Filter Effects 1, 9.10 and 9.18 to 21).

use crate::Error;
use crate::effects::{Part, Pixel, Plane, multiplied};
use paranoid_vector::Meter;

/// Units of work a pixel lit.
const LIGHT_WORK: u64 = 120;

/// Where light comes from, in pixels.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Lamp {
    /// From one side: the direction to it.
    Distant([f64; 3]),
    Point([f64; 3]),
    Spot {
        at: [f64; 3],
        /// The way it shines.
        way: [f64; 3],
        exponent: f64,
        /// The cosine of the angle past which there is no light.
        cone: Option<f64>,
    },
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Light {
    pub(crate) lamp: Lamp,
    /// 0 to 1.
    pub(crate) colour: [f64; 3],
    pub(crate) height: f64,
    pub(crate) constant: f64,
    /// Of a shine; without it the light is spread.
    pub(crate) exponent: Option<f64>,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn unit(v: [f64; 3]) -> [f64; 3] {
    let long = dot(v, v).sqrt();
    if long > 0.0 { v.map(|v| v / long) } else { v }
}

/// How steep the surface is at a pixel, by those around it. At the edges by those there are.
fn normal(plane: &Plane, (x, y): (i64, i64), height: f64) -> [f64; 3] {
    let side = |len: usize| i64::try_from(len).unwrap_or(i64::MAX);
    // The neighbours, with shares of the middle row twice those beside it; none past an edge.
    let steps = |v: i64, len: i64| (v > 0, v.saturating_add(1) < len);
    let ((left, right), (above, below)) =
        (steps(x, side(plane.width)), steps(y, side(plane.height)));
    let at = |dx: i64, dy: i64| f64::from(plane.at(x.saturating_add(dx), y.saturating_add(dy))[3]);
    let slope = |low: bool, high: bool, sides: (bool, bool), at: &dyn Fn(i64, i64) -> f64| {
        let (from, to) = (if low { -1 } else { 0 }, i64::from(high));
        let long = f64::from(i32::from(low).saturating_add(i32::from(high)));
        let (mut sum, mut shares) = (0.0, 0.0);
        for (there, beside, share) in [(true, 0, 2.0), (sides.0, -1, 1.0), (sides.1, 1, 1.0)] {
            if there {
                sum += share * (at(to, beside) - at(from, beside));
                shares += share;
            }
        }
        // (The specification's slopes are those for two pixels.)
        if long > 0.0 { 2.0 * sum / (shares * long) } else { 0.0 }
    };
    let across = slope(left, right, (above, below), &|along, beside| at(along, beside));
    let down = slope(above, below, (left, right), &|along, beside| at(beside, along));
    unit([-height * across / 255.0, -height * down / 255.0, 1.0])
}

/// The surface that `plane`'s alpha is, lit. `from` is where its first pixel is in the lamp's space.
pub(crate) fn lit(
    plane: &Plane,
    light: &Light,
    part: &Part,
    meter: &mut Meter,
) -> Result<Plane, Error> {
    let mut out = Plane::new(plane.width, plane.height, meter)?;
    let pixels = u64::try_from(plane.pixels.len()).unwrap_or(u64::MAX);
    meter.spend(pixels.saturating_mul(LIGHT_WORK))?;
    for y in part.y.0..part.y.1.min(plane.height) {
        let row = out.row_mut(y);
        let own = plane.row(y);
        let to = part.x.1.min(plane.width);
        let down = i64::try_from(y).unwrap_or(i64::MAX);
        for (x, (slot, own)) in (0..i64::MAX).zip(row.iter_mut().zip(own)).take(to).skip(part.x.0) {
            *slot = one(plane, light, (x, down), own[3]);
        }
    }
    Ok(out)
}

fn one(plane: &Plane, light: &Light, at: (i64, i64), alpha: u8) -> Pixel {
    let whole = |v: i64| f64::from(i32::try_from(v).unwrap_or(0));
    let surface = [whole(at.0), whole(at.1), light.height * f64::from(alpha) / 255.0];
    let from = |at: [f64; 3]| unit([at[0] - surface[0], at[1] - surface[1], at[2] - surface[2]]);
    let (to_lamp, mut share) = match light.lamp {
        Lamp::Distant(way) => (way, 1.0),
        Lamp::Point(at) => (from(at), 1.0),
        Lamp::Spot { at, way, exponent, cone } => {
            let to_lamp = from(at);
            let along = -dot(to_lamp, way);
            let within = cone.is_none_or(|cone| along >= cone);
            (to_lamp, if along > 0.0 && within { along.powf(exponent) } else { 0.0 })
        }
    };
    let normal = normal(plane, at, light.height);
    share *= light.constant;
    if let Some(exponent) = light.exponent {
        // Half way between the lamp and the eye, which is straight above.
        let half = unit([to_lamp[0], to_lamp[1], to_lamp[2] + 1.0]);
        let along = dot(normal, half);
        share *= if along > 0.0 { along.powf(exponent) } else { 0.0 };
        let colour = light.colour.map(|v| (v * share).clamp(0.0, 1.0));
        // As much alpha as the brightest needs: the colours are those times it already.
        let most = colour[0].max(colour[1]).max(colour[2]);
        let [r, g, b] = colour.map(|v| if most > 0.0 { v / most } else { 0.0 });
        return multiplied([r, g, b, most]);
    }
    share *= dot(normal, to_lamp).max(0.0);
    let [r, g, b] = light.colour.map(|v| v * share);
    multiplied([r, g, b, 1.0])
}
