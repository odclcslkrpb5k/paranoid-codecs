//! What is drawn over a frame's samples: pieces of earlier frames, lines and noise (Annex K); and frames put over others
//! (Annex F.2).
#![expect(clippy::many_single_char_names, reason = "places in a small square, or X, Y and B")]

use crate::bits::Bits;
use crate::entropy::{Coding, Numbers};
use crate::header::{Blend, Frame, Image as Header, Ink};
use crate::num::{at, long, low, real, real_size, signed, size, whole};
use crate::render::{Plane, mirror, passing};
use crate::{Error, Work, many, push};
use std::f32::consts::{FRAC_1_SQRT_2, PI, SQRT_2};

const fn bad(what: &'static str) -> Error {
    Error::Corrupt(what)
}

/// Work for a sample put with another; for a dot of a line, and a sample of one; and for a sample of noise.
const MIX_WORK: u64 = 4;
const DOT_WORK: u64 = 400;
const LINE_WORK: u64 = 12;
const NOISE_WORK: u64 = 40;

/// A frame's samples: its colours, and the extra channels.
#[derive(Debug, Default)]
pub(crate) struct Layers {
    pub(crate) colours: [Plane; 3],
    pub(crate) extras: Vec<Plane>,
    /// Whether inks of their own are mixed in already.
    pub(crate) inked: bool,
}

impl Layers {
    pub(crate) fn all(&self) -> impl Iterator<Item = &Plane> {
        self.colours.iter().chain(&self.extras)
    }

    pub(crate) fn all_mut(&mut self) -> impl Iterator<Item = &mut Plane> {
        self.colours.iter_mut().chain(&mut self.extras)
    }

    pub(crate) fn new(w: usize, h: usize, extras: usize) -> Result<Self, Error> {
        let mut own = Self {
            colours: [Plane::new(w, h)?, Plane::new(w, h)?, Plane::new(w, h)?],
            extras: Vec::new(),
            inked: false,
        };
        for _ in 0..extras {
            push(&mut own.extras, Plane::new(w, h)?)?;
        }
        Ok(own)
    }

    pub(crate) fn copy(&self, work: &mut Work) -> Result<Self, Error> {
        let mut own = Self::default();
        for (slot, plane) in own.colours.iter_mut().zip(&self.colours) {
            work.spend(passing(plane.data.len()))?;
            *slot = plane.copy()?;
        }
        for plane in &self.extras {
            work.spend(passing(plane.data.len()))?;
            push(&mut own.extras, plane.copy()?)?;
        }
        Ok(own)
    }

    pub(crate) fn size(&self) -> (usize, usize) {
        let [first, ..] = &self.colours;
        (first.w, first.h)
    }
}

/// How new samples and old ones become one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Keep,
    Replace,
    Add,
    Multiply,
    Over,
    Under,
    /// Adds as much of the new as its alpha says, or of the old as its does.
    AddOver,
    AddUnder,
}

impl Mode {
    fn of_patch(v: u32) -> Option<Self> {
        Some(match v {
            0 => Self::Keep,
            1 => Self::Replace,
            2 => Self::Add,
            3 => Self::Multiply,
            4 => Self::Over,
            5 => Self::Under,
            6 => Self::AddOver,
            7 => Self::AddUnder,
            _ => return None,
        })
    }

    fn uses_alpha(self) -> bool {
        matches!(self, Self::Over | Self::Under | Self::AddOver | Self::AddUnder)
    }
}

#[derive(Clone, Copy, Debug)]
struct How {
    mode: Mode,
    alpha: usize,
    clamp: bool,
}

impl How {
    fn of(b: &Blend) -> Self {
        let mode = match b.mode {
            0 => Mode::Replace,
            1 => Mode::Add,
            2 => Mode::Over,
            3 => Mode::AddOver,
            _ => Mode::Multiply,
        };
        Self { mode, alpha: b.alpha, clamp: b.clamp }
    }

    fn limit(self, v: f32) -> f32 {
        if self.clamp { v.clamp(0.0, 1.0) } else { v }
    }
}

/// How much is covered by both, of how much each does.
fn covered(a: f32, b: f32) -> f32 {
    1.0 - (1.0 - a) * (1.0 - b)
}

