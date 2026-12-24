//! Pictures as light, which may be brighter than white, and how they are made ones to show.
#![expect(clippy::many_single_char_names, reason = "rows and columns of small matrices")]

use crate::{Channels, Error, Raster, Size, sample_len};

/// A picture as light: samples are numbers in proportion to it, 1 is white and there may be more, for colours of
/// sRGB. Alpha, where there is one, is not mixed with them.
#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    size: Size,
    channels: Channels,
    samples: Vec<f32>,
}

impl Light {
    /// From samples, a row after the other.
    ///
    /// # Errors
    /// [`Error::WrongLength`] if there are not as many as there are to be.
    pub fn new(size: Size, channels: Channels, samples: Vec<f32>) -> Result<Self, Error> {
        let expected = sample_len(size, channels)?;
        if samples.len() != expected {
            let long = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
            return Err(Error::WrongLength {
                expected: long(expected),
                found: long(samples.len()),
            });
        }
        Ok(Self { size, channels, samples })
    }

    #[must_use]
    pub fn size(&self) -> Size {
        self.size
    }

    #[must_use]
    pub fn channels(&self) -> Channels {
        self.channels
    }

    #[must_use]
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    #[must_use]
    pub fn into_samples(self) -> Vec<f32> {
        self.samples
    }

    /// The picture to show.
    ///
    /// # Errors
    /// [`Error::TooLarge`] if there is no memory for it.
    pub fn raster(&self, look: Look) -> Result<Raster, Error> {
        let shade = Shade::new(look);
        let mut out = Vec::new();
        out.try_reserve_exact(self.samples.len()).map_err(|_e| Error::TooLarge)?;
        out.resize(self.samples.len(), 0);
        let each = self.channels.count().max(1);
        for (to, from) in out.chunks_exact_mut(each).zip(self.samples.chunks_exact(each)) {
            match (to, from) {
                ([r, g, b], &[r2, g2, b2]) => [*r, *g, *b] = shade.colour([r2, g2, b2]),
                ([r, g, b, a], &[r2, g2, b2, a2]) if self.channels.alpha() => {
                    [*r, *g, *b] = shade.colour([r2, g2, b2]);
                    *a = Shade::alpha(a2);
                }
                ([v, a], &[v2, a2]) if self.channels.alpha() => {
                    (*v, *a) = (shade.colour([v2; 3])[0], Shade::alpha(a2));
                }
                (to, from) => {
                    for (to, &from) in to.iter_mut().zip(from) {
                        *to = shade.colour([from; 3])[0];
                    }
                }
            }
        }
        Raster::new(self.size, self.channels, out)
    }
}

/// How light is made a picture to show. As it is by default, white is what is 1, and so is all that is brighter.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Look {
    /// How much brighter, in stops: with 1 all is twice as bright.
    pub exposure: f32,
    /// What is bright is made darker, the more the brighter it is, so that there is something to be seen in it.
    pub soft: bool,
}

/// Light to bytes as sRGB has them.
///
/// Light's own bits, its exponent and the first of the rest, say which byte it is or that it is that or the next.
#[derive(Debug, Clone)]
pub struct Shade {
    /// The least light for each byte, and for one more, which there is none of.
    least: [f32; 257],
    /// The byte of the least light of each step.
    near: [u8; STEPS + 1],
    by: f32,
    soft: bool,
}

/// Light of less than this (two to the power of -13) is black: half of a byte's step is a little more.
const BLACK: f32 = 1.0 / 8192.0;
/// Bits of light that are not looked at to find its step: there are 256 steps from any light to twice that, so
/// none has two bytes' beginnings in it. And how many steps there are from [`BLACK`] to white.
const SHIFT: u32 = 15;
const STEPS: usize = 13 * 256;
/// With [`Look::soft`]: up to here light is as it is. (Half of white is seen as three quarters of it.)
const KNEE: f32 = 0.5;
/// Light as bright as this is no brighter: far more than any there is, and far from where numbers end.
const BRIGHTEST: f32 = 1e30;

