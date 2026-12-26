//! Colours: from X, Y and B, or from light and two colours, to the file's own; and from those to what is to be shown.
#![expect(clippy::many_single_char_names, reason = "places in a matrix, or X, Y and B")]

use crate::header::{Colour, Image as Header};
use crate::num::{at, long, real};
use crate::render::Plane;
use crate::{Error, Work, many};
use paranoid_pixels::{Primaries, to_light};

/// Work for a pixel made of X, Y and B, or of light and two colours; and to store light in a curve.
const MADE_WORK: u64 = 8;
const CURVE_WORK: u64 = 60;

/// How bright white is when nothing is said, in candelas a square metre: colours of X, Y and B are for that.
const USUAL: f32 = 255.0;

type Row = [f64; 3];
type Matrix = [Row; 3];

fn sum([a, b, c]: Row, [x, y, z]: Row) -> f64 {
    a * x + b * y + c * z
}

fn turned([[a, b, c], [d, e, f], [g, h, i]]: Matrix) -> Matrix {
    [[a, d, g], [b, e, h], [c, f, i]]
}

fn times(first: Matrix, second: Matrix) -> Matrix {
    let columns = turned(second);
    first.map(|row| columns.map(|column| sum(row, column)))
}

fn inverse(m: Matrix) -> Result<Matrix, Error> {
    let [a, b, c] = m;
    let cross = |[a, b, c]: Row, [x, y, z]: Row| [b * z - c * y, c * x - a * z, a * y - b * x];
    let parts = [cross(b, c), cross(c, a), cross(a, b)];
    let [first, ..] = parts;
    let whole = sum(a, first);
    if whole.abs() < 1e-10 {
        return Err(Error::Corrupt("red, green and blue in a line"));
    }
    Ok(turned(parts).map(|row| row.map(|v| v / whole)))
}

type Point = (f64, f64);

fn light((x, y): Point) -> Result<Row, Error> {
    if y.abs() < 1e-10 {
        return Err(Error::Corrupt("a white of no light"));
    }
    Ok([x / y, 1.0, (1.0 - x - y) / y])
}

/// Red, green and blue to X, Y and Z.
fn to_xyz(primaries: [Point; 3], white: Point) -> Result<Matrix, Error> {
    let m = [primaries.map(|p| p.0), primaries.map(|p| p.1), primaries.map(|p| 1.0 - p.0 - p.1)];
    let white = light(white)?;
    let [a, b, c] = inverse(m)?.map(|row| sum(row, white));
    Ok(m.map(|[x, y, z]| [x * a, y * b, z * c]))
}

/// X, Y and Z under one white to those under D50 (Bradford).
fn to_d50(white: Point) -> Result<Matrix, Error> {
    /// What the three cones of the eye see of X, Y and Z, by Bradford.
    const CONES: Matrix =
        [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];
    /// The white of colour profiles, D50, as X, Y and Z.
    const D50: Row = [0.964_22, 1.0, 0.825_21];
    let cones = |white: Row| CONES.map(|row| sum(row, white));
    let (from, to) = (cones(light(white)?), cones(D50));
    let mut scaled = CONES;
    for (row, (from, to)) in scaled.iter_mut().zip(from.iter().zip(to)) {
        if from.abs() < 1e-10 {
            return Err(Error::Corrupt("a white that is not seen"));
        }
        *row = row.map(|v| v * to / from);
    }
    Ok(times(inverse(CONES)?, scaled))
}

/// The primaries and white of sRGB.
const SRGB: [Point; 3] = [
    (0.639_998_686, 0.330_010_138),
    (0.300_003_784, 0.600_003_357),
    (0.150_002_046, 0.059_997_204),
];
const D65: Point = (0.3127, 0.3290);

impl Colour {
    fn white_point(&self) -> Point {
        let [own, ..] = self.own;
        match self.white {
            2 => (f64::from(own.0) / 1e6, f64::from(own.1) / 1e6),
            10 => (1.0 / 3.0, 1.0 / 3.0),
            11 => (0.314, 0.351),
            _ => D65,
        }
    }

    fn primary_points(&self) -> [Point; 3] {
        let [_, own @ ..] = self.own;
        match self.primaries {
            2 => own.map(|(x, y)| (f64::from(x) / 1e6, f64::from(y) / 1e6)),
            9 => [(0.708, 0.292), (0.170, 0.797), (0.131, 0.046)],
            11 => [(0.680, 0.320), (0.265, 0.690), (0.150, 0.060)],
            _ => SRGB,
        }
    }

    /// Whether X, Y and B can be made this at once; else they are made light of sRGB's red, green and blue.
    pub(crate) fn is_known(&self) -> bool {
        !self.profile && (self.space != 1 || self.white == 1)
    }
}

