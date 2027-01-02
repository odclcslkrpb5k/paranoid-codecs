//! Filters (Filter Effects 1): what an element's `filter` asks for, read, and then done to a picture of
//! the element by itself.
//!
//! The work is done on a frame: the part of the filter's region that can change what shows, in pixels
//! as large as the picture's. It is never more than four times the picture, whatever the file says.

use crate::apart::Paint;
use crate::blend::{Blend, mix};
use crate::canvas::{Area, Canvas, over, part};
use crate::colour::{Colour, byte, colour};
use crate::document::Tag;
use crate::draw::{Drawing, Place};
use crate::effects::{Edge, Matrix, Part, Plane, multiplied, nearest, table, whole};
use crate::gradient::to_light;
use crate::keys::{ByKey, Key};
use crate::light::{Lamp, Light, lit, unit};
use crate::missing::Missing;
use crate::noise::{Clouds, Noise, Stitch};
use crate::style::url;
use crate::values::{Measure, Of, Values};
use crate::{Error, push};
use paranoid_vector::{Point, Transform};

/// The most filters one may take its parts from, each linking to the next.
const MAX_LINKS: usize = 32;
/// Pictures between primitives kept at once, for all filters within filters.
const MAX_HELD: usize = 24;
/// The most octaves of noise: past them each adds less than a level.
const MAX_OCTAVES: u32 = 12;
/// Units of work a primitive read; a pixel composed of two; blended; moved to the picture at a slant;
/// and a pixel of one octave of noise in one channel.
const STEP_WORK: u64 = 512;
/// Units the tables of a transfer.
const CURVE_WORK: u64 = 1 << 15;
const JOIN_WORK: u64 = 12;
const BLEND_WORK: u64 = 40;
const SLANT_WORK: u64 = 60;
const NOISE_WORK: u64 = 24;

/// What `filter` comes to.
pub(crate) enum Wanted<'s> {
    None,
    /// The element is not drawn.
    Nothing,
    Steps(Vec<Step<'s>>),
}

/// One filter of a list.
pub(crate) struct Step<'s> {
    /// The element it is from, if any.
    element: Option<usize>,
    /// What it leaves; a function has no bounds.
    region: Option<Rect>,
    parts: Vec<Primitive<'s>>,
}

/// A rectangle in the element's own space.
#[derive(Debug, Clone, Copy, Default)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Rect {
    fn around(&self, other: &Self) -> Self {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        let right = (self.x + self.width).max(other.x + other.width);
        let bottom = (self.y + self.height).max(other.y + other.height);
        Self { x, y, width: right - x, height: bottom - y }
    }

    /// The pixels it touches, when a unit is `scale` pixels: from and to, across and down.
    fn pixels(&self, scale: (f64, f64), shift: (f64, f64)) -> [f64; 4] {
        // (What is a pixel's edge but for rounding is that edge.)
        let near = |v: f64| if (v - v.round()).abs() < 1e-6 { v.round() } else { v };
        let across = |x: f64| near(x * scale.0 + shift.0);
        let down = |y: f64| near(y * scale.1 + shift.1);
        [
            across(self.x).floor(),
            down(self.y).floor(),
            across(self.x + self.width).ceil(),
            down(self.y + self.height).ceil(),
        ]
    }

    /// The same for a filter's region, which is as many pixels as it is long, wherever it begins.
    fn region(&self, scale: (f64, f64), shift: (f64, f64)) -> [f64; 4] {
        let [x, y, ..] = self.pixels(scale, shift);
        let size = Self { x: 0.0, y: 0.0, ..*self }.pixels(scale, (0.0, 0.0));
        [x, y, x + size[2], y + size[3]]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Input {
    Source,
    Alpha,
    /// What an earlier primitive made.
    Made(usize),
}

struct Primitive<'s> {
    kind: Kind,
    inputs: Vec<Input>,
    name: Option<&'s str>,
    /// Its part; without one, everything.
    rect: Option<Rect>,
    /// Works on light's own amounts.
    linear: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Composite {
    Over,
    In,
    Out,
    Atop,
    Xor,
    Lighter,
    Arithmetic([f64; 4]),
}

/// What a primitive does, its lengths in pixels.
enum Kind {
    /// Gives back what it is given.
    Same,
    /// Gives nothing.
    Clear,
    Blend(Blend),
    Blur((f64, f64)),
    Matrix([f64; 20]),
    Transfer([Curve; 4]),
    Composite(Composite),
    Convolve(Matrix),
    Displace {
        channels: (usize, usize),
        scale: (f64, f64),
    },
    Flood(Colour),
    Light(Light),
    /// An element of the drawing, from the corner of its part.
    Image(Option<usize>),
    /// The picture that this very element carries.
    Picture(usize),
    Merge,
    Spread {
        radius: (f64, f64),
        greatest: bool,
    },
    Offset((f64, f64)),
    Shadow {
        offset: (f64, f64),
        deviation: (f64, f64),
        colour: Colour,
    },
    Tile,
    Noise {
        clouds: Clouds,
        seed: f64,
    },
}

impl Kind {
    /// How far from a pixel what decides it may be.
    fn reach(&self) -> (f64, f64) {
        let blur = |v: f64| if v > 0.0 { 3.0 * v + 2.0 } else { 0.0 };
        match self {
            Self::Same
            | Self::Clear
            | Self::Blend(_)
            | Self::Matrix(_)
            | Self::Transfer(_)
            | Self::Composite(_)
            | Self::Flood(_)
            | Self::Image(_)
            | Self::Picture(_)
            | Self::Merge
            | Self::Noise { .. } => (0.0, 0.0),
            Self::Blur((x, y)) => (blur(*x), blur(*y)),
            Self::Convolve(matrix) => {
                let rows = matrix.values.len().checked_div(matrix.columns).unwrap_or(0);
                let side = |v: usize| f64::from(u32::try_from(v).unwrap_or(u32::MAX));
                (side(matrix.columns), side(rows))
            }
            Self::Displace { scale, .. } => (scale.0.abs(), scale.1.abs()),
            Self::Light(_) => (1.0, 1.0),
            Self::Spread { radius, .. } => *radius,
            Self::Offset((x, y)) => (x.abs(), y.abs()),
            Self::Shadow { offset, deviation, .. } => {
                (offset.0.abs() + blur(deviation.0), offset.1.abs() + blur(deviation.1))
            }
            Self::Tile => (f64::INFINITY, f64::INFINITY),
        }
    }
}

/// Where a filter works.
struct Frame {
    /// From the element's space to the frame's pixels.
    to: Transform,
    scale: (f64, f64),
    shift: (f64, f64),
    side: (usize, usize),
}

impl Frame {
    fn part(&self, rect: &Rect) -> Part {
        self.held(rect.pixels(self.scale, self.shift))
    }

    fn region(&self, rect: &Rect) -> Part {
        self.held(rect.region(self.scale, self.shift))
    }

    /// How many pixels a unit upward is, toward the eye: as many as one along the picture.
    fn upward(&self) -> f64 {
        let (sx, sy) = self.scale;
        f64::midpoint(sx * sx, sy * sy).sqrt()
    }

    /// A lamp in the element's space, in pixels.
    fn lamp(&self, lamp: Lamp) -> Lamp {
        let here = |[x, y, z]: [f64; 3]| {
            let p = self.to.apply(Point::new(x, y));
            [p.x, p.y, z * self.upward()]
        };
        match lamp {
            Lamp::Distant(way) => Lamp::Distant(way),
            Lamp::Point(at) => Lamp::Point(here(at)),
            Lamp::Spot { at, way, exponent, cone } => {
                let (at, to) = (here(at), here(way));
                let way = unit([to[0] - at[0], to[1] - at[1], to[2] - at[2]]);
                Lamp::Spot { at, way, exponent, cone }
            }
        }
    }

    /// Of some pixels those that are the frame's.
    fn held(&self, [x, y, right, bottom]: [f64; 4]) -> Part {
        let across = |v: f64| whole(v, self.side.0);
        let down = |v: f64| whole(v, self.side.1);
        Part { x: (across(x), across(right)), y: (down(y), down(bottom)) }
    }
}

/// A picture between primitives, and whether its colours are light's own amounts.
struct Made {
    plane: Plane,
    linear: bool,
}

/// Reads numbers up to the first thing that is none; `None` if there is something else.
fn list(text: &str) -> Result<Option<Vec<f64>>, Error> {
    let mut out = Vec::new();
    let mut values = Values::new(text);
    while !values.is_done() {
        let Some(number) = values.number() else { return Ok(None) };
        push(&mut out, number)?;
        values.comma();
    }
    Ok(Some(out))
}

/// One number or two, the second as the first if it is not there; `None` when there are others or none.
fn pair(text: &str) -> Option<(f64, f64)> {
    let mut values = Values::new(text);
    values.space();
    let first = values.number()?;
    values.comma();
    if values.is_done() {
        return Some((first, first));
    }
    let second = values.number()?;
    values.is_done().then_some((first, second))
}

fn saturate(v: f64) -> [f64; 20] {
    let of = |own: f64, share: f64| own + v * share;
    [
        of(0.213, 0.787),
        of(0.715, -0.715),
        of(0.072, -0.072),
        0.0,
        0.0,
        of(0.213, -0.213),
        of(0.715, 0.285),
        of(0.072, -0.072),
        0.0,
        0.0,
        of(0.213, -0.213),
        of(0.715, -0.715),
        of(0.072, 0.928),
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
    ]
}

fn turn_hue(degrees: f64) -> [f64; 20] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let of = |own: f64, c: f64, s: f64| own + cos * c + sin * s;
    [
        of(0.213, 0.787, -0.213),
        of(0.715, -0.715, -0.715),
        of(0.072, -0.072, 0.928),
        0.0,
        0.0,
        of(0.213, -0.213, 0.143),
        of(0.715, 0.285, 0.140),
        of(0.072, -0.072, -0.283),
        0.0,
        0.0,
        of(0.213, -0.213, -0.787),
        of(0.715, -0.715, 0.715),
        of(0.072, 0.928, 0.072),
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
    ]
}