/// Light, from as it is stored in sRGB.
#[must_use]
pub fn to_light(v: f32) -> f32 {
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "`as` takes what is too large, less than 0 or no number for the nearest there is"
)]
fn byte(v: f32) -> u8 {
    (v + 0.5) as u8
}

impl Shade {
    #[must_use]
    pub fn new(look: Look) -> Self {
        let mut least = [f32::INFINITY; 257];
        for (v, slot) in (0u8..=255).zip(&mut least) {
            *slot = to_light((f32::from(v) - 0.5) / 255.0);
        }
        let mut near = [0u8; STEPS + 1];
        let mut v = 0u8;
        for (bits, slot) in (BLACK.to_bits()..).step_by(1 << SHIFT).zip(&mut near) {
            let light = f32::from_bits(bits);
            while least.get(usize::from(v).wrapping_add(1)).is_some_and(|&next| light >= next) {
                v = v.wrapping_add(1);
            }
            *slot = v;
        }
        let by = if look.exposure.is_finite() { look.exposure.exp2() } else { 1.0 };
        Self { least, near, by, soft: look.soft }
    }

    /// Light from 0 to 1 to the nearest byte.
    #[must_use]
    pub fn byte(&self, light: f32) -> u8 {
        // (What is no number is nothing.)
        let light = if light > 0.0 { light.min(1.0) } else { 0.0 };
        let step = light.to_bits().saturating_sub(BLACK.to_bits()).wrapping_shr(SHIFT);
        let step = usize::try_from(step).unwrap_or(STEPS);
        let v = self.near.get(step).copied().unwrap_or(u8::MAX);
        let next = self.least.get(usize::from(v).wrapping_add(1)).copied();
        v.saturating_add(u8::from(light >= next.unwrap_or(f32::INFINITY)))
    }

    /// Red, green and blue of any brightness.
    #[must_use]
    pub fn colour(&self, light: [f32; 3]) -> [u8; 3] {
        // (No number is no light, and there is an end to how bright it gets.)
        let much = |v: f32| if v > 0.0 { (v * self.by).min(BRIGHTEST) } else { 0.0 };
        let mut light = light.map(much);
        if self.soft {
            let [r, g, b] = light;
            let most = r.max(g).max(b);
            if most > KNEE {
                // All three by the same, so that the colour stays.
                let over = most / KNEE - 1.0;
                let by = (KNEE + (1.0 - KNEE) * (over / (over + (1.0 - KNEE) / KNEE))) / most;
                light = light.map(|v| v * by);
            }
        }
        light.map(|v| self.byte(v))
    }

    #[must_use]
    pub fn alpha(v: f32) -> u8 {
        byte(v * 255.0)
    }
}

/// A number of 16 bits (IEEE 754's binary16).
#[must_use]
pub fn from_half(v: u16) -> f32 {
    let size = u32::from(v & 0x7FFF).wrapping_shl(13);
    let sign = u32::from(v & 0x8000).wrapping_shl(16);
    if v & 0x7C00 == 0x7C00 {
        // Endless, or no number.
        return f32::from_bits(sign | 0x7F80_0000 | size);
    }
    // (Exponents begin elsewhere: two to the power of 112 apart. The least numbers come right too.)
    let v = f32::from_bits(size) * f32::from_bits(0x7780_0000);
    f32::from_bits(v.to_bits() | sign)
}

/// Where the colours of a picture are, as x and y of CIE 1931: red, green, blue, and white.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Primaries(pub [[f32; 2]; 4]);

type Matrix = [[f64; 3]; 3];

/// How the eye tells white from another (Bradford).
const EYE: Matrix =
    [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    let ([a0, a1, a2], [b0, b1, b2]) = (a, b);
    a0 * b0 + a1 * b1 + a2 * b2
}

fn turned([[a, b, c], [d, e, f], [g, h, i]]: Matrix) -> Matrix {
    [[a, d, g], [b, e, h], [c, f, i]]
}

fn times(a: Matrix, b: Matrix) -> Matrix {
    let columns = turned(b);
    a.map(|row| columns.map(|column| dot(row, column)))
}