/// A piece of a row: where it is, and how many samples.
#[derive(Clone, Copy, Debug)]
struct Piece {
    x: usize,
    y: usize,
    wide: usize,
}

impl Piece {
    fn of(self, plane: &Plane) -> &[f32] {
        let own = plane.row(self.y).get(self.x..).unwrap_or_default();
        own.get(..self.wide).unwrap_or(own)
    }

    fn of_mut(self, plane: &mut Plane) -> impl Iterator<Item = &mut f32> {
        plane.row_mut(self.y).iter_mut().skip(self.x).take(self.wide)
    }
}

fn row(all: &[Vec<f32>], c: usize) -> &[f32] {
    all.get(c).map(Vec::as_slice).unwrap_or_default()
}

/// Puts rows of samples with others.
struct Mixer<'i> {
    image: &'i Header,
    /// What there was, of each channel, and what is new.
    old: Vec<Vec<f32>>,
    new: Vec<Vec<f32>>,
}

impl<'i> Mixer<'i> {
    /// For rows of `wide` samples at most.
    fn new(image: &'i Header, wide: usize) -> Result<Self, Error> {
        let (mut old, mut new) = (Vec::new(), Vec::new());
        for _ in 0..image.extras.len().saturating_add(3) {
            push(&mut old, many(wide, 0.0)?)?;
            push(&mut new, many(wide, 0.0)?)?;
        }
        Ok(Self { image, old, new })
    }

    /// Puts a piece of `from` over one of `to`. `how`: of the colours, and then of each extra channel.
    fn put(
        &mut self,
        to: &mut Layers,
        there: Piece,
        from: &Layers,
        here: Piece,
        how: &[How],
    ) -> Result<(), Error> {
        for (row, plane) in self.old.iter_mut().zip(to.all()) {
            row.iter_mut().zip(there.of(plane)).for_each(|(slot, v)| *slot = *v);
        }
        for (row, plane) in self.new.iter_mut().zip(from.all()) {
            row.iter_mut().zip(here.of(plane)).for_each(|(slot, v)| *slot = *v);
        }
        // The colours last: they write alpha as well, whatever it was told to be.
        for c in (3..self.old.len()).chain(0..3) {
            let own = how.get(c.saturating_sub(2)).ok_or(bad("a channel put no way"))?;
            self.channel(to, there, c, *own)?;
        }
        Ok(())
    }

    fn channel(&self, to: &mut Layers, there: Piece, c: usize, how: How) -> Result<(), Error> {
        /// What is said of a file where a layer is mixed by a channel it lacks.
        const NONE: Error = bad("alpha that is not there");
        let colour = c < 3;
        let mut mode = how.mode;
        if colour && mode.uses_alpha() && self.image.alpha().is_none() {
            let adds = matches!(mode, Mode::AddOver | Mode::AddUnder);
            mode = if adds { Mode::Add } else { Mode::Replace };
        }
        let alpha = how.alpha.saturating_add(3);
        if mode.uses_alpha() && alpha >= self.old.len() {
            return Err(NONE);
        }
        let (old, new) = (row(&self.old, c), row(&self.new, c));
        let (old_alpha, new_alpha) = (row(&self.old, alpha), row(&self.new, alpha));
        let is_alpha = c == alpha;
        let Some(plane) = to.all_mut().nth(c) else { return Ok(()) };
        let slots = there.of_mut(plane);
        let both = old.iter().zip(new);
        match mode {
            Mode::Keep => {}
            Mode::Replace => slots.zip(new).for_each(|(slot, v)| *slot = *v),
            Mode::Add => slots.zip(both).for_each(|(slot, (a, b))| *slot = a + b),
            Mode::Multiply => {
                slots.zip(both).for_each(|(slot, (a, b))| *slot = a * how.limit(*b));
            }
            Mode::AddOver | Mode::AddUnder => {
                let (under, over, much) = if mode == Mode::AddOver {
                    (old, new, new_alpha)
                } else {
                    (new, old, old_alpha)
                };
                for (slot, ((u, o), a)) in slots.zip(under.iter().zip(over).zip(much)) {
                    *slot = if is_alpha { *u } else { u + o * how.limit(*a) };
                }
            }
            Mode::Over | Mode::Under => {
                let (under, over) = if mode == Mode::Over {
                    ((old, old_alpha), (new, new_alpha))
                } else {
                    ((new, new_alpha), (old, old_alpha))
                };
                let mixed = self
                    .image
                    .extras
                    .get(how.alpha)
                    .is_some_and(|e| matches!(e.ink, Ink::Alpha { mixed: true }));
                let samples = under.0.iter().zip(under.1).zip(over.0.iter().zip(over.1));
                for (slot, ((u, ua), (o, a))) in slots.zip(samples) {
                    let a = how.limit(*a);
                    let all = covered(*ua, a);
                    *slot = if is_alpha {
                        all
                    } else if mixed {
                        o + u * (1.0 - a)
                    } else if all > 0.0 {
                        (o * a + u * ua * (1.0 - a)) / all
                    } else {
                        0.0
                    };
                }
                if c == 0 {
                    let much = under.1.iter().zip(over.1);
                    let Some(plane) = to.all_mut().nth(alpha) else { return Ok(()) };
                    for (slot, (ua, a)) in there.of_mut(plane).zip(much) {
                        *slot = covered(*ua, how.limit(*a));
                    }
                }
            }
        }
        Ok(())
    }
}