/// Brown, as far as `v` (0 to 1) says.
fn sepia(v: f64) -> [f64; 20] {
    let less = 1.0 - v;
    let of = |all: f64, own: f64| all + own * less;
    [
        of(0.393, 0.607),
        of(0.769, -0.769),
        of(0.189, -0.189),
        0.0,
        0.0,
        of(0.349, -0.349),
        of(0.686, 0.314),
        of(0.168, -0.168),
        0.0,
        0.0,
        of(0.272, -0.272),
        of(0.534, -0.534),
        of(0.131, 0.869),
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
    ]
}

/// What becomes of the levels of one channel.
#[derive(Debug, Default)]
enum Curve {
    #[default]
    Same,
    /// So many times as much, and so much more.
    Linear(f64, f64),
    /// The same of a power of it.
    Power(f64, f64, f64),
    /// Between these, or the nearest before.
    Table(Vec<f64>),
    Steps(Vec<f64>),
}

impl Curve {
    fn levels(&self) -> [u8; 256] {
        let side = |v: usize| f64::from(u32::try_from(v).unwrap_or(u32::MAX));
        let at = |values: &[f64], i: usize| {
            values.get(i.min(values.len().saturating_sub(1))).copied().unwrap_or(0.0)
        };
        match self {
            Self::Same => table(|v| v),
            Self::Linear(by, more) => table(|v| by * v + more),
            Self::Power(by, power, more) => table(|v| by * v.powf(*power) + more),
            Self::Steps(values) => table(|v| at(values, whole(v * side(values.len()), usize::MAX))),
            Self::Table(values) => table(|v| {
                let place = v * side(values.len().saturating_sub(1));
                let i = whole(place, usize::MAX);
                let (a, b) = (at(values, i), at(values, i.saturating_add(1)));
                a + (place - side(i)) * (b - a)
            }),
        }
    }
}

/// So many times each colour and so much more, and so many times alpha.
fn linear(by: f64, more: f64, alpha: f64) -> Kind {
    let colours = || Curve::Linear(by, more);
    Kind::Transfer([colours(), colours(), colours(), Curve::Linear(alpha, 0.0)])
}

fn joined(how: Composite, a: [u8; 4], b: [u8; 4]) -> [u8; 4] {
    let not = |v: u8| 255u8.wrapping_sub(v);
    let sum = |of_a: u8, of_b: u8| {
        let mut out = a.map(|v| part(v, of_a));
        for (slot, b) in out.iter_mut().zip(b) {
            *slot = slot.saturating_add(part(b, of_b));
        }
        out
    };
    match how {
        Composite::Over => over(a, b),
        Composite::In => sum(b[3], 0),
        Composite::Out => sum(not(b[3]), 0),
        Composite::Atop => sum(b[3], not(a[3])),
        Composite::Xor => sum(not(b[3]), not(a[3])),
        Composite::Lighter => sum(255, 255),
        Composite::Arithmetic([k1, k2, k3, k4]) => {
            let (a, b) = (a.map(|v| f64::from(v) / 255.0), b.map(|v| f64::from(v) / 255.0));
            let mut out = [0u8; 4];
            for ((slot, a), b) in out.iter_mut().zip(a).zip(b) {
                *slot = byte(k1 * a * b + k2 * a + k3 * b + k4);
            }
            // No colour is more than alpha lets it be.
            let [r, g, b, a] = out;
            [r.min(a), g.min(a), b.min(a), a]
        }
    }
}

impl<'s> Drawing<'s> {
    // Reading.