/// Makes a frame's colours those of the file.
pub(crate) fn from_stored(
    planes: &mut [Plane; 3],
    ycbcr: bool,
    image: &Header,
    work: &mut Work,
) -> Result<(), Error> {
    let [first, ..] = &*planes;
    let pixels = long(first.data.len());
    if ycbcr {
        work.spend(pixels.saturating_mul(MADE_WORK))?;
        from_ycbcr(planes);
        return Ok(());
    }
    if !image.xyb {
        return Ok(());
    }
    let curve = Curve::new(&image.colour, image.intensity);
    let each = if curve.is_none() { MADE_WORK } else { MADE_WORK.saturating_add(CURVE_WORK) };
    work.spend(pixels.saturating_mul(each))?;
    from_xyb(planes, image, curve).map(|_bright| ())
}

/// Makes a frame's X, Y and B those of the file, with what `inks` does to them as light on the way.
pub(crate) fn from_stored_with(
    planes: &mut [Plane; 3],
    image: &Header,
    work: &mut Work,
    inks: impl FnOnce(&mut [Plane; 3], &mut Work) -> Result<(), Error>,
) -> Result<(), Error> {
    let [first, ..] = &*planes;
    let pixels = long(first.data.len());
    work.spend(pixels.saturating_mul(MADE_WORK.saturating_add(CURVE_WORK)))?;
    let bright = from_xyb(planes, image, None)?;
    inks(planes, work)?;
    let Some(curve) = Curve::new(&image.colour, image.intensity) else { return Ok(()) };
    let [a, b, c] = planes;
    for ((a, b), c) in a.data.iter_mut().zip(&mut b.data).zip(&mut c.data) {
        [*a, *b, *c] = curve.store([*a, *b, *c], bright);
    }
    Ok(())
}

/// Cb, Y and Cr, as JPEG has them, to red, green and blue.
fn from_ycbcr(planes: &mut [Plane; 3]) {
    let [cb, y, cr] = planes;
    for ((cb, y), cr) in cb.data.iter_mut().zip(&mut y.data).zip(&mut cr.data) {
        let (blue, bright, red) = (*cb, *y + 128.0 / 255.0, *cr);
        *cb = bright + 1.402 * red;
        *y = bright - 0.114 * 1.772 / 0.587 * blue - 0.299 * 1.402 / 0.587 * red;
        *cr = bright + 1.772 * blue;
    }
}

/// X, Y and B to the file's own colours. Says how much each of red, green and blue is of how bright it is.
fn from_xyb(
    planes: &mut [Plane; 3],
    image: &Header,
    curve: Option<Curve>,
) -> Result<[f32; 3], Error> {
    let c = &image.colour;
    let grey = c.space == 1;
    let [a, b, d, e, f, g, h, i, j] = image.opsin.map(f64::from);
    let mut m = [[a, b, d], [e, f, g], [h, i, j]];
    let mut bright = [0.2126, 0.7152, 0.0722];
    if c.is_known() && !grey && (c.primaries != 1 || c.white != 1) {
        let own = to_xyz(c.primary_points(), c.white_point())?;
        [_, bright, _] = own;
        let ours = times(to_d50(D65)?, to_xyz(SRGB, D65)?);
        let theirs = times(to_d50(c.white_point())?, own);
        m = times(times(inverse(theirs)?, ours), m);
    }
    if grey {
        m = times([bright; 3], m);
    }
    let scale = f64::from(USUAL / image.intensity);
    let m = m.map(|row| row.map(|v| single(v * scale)));
    let bright = bright.map(single);
    // (Each has a loop of its own, that of sRGB with nothing in it but sums.)
    match curve {
        None => mixed(planes, image.bias, m, |own| own),
        Some(Curve::Srgb) => mixed(planes, image.bias, m, |own| own.map(srgb)),
        Some(curve) => mixed(planes, image.bias, m, |own| curve.store(own, bright)),
    }
    Ok(bright)
}

/// Light as sRGB stores it: libjxl's curve, a fraction of two polynomials of its root. It is within 2e-7 of the
/// true one up to white; at twice that it is 0.00005 off, as libjxl's is.
#[inline]
fn srgb(v: f32) -> f32 {
    let a = v.abs();
    let x = a.sqrt();
    let over = (((0.735_262_96 * x + 1.474_205_3) * x + 0.390_384_3) * x + 0.005_287_254_6) * x
        - 0.000_513_515_2;
    let under = (((0.024_248_678 * x + 0.925_848_2) * x + 1.340_816_9) * x + 0.303_667_5) * x
        + 0.010_045_196;
    let own = if a > 0.003_130_8 { over / under } else { a * 12.92 };
    own.copysign(v)
}