fn cross([a, b, c]: [f64; 3], [d, e, f]: [f64; 3]) -> [f64; 3] {
    [b * f - c * e, c * d - a * f, a * e - b * d]
}

/// The way back, if there is one.
fn inverse([a, b, c]: Matrix) -> Option<Matrix> {
    let all = dot(a, cross(b, c));
    if all.is_nan() || all.abs() < 1e-9 {
        return None;
    }
    Some(turned([cross(b, c), cross(c, a), cross(a, b)].map(|row| row.map(|v| v / all))))
}

/// Scales what each of three is by.
fn scaled(rows: Matrix, by: [f64; 3]) -> Matrix {
    let ([a, b, c], [x, y, z]) = (rows, by);
    [a.map(|v| v * x), b.map(|v| v * y), c.map(|v| v * z)]
}

fn nearest(all: Matrix) -> [[f32; 3]; 3] {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "`as` takes the nearest there is"
    )]
    all.map(|row| row.map(|v| v as f32))
}

impl Primaries {
    /// Those of sRGB.
    pub const SRGB: Self = Self([[0.64, 0.33], [0.3, 0.6], [0.15, 0.06], [0.3127, 0.329]]);

    /// To XYZ, and what white is there.
    fn to_xyz(self) -> Option<(Matrix, [f64; 3])> {
        if self.0.iter().flatten().any(|v| !v.is_finite() || v.abs() > 10.0) {
            return None;
        }
        let whole = |[x, y]: [f32; 2]| {
            let (x, y) = (f64::from(x), f64::from(y));
            [x, y, 1.0 - x - y]
        };
        let [red, green, blue, white] = self.0.map(whole);
        let [x, y, z] = white;
        if y < 1e-6 {
            return None;
        }
        let white = [x / y, 1.0, z / y];
        let rows = [red, green, blue];
        let much = inverse(turned(rows))?.map(|row| dot(row, white));
        Some((turned(scaled(rows, much)), white))
    }

    /// How much each colour has to do with how light it is: they are 1 together. (Those of sRGB, if these are no
    /// colours.)
    #[must_use]
    pub fn luma(self) -> [f32; 3] {
        let own = self.to_xyz().map(|(all, _)| {
            let [_, light, _] = nearest(all);
            light
        });
        own.unwrap_or([0.2126, 0.7152, 0.0722])
    }

    /// From XYZ to these colours: a row for each. `None` if they are no colours.
    #[must_use]
    pub fn from_xyz(self) -> Option<[[f32; 3]; 3]> {
        Some(nearest(inverse(self.to_xyz()?.0)?))
    }

    /// What makes light of these colours that of sRGB's: a row for each of its three. White stays white, but
    /// where they are X, Y and Z, as such a picture says itself what its white is. `None`
    /// if there is nothing to do, or these are no colours.
    #[must_use]
    pub fn to_srgb(self) -> Option<[[f32; 3]; 3]> {
        let is = |other: &[[f32; 2]]| {
            let pairs = self.0.iter().flatten().zip(other.iter().flatten());
            pairs.into_iter().all(|(a, b)| (a - b).abs() < 1e-3)
        };
        if is(&Self::SRGB.0) {
            return None;
        }
        // Where the colours are X, Y and Z themselves, each colour is one the eye sees, and so is white.
        if is(&[[1.0, 0.0], [0.0, 1.0], [0.0, 0.0]]) {
            return Self::SRGB.from_xyz();
        }
        let ((from, white), (to, white2)) = (self.to_xyz()?, Self::SRGB.to_xyz()?);
        let (seen, seen2) = (EYE.map(|row| dot(row, white)), EYE.map(|row| dot(row, white2)));
        let ([r, g, b], [r2, g2, b2]) = (seen, seen2);
        if [r, g, b].iter().any(|v| v.abs() < 1e-6) {
            return None;
        }
        let adapted = times(inverse(EYE)?, scaled(EYE, [r2 / r, g2 / g, b2 / b]));
        let all = times(inverse(to)?, times(adapted, from));
        Some(nearest(all))
    }
}
