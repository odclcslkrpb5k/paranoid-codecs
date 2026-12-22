//! `feTurbulence`: Perlin's noise, by the very steps the specification prints (Filter Effects 1, 9.22),
//! so that a seed gives the same clouds everywhere.

use crate::Error;

/// Numbers in the lattice, and a mask for them.
const SIZE: usize = 256;
const MASK: usize = 255;
/// So that what is taken for a place in the lattice is not less than 0.
const FAR: f64 = 4096.0;

pub(crate) struct Noise {
    lattice: [usize; SIZE * 2 + 2],
    /// For each channel.
    slopes: [Vec<[f64; 2]>; 4],
}

/// The part of the plane that is to join with itself.
#[derive(Clone, Copy)]
pub(crate) struct Stitch {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

/// Where the lattice begins again.
#[derive(Clone, Copy)]
struct Wrap {
    size: (f64, f64),
    at: (f64, f64),
}

pub(crate) struct Clouds {
    pub(crate) frequency: (f64, f64),
    pub(crate) octaves: u32,
    pub(crate) fractal: bool,
    pub(crate) stitch: Option<Stitch>,
}

/// The next of the series of random numbers.
fn random(seed: i64) -> i64 {
    // Park and Miller's: 16807 times the last, of 2^31 less 1.
    const MOST: i64 = 2_147_483_647;
    let (whole, rest) = (seed / 127_773, seed % 127_773);
    let next = rest.wrapping_mul(16_807).wrapping_sub(whole.wrapping_mul(2_836));
    if next <= 0 { next.wrapping_add(MOST) } else { next }
}

fn small(v: i64) -> f64 {
    f64::from(i32::try_from(v).unwrap_or(0))
}

/// A place in the lattice: a whole number not less than 0, of 256.
fn place(v: f64) -> usize {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "`as` takes what is too large or less than 0 for the nearest there is; then masked"
    )]
    let v = v as u64 as usize;
    v & MASK
}

impl Noise {
    pub(crate) fn new(seed: f64) -> Result<Self, Error> {
        let seed = crate::effects::nearest(seed.trunc());
        let mut seed = match seed.clamp(-(1 << 40), 1 << 40) {
            seed if seed <= 0 => seed.wrapping_neg().wrapping_rem(2_147_483_646).wrapping_add(1),
            seed => seed.min(2_147_483_646),
        };
        let mut this = Self { lattice: [0; SIZE * 2 + 2], slopes: Default::default() };
        for slopes in &mut this.slopes {
            slopes.try_reserve_exact(SIZE * 2 + 2).map_err(|_e| Error::OutOfMemory)?;
            slopes.resize(SIZE * 2 + 2, [0.0; 2]);
        }
        for slopes in &mut this.slopes {
            for (i, (slope, number)) in (0..SIZE).zip(slopes.iter_mut().zip(&mut this.lattice)) {
                *number = i;
                for v in slope.iter_mut() {
                    seed = random(seed);
                    *v = small((seed % 512).wrapping_sub(256)) / 256.0;
                }
                let long = slope[0].hypot(slope[1]);
                *slope = slope.map(|v| v / long);
            }
        }
        for i in (1..SIZE).rev() {
            seed = random(seed);
            let j = usize::try_from(seed).unwrap_or(0) & MASK;
            this.lattice.swap(i, j);
        }
        for i in 0..SIZE + 2 {
            let from = i & MASK;
            let number = this.lattice.get(from).copied().unwrap_or(0);
            if let Some(slot) = this.lattice.get_mut(i.wrapping_add(SIZE)) {
                *slot = number;
            }
            for slopes in &mut this.slopes {
                let slope = slopes.get(from).copied().unwrap_or_default();
                if let Some(slot) = slopes.get_mut(i.wrapping_add(SIZE)) {
                    *slot = slope;
                }
            }
        }
        Ok(this)
    }

    /// The noise of one channel at a point, from about -1 to 1.
    fn at(&self, channel: usize, (x, y): (f64, f64), wrap: Option<Wrap>) -> f64 {
        let (x, y) = (x + FAR, y + FAR);
        let (mut bx, mut by) = (x.floor(), y.floor());
        let (rx, ry) = (x - bx, y - by);
        let (mut bx1, mut by1) = (bx + 1.0, by + 1.0);
        if let Some(wrap) = wrap {
            let back = |v: f64, at: f64, size: f64| if v >= at { v - size } else { v };
            (bx, bx1) = (back(bx, wrap.at.0, wrap.size.0), back(bx1, wrap.at.0, wrap.size.0));
            (by, by1) = (back(by, wrap.at.1, wrap.size.1), back(by1, wrap.at.1, wrap.size.1));
        }
        let (bx, bx1, by, by1) = (place(bx), place(bx1), place(by), place(by1));
        let number = |i: usize| self.lattice.get(i).copied().unwrap_or(0);
        let (i, j) = (number(bx), number(bx1));
        let slopes = self.slopes.get(channel);
        let slope = |i: usize, x: f64, y: f64| {
            let slope = slopes.and_then(|slopes| slopes.get(number(i)));
            slope.map_or(0.0, |slope| x * slope[0] + y * slope[1])
        };
        let ease = |t: f64| t * t * (3.0 - 2.0 * t);
        let between = |t: f64, a: f64, b: f64| a + t * (b - a);
        let (sx, sy) = (ease(rx), ease(ry));
        let above =
            between(sx, slope(i.wrapping_add(by), rx, ry), slope(j.wrapping_add(by), rx - 1.0, ry));
        let below = between(
            sx,
            slope(i.wrapping_add(by1), rx, ry - 1.0),
            slope(j.wrapping_add(by1), rx - 1.0, ry - 1.0),
        );
        between(sy, above, below)
    }

    /// One channel of the clouds at a point, from 0 to 1 or a little past.
    pub(crate) fn cloud(&self, channel: usize, point: (f64, f64), of: &Clouds) -> f64 {
        let (mut fx, mut fy) = of.frequency;
        let mut wrap = None;
        if let Some(tile) = of.stitch {
            // A whole number of waves goes into the part.
            let fit = |f: f64, size: f64| {
                if f == 0.0 || size <= 0.0 {
                    return f;
                }
                let (low, high) = ((size * f).floor() / size, (size * f).ceil() / size);
                if low > 0.0 && f / low < high / f { low } else { high }
            };
            (fx, fy) = (fit(fx, tile.width), fit(fy, tile.height));
            let size = ((tile.width * fx + 0.5).floor(), (tile.height * fy + 0.5).floor());
            let at = |from: f64, f: f64, size: f64| (from * f + FAR + size).floor();
            wrap = Some(Wrap { size, at: (at(tile.x, fx, size.0), at(tile.y, fy, size.1)) });
        }
        let (mut x, mut y) = (point.0 * fx, point.1 * fy);
        let (mut sum, mut ratio) = (0.0, 1.0);
        for _ in 0..of.octaves {
            let own = self.at(channel, (x, y), wrap);
            sum += if of.fractal { own } else { own.abs() } / ratio;
            (x, y, ratio) = (x * 2.0, y * 2.0, ratio * 2.0);
            if let Some(wrap) = &mut wrap {
                wrap.size = (wrap.size.0 * 2.0, wrap.size.1 * 2.0);
                wrap.at = (2.0 * wrap.at.0 - FAR, 2.0 * wrap.at.1 - FAR);
            }
        }
        if of.fractal { f64::midpoint(sum, 1.0) } else { sum }
    }
}