#[inline]
fn mixed(
    planes: &mut [Plane; 3],
    bias: [f32; 3],
    m: [[f32; 3]; 3],
    store: impl Fn([f32; 3]) -> [f32; 3],
) {
    let [root_a, root_b, root_c] = bias.map(f32::cbrt);
    let [bias_a, bias_b, bias_c] = bias;
    let [x, y, b] = planes;
    for ((x, y), b) in x.data.iter_mut().zip(&mut y.data).zip(&mut b.data) {
        let cube = |v: f32, root: f32, bias: f32| {
            let v = v - root;
            v * v * v + bias
        };
        let long = cube(*y + *x, root_a, bias_a);
        let middle = cube(*y - *x, root_b, bias_b);
        let short = cube(*b, root_c, bias_c);
        [*x, *y, *b] = store(m.map(|[a, b, c]| a * long + b * middle + c * short));
    }
}

#[expect(clippy::as_conversions, clippy::cast_possible_truncation, reason = "the nearest there is")]
fn single(v: f64) -> f32 {
    v as f32
}

/// How light is stored.
#[derive(Clone, Copy, Debug)]
enum Curve {
    Power(f32),
    /// BT.709's.
    Television,
    Srgb,
    /// How bright white is, as a part of the brightest there is.
    Pq(f32),
    /// By what power of how bright it is light was made more, less one.
    Hlg(f32),
}

impl Curve {
    /// None: light itself.
    fn new(c: &Colour, intensity: f32) -> Option<Self> {
        if c.is_known() { Self::of(c, intensity) } else { None }
    }

    /// As the file says, whether X, Y and B can be made such or not.
    fn of(c: &Colour, intensity: f32) -> Option<Self> {
        if let Some(gamma) = c.gamma {
            return Some(Self::Power(real(gamma.cast_signed()) * 1e-7));
        }
        Some(match c.transfer {
            1 => Self::Television,
            13 => Self::Srgb,
            16 => Self::Pq(intensity / 10_000.0),
            17 => Self::Power(1.0 / 2.6),
            18 => Self::Hlg(1.0 / 1.2 * 1.111f32.powf(-(intensity / 1000.0).log2()) - 1.0),
            _ => return None,
        })
    }

    /// Light, from as it is stored, for the white of a page; of HLG, before it is made what is shown.
    fn light(self, v: f32) -> f32 {
        match self {
            Self::Power(power) => v.powf(1.0 / power),
            // (Films' ways of storing light are taken for sRGB's, as others do.)
            Self::Television | Self::Srgb => to_light(v),
            Self::Pq(_) => {
                // SMPTE ST 2084.
                let root = v.min(1.0).powf(32.0 / 2523.0);
                let part = (root - 0.835_937_5).max(0.0) / (18.851_563 - 18.6875 * root);
                part.powf(8192.0 / 1305.0) * (10_000.0 / PAPER)
            }
            // ARIB STD-B67.
            Self::Hlg(_) if v <= 0.5 => v * v / 3.0,
            Self::Hlg(_) => (((v - 0.559_910_7) / 0.178_832_77).exp() + 0.284_668_92) / 12.0,
        }
    }

    fn store(self, own: [f32; 3], bright: [f32; 3]) -> [f32; 3] {
        match self {
            // (As in libjxl, that takes the least light for none.)
            Self::Power(power) => own.map(|v| if v <= 1e-5 { 0.0 } else { v.powf(power) }),
            Self::Television => {
                own.map(|v| if v <= 0.018 { 4.5 * v } else { 1.099 * v.powf(0.45) - 0.099 })
            }
            Self::Srgb => own.map(srgb),
            Self::Pq(white) => own.map(|v| {
                let p = (v.abs() * white).powf(2610.0 / 16_384.0);
                let part = (0.835_937_5 + 18.851_563 * p) / (1.0 + 18.6875 * p);
                part.powf(2523.0 / 32.0).copysign(v)
            }),
            Self::Hlg(power) => {
                let mut own = own;
                if power.abs() >= 0.01 {
                    // (Less than no light, as noise in black has it, has no such power.)
                    let all: f32 = own.iter().zip(bright).map(|(v, much)| v * much).sum();
                    let by = if all > 0.0 { all.powf(power).min(1e9) } else { 0.0 };
                    own = own.map(|v| v * by);
                }
                own.map(|v| {
                    /// ARIB STD-B67's `a`: how fast the upper part of the curve rises.
                    const K: f32 = 0.178_832_77;
                    let a = v.abs();
                    let own = if a <= 1.0 / 12.0 {
                        (3.0 * a).sqrt()
                    } else {
                        K * (12.0 * a - (1.0 - 4.0 * K)).ln() + 0.559_910_7
                    };
                    own.copysign(v)
                })
            }
        }
    }
}