/// A frame later ones are put over or take pieces of.
#[derive(Debug)]
pub(crate) struct Reference {
    pub(crate) layers: Layers,
    /// Kept before its colours were made ones to show.
    pub(crate) before: bool,
}

pub(crate) type References = [Option<Reference>; 4];

fn kept(all: &References, which: usize) -> Option<&Reference> {
    all.get(which)?.as_ref()
}

/// A piece of an earlier frame, and where it goes.
#[derive(Clone, Copy, Debug)]
struct Patch {
    frame: usize,
    from: (usize, usize),
    size: (usize, usize),
    to: (usize, usize),
}

#[derive(Debug)]
pub(crate) struct Patches {
    places: Vec<Patch>,
    /// How each is put, of the colours and of each extra channel.
    how: Vec<How>,
}

impl Patches {
    /// `sides`: of the frame, with its last blocks whole.
    pub(crate) fn read(
        bits: &mut Bits<'_>,
        sides: (usize, usize),
        image: &Header,
        frames: &References,
    ) -> Result<Self, Error> {
        /// What is said of a file where a patch is taken from beyond the kept frame.
        const OUTSIDE: Error = bad("a piece from outside its frame");
        /// What is said of a file where patches pass the limits below.
        const MANY: Error = bad("too many pieces of other frames");
        let coding = Coding::read(bits, 10)?;
        let mut numbers = Numbers::new(&coding, bits, 0)?;
        let mut next = |bits: &mut Bits<'_>, context| numbers.next(bits, context).map(size);
        // (libjxl's limits: at most a source for four pixels, and four places for each.)
        let most = (sides.0.saturating_mul(sides.1) / 4).saturating_add(1024);
        let count = next(bits, 0)?;
        if count > most {
            return Err(MANY);
        }
        let extras = image.extras.len();
        let mut own = Self { places: Vec::new(), how: Vec::new() };
        for _ in 0..count {
            let frame = next(bits, 1)?;
            let source = kept(frames, frame).ok_or(bad("a piece of no frame"))?;
            if !source.before {
                return Err(bad("a piece of a frame with colours to show"));
            }
            let whole = source.layers.size();
            let from = (next(bits, 3)?, next(bits, 3)?);
            let (w, h) = (next(bits, 2)?.saturating_add(1), next(bits, 2)?.saturating_add(1));
            if from.0.saturating_add(w) > whole.0 || from.1.saturating_add(h) > whole.1 {
                return Err(OUTSIDE);
            }
            let room = sides.0.checked_sub(w).zip(sides.1.checked_sub(h)).ok_or(OUTSIDE)?;
            let places = next(bits, 7)?;
            if places >= most.saturating_mul(4).saturating_sub(own.places.len()) {
                return Err(MANY);
            }
            let mut last = None;
            for _ in 0..=places {
                let to = match last {
                    None => (next(bits, 4)?, next(bits, 4)?),
                    Some((x, y)) => {
                        let mut moved = |from: usize| {
                            let by = signed(
                                next(bits, 6)
                                    .and_then(|v| u32::try_from(v).map_err(|_e| OUTSIDE))?,
                            );
                            let by = isize::try_from(by).unwrap_or(isize::MAX);
                            from.checked_add_signed(by).ok_or(OUTSIDE)
                        };
                        (moved(x)?, moved(y)?)
                    }
                };
                if to.0 > room.0 || to.1 > room.1 {
                    return Err(OUTSIDE);
                }
                last = Some(to);
                push(&mut own.places, Patch { frame, from, size: (w, h), to })?;
                for _ in 0..=extras {
                    let mode = next(bits, 5)?;
                    let mode = u32::try_from(mode).ok().and_then(Mode::of_patch);
                    let mode = mode.ok_or(bad("a way of blending there is none of"))?;
                    let some = mode.uses_alpha() && extras > 1;
                    let alpha = if some { next(bits, 8)? } else { 0 };
                    if alpha >= extras.max(1) {
                        return Err(bad("blending by a channel there is none of"));
                    }
                    let limits = mode.uses_alpha() || mode == Mode::Multiply;
                    let clamp = limits && next(bits, 9)? != 0;
                    push(&mut own.how, How { mode, alpha, clamp })?;
                }
            }
        }
        numbers.end()?;
        Ok(own)
    }