    /// What an element's `filter` asks for.
    pub(crate) fn filters(
        &mut self,
        given: &ByKey<&'s str>,
        place: &Place<'s, '_>,
        paint: Paint<'_, 's>,
    ) -> Result<Wanted<'s>, Error> {
        let Some(text) = given.get(Key::Filter).map(str::trim) else { return Ok(Wanted::None) };
        if text.is_empty() || matches!(text, "none" | "inherit") {
            return Ok(Wanted::None);
        }
        let scale = Self::scale(&place.to_pixels);
        let mut steps = Vec::new();
        let mut values = Values::new(text);
        let (mut names, mut lost) = (0usize, 0usize);
        let mut boxed: Option<Option<Rect>> = None;
        while !values.is_done() {
            self.meter.spend(STEP_WORK)?;
            names = names.saturating_add(1);
            let Some(id) = url(&mut values) else {
                let Some(kind) = Self::function(&mut values, place, scale) else {
                    // One that is wrong makes all of it wrong.
                    return Ok(Wanted::None);
                };
                let mut parts = Vec::new();
                let mut inputs = Vec::new();
                push(&mut inputs, Input::Source)?;
                push(
                    &mut parts,
                    Primitive { kind, inputs, name: None, rect: None, linear: false },
                )?;
                push(&mut steps, Step { element: None, region: None, parts })?;
                continue;
            };
            let found = self.document.find(id);
            let found = found
                .filter(|&i| self.document.elements.get(i).is_some_and(|e| e.tag == Tag::Filter));
            let Some(element) = found else {
                lost = lost.saturating_add(1);
                continue;
            };
            if self.within.contains(&element) {
                // One that leads back to itself is passed over there.
                continue;
            }
            let bounds = if let Some(bounds) = boxed {
                bounds
            } else {
                let found = self.bounds(place, paint)?;
                let found = found.map(|t| Rect { x: t.e, y: t.f, width: t.a, height: t.d });
                *boxed.insert(found)
            };
            let Some(step) = self.step(element, bounds, place, scale)? else {
                return Ok(Wanted::Nothing);
            };
            push(&mut steps, step)?;
        }
        if lost > 0 && lost == names {
            return Ok(Wanted::Nothing);
        }
        Ok(if steps.is_empty() { Wanted::None } else { Wanted::Steps(steps) })
    }

    /// Pixels a unit, across and down.
    fn scale(to: &Transform) -> (f64, f64) {
        (to.a.hypot(to.b), to.c.hypot(to.d))
    }

    /// A function as CSS has them, such as `blur(3px)`.
    fn function(values: &mut Values<'s>, place: &Place<'s, '_>, scale: (f64, f64)) -> Option<Kind> {
        let name = values.word();
        if !values.take("(") {
            return None;
        }
        let measure = place.measure();
        let length = |values: &mut Values<'s>| {
            let mut own = values.clone();
            let length = measure.read(&mut own, Of::Both)?;
            // (No percentages here.)
            let used = values.rest().len().saturating_sub(own.rest().len());
            if values.rest().bytes().take(used).any(|b| b == b'%') {
                return None;
            }
            *values = own;
            values.space();
            Some(length)
        };
        values.space();
        let none = values.peek() == Some(b')');
        let kind = match name {
            "blur" => {
                let v = if none { 0.0 } else { length(values)? };
                (v >= 0.0).then_some(Kind::Blur((v * scale.0, v * scale.1)))?
            }
            "drop-shadow" => {
                let own = |values: &mut Values<'s>| {
                    let mut one = values.clone();
                    let found = if one.take("currentColor") || one.take("currentcolor") {
                        place.style.colour
                    } else {
                        colour(&mut one)?
                    };
                    *values = one;
                    values.space();
                    Some(found)
                };
                let before = own(values);
                let offset = (length(values)?, length(values)?);
                let deviation = length(values).unwrap_or(0.0);
                let colour = before.or_else(|| own(values)).unwrap_or(place.style.colour);
                (deviation >= 0.0).then_some(Kind::Shadow {
                    offset: (offset.0 * scale.0, offset.1 * scale.1),
                    deviation: (deviation * scale.0, deviation * scale.1),
                    colour,
                })?
            }
            "hue-rotate" => {
                let mut angle = 0.0;
                if !none {
                    let v = values.number()?;
                    angle = match values.word() {
                        "deg" => v,
                        "grad" => v * 0.9,
                        "rad" => v.to_degrees(),
                        "turn" => v * 360.0,
                        "" if v == 0.0 => 0.0,
                        _ => return None,
                    };
                }
                Kind::Matrix(turn_hue(angle))
            }
            _ => {
                let mut v = 1.0;
                if !none {
                    v = values.number()?;
                    if values.take("%") {
                        v /= 100.0;
                    }
                }
                if v < 0.0 {
                    return None;
                }
                let least = v.min(1.0);
                match name {
                    "brightness" => linear(v, 0.0, 1.0),
                    "contrast" => linear(v, 0.5 - 0.5 * v, 1.0),
                    "invert" => linear(1.0 - 2.0 * least, least, 1.0),
                    "opacity" => linear(1.0, 0.0, least),
                    "grayscale" => Kind::Matrix(saturate(1.0 - least)),
                    "sepia" => Kind::Matrix(sepia(least)),
                    "saturate" => Kind::Matrix(saturate(v)),
                    _ => return None,
                }
            }
        };
        values.space();
        values.take(")").then_some(kind)
    }

    /// A filter element, for an element whose box is `bounds`; `None` when nothing is to be drawn.
    fn step(
        &mut self,
        element: usize,
        bounds: Option<Rect>,
        place: &Place<'s, '_>,
        scale: (f64, f64),
    ) -> Result<Option<Step<'s>>, Error> {
        // It, and those it takes from: each part is the nearest's that says it.
        let mut links: Vec<(usize, ByKey<&'s str>)> = Vec::new();
        let mut next = Some(element);
        while let Some(i) = next {
            self.meter.spend(STEP_WORK)?;
            let filter = self.document.elements.get(i).is_some_and(|e| e.tag == Tag::Filter);
            if !filter || links.len() >= MAX_LINKS || links.iter().any(|link| link.0 == i) {
                break;
            }
            let given = self.given.of(i, &mut self.meter)?;
            push(&mut links, (i, given))?;
            let id = given.get(Key::Href).and_then(|href| href.trim().strip_prefix('#'));
            next = id.and_then(|id| self.document.find(id));
        }
        let any = |key| links.iter().find_map(|link| link.1.get(key)).map(str::trim);
        let measure = place.measure();
        let boxed = any(Key::FilterUnits) != Some("userSpaceOnUse");
        let boxed_parts = any(Key::PrimitiveUnits) == Some("objectBoundingBox");
        if (boxed || boxed_parts) && bounds.is_none() {
            return Ok(None);
        }
        let bounds = bounds.unwrap_or_default();
        let units = Units { boxed, bounds, measure };
        let length = |key, of, or: &str| {
            let own = any(key).and_then(|v| units.length(v, of));
            own.or_else(|| units.length(or, of)).unwrap_or(0.0)
        };
        let mut region = Rect {
            x: length(Key::X, Of::Width, "-10%"),
            y: length(Key::Y, Of::Height, "-10%"),
            width: length(Key::Width, Of::Width, "120%"),
            height: length(Key::Height, Of::Height, "120%"),
        };
        if boxed {
            (region.x, region.y) = (region.x + bounds.x, region.y + bounds.y);
        }
        if !(region.width > 0.0 && region.height > 0.0) {
            return Ok(None);
        }
        let units = Units { boxed: boxed_parts, bounds, measure };
        let mut parts: Vec<Primitive<'s>> = Vec::new();
        for &(link, _) in &links {
            let mut child = self.document.elements.get(link).and_then(|e| e.first_child);
            while let Some(i) = child {
                self.meter.spend(STEP_WORK)?;
                child = self.document.elements.get(i).and_then(|e| e.next);
                let Some(tag) = self.document.elements.get(i).map(|e| e.tag) else { break };
                if !tag.is_primitive() {
                    continue;
                }
                let Some(part) = self.primitive(i, tag, &parts, &region, &units, scale)? else {
                    return Ok(None);
                };
                push(&mut parts, part)?;
            }
            if !parts.is_empty() {
                break;
            }
        }
        let step = Step { element: Some(element), region: Some(region), parts };
        Ok((!step.parts.is_empty()).then_some(step))
    }

    /// The input a name means: one of the two there always are, what was made under it last, or, when
    /// there is no such name, what was made last.
    fn input(name: Option<&str>, parts: &[Primitive<'s>]) -> Input {
        let last = parts.len().checked_sub(1).map_or(Input::Source, Input::Made);
        match name.map(str::trim) {
            Some("SourceGraphic") => Input::Source,
            Some("SourceAlpha") => Input::Alpha,
            Some(name) => {
                parts.iter().rposition(|part| part.name == Some(name)).map_or(last, Input::Made)
            }
            None => last,
        }
    }

    /// One primitive; `None` when its part is none at all.
    fn primitive(
        &mut self,
        i: usize,
        tag: Tag,
        before: &[Primitive<'s>],
        region: &Rect,
        units: &Units,
        scale: (f64, f64),
    ) -> Result<Option<Primitive<'s>>, Error> {
        let given = self.given.of(i, &mut self.meter)?;
        self.meter.spend(u64::try_from(before.len()).unwrap_or(u64::MAX).saturating_mul(4))?;
        let mut inputs = Vec::new();
        #[expect(clippy::wildcard_enum_match_arm, reason = "all others take one or two")]
        match tag {
            Tag::FeFlood | Tag::FeImage | Tag::FeTurbulence => {}
            Tag::FeMerge => {
                let mut child = self.document.elements.get(i).and_then(|e| e.first_child);
                while let Some(node) = child {
                    let Some(element) = self.document.elements.get(node) else { break };
                    child = element.next;
                    if element.tag == Tag::FeMergeNode {
                        let cost = u64::try_from(before.len()).unwrap_or(u64::MAX);
                        self.meter.spend(cost.saturating_mul(4).saturating_add(64))?;
                        let name = self.given.one(node, Key::In, &mut self.meter)?;
                        push(&mut inputs, Self::input(name, before))?;
                    }
                }
            }
            _ => {
                push(&mut inputs, Self::input(given.get(Key::In), before))?;
                if matches!(tag, Tag::FeBlend | Tag::FeComposite | Tag::FeDisplacementMap) {
                    push(&mut inputs, Self::input(given.get(Key::In2), before))?;
                }
            }
        }
        // By itself as large as what it is made from, unless that is the element, or nothing.
        let mut rect: Option<Rect> = None;
        for input in &inputs {
            let own = match input {
                Input::Source | Input::Alpha => Some(*region),
                Input::Made(i) => before.get(*i).and_then(|part| part.rect),
            };
            rect = match (rect, own) {
                (Some(rect), Some(own)) => Some(rect.around(&own)),
                (rect, own) => rect.or(own),
            };
        }
        if tag == Tag::FeTile {
            rect = None;
        }
        let mut rect = rect.unwrap_or(*region);
        let length = |key, of| given.get(key).and_then(|v| units.length(v.trim(), of));
        if let Some(x) = length(Key::X, Of::Width) {
            rect.x = if units.boxed { units.bounds.x + x } else { x };
        }
        if let Some(y) = length(Key::Y, Of::Height) {
            rect.y = if units.boxed { units.bounds.y + y } else { y };
        }
        rect.width = length(Key::Width, Of::Width).unwrap_or(rect.width);
        rect.height = length(Key::Height, Of::Height).unwrap_or(rect.height);
        if !(rect.width > 0.0 && rect.height > 0.0) {
            return Ok(None);
        }
        // Inherited: its own, or the nearest's around it.
        let mut linear = None;
        let mut at = Some(i);
        while let (Some(i), None) = (at, linear) {
            self.meter.spend(STEP_WORK / 2)?;
            let said = self.given.one(i, Key::ColorInterpolationFilters, &mut self.meter)?;
            linear = match said.map(str::trim) {
                Some("sRGB") => Some(false),
                Some("linearRGB" | "auto") => Some(true),
                _ => None,
            };
            at = self.document.elements.get(i).and_then(|e| e.parent);
        }
        let linear = linear.unwrap_or(true);
        let kind = self.kind(i, tag, &given, units, scale, linear)?;
        let name = given.get(Key::Result).map(str::trim);
        Ok(Some(Primitive { kind, inputs, name, rect: Some(rect), linear }))
    }

    #[expect(clippy::too_many_lines, reason = "one arm for each primitive")]
    fn kind(
        &mut self,
        i: usize,
        tag: Tag,
        given: &ByKey<&'s str>,
        units: &Units,
        scale: (f64, f64),
        linear: bool,
    ) -> Result<Kind, Error> {
        let get = |key| given.get(key).map(str::trim);
        let number = |key, or: f64| get(key).and_then(one).unwrap_or(or);
        // Lengths two at a time: of the box when that is the unit.
        let own = if units.boxed { (units.bounds.width, units.bounds.height) } else { (1.0, 1.0) };
        let scaled = |(x, y): (f64, f64)| (x * own.0 * scale.0, y * own.1 * scale.1);
        let offset = |or: f64| {
            // (Numbers alone: a percentage is none.)
            scaled((number(Key::Dx, or), number(Key::Dy, or)))
        };
        #[expect(clippy::wildcard_enum_match_arm, reason = "the primitives among many elements")]
        Ok(match tag {
            Tag::FeBlend => {
                let mode = get(Key::Mode).and_then(Blend::named);
                Kind::Blend(mode.filter(|&mode| mode != Blend::PlusLighter).unwrap_or_default())
            }
            Tag::FeGaussianBlur => {
                let deviation = get(Key::StdDeviation).and_then(pair).unwrap_or((0.0, 0.0));
                if deviation.0 < 0.0 || deviation.1 < 0.0 {
                    Kind::Same
                } else {
                    Kind::Blur(scaled(deviation))
                }
            }
            Tag::FeDropShadow => {
                let deviation = get(Key::StdDeviation).and_then(pair).unwrap_or((2.0, 2.0));
                Kind::Shadow {
                    offset: offset(2.0),
                    deviation: scaled((deviation.0.max(0.0), deviation.1.max(0.0))),
                    colour: self.said_colour(
                        i,
                        Key::FloodColor,
                        Key::FloodOpacity,
                        Colour::BLACK,
                    )?,
                }
            }
            Tag::FeOffset => Kind::Offset(offset(0.0)),
            Tag::FeFlood => Kind::Flood(self.said_colour(
                i,
                Key::FloodColor,
                Key::FloodOpacity,
                Colour::BLACK,
            )?),
            Tag::FeMerge => Kind::Merge,
            Tag::FeTile => Kind::Tile,
            Tag::FeComposite => Kind::Composite(match get(Key::Operator) {
                Some("in") => Composite::In,
                Some("out") => Composite::Out,
                Some("atop") => Composite::Atop,
                Some("xor") => Composite::Xor,
                Some("lighter") => Composite::Lighter,
                Some("arithmetic") => {
                    let k = [Key::K1, Key::K2, Key::K3, Key::K4];
                    Composite::Arithmetic(k.map(|key| number(key, 0.0)))
                }
                _ => Composite::Over,
            }),
            Tag::FeColorMatrix => {
                let values = get(Key::Values).map(list).transpose()?.flatten();
                let first = values.as_ref().and_then(|v| v.first().copied());
                let alone = values.as_ref().is_none_or(|v| v.len() <= 1);
                match get(Key::Type) {
                    Some("saturate") if alone => {
                        first.map_or(Kind::Same, |v| Kind::Matrix(saturate(v)))
                    }
                    Some("hueRotate") if alone => Kind::Matrix(turn_hue(first.unwrap_or(0.0))),
                    Some("luminanceToAlpha") => {
                        let mut matrix = [0.0; 20];
                        matrix[15..18].copy_from_slice(&[0.2125, 0.7154, 0.0721]);
                        Kind::Matrix(matrix)
                    }
                    Some("saturate" | "hueRotate") => Kind::Same,
                    _ => {
                        let matrix = values.and_then(|v| <[f64; 20]>::try_from(v).ok());
                        matrix.map_or(Kind::Same, Kind::Matrix)
                    }
                }
            }
            Tag::FeComponentTransfer => {
                let mut all: [Curve; 4] = Default::default();
                let mut child = self.document.elements.get(i).and_then(|e| e.first_child);
                while let Some(c) = child {
                    self.meter.spend(STEP_WORK)?;
                    let Some(element) = self.document.elements.get(c) else { break };
                    child = element.next;
                    let slot = match element.tag {
                        Tag::FeFuncR => 0usize,
                        Tag::FeFuncG => 1,
                        Tag::FeFuncB => 2,
                        Tag::FeFuncA => 3,
                        _ => continue,
                    };
                    let given = self.given.of(c, &mut self.meter)?;
                    // (The last for a channel is the one that holds.)
                    if let Some(slot) = all.get_mut(slot) {
                        *slot = curve(&given)?;
                    }
                }
                Kind::Transfer(all)
            }
            Tag::FeConvolveMatrix => convolution(given)?.map_or(Kind::Same, Kind::Convolve),
            Tag::FeDisplacementMap => {
                let channel = |key| match get(key) {
                    Some("R") => 0usize,
                    Some("G") => 1,
                    Some("B") => 2,
                    _ => 3,
                };
                let by = number(Key::Scale, 0.0);
                Kind::Displace {
                    channels: (channel(Key::XChannelSelector), channel(Key::YChannelSelector)),
                    scale: scaled((by, by)),
                }
            }
            Tag::FeMorphology => {
                // None or less, either way, and nothing is changed.
                match get(Key::Radius).and_then(pair).filter(|r| r.0 > 0.0 && r.1 > 0.0) {
                    Some(radius) => {
                        let greatest = get(Key::Operator) == Some("dilate");
                        Kind::Spread { radius: scaled(radius), greatest }
                    }
                    None => Kind::Same,
                }
            }
            Tag::FeTurbulence => {
                let frequency = get(Key::BaseFrequency).map_or(Some((0.0, 0.0)), pair);
                let frequency = frequency.unwrap_or((0.0, 0.0));
                let octaves = number(Key::NumOctaves, 1.0);
                let octaves = if octaves < 0.0 { 1.0 } else { octaves };
                if frequency.0 < 0.0 || frequency.1 < 0.0 {
                    return Ok(Kind::Clear);
                }
                let octaves = whole(octaves, usize::MAX);
                Kind::Noise {
                    clouds: Clouds {
                        frequency,
                        octaves: u32::try_from(octaves).unwrap_or(u32::MAX).min(MAX_OCTAVES),
                        fractal: get(Key::Type) == Some("fractalNoise"),
                        // (Its place is known once the part is.)
                        stitch: (get(Key::StitchTiles) == Some("stitch")).then_some(Stitch {
                            x: 0.0,
                            y: 0.0,
                            width: 0.0,
                            height: 0.0,
                        }),
                    },
                    seed: number(Key::Seed, 0.0),
                }
            }
            Tag::FeDiffuseLighting | Tag::FeSpecularLighting => {
                self.lighting(i, tag, given, units, linear)?.map_or(Kind::Clear, Kind::Light)
            }
            Tag::FeImage => match get(Key::Href).map(|href| href.strip_prefix('#')) {
                Some(Some(id)) => Kind::Image(self.document.find(id)),
                Some(None) => Kind::Picture(i),
                None => Kind::Clear,
            },
            _ => Kind::Clear,
        })
    }

    /// A light, its lamp in the element's own space.
    fn lighting(
        &mut self,
        i: usize,
        tag: Tag,
        given: &ByKey<&'s str>,
        units: &Units,
        linear: bool,
    ) -> Result<Option<Light>, Error> {
        let get = |key| given.get(key).map(str::trim).and_then(one);
        let shiny = tag == Tag::FeSpecularLighting;
        let constant =
            get(if shiny { Key::SpecularConstant } else { Key::DiffuseConstant }).unwrap_or(1.0);
        let exponent = get(Key::SpecularExponent).unwrap_or(1.0);
        if shiny && !(0.0..=128.0).contains(&exponent) {
            return Ok(None);
        }
        let mut child = self.document.elements.get(i).and_then(|e| e.first_child);
        let mut lamp = None;
        while let (Some(c), None) = (child, lamp) {
            self.meter.spend(STEP_WORK)?;
            let Some(element) = self.document.elements.get(c) else { break };
            child = element.next;
            let given = self.given.of(c, &mut self.meter)?;
            let get = |key| given.get(key).map(str::trim).and_then(one).unwrap_or(0.0);
            let point = |[x, y, z]: [Key; 3]| units.point([get(x), get(y), get(z)]);
            #[expect(clippy::wildcard_enum_match_arm, reason = "the lamps among many elements")]
            match element.tag {
                Tag::FeDistantLight => {
                    let (azimuth, elevation) =
                        (get(Key::Azimuth).to_radians(), get(Key::Elevation).to_radians());
                    let flat = elevation.cos();
                    let way = [azimuth.cos() * flat, azimuth.sin() * flat, elevation.sin()];
                    lamp = Some(Lamp::Distant(way));
                }
                Tag::FePointLight => lamp = Some(Lamp::Point(point([Key::X, Key::Y, Key::Z]))),
                Tag::FeSpotLight => {
                    let exponent = given.get(Key::SpecularExponent).map(str::trim).and_then(one);
                    let cone = given.get(Key::LimitingConeAngle).map(str::trim).and_then(one);
                    lamp = Some(Lamp::Spot {
                        at: point([Key::X, Key::Y, Key::Z]),
                        // (Where it points; the way is known in pixels.)
                        way: point([Key::PointsAtX, Key::PointsAtY, Key::PointsAtZ]),
                        exponent: exponent.unwrap_or(1.0),
                        cone: cone.map(|angle| angle.abs().to_radians().cos()),
                    });
                }
                _ => {}
            }
        }
        let Some(lamp) = lamp else { return Ok(None) };
        let white = Colour { rgb: [255; 3], alpha: 255 };
        let colour = self.said_colour(i, Key::LightingColor, Key::Offset, white)?;
        let own = |v: u8| {
            let v = f64::from(v) / 255.0;
            if linear { to_light(v) } else { v }
        };
        Ok(Some(Light {
            lamp,
            colour: colour.rgb.map(own),
            height: get(Key::SurfaceScale).unwrap_or(1.0),
            constant,
            exponent: shiny.then_some(exponent),
        }))
    }

    // Doing.

    /// Paints an element by itself and does these filters to it: what is then to be put on the layer
    /// under it, or nothing.
    pub(crate) fn filtered(
        &mut self,
        steps: &[Step<'s>],
        place: &Place<'s, '_>,
        paint: Paint<'_, 's>,
    ) -> Result<Option<Canvas>, Error> {
        let under = self.layers.last().map_or(Area::new(self.side), Canvas::area);
        let Some((frame, to_picture)) = self.frame(steps, place, &under) else { return Ok(None) };
        let inner = Place { to_pixels: frame.to, clip: None, ..*place };
        let source = self.on_frame(frame.side, |this| paint(this, &inner))?;
        let mut made = Made { plane: source, linear: false };
        for step in steps {
            if let Some(element) = step.element {
                push(&mut self.within, element)?;
            }
            let held = self.held;
            let result = self.run(step, made, &frame, place);
            self.held = held;
            if step.element.is_some() {
                self.within.pop();
            }
            made = result?;
        }
        if made.linear {
            made.plane.change_light(false, &mut self.meter)?;
        }
        self.unframed(&made.plane, &to_picture, &under)
    }

    /// The frame for some filters, and from it to the picture; `None` when nothing of it shows.
    fn frame(
        &mut self,
        steps: &[Step<'s>],
        place: &Place<'s, '_>,
        under: &Area,
    ) -> Option<(Frame, Transform)> {
        let own = place.to_pixels;
        let scale = Self::scale(&own);
        // Straight, its pixels are the picture's; at a slant, they are the element's, as large.
        let straight = own.b == 0.0 && own.c == 0.0 && own.a > 0.0 && own.d > 0.0;
        let to = if straight { own } else { Transform::scale(scale.0, scale.1) };
        let back = to.after(&own.inverse()?);
        let ((x, y), (width, height)) = under.sides();
        let side = |v: usize| f64::from(u32::try_from(v).unwrap_or(u32::MAX));
        let (x, y, width, height) = (side(x), side(y), side(width), side(height));
        let mut low = Point::new(f64::INFINITY, f64::INFINITY);
        let mut high = Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
        for (dx, dy) in [(0.0, 0.0), (width, 0.0), (0.0, height), (width, height)] {
            let p = back.apply(Point::new(x + dx, y + dy));
            low = Point::new(low.x.min(p.x), low.y.min(p.y));
            high = Point::new(high.x.max(p.x), high.y.max(p.y));
        }
        // What is further away than this from all that shows does not count.
        let most = (((high.x - low.x) / 2.0).max(1.0), ((high.y - low.y) / 2.0).max(1.0));
        let mut reach = (0.0f64, 0.0f64);
        // From the last filter to the first: each needs as much more around as it reaches.
        let mut frame = [low.x.floor(), low.y.floor(), high.x.ceil(), high.y.ceil()];
        for step in steps.iter().rev() {
            if let Some(region) = &step.region {
                let [x, y, right, bottom] = region.region(scale, (to.e, to.f));
                frame =
                    [frame[0].max(x), frame[1].max(y), frame[2].min(right), frame[3].min(bottom)];
            }
            let before = reach;
            for part in &step.parts {
                let own = part.kind.reach();
                reach = ((reach.0 + own.0).min(most.0), (reach.1 + own.1).min(most.1));
            }
            let more = ((reach.0 - before.0).ceil(), (reach.1 - before.1).ceil());
            frame = [frame[0] - more.0, frame[1] - more.1, frame[2] + more.0, frame[3] + more.1];
        }
        if let Some(region) = steps.first().and_then(|step| step.region) {
            // The first sees nothing outside its region.
            let [x, y, right, bottom] = region.region(scale, (to.e, to.f));
            frame = [frame[0].max(x), frame[1].max(y), frame[2].min(right), frame[3].min(bottom)];
        }
        let (across, down) = (frame[2] - frame[0], frame[3] - frame[1]);
        if !(across >= 1.0 && down >= 1.0) {
            return None;
        }
        // (At a steep slant what shows may be spread over far more.)
        // (Of the picture itself: in a frame within a frame it would be four times as much at each.)
        let most = (4.0 * side(self.picture.0) * side(self.picture.1) + 65536.0)
            .min(f64::from(u32::try_from(self.limits.max_pixels).unwrap_or(u32::MAX)));
        if across * down > most {
            self.missing.add(Missing::LIMITED);
            return None;
        }
        let side = (whole(across, usize::MAX), whole(down, usize::MAX));
        let origin = Transform::translate(-frame[0], -frame[1]);
        let to_picture = own.after(&to.inverse()?).after(&Transform::translate(frame[0], frame[1]));
        let to = origin.after(&to);
        Some((Frame { to, scale, shift: (to.e, to.f), side }, to_picture))
    }

    /// What `paint` paints on pixels of their own.
    pub(crate) fn on_frame(
        &mut self,
        side: (usize, usize),
        paint: impl FnOnce(&mut Self) -> Result<(), Error>,
    ) -> Result<Plane, Error> {
        let canvas = Canvas::new(Area::new(side), &mut self.meter)?;
        let outside = std::mem::replace(&mut self.side, side);
        let around = std::mem::take(&mut self.layers);
        // (As many layers are left as there were.)
        let depth = self.limits.max_layers;
        self.limits.max_layers = depth.saturating_sub(around.len());
        let result = push(&mut self.layers, canvas).and_then(|()| paint(self));
        let own = std::mem::replace(&mut self.layers, around).into_iter().next();
        self.limits.max_layers = depth;
        self.side = outside;
        result?;
        let pixels = own.map(Canvas::into_pixels).unwrap_or_default();
        Ok(Plane { width: side.0, height: side.1, pixels })
    }

    /// A frame's pixels as a canvas of the picture, the size of what they take in.
    fn unframed(
        &mut self,
        plane: &Plane,
        to_picture: &Transform,
        under: &Area,
    ) -> Result<Option<Canvas>, Error> {
        let side = |v: usize| f64::from(u32::try_from(v).unwrap_or(u32::MAX));
        let (width, height) = (side(plane.width), side(plane.height));
        let mut low = Point::new(f64::INFINITY, f64::INFINITY);
        let mut high = Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
        for (x, y) in [(0.0, 0.0), (width, 0.0), (0.0, height), (width, height)] {
            let p = to_picture.apply(Point::new(x, y));
            low = Point::new(low.x.min(p.x), low.y.min(p.y));
            high = Point::new(high.x.max(p.x), high.y.max(p.y));
        }
        let straight = to_picture.b == 0.0 && to_picture.c == 0.0 && to_picture.a > 0.0;
        if straight {
            (low, high) = (
                Point::new(low.x.round(), low.y.round()),
                Point::new(high.x.round(), high.y.round()),
            );
        }
        let area = under.around(low, high);
        let ((left, top), (width, height)) = area.sides();
        let mut out = Plane::new(width, height, &mut self.meter)?;
        let Some(back) = to_picture.inverse() else { return Ok(None) };
        let signed = |v: usize| i64::try_from(v).unwrap_or(i64::MAX);
        if straight {
            let (dx, dy) = (nearest(low.x), nearest(low.y));
            for y in 0..height {
                let from = signed(top.saturating_add(y)).saturating_sub(dy);
                let Ok(from) = usize::try_from(from) else { continue };
                let skip = usize::try_from(signed(left).saturating_sub(dx)).unwrap_or(0);
                let row = plane.row(from).iter().skip(skip);
                for (slot, &pixel) in out.row_mut(y).iter_mut().zip(row) {
                    *slot = pixel;
                }
            }
            return Ok(Canvas::of(area, out.pixels));
        }
        let pixels = u64::try_from(out.pixels.len()).unwrap_or(u64::MAX);
        self.meter.spend(pixels.saturating_mul(SLANT_WORK))?;
        for y in 0..height {
            let down = side(top.saturating_add(y)) + 0.5;
            for (x, slot) in (0..width).zip(out.row_mut(y)) {
                // Between the four pixels around the place it comes from.
                let p = back.apply(Point::new(side(left.saturating_add(x)) + 0.5, down));
                let (px, py) = (p.x - 0.5, p.y - 0.5);
                let (fx, fy) = (px.floor(), py.floor());
                let (sx, sy) = (px - fx, py - fy);
                let (cx, cy) = (nearest(fx), nearest(fy));
                let mut sum = [0.0; 4];
                for (dx, dy, share) in [
                    (0, 0, (1.0 - sx) * (1.0 - sy)),
                    (1, 0, sx * (1.0 - sy)),
                    (0, 1, (1.0 - sx) * sy),
                    (1, 1, sx * sy),
                ] {
                    let pixel = plane.at(cx.saturating_add(dx), cy.saturating_add(dy));
                    for (sum, v) in sum.iter_mut().zip(pixel) {
                        *sum += share * f64::from(v);
                    }
                }
                *slot = sum.map(|v| byte(v / 255.0));
            }
        }
        Ok(Canvas::of(area, out.pixels))
    }

    /// Does one filter, primitive by primitive. Each picture is let go when nothing later needs it.
    fn run(
        &mut self,
        step: &Step<'s>,
        source: Made,
        frame: &Frame,
        place: &Place<'s, '_>,
    ) -> Result<Made, Error> {
        let mut source = Some(source);
        if let (Some(source), Some(region)) = (&mut source, &step.region) {
            source.plane.keep(&frame.region(region), &mut self.meter)?;
        }
        // The last primitive that needs the source, and each of the others.
        let mut last_source = 0usize;
        let mut last: Vec<usize> = Vec::new();
        for (n, part) in (0..usize::MAX).zip(&step.parts) {
            push(&mut last, n)?;
            for input in &part.inputs {
                match input {
                    Input::Source | Input::Alpha => last_source = n,
                    Input::Made(i) => {
                        if let Some(slot) = last.get_mut(*i) {
                            *slot = n;
                        }
                    }
                }
            }
        }
        let end = step.parts.len().saturating_sub(1);
        let mut made: Vec<Option<Made>> = Vec::new();
        for (n, part) in (0..usize::MAX).zip(&step.parts) {
            let mut given: Vec<Made> = Vec::new();
            for (k, input) in (0..usize::MAX).zip(&part.inputs) {
                // One used for the last time is taken, and any other copied.
                let again = part.inputs.iter().skip(k.saturating_add(1)).any(|other| {
                    let of_source = |input: &Input| matches!(input, Input::Source | Input::Alpha);
                    other == input || (of_source(other) && of_source(input))
                });
                let (slot, done) = match input {
                    Input::Source | Input::Alpha => (Some(&mut source), last_source <= n),
                    Input::Made(i) => (made.get_mut(*i), last.get(*i).is_none_or(|&l| l <= n)),
                };
                let own = match slot {
                    Some(slot) if done && !again => slot.take(),
                    Some(Some(own)) => {
                        Some(Made { plane: own.plane.copy(&mut self.meter)?, linear: own.linear })
                    }
                    _ => None,
                };
                let mut own = match own {
                    Some(own) => own,
                    None => self.clear(frame)?,
                };
                if *input == Input::Alpha {
                    own.plane.each(2, &mut self.meter, |[_, _, _, a]| [0, 0, 0, a])?;
                    own.linear = part.linear;
                }
                let moves = matches!(part.kind, Kind::Offset(_) | Kind::Tile | Kind::Same);
                if own.linear != part.linear && !moves {
                    own.plane.change_light(part.linear, &mut self.meter)?;
                    own.linear = part.linear;
                }
                // (A merge puts them together as they come, and holds two at most.)
                if part.kind.is_merge()
                    && let Some(under) = given.first_mut()
                {
                    let above = own.plane;
                    under.plane.with(&above, JOIN_WORK, &mut self.meter, |a, b| over(b, a))?;
                    continue;
                }
                push(&mut given, own)?;
            }
            let of = |input: &Input| match input {
                Input::Made(i) => step.parts.get(*i).and_then(|part| part.rect),
                Input::Source | Input::Alpha => step.region,
            };
            let input_part = part.inputs.first().and_then(of);
            let mut result = self.make(part, given, input_part, frame, place)?;
            if let Some(rect) = &part.rect {
                result.plane.keep(&frame.part(rect), &mut self.meter)?;
            }
            if let (Some(region), true) = (&step.region, n == end) {
                result.plane.keep(&frame.region(region), &mut self.meter)?;
            }
            if n == end {
                return Ok(result);
            }
            // One that nothing needs is not kept.
            let needed = last.get(n).is_some_and(|&last| last > n);
            push(&mut made, needed.then_some(result))?;
            let mut held = 0usize;
            for made in &made {
                held = held.saturating_add(usize::from(made.is_some()));
            }
            self.meter.spend(u64::try_from(made.len()).unwrap_or(u64::MAX))?;
            if held.saturating_add(self.held) > MAX_HELD {
                self.missing.add(Missing::LIMITED);
                break;
            }
            if last_source <= n {
                source = None;
            }
        }
        self.clear(frame)
    }

    fn clear(&mut self, frame: &Frame) -> Result<Made, Error> {
        let plane = Plane::new(frame.side.0, frame.side.1, &mut self.meter)?;
        Ok(Made { plane, linear: false })
    }

    /// What one primitive makes of what it is given.
    fn make(
        &mut self,
        part: &Primitive<'s>,
        given: Vec<Made>,
        input_part: Option<Rect>,
        frame: &Frame,
        place: &Place<'s, '_>,
    ) -> Result<Made, Error> {
        let mut given = given.into_iter();
        let mut first = match given.next() {
            Some(first) => first,
            None => self.clear(frame)?,
        };
        let second = given.next();
        let meter = &mut self.meter;
        match &part.kind {
            Kind::Same | Kind::Merge => {}
            Kind::Clear => return self.clear(frame),
            Kind::Blend(blend) => {
                if let Some(second) = second {
                    let blend = *blend;
                    first.plane.with(&second.plane, BLEND_WORK, meter, |above, under| {
                        mix(blend, above, under)
                    })?;
                }
            }
            Kind::Composite(how) => {
                if let Some(second) = second {
                    let how = *how;
                    first.plane.with(&second.plane, BLEND_WORK, meter, |a, b| joined(how, a, b))?;
                }
            }
            Kind::Blur(deviation) => first.plane.blur(*deviation, meter)?,
            Kind::Matrix(matrix) => first.plane.matrix(matrix, meter)?,
            Kind::Transfer(curves) => {
                meter.spend(CURVE_WORK)?;
                first.plane.transfer(&curves.each_ref().map(Curve::levels), meter)?;
            }
            Kind::Convolve(matrix) => first.plane = first.plane.convolve(matrix, meter)?,
            Kind::Displace { channels, scale } => {
                if let Some(second) = second {
                    first.plane = first.plane.displace(&second.plane, *channels, *scale, meter)?;
                }
            }
            Kind::Flood(colour) => {
                let [r, g, b] = colour.rgb.map(|v| crate::canvas::part(v, colour.alpha));
                first.plane.each(2, meter, |_| [r, g, b, colour.alpha])?;
                first.linear = false;
            }
            Kind::Offset((x, y)) => {
                first.plane = first.plane.offset(nearest(*x), nearest(*y), meter)?;
            }
            Kind::Spread { radius, greatest } => {
                // As wide as twice the radius, as near as an odd number of pixels comes to it.
                let most = frame.side.0.max(frame.side.1);
                let radius = (whole(radius.0.round(), most), whole(radius.1.round(), most));
                first.plane.spread(radius, *greatest, meter)?;
            }
            Kind::Shadow { offset, deviation, colour } => {
                let own = |v: u8| {
                    let v = f64::from(v) / 255.0;
                    byte(if part.linear { to_light(v) } else { v })
                };
                let colour = Colour { rgb: colour.rgb.map(own), ..*colour };
                shade(&mut first.plane, *offset, *deviation, colour, meter)?;
            }
            Kind::Tile => {
                if let Some(rect) = &input_part {
                    // (All of it, though part may be outside the frame.)
                    let [x, y, right, bottom] = rect.pixels(frame.scale, frame.shift).map(nearest);
                    let long = |from: i64, to: i64| to.saturating_sub(from);
                    let size = (long(x, right), long(y, bottom));
                    first.plane = first.plane.tile((x, y), size, meter)?;
                }
            }
            Kind::Noise { clouds, seed } => {
                noise(&mut first.plane, clouds, *seed, part.rect, frame, meter)?;
                first.linear = part.linear;
            }
            Kind::Light(light) => {
                let lamp = frame.lamp(light.lamp);
                let all = Part { x: (0, frame.side.0), y: (0, frame.side.1) };
                let own = part.rect.map_or(all, |rect| frame.part(&rect));
                // (Or a drawing shown larger would look flatter.)
                let height = light.height * frame.upward();
                let light = Light { lamp, height, ..*light };
                first.plane = lit(&first.plane, &light, &own, meter)?;
                first.linear = part.linear;
            }
            Kind::Picture(element) => {
                if let Some(rect) = part.rect {
                    let given = self.given.of(*element, &mut self.meter)?;
                    // (It is not to look like the element the filter is on.)
                    let style = self.style_of(*element, place.view)?;
                    let inner = Place { style, to_pixels: frame.to, clip: None, ..*place };
                    let (corner, size) =
                        (Point::new(rect.x, rect.y), (Some(rect.width), Some(rect.height)));
                    first.plane = self.on_frame(frame.side, |this| {
                        this.picture(*element, &ByKey::new(), corner, size, &inner, &given)
                    })?;
                    first.linear = false;
                }
            }
            Kind::Image(element) => {
                if let (Some(element), Some(rect)) = (*element, part.rect) {
                    let corner = Transform::translate(rect.x, rect.y);
                    first.plane = self.drawn(element, &corner, frame, place)?;
                    first.linear = false;
                }
            }
        }
        Ok(first)
    }

    /// An element of the drawing on a frame of its own, as a `use` would bring it in.
    fn drawn(
        &mut self,
        element: usize,
        moved: &Transform,
        frame: &Frame,
        place: &Place<'s, '_>,
    ) -> Result<Plane, Error> {
        if self.within.len() >= self.limits.max_depth || self.limits.max_layers == 0 {
            self.missing.add(Missing::LIMITED);
            return Ok(self.clear(frame)?.plane);
        }
        let around = self.document.elements.get(element).and_then(|e| e.parent);
        let mut style = place.style;
        if let Some(around) = around {
            style = self.style_of(around, place.view)?;
        }
        let to_pixels = frame.to.after(moved);
        let inner = Place { style, to_pixels, clip: None, size: (None, None), ..*place };
        // (What this holds meanwhile counts for the filters within.)
        self.held = self.held.saturating_add(4);
        let result = self.on_frame(frame.side, |this| this.element(element, &inner));
        self.held = self.held.saturating_sub(4);
        result
    }
}

impl Kind {
    fn is_merge(&self) -> bool {
        matches!(self, Self::Merge)
    }
}

/// Puts a shadow under what is in a plane.
fn shade(
    plane: &mut Plane,
    offset: (f64, f64),
    deviation: (f64, f64),
    colour: Colour,
    meter: &mut paranoid_vector::Meter,
) -> Result<(), Error> {
    let mut shadow = plane.copy(meter)?;
    // (Moved last: what is moved out of the frame would be missing from the blur.)
    shadow.blur(deviation, meter)?;
    let mut shadow = shadow.offset(nearest(offset.0), nearest(offset.1), meter)?;
    shadow.each(8, meter, |[_, _, _, a]| {
        let a = part(a, colour.alpha);
        let [r, g, b] = colour.rgb.map(|v| part(v, a));
        [r, g, b, a]
    })?;
    plane.with(&shadow, JOIN_WORK, meter, over)
}

/// What numbers of a filter are measured by.
struct Units {
    /// They are shares of the element's box.
    boxed: bool,
    bounds: Rect,
    measure: Measure,
}

impl Units {
    fn length(&self, text: &str, of: Of) -> Option<f64> {
        if !self.boxed {
            return self.measure.length(text, of);
        }
        let one = Measure { width: 1.0, height: 1.0, ..self.measure };
        let v = one.length(text, of)?;
        Some(match of {
            Of::Width => v * self.bounds.width,
            Of::Height => v * self.bounds.height,
            Of::Both => v,
        })
    }

    fn point(&self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        if !self.boxed {
            return [x, y, z];
        }
        let Rect { x: left, y: top, width, height } = self.bounds;
        let both = f64::midpoint(width * width, height * height).sqrt();
        [left + x * width, top + y * height, z * both]
    }
}

/// `text` as one number and nothing more.
fn one(text: &str) -> Option<f64> {
    let mut values = Values::new(text);
    values.space();
    let v = values.number()?;
    values.is_done().then_some(v)
}

/// What a `feFunc…` does to its channel.
fn curve(given: &ByKey<&str>) -> Result<Curve, Error> {
    let get = |key, or: f64| given.get(key).and_then(one).unwrap_or(or);
    let kind = given.get(Key::Type).map(str::trim);
    Ok(match kind {
        Some("table" | "discrete") => {
            let values = given.get(Key::TableValues).map(list).transpose()?.flatten();
            match values.filter(|values| !values.is_empty()) {
                None => Curve::Same,
                Some(values) if kind == Some("table") => Curve::Table(values),
                Some(values) => Curve::Steps(values),
            }
        }
        Some("linear") => Curve::Linear(get(Key::Slope, 1.0), get(Key::Intercept, 0.0)),
        Some("gamma") => {
            Curve::Power(get(Key::Amplitude, 1.0), get(Key::Exponent, 1.0), get(Key::Offset, 0.0))
        }
        _ => Curve::Same,
    })
}

/// The matrix of a `feConvolveMatrix`; `None` when it is wrong.
fn convolution(given: &ByKey<&str>) -> Result<Option<Matrix>, Error> {
    let get = |key| given.get(key).map(str::trim);
    let side = |v: f64| (v >= 1.0 && v.fract() == 0.0).then(|| whole(v, 1 << 20));
    let order = get(Key::Order).map_or(Some((3.0, 3.0)), pair);
    let Some((Some(columns), Some(rows))) = order.map(|(x, y)| (side(x), side(y))) else {
        return Ok(None);
    };
    let values = get(Key::KernelMatrix).map(list).transpose()?.flatten().unwrap_or_default();
    if Some(values.len()) != columns.checked_mul(rows) {
        return Ok(None);
    }
    let sum: f64 = values.iter().sum();
    // (Tenths do not come to nothing exactly.)
    let sum = if sum.abs() < 1e-6 { 1.0 } else { sum };
    let divisor = get(Key::Divisor).and_then(one).filter(|&v| v != 0.0).unwrap_or(sum);
    // One that is not in the matrix is as none.
    let target = |key, len: usize| {
        let own = get(key).and_then(one).map(nearest);
        let own = own.filter(|&v| usize::try_from(v).is_ok_and(|v| v < len));
        own.unwrap_or(i64::try_from(len / 2).unwrap_or(0))
    };
    let (x, y) = (target(Key::TargetX, columns), target(Key::TargetY, rows));
    Ok(Some(Matrix {
        columns,
        values,
        target: (x, y),
        divisor,
        bias: get(Key::Bias).and_then(one).unwrap_or(0.0),
        edge: match get(Key::EdgeMode) {
            Some("none") => Edge::None,
            Some("wrap") => Edge::Wrap,
            _ => Edge::Duplicate,
        },
        keeps_alpha: get(Key::PreserveAlpha) == Some("true"),
    }))
}

/// Fills a plane with clouds, each pixel by its place in the element's own space.
fn noise(
    plane: &mut Plane,
    clouds: &Clouds,
    seed: f64,
    rect: Option<Rect>,
    frame: &Frame,
    meter: &mut paranoid_vector::Meter,
) -> Result<(), Error> {
    let Some(back) = frame.to.inverse() else { return Ok(()) };
    let rect = rect.unwrap_or_default();
    let stitch = clouds.stitch.map(|_| Stitch {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    });
    let clouds = Clouds { stitch, ..*clouds };
    let part = frame.part(&rect);
    let across = part.x.1.saturating_sub(part.x.0);
    let pixels = across.saturating_mul(part.y.1.saturating_sub(part.y.0));
    let each = NOISE_WORK.saturating_mul(4).saturating_mul(u64::from(clouds.octaves));
    let each = each.saturating_add(NOISE_WORK);
    meter.spend(u64::try_from(pixels).unwrap_or(u64::MAX).saturating_mul(each))?;
    meter.spend(1 << 15)?;
    let noise = Noise::new(seed)?;
    let side = |v: usize| f64::from(u32::try_from(v).unwrap_or(u32::MAX));
    for y in part.y.0..part.y.1 {
        for (x, slot) in (0..part.x.1).zip(plane.row_mut(y)).skip(part.x.0) {
            let p = back.apply(Point::new(side(x), side(y)));
            let channel = |channel| noise.cloud(channel, (p.x, p.y), &clouds);
            *slot = multiplied([channel(0), channel(1), channel(2), channel(3)]);
        }
    }
    Ok(())
}
