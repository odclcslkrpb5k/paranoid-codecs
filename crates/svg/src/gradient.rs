//! Gradients (SVG 2, chapter 14): what an element and those it links to say, and the colour that makes
//! of each pixel.

use crate::colour::{Colour, byte};
use crate::{Error, push};
use paranoid_vector::{Meter, Point, Transform};

/// The colours kept of a gradient, from its beginning to its end.
const COLOURS: usize = 1024;
/// Units of work a colour kept.
const COLOUR_WORK: u64 = 8;
/// The nearest a focal point may be to the edge of the circle, of its radius: past it no colour is
/// the nearest.
const FOCAL_REACH: f64 = 0.9999;

/// A colour somewhere along a gradient, at 0 to 1.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stop {
    pub(crate) offset: f64,
    pub(crate) colour: Colour,
}

/// What comes before the first colour and after the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Spread {
    /// Those two colours, for ever.
    #[default]
    Pad,
    Reflect,
    Repeat,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Shape {
    /// From x 0 to x 1.
    Linear,
    /// From a circle at `focus` of radius `radius` to the one at the origin of radius 1.
    Radial { focus: Point, radius: f64 },
}

#[derive(Debug)]
pub(crate) struct Gradient {
    /// From pixels to the space of `shape`.
    from_pixels: Transform,
    shape: Shape,
    spread: Spread,
    /// Multiplied by alpha.
    colours: Vec<[u8; 4]>,
    /// The first and the last, which go on before and after: several stops may share an end.
    ends: [[u8; 4]; 2],
}

/// A part of the way as light, not as it is stored, and back (sRGB).
pub(crate) fn to_light(v: f64) -> f64 {
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn from_light(v: f64) -> f64 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// A place among the colours, from one of 0 to 1.
fn place(t: f64) -> usize {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "0 to COLOURS less 1; what is no number becomes 0"
    )]
    let place = (t * 1023.0 + 0.5) as usize;
    place
}

impl Gradient {
    /// One of `stops`, in order, mixed as light if `light`. `None` when `to_pixels` leaves nothing.
    pub(crate) fn new(
        shape: Shape,
        to_pixels: &Transform,
        spread: Spread,
        stops: &[Stop],
        light: bool,
        meter: &mut Meter,
    ) -> Result<Option<Self>, Error> {
        let Some(from_pixels) = to_pixels.inverse() else { return Ok(None) };
        let count = u64::try_from(COLOURS.saturating_add(stops.len())).unwrap_or(u64::MAX);
        meter.spend(count.saturating_mul(COLOUR_WORK))?;
        let shape = match shape {
            Shape::Linear => shape,
            Shape::Radial { focus, radius } => {
                let away = focus.x.hypot(focus.y);
                let by = if away > FOCAL_REACH { FOCAL_REACH / away } else { 1.0 };
                Shape::Radial { focus: Point::new(focus.x * by, focus.y * by), radius }
            }
        };
        let mixed = |stop: &Stop| {
            let part = |v: u8| f64::from(v) / 255.0;
            let [r, g, b] = stop.colour.rgb.map(part).map(|v| if light { to_light(v) } else { v });
            [r, g, b, part(stop.colour.alpha)]
        };
        let mut colours = Vec::new();
        colours.try_reserve_exact(COLOURS).map_err(|_e| Error::OutOfMemory)?;
        let whole = |[r, g, b, alpha]: [f64; 4]| {
            let whole = |v: f64| byte(if light { from_light(v) } else { v } * alpha);
            [whole(r), whole(g), whole(b), byte(alpha)]
        };
        let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return Ok(None) };
        let ends = [whole(mixed(first)), whole(mixed(last))];
        let mut before = first;
        let mut stops = stops.iter().peekable();
        let mut at = 0.0;
        while colours.len() < COLOURS {
            let t = at / 1023.0;
            at += 1.0;
            // The last stop not past this place, and the one after it.
            while let Some(next) = stops.next_if(|next| next.offset <= t) {
                before = next;
            }
            let colour = match stops.peek() {
                Some(after) if t > before.offset => {
                    let part = (t - before.offset) / (after.offset - before.offset);
                    let (a, b) = (mixed(before), mixed(after));
                    let mut mix = a;
                    for (mix, b) in mix.iter_mut().zip(b) {
                        *mix += (b - *mix) * part;
                    }
                    mix
                }
                _ => mixed(before),
            };
            colours.push(whole(colour));
        }
        Ok(Some(Self { from_pixels, shape, spread, colours, ends }))
    }

    /// Units of work a pixel.
    pub(crate) fn pixel_work(&self) -> u64 {
        match self.shape {
            Shape::Linear => 8,
            Shape::Radial { .. } => 16,
        }
    }

    /// The colours of the pixels of row `y` from `x` on, for ever.
    pub(crate) fn row(&self, x: usize, y: usize) -> impl FnMut() -> [u8; 4] {
        let real = |v: usize| f64::from(u32::try_from(v).unwrap_or(u32::MAX)) + 0.5;
        let mut p = self.from_pixels.apply(Point::new(real(x), real(y)));
        let step = (self.from_pixels.a, self.from_pixels.b);
        move || {
            let t = match self.shape {
                Shape::Linear => p.x,
                Shape::Radial { focus, radius } => between(p, focus, radius),
            };
            p = Point::new(p.x + step.0, p.y + step.1);
            let t = match self.spread {
                Spread::Pad if t < 0.0 => return self.ends[0],
                Spread::Pad if t > 1.0 => return self.ends[1],
                Spread::Pad => t,
                Spread::Repeat => t - t.floor(),
                Spread::Reflect => {
                    let twice = t - (t / 2.0).floor() * 2.0;
                    if twice > 1.0 { 2.0 - twice } else { twice }
                }
            };
            self.colours.get(place(t)).copied().unwrap_or_default()
        }
    }
}

/// How far `p` is from the circle at `focus` of `radius` (0) to the unit circle (1): the greatest t whose
/// circle, between those two and past them, goes through it and has a radius.
fn between(p: Point, focus: Point, radius: f64) -> f64 {
    let (dx, dy) = (p.x - focus.x, p.y - focus.y);
    let grown = 1.0 - radius;
    // a·t² − 2b·t + c = 0.
    let a = focus.x * focus.x + focus.y * focus.y - grown * grown;
    let b = radius * grown - dx * focus.x - dy * focus.y;
    let c = dx * dx + dy * dy - radius * radius;
    if a.abs() < 1e-9 {
        return c / (2.0 * b);
    }
    let root = (b * b - a * c).max(0.0).sqrt();
    let (one, other) = ((b + root) / a, (b - root) / a);
    let (less, more) = if one < other { (one, other) } else { (other, one) };
    if radius + more * grown >= 0.0 { more } else { less }
}

/// Puts stops in order: none before 0 or after 1, nor before the one before it.
pub(crate) fn add_stop(stops: &mut Vec<Stop>, stop: Stop) -> Result<(), Error> {
    let least = stops.last().map_or(0.0, |last| last.offset);
    let offset = stop.offset.max(least).min(1.0);
    push(stops, Stop { offset, ..stop })
}