    pub(crate) fn draw(
        &self,
        to: &mut Layers,
        image: &Header,
        frames: &References,
        work: &mut Work,
    ) -> Result<(), Error> {
        let (w, h) = to.size();
        let mut mixer = Mixer::new(image, w)?;
        let channels = image.extras.len().saturating_add(3);
        let each = image.extras.len().saturating_add(1);
        for (place, how) in self.places.iter().zip(self.how.chunks_exact(each)) {
            let source = kept(frames, place.frame).ok_or(bad("a piece of no frame"))?;
            let (x, y) = place.to;
            let wide = place.size.0.min(w.saturating_sub(x));
            let high = place.size.1.min(h.saturating_sub(y));
            let count = long(wide).saturating_add(8).saturating_mul(long(high));
            work.spend(count.saturating_mul(long(channels)).saturating_mul(MIX_WORK))?;
            for row in 0..high {
                let there = Piece { x, y: y.wrapping_add(row), wide };
                let here = Piece { x: place.from.0, y: place.from.1.wrapping_add(row), wide };
                mixer.put(to, there, &source.layers, here, how)?;
            }
        }
        Ok(())
    }
}

/// How much of a frame is before the image, and where in the image the rest begins.
fn origin(v: i32) -> (usize, usize) {
    let own = size(v.unsigned_abs());
    if v < 0 { (own, 0) } else { (0, own) }
}

/// Whether a frame is all there is to see where it is put.
pub(crate) fn is_alone(layers: &Layers, frame: &Frame, image: &Header) -> bool {
    let whole = (size(image.width), size(image.height));
    !frame.is_shown()
        || (frame.origin == (0, 0)
            && layers.size() == whole
            && frame.blends.iter().all(|b| b.mode == 0))
}

/// A frame put over those it says.
pub(crate) fn compose(
    layers: &Layers,
    frame: &Frame,
    image: &Header,
    frames: &References,
    work: &mut Work,
) -> Result<Layers, Error> {
    let (w, h) = (size(image.width), size(image.height));
    let channels = image.extras.len().saturating_add(3);
    let count = long(w).saturating_mul(long(h)).saturating_mul(long(channels));
    work.spend(count.saturating_mul(MIX_WORK))?;
    let mut how = Vec::new();
    for blend in &frame.blends {
        push(&mut how, How::of(blend))?;
    }
    let mut to = Layers::new(w, h, image.extras.len())?;
    for (c, plane) in (0usize..usize::MAX).zip(to.all_mut()) {
        let source = frame.blends.get(c.saturating_sub(2)).map_or(0, |b| b.source);
        let Some(under) = kept(frames, source) else { continue };
        if under.before && c < 3 {
            return Err(bad("a frame over one without colours to show"));
        }
        let own = under.layers.all().nth(c).filter(|own| own.w >= w && own.h >= h);
        let own = own.ok_or(bad("a frame over a smaller one"))?;
        for y in 0..h {
            plane.row_mut(y).iter_mut().zip(own.row(y)).for_each(|(slot, v)| *slot = *v);
        }
    }
    let ((from_x, x), (from_y, y)) = (origin(frame.origin.0), origin(frame.origin.1));
    let own = layers.size();
    let wide = own.0.saturating_sub(from_x).min(w.saturating_sub(x));
    let high = own.1.saturating_sub(from_y).min(h.saturating_sub(y));
    if wide > 0 {
        let mut mixer = Mixer::new(image, wide)?;
        for row in 0..high {
            let there = Piece { x, y: y.wrapping_add(row), wide };
            let here = Piece { x: from_x, y: from_y.wrapping_add(row), wide };
            mixer.put(&mut to, there, layers, here, &how)?;
        }
    }
    Ok(to)
}