/// How bright the white of a page is (ITU-R BT.2408): what is 1 in a picture as light.
const PAPER: f32 = 203.0;
/// How bright white is where HLG is shown.
const HLG_MOST: f32 = 1000.0;
/// Steps of a table of light, from none to white: between them it is as good as straight.
const STEPS: u16 = 4096;
/// Work for each of them: two powers of a number, for the dearest curve.
const STEP_WORK: u64 = 20;

/// How the colours of a file are made light, for sRGB's red, green and blue: 1 is the white of a page.
#[derive(Debug)]
pub(crate) struct Lamp {
    curve: Option<Curve>,
    /// Light for each step, and for one after the last.
    table: Vec<f32>,
    /// What light is times, if it is stored as such.
    much: f32,
    to_srgb: Option<[[f32; 3]; 3]>,
    /// The share of each in light, for HLG: how bright a colour is shown depends on how bright it is.
    shares: Option<[f32; 3]>,
}

impl Lamp {
    /// None: colours are stored as sRGB has them, or as nobody knows.
    pub(crate) fn new(image: &Header, work: &mut Work) -> Result<Option<Self>, Error> {
        let c = &image.colour;
        if c.is_known() && c.space == 3 {
            return Ok(None);
        }
        let known = !c.profile && (c.is_known() || !image.xyb);
        let primaries = if known && c.space == 0 {
            let near = |(x, y): Point| [single(x), single(y)];
            let [red, green, blue] = c.primary_points().map(near);
            Primaries([red, green, blue, near(c.white_point())])
        } else {
            Primaries::SRGB
        };
        let to_srgb = primaries.to_srgb();
        let usual = matches!(c.transfer, 1 | 2 | 13) && c.gamma.is_none();
        if known && usual && to_srgb.is_none() {
            return Ok(None);
        }
        let curve = if known { Curve::of(c, image.intensity) } else { None };
        work.spend(u64::from(STEPS).saturating_mul(STEP_WORK))?;
        let mut table = many(usize::from(STEPS).saturating_add(2), 0f32)?;
        for (v, slot) in (0u16..u16::MAX).zip(&mut table) {
            let v = f32::from(v) / f32::from(STEPS);
            *slot = curve.map_or(v, |curve| curve.light(v));
        }
        let much = if is_bright(image) { image.intensity / PAPER } else { 1.0 };
        let shares = matches!(curve, Some(Curve::Hlg(_))).then(|| primaries.luma());
        Ok(Some(Self { curve, table, much, to_srgb, shares }))
    }

    fn one(&self, v: f32) -> f32 {
        // (No number is no light.)
        let v = if v > 0.0 { v } else { 0.0 };
        let Some(curve) = self.curve else { return v * self.much };
        if v > 1.0 {
            return curve.light(v);
        }
        let place = v * f32::from(STEPS);
        let first = crate::num::whole(place);
        let (a, b) = (at(&self.table, first), at(&self.table, first.wrapping_add(1)));
        a + (b - a) * place.fract()
    }

    pub(crate) fn light(&self, stored: [f32; 3]) -> [f32; 3] {
        let mut own = stored.map(|v| self.one(v));
        if let Some(shares) = self.shares {
            let all: f32 = own.iter().zip(shares).map(|(v, share)| v * share).sum();
            let by = all.max(0.0).powf(0.2) * (HLG_MOST / PAPER);
            own = own.map(|v| v * by);
        }
        if let Some(rows) = self.to_srgb {
            let [r, g, b] = own;
            own = rows.map(|[x, y, z]| r * x + g * y + b * z);
        }
        own
    }
}

/// Whether there may be light brighter than white: where it is stored so, or as light for a white brighter than usual.
pub(crate) fn is_bright(image: &Header) -> bool {
    let c = &image.colour;
    let light = c.transfer == 8 && c.gamma.is_none() || (image.xyb && !c.is_known());
    if light { image.intensity > USUAL } else { !c.profile && matches!(c.transfer, 16 | 18) }
}

/// Whether what is stored is for a profile, which says what it is.
pub(crate) fn has_profile(image: &Header) -> bool {
    image.colour.profile && !image.xyb && image.black().is_none()
}

#[cfg(test)]
mod tests {
    use super::srgb;

    #[test]
    fn srgb_is_as_it_is_written() {
        for v in 0u16..=2000 {
            let v = f32::from(v) / 1000.0;
            let own = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
            let room = if v <= 1.0 { 1e-6 } else { 1e-4 };
            assert!((srgb(v) - own).abs() < room, "{v}: {} for {own}", srgb(v));
            assert_eq!(srgb(-v), -srgb(v));
        }
    }
}