/// Whether inks of their own go into a frame's colours while those are light: as in libjxl that is so if they are stored as XYB
/// and the frame is all there is to see. Else they go into the colours as the file has them.
pub(crate) fn are_spots_light(frame: &Frame, image: &Header) -> bool {
    image.xyb
        && image.extras.iter().any(|e| matches!(e.ink, Ink::Spot(_)))
        && frame.is_shown()
        && !frame.is_kept()
        && !frame.partial
        && frame.blends.iter().all(|b| b.mode == 0)
}

/// Inks of their own, mixed into the colours.
pub(crate) fn spots(
    colours: &mut [Plane; 3],
    extras: &[Plane],
    image: &Header,
    work: &mut Work,
) -> Result<(), Error> {
    for (extra, ink) in image.extras.iter().zip(extras) {
        let Ink::Spot([red, green, blue, much]) = extra.ink else { continue };
        work.spend(long(ink.data.len()).saturating_mul(3 * MIX_WORK))?;
        for (plane, colour) in colours.iter_mut().zip([red, green, blue]) {
            for (slot, v) in plane.data.iter_mut().zip(&ink.data) {
                let mix = much * v;
                *slot = mix * colour + (1.0 - mix) * *slot;
            }
        }
    }
    Ok(())
}

type Point = (f32, f32);

#[derive(Debug)]
struct Spline {
    points: Vec<Point>,
    /// Frequencies of X, Y, B and of how wide it is, along the line.
    waves: [[f32; 32]; 4],
}

/// Curved lines.
#[derive(Debug)]
pub(crate) struct Splines(Vec<Spline>);

/// Points further out than this are refused, as in libjxl.
const FAR: i64 = 1 << 23;

impl Splines {
    /// `pixels`: how many the frame has.
    pub(crate) fn read(bits: &mut Bits<'_>, pixels: usize) -> Result<Self, Error> {
        /// What is said of a file where a spline's points are too far out to be drawn.
        const LEADS: Error = bad("a line that leads too far");
        /// What is said of a file where there are more splines, or points, than pixels allow.
        const MANY: Error = bad("too many lines");
        #[expect(clippy::as_conversions, clippy::cast_precision_loss, reason = "none is so far")]
        fn point((x, y): (i64, i64)) -> Point {
            (x as f32, y as f32)
        }
        let is_far =
            |(x, y): (i64, i64)| x.unsigned_abs().max(y.unsigned_abs()) >= FAR.unsigned_abs();
        let sum = |a: (i64, i64), b: (i64, i64)| (a.0.saturating_add(b.0), a.1.saturating_add(b.1));
        let coding = Coding::read(bits, 6)?;
        let mut numbers = Numbers::new(&coding, bits, 0)?;
        let mut next = |bits: &mut Bits<'_>, context| numbers.next(bits, context);
        let most = (pixels / 2).min(1 << 20);
        let count = size(next(bits, 2)?);
        if count >= most {
            return Err(MANY);
        }
        let mut starts: Vec<(i64, i64)> = Vec::new();
        for _ in 0..=count {
            let (x, y) = (next(bits, 1)?, next(bits, 1)?);
            let start = match starts.last() {
                Some(last) => sum(*last, (signed(x).into(), signed(y).into())),
                None => (x.into(), y.into()),
            };
            if is_far(start) {
                return Err(LEADS);
            }
            push(&mut starts, start)?;
        }
        let finer = real(signed(next(bits, 0)?)) * 0.125;
        let step = if finer >= 0.0 { 1.0 / (1.0 + finer) } else { 1.0 - finer };
        let mut total = count;
        let mut lines = Vec::new();
        for start in starts {
            let more = size(next(bits, 3)?);
            total = total.saturating_add(more);
            if total >= most {
                return Err(MANY);
            }
            let (mut here, mut by) = (start, (0, 0));
            let mut points = Vec::new();
            push(&mut points, point(here))?;
            for _ in 0..more {
                let own = (signed(next(bits, 4)?).into(), signed(next(bits, 4)?).into());
                by = sum(by, own);
                if by == (0, 0) {
                    return Err(bad("a line that stands still"));
                }
                here = sum(here, by);
                if is_far(by) || is_far(here) {
                    return Err(LEADS);
                }
                push(&mut points, point(here))?;
            }
            let mut waves = [[0f32; 32]; 4];
            for (wave, weight) in waves.iter_mut().zip([0.0042, 0.075, 0.07, 0.3333]) {
                let mut first = FRAC_1_SQRT_2;
                for v in wave {
                    *v = real(signed(next(bits, 5)?)) * first * weight * step;
                    first = 1.0;
                }
            }
            push(&mut lines, Spline { points, waves })?;
        }
        numbers.end()?;
        Ok(Self(lines))
    }

    /// `base`: what X and B have of Y.
    pub(crate) fn draw(
        &self,
        to: &mut [Plane; 3],
        base: [f32; 2],
        work: &mut Work,
    ) -> Result<(), Error> {
        for line in &self.0 {
            let [mut x, light, mut b, wide] = line.waves;
            for (wave, much) in [&mut x, &mut b].into_iter().zip(base) {
                wave.iter_mut().zip(light).for_each(|(slot, v)| *slot += much * v);
            }
            let dots = dots(&curve(&line.points)?, work)?;
            let length = real_size(dots.len()) - 2.0 + dots.last().map_or(0.0, |d| d.1);
            if length <= 0.0 {
                continue;
            }
            work.spend(long(dots.len()).saturating_mul(DOT_WORK))?;
            for (k, (place, weight)) in crate::num::numbered(&dots) {
                let along = 31.0 * (real_size(k) / length).min(1.0) + 0.5;
                // (All four at once: the cosines are the same.)
                let mut v = [0f32; 4];
                let waves = x.iter().zip(&light).zip(b.iter().zip(&wide));
                for (i, ((x, y), (b, wide))) in (0u8..u8::MAX).zip(waves) {
                    let cos = SQRT_2 * (PI / 32.0 * f32::from(i) * along).cos();
                    v.iter_mut().zip([x, y, b, wide]).for_each(|(slot, v)| *slot += v * cos);
                }
                dot(to, *place, *weight, v, work)?;
            }
        }
        Ok(())
    }
}

fn towards(a: Point, b: Point, by: f32) -> Point {
    (a.0 + by * (b.0 - a.0), a.1 + by * (b.1 - a.1))
}

fn far(a: Point, b: Point) -> f32 {
    ((b.0 - a.0) * (b.0 - a.0) + (b.1 - a.1) * (b.1 - a.1)).sqrt()
}

/// 16 points for each part of a centripetal Catmull-Rom spline.
fn curve(points: &[Point]) -> Result<Vec<Point>, Error> {
    let mut out = Vec::new();
    let [first, .., last] = points else {
        for one in points {
            push(&mut out, *one)?;
        }
        return Ok(out);
    };
    // One more at each end, as far on as the next is back.
    let more =
        |end: &Point, next: Option<&Point>| next.map_or(*end, |next| towards(*end, *next, -1.0));
    let mut p = many(points.len().saturating_add(2), *first)?;
    if let [start, middle @ .., end] = p.as_mut_slice() {
        middle.copy_from_slice(points);
        *start = more(first, points.get(1));
        *end = more(last, points.iter().rev().nth(1));
    }
    for p in p.windows(4) {
        let &[a, b, c, d] = p else { continue };
        push(&mut out, b)?;
        let [ab, bc, cd] = [far(a, b), far(b, c), far(c, d)].map(f32::sqrt);
        for i in 1..16u8 {
            // From `b` on.
            let t = f32::from(i) / 16.0 * bc;
            let first = towards(a, b, (t + ab) / ab);
            let second = towards(b, c, t / bc);
            let third = towards(c, d, (t - bc) / cd);
            let one = towards(first, second, (t + ab) / (ab + bc));
            let two = towards(second, third, t / (bc + cd));
            push(&mut out, towards(one, two, t / bc))?;
        }
    }
    push(&mut out, *last)?;
    Ok(out)
}

/// Points one pixel apart along a way, and how far each is from the one before: 1, but for the last.
fn dots(way: &[Point], work: &mut Work) -> Result<Vec<(Point, f32)>, Error> {
    let mut out = Vec::new();
    let Some(&first) = way.first() else { return Ok(out) };
    push(&mut out, (first, 1.0))?;
    let (mut from, mut done) = (first, 0f32);
    for &to in way {
        loop {
            let more = far(from, to);
            if done + more < 1.0 || more.is_nan() {
                done += more;
                from = to;
                break;
            }
            work.spend(LINE_WORK)?;
            from = towards(from, to, (1.0 - done) / more);
            push(&mut out, (from, 1.0))?;
            done = 0.0;
        }
    }
    push(&mut out, (from, done))?;
    Ok(out)
}

/// The error function, as near as libjxl has it (7e-4).
fn erf(x: f32) -> f32 {
    let a = x.abs();
    let d = (((a * 7.773_944e-2 + 2.052_600_2e-4) * a + 2.321_202e-1) * a + 2.778_208e-1) * a;
    let d = 1.0 / ((d + 1.0) * (d + 1.0));
    (1.0 - d * d).copysign(x)
}

/// A dot of a line: a soft spot, of X, Y and B, and so wide.
fn dot(
    to: &mut [Plane; 3],
    (x, y): Point,
    weight: f32,
    [first, light, last, wide]: [f32; 4],
    work: &mut Work,
) -> Result<(), Error> {
    /// 1 / (2 sqrt 2).
    const EDGE: f32 = 0.353_553_4;
    let inverse = 1.0 / wide;
    if !(wide.is_finite() && inverse.is_finite() && weight.is_finite()) {
        return Ok(());
    }
    let colours = [first, light, last];
    let most = colours.iter().fold(0.01f32, |most, c| most.max((c * weight).abs()));
    // Further out than this, less than a thousandth is left.
    let reach = (-2.0 * wide * wide * (0.1f32.ln() * 3.0 - most.ln())).sqrt();
    let [plane, ..] = &*to;
    let (w, h) = (plane.w, plane.h);
    let span = |c: f32, all: usize| {
        let to = whole((c + reach).round() + 1.0).min(all);
        let from = whole((c - reach).round()).min(to);
        (from, to.wrapping_sub(from))
    };
    let ((x0, across), (y0, down)) = (span(x, w), span(y, h));
    work.spend(long(across).saturating_mul(long(down)).saturating_mul(LINE_WORK))?;
    let strength = 0.25 * wide * weight;
    for row in y0..y0.saturating_add(down) {
        let off_y = real_size(row) - y;
        let [a, b, c] = &mut *to;
        let rows = a.row_mut(row).iter_mut().zip(b.row_mut(row)).zip(c.row_mut(row));
        for (column, ((a, b), c)) in crate::num::numbered(rows).skip(x0).take(across) {
            let off_x = real_size(column) - x;
            let half = (off_x * off_x + off_y * off_y).sqrt() * 0.5;
            let one = erf((half + EDGE) * inverse) - erf((half - EDGE) * inverse);
            let much = strength * one * one;
            *a += first * much;
            *b += light * much;
            *c += last * much;
        }
    }
    Ok(())
}

/// Eight generators side by side (xorshift128+), begun from four numbers.
struct Random([(u64, u64); 8]);

impl Random {
    fn new((a, b): (u32, u32), (c, d): (u32, u32)) -> Self {
        let mixed = |z: u64, by: u32, times: u64| (z ^ z.wrapping_shr(by)).wrapping_mul(times);
        let first = |high: u32, low: u32| {
            let both = u64::from(high).wrapping_shl(32) | u64::from(low);
            both.wrapping_add(0x9E37_79B9_7F4A_7C15)
        };
        // (The way splitmix64 has it, but for what is added each time.)
        let next = |z: &mut u64| {
            let own = mixed(mixed(*z, 30, 0xBF58_476D_1CE4_E5B9), 27, 0x94D0_49BB_1331_11EB);
            *z = own ^ own.wrapping_shr(31);
            *z
        };
        let (mut one, mut two) = (first(a, b), first(c, d));
        Self(std::array::from_fn(|_| (next(&mut one), next(&mut two))))
    }

    /// 16 numbers from 1 up to 2.
    fn next(&mut self) -> [f32; 16] {
        let mut out = [0.0; 16];
        let (pairs, _) = out.as_chunks_mut::<2>();
        for ((a, b), pair) in self.0.iter_mut().zip(pairs) {
            let bits = a.wrapping_add(*b);
            let old = *a ^ a.wrapping_shl(23);
            *a = *b;
            *b ^= old ^ old.wrapping_shr(18) ^ b.wrapping_shr(5);
            let part = |v: u32| f32::from_bits(v.wrapping_shr(9) | 0x3F80_0000);
            *pair = [part(low(bits)), part(low(bits.wrapping_shr(32)))];
        }
        out
    }
}

/// Noise as film has it: stronger or weaker by how light it is, as eight numbers say. `begin`: which frame it is.
pub(crate) fn noise(
    to: &mut [Plane; 3],
    strength: &[f32; 8],
    group: usize,
    begin: (u32, u32),
    base: [f32; 2],
    work: &mut Work,
) -> Result<(), Error> {
    let [first, ..] = &*to;
    let (w, h) = (first.w, first.h);
    work.spend(long(first.data.len()).saturating_mul(NOISE_WORK))?;
    let number = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
    let mut raw = [Plane::new(w, h)?, Plane::new(w, h)?, Plane::new(w, h)?];
    for top in (0..h).step_by(group.max(1)) {
        for left in (0..w).step_by(group.max(1)) {
            let mut random = Random::new(begin, (number(left), number(top)));
            for plane in &mut raw {
                for y in top..top.saturating_add(group).min(h) {
                    let row = plane.row_mut(y).get_mut(left..).unwrap_or_default();
                    let wide = group.min(row.len());
                    for part in row.get_mut(..wide).unwrap_or_default().chunks_mut(16) {
                        part.iter_mut().zip(random.next()).for_each(|(slot, v)| *slot = v);
                    }
                }
            }
        }
    }
    let of = |v: f32| {
        let v = (v * 6.0).max(0.0);
        let (i, part) = if v >= 7.0 { (6, 1.0) } else { (whole(v), v.fract()) };
        let (one, two) = (at(strength, i), at(strength, i.wrapping_add(1)));
        (one + (two - one) * part).clamp(0.0, 1.0)
    };
    let mut rough = [many(w, 0f32)?, many(w, 0f32)?, many(w, 0f32)?];
    let mut sums = many(w, 0f32)?;
    for y in 0..h {
        // What is left when the mean of the 5 by 5 round it is taken away.
        for (out, plane) in rough.iter_mut().zip(&raw) {
            sums.fill(0.0);
            for i in 0..5usize {
                let from = plane.row(mirror(y.wrapping_add(i), 2, h));
                sums.iter_mut().zip(from).for_each(|(slot, v)| *slot += v);
            }
            for (x, (slot, own)) in crate::num::numbered(out.iter_mut().zip(plane.row(y))) {
                let around = (0..5usize).map(|i| at(&sums, mirror(x.wrapping_add(i), 2, w)));
                *slot = around.sum::<f32>() * 0.16 - 4.0 * own;
            }
        }
        let [red, green, both] = &rough;
        let [x, light, b] = &mut *to;
        let [of_x, of_b] = base;
        let slots = x.row_mut(y).iter_mut().zip(light.row_mut(y)).zip(b.row_mut(y));
        for (((x, y), b), ((red, green), both)) in slots.zip(red.iter().zip(green).zip(both)) {
            let both = both * 0.22 * (127.0 / 128.0);
            let red = of(f32::midpoint(*y, *x)) * (red * (0.22 / 128.0) + both);
            let green = of(f32::midpoint(*y, -*x)) * (green * (0.22 / 128.0) + both);
            let all = red + green;
            *x += of_x * all + (red - green);
            *y += all;
            *b += of_b * all;
        }
    }
    Ok(())
}

/// Eight numbers of ten bits: how strong noise is, from dark to light.
pub(crate) fn read_noise(bits: &mut Bits<'_>) -> Result<[f32; 8], Error> {
    let mut strength = [0.0; 8];
    for v in &mut strength {
        *v = real(bits.read(10)?.cast_signed()) / 1024.0;
    }
    Ok(strength)
}
