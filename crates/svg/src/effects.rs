//! What filter primitives do to pixels (Filter Effects 1, chapter 9). Nothing here costs more for a
//! larger radius; what does cost more for a larger number (a matrix, octaves) charges by it.

use crate::Error;
use crate::blur::{self, NOTHING, Wide, level, lines};
use crate::canvas::part;
use crate::colour::byte;
use crate::gradient::{from_light, to_light};
use paranoid_vector::Meter;

/// RGBA, colours multiplied by alpha.
pub(crate) type Pixel = [u8; 4];

/// Pixels of a rectangle, row by row.
#[derive(Debug, Clone, Default)]
pub(crate) struct Plane {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) pixels: Vec<Pixel>,
}

/// A part of a plane: where it begins and ends, across and down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Part {
    pub(crate) x: (usize, usize),
    pub(crate) y: (usize, usize),
}

/// Units of work a pixel, for copying and the plainest arithmetic; with a division or two; with
/// floating point throughout; and blurred along one axis.
const COPY_WORK: u64 = 2;
const PLAIN_WORK: u64 = 8;
const FLOAT_WORK: u64 = 32;
const BLUR_WORK: u64 = 24;
/// Units of work a pixel blurred on a smaller copy, both ways.
const WIDE_WORK: u64 = 24;

fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// A number held to `0..=most`.
pub(crate) fn whole(v: f64, most: usize) -> usize {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "`as` takes what is too large, less than 0 or no number for the nearest there is"
    )]
    let whole = v as usize;
    whole.min(most)
}

/// A pixel's colours and alpha from 0 to 1, the colours not multiplied.
pub(crate) fn straight(pixel: Pixel) -> [f64; 4] {
    let [r, g, b, a] = pixel.map(f64::from);
    if a <= 0.0 { [0.0; 4] } else { [r / a, g / a, b / a, a / 255.0] }
}

/// The other way about; each held to 0 to 1.
pub(crate) fn multiplied([r, g, b, a]: [f64; 4]) -> Pixel {
    let a = if a > 0.0 { a.min(1.0) } else { 0.0 };
    let of = |v: f64| byte(v.clamp(0.0, 1.0) * a);
    [of(r), of(g), of(b), byte(a)]
}

/// Changes each colour, not multiplied, by a table for it, and alpha too.
fn through(pixel: Pixel, tables: &[[u8; 256]; 4], shares: &[u64; 256]) -> Pixel {
    let alpha = u64::from(pixel[3]);
    let share = shares.get(usize::from(pixel[3])).copied().unwrap_or(0);
    let own = |v: u8| {
        let v = u64::from(v).wrapping_mul(255).wrapping_add(alpha / 2);
        usize::try_from(v.wrapping_mul(share).wrapping_shr(24)).unwrap_or(0).min(255)
    };
    let look = |table: &[u8; 256], v: usize| table.get(v).copied().unwrap_or(0);
    let opaque = look(&tables[3], usize::from(pixel[3]));
    let of = |table, v| part(look(table, own(v)), opaque);
    [of(&tables[0], pixel[0]), of(&tables[1], pixel[1]), of(&tables[2], pixel[2]), opaque]
}

/// A table of what `curve` gives for each of 256 levels.
pub(crate) fn table(curve: impl Fn(f64) -> f64) -> [u8; 256] {
    let mut out = [0; 256];
    for (slot, v) in out.iter_mut().zip(0u8..=255) {
        *slot = byte(curve(f64::from(v) / 255.0));
    }
    out
}

impl Plane {
    pub(crate) fn new(width: usize, height: usize, meter: &mut Meter) -> Result<Self, Error> {
        let len = width.saturating_mul(height);
        meter.spend(count(len).saturating_mul(COPY_WORK))?;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
        pixels.resize(len, [0; 4]);
        Ok(Self { width, height, pixels })
    }

    pub(crate) fn copy(&self, meter: &mut Meter) -> Result<Self, Error> {
        let mut out = Self::new(self.width, self.height, meter)?;
        for (to, &from) in out.pixels.iter_mut().zip(&self.pixels) {
            *to = from;
        }
        Ok(out)
    }

    fn spend(&self, meter: &mut Meter, units: u64) -> Result<(), Error> {
        Ok(meter.spend(count(self.pixels.len()).saturating_mul(units))?)
    }

    pub(crate) fn row(&self, y: usize) -> &[Pixel] {
        let from = y.saturating_mul(self.width);
        self.pixels.get(from..from.saturating_add(self.width)).unwrap_or_default()
    }

    pub(crate) fn row_mut(&mut self, y: usize) -> &mut [Pixel] {
        let from = y.saturating_mul(self.width);
        self.pixels.get_mut(from..from.saturating_add(self.width)).unwrap_or_default()
    }

    /// The pixel at a place that may be outside, where there is nothing.
    pub(crate) fn at(&self, x: i64, y: i64) -> Pixel {
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else { return [0; 4] };
        if x >= self.width {
            return [0; 4];
        }
        self.row(y).get(x).copied().unwrap_or_default()
    }

    /// Does `change` to every pixel, at `units` each.
    pub(crate) fn each(
        &mut self,
        units: u64,
        meter: &mut Meter,
        change: impl Fn(Pixel) -> Pixel,
    ) -> Result<(), Error> {
        self.spend(meter, units)?;
        for pixel in &mut self.pixels {
            *pixel = change(*pixel);
        }
        Ok(())
    }

    /// Does `join` to every pixel and that of another in the same place.
    pub(crate) fn with(
        &mut self,
        other: &Self,
        units: u64,
        meter: &mut Meter,
        join: impl Fn(Pixel, Pixel) -> Pixel,
    ) -> Result<(), Error> {
        self.spend(meter, units)?;
        for (pixel, &other) in self.pixels.iter_mut().zip(&other.pixels) {
            *pixel = join(*pixel, other);
        }
        Ok(())
    }

    /// Leaves nothing outside `part`.
    pub(crate) fn keep(&mut self, part: &Part, meter: &mut Meter) -> Result<(), Error> {
        self.spend(meter, COPY_WORK)?;
        for y in 0..self.height {
            let inside = (part.y.0..part.y.1).contains(&y);
            let row = self.row_mut(y);
            if inside {
                row.iter_mut().take(part.x.0).for_each(|pixel| *pixel = [0; 4]);
                row.iter_mut().skip(part.x.1).for_each(|pixel| *pixel = [0; 4]);
            } else {
                row.fill([0; 4]);
            }
        }
        Ok(())
    }

    /// From colours as they are written to light's own amounts, or back.
    pub(crate) fn change_light(&mut self, to_linear: bool, meter: &mut Meter) -> Result<(), Error> {
        let curve = if to_linear { table(to_light) } else { table(from_light) };
        self.transfer(&[curve, curve, curve, table(|v| v)], meter)
    }

    pub(crate) fn transfer(
        &mut self,
        tables: &[[u8; 256]; 4],
        meter: &mut Meter,
    ) -> Result<(), Error> {
        self.spend(meter, PLAIN_WORK)?;
        // A division by each alpha, as a product: exact for all there is to divide.
        let mut shares = [0u64; 256];
        for (share, alpha) in shares.iter_mut().zip(0u64..) {
            *share = (1u64 << 24).checked_div(alpha).map_or(0, |share| share.saturating_add(1));
        }
        // (Pixels are often those before them again.)
        let mut last = [0; 4];
        let mut made = through(last, tables, &shares);
        for pixel in &mut self.pixels {
            if *pixel != last {
                last = *pixel;
                made = through(last, tables, &shares);
            }
            *pixel = made;
        }
        Ok(())
    }

    /// Multiplies each pixel, as four numbers and 1, by a matrix of five columns.
    pub(crate) fn matrix(&mut self, matrix: &[f64; 20], meter: &mut Meter) -> Result<(), Error> {
        let rows = matrix.as_chunks::<5>().0;
        self.each(FLOAT_WORK, meter, |pixel| {
            let v = straight(pixel);
            let mut out = [0.0; 4];
            for (slot, [a, b, c, d, e]) in out.iter_mut().zip(rows) {
                *slot = a * v[0] + b * v[1] + c * v[2] + d * v[3] + e;
            }
            multiplied(out)
        })
    }

    /// Moves everything; what comes in from outside is nothing.
    pub(crate) fn offset(&self, dx: i64, dy: i64, meter: &mut Meter) -> Result<Self, Error> {
        let mut out = Self::new(self.width, self.height, meter)?;
        let gap = |d: i64, len: usize| usize::try_from(d.unsigned_abs()).unwrap_or(len).min(len);
        let (across, down) = (gap(dx, self.width), gap(dy, self.height));
        let len = self.width.saturating_sub(across);
        for i in 0..self.height.saturating_sub(down) {
            let further = i.saturating_add(down);
            let (from, to) = if dy > 0 { (i, further) } else { (further, i) };
            let (skip, begin) = if dx > 0 { (0, across) } else { (across, 0) };
            let from = self.row(from).iter().skip(skip).take(len);
            for (to, &from) in out.row_mut(to).iter_mut().skip(begin).zip(from) {
                *to = from;
            }
        }
        Ok(out)
    }

    /// Blurs by a deviation of this many pixels across and down.
    pub(crate) fn blur(&mut self, (x, y): (f64, f64), meter: &mut Meter) -> Result<(), Error> {
        let ways = u64::from(x > 0.0).saturating_add(u64::from(y > 0.0));
        let each = if blur::is_wide((x, y)) { WIDE_WORK } else { BLUR_WORK.saturating_mul(ways) };
        self.spend(meter, each)?;
        blur::blur(&mut self.pixels, self.width, (x, y))
    }

    /// The least or the greatest of each colour and alpha within `radius` pixels.
    pub(crate) fn spread(
        &mut self,
        radius: (usize, usize),
        greatest: bool,
        meter: &mut Meter,
    ) -> Result<(), Error> {
        let pick = |a: Wide, b: Wide| {
            let mut out = a;
            for (slot, b) in out.iter_mut().zip(b) {
                *slot = if greatest { b.max(*slot) } else { b.min(*slot) };
            }
            out
        };
        for (radius, across) in [(radius.0, true), (radius.1, false)] {
            if radius > 0 {
                self.spend(meter, FLOAT_WORK)?;
                let open = |pixel: Pixel| pixel.map(f32::from);
                let close = |v: [f32; 4]| v.map(level);
                let run = |line: &mut Vec<Wide>, spare: &mut Vec<Wide>| {
                    extremes(line, spare, radius, pick);
                };
                lines(&mut self.pixels, self.width, across, open, close, run)?;
            }
        }
        Ok(())
    }

    /// The part that begins at `from`, over and over.
    pub(crate) fn tile(
        &self,
        from: (i64, i64),
        size: (i64, i64),
        meter: &mut Meter,
    ) -> Result<Self, Error> {
        let mut out = Self::new(self.width, self.height, meter)?;
        self.spend(meter, FLOAT_WORK)?;
        let within = |v: i64, from: i64, size: i64| {
            wrapped(v.saturating_sub(from), size).saturating_add(from)
        };
        for (y, row) in (0..i64::MAX).zip(out.pixels.chunks_mut(self.width.max(1))) {
            let y = within(y, from.1, size.1);
            for (x, slot) in (0..i64::MAX).zip(row) {
                *slot = self.at(within(x, from.0, size.0), y);
            }
        }
        Ok(out)
    }

    /// Moves each pixel by what `map` has in two of its channels, as `scale` says.
    pub(crate) fn displace(
        &self,
        map: &Self,
        channels: (usize, usize),
        scale: (f64, f64),
        meter: &mut Meter,
    ) -> Result<Self, Error> {
        let mut out = Self::new(self.width, self.height, meter)?;
        self.spend(meter, FLOAT_WORK)?;
        let mut maps = map.pixels.iter();
        for (y, row) in (0..i64::MAX).zip(out.pixels.chunks_mut(self.width.max(1))) {
            for ((x, slot), &map) in (0..i64::MAX).zip(row).zip(&mut maps) {
                let map = straight(map);
                let by = |channel: usize, scale: f64| {
                    let v = map.get(channel).copied().unwrap_or(0.0);
                    nearest(scale * (v - 0.5))
                };
                let (dx, dy) = (by(channels.0, scale.0), by(channels.1, scale.1));
                *slot = self.at(x.saturating_add(dx), y.saturating_add(dy));
            }
        }
        Ok(out)
    }

    /// Each pixel from those around it, by a matrix.
    pub(crate) fn convolve(&self, matrix: &Matrix, meter: &mut Meter) -> Result<Self, Error> {
        let mut out = Self::new(self.width, self.height, meter)?;
        let each = count(matrix.values.len()).saturating_mul(PLAIN_WORK).saturating_add(FLOAT_WORK);
        self.spend(meter, each)?;
        let columns = matrix.columns.max(1);
        let side = |len: usize| i64::try_from(len).unwrap_or(i64::MAX);
        let (width, height) = (side(self.width), side(self.height));
        let place = |v: i64, len: i64| match matrix.edge {
            Edge::None => v,
            Edge::Duplicate => v.min(len.saturating_sub(1)).max(0),
            Edge::Wrap => wrapped(v, len),
        };
        for (y, row) in (0..i64::MAX).zip(out.pixels.chunks_mut(self.width.max(1))) {
            for (x, slot) in (0..i64::MAX).zip(row) {
                let mut sum = [0.0; 4];
                // The matrix is laid on turned by half a circle.
                for (i, line) in (0..i64::MAX).zip(matrix.values.rchunks(columns)) {
                    let y = y.saturating_sub(matrix.target.1).saturating_add(i);
                    for (j, &by) in (0..i64::MAX).zip(line.iter().rev()) {
                        let x = x.saturating_sub(matrix.target.0).saturating_add(j);
                        let pixel = self.at(place(x, width), place(y, height));
                        let pixel = if matrix.keeps_alpha {
                            straight(pixel)
                        } else {
                            pixel.map(|v| f64::from(v) / 255.0)
                        };
                        for (sum, v) in sum.iter_mut().zip(pixel) {
                            *sum += v * by;
                        }
                    }
                }
                let own = self.at(x, y)[3];
                let alpha = if matrix.keeps_alpha {
                    f64::from(own) / 255.0
                } else {
                    sum[3] / matrix.divisor + matrix.bias
                };
                let alpha = alpha.clamp(0.0, 1.0);
                let of = |sum: f64| {
                    let v = sum / matrix.divisor + matrix.bias;
                    // (No `clamp` to alpha, which panics when that is no number.)
                    if matrix.keeps_alpha {
                        v.clamp(0.0, 1.0) * alpha
                    } else {
                        v.max(0.0).min(alpha)
                    }
                };
                *slot = [byte(of(sum[0])), byte(of(sum[1])), byte(of(sum[2])), byte(alpha)];
            }
        }
        Ok(out)
    }
}

/// `v` in rounds of `len`: from 0 on. (By hand: `rem_euclid` has a panic no compiler can rule out.)
fn wrapped(v: i64, len: i64) -> i64 {
    let rest = v.checked_rem(len).unwrap_or(0);
    if rest < 0 { rest.saturating_add(len) } else { rest }
}

/// The nearest whole number.
pub(crate) fn nearest(v: f64) -> i64 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "`as` takes what is too large or no number for the nearest there is"
    )]
    let nearest = v.round() as i64;
    nearest
}

/// What is past the edges, for a matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edge {
    None,
    Duplicate,
    Wrap,
}

#[derive(Debug)]
pub(crate) struct Matrix {
    pub(crate) columns: usize,
    /// Row by row.
    pub(crate) values: Vec<f64>,
    pub(crate) target: (i64, i64),
    pub(crate) divisor: f64,
    pub(crate) bias: f64,
    pub(crate) edge: Edge,
    pub(crate) keeps_alpha: bool,
}

/// The extreme of each pixel and those `radius` to either side; nothing is outside. By blocks as long
/// as what is looked at (van Herk): three comparisons a pixel, whatever the radius.
fn extremes(
    line: &mut [Wide],
    spare: &mut Vec<Wide>,
    radius: usize,
    pick: impl Fn(Wide, Wide) -> Wide,
) {
    let len = line.len();
    // (`spare` has room for three lines.)
    let radius = radius.min(len);
    let around = radius.saturating_mul(2);
    let block = around.saturating_add(1);
    let place = |k: usize| k.checked_rem(block).unwrap_or(0);
    // The line with nothing for a radius at both ends; then for each place the extreme from it to the
    // end of its block.
    let nothing = || std::iter::repeat_n(NOTHING, radius);
    spare.clear();
    spare.extend(nothing().chain(line.iter().copied()).chain(nothing()));
    let mut best = NOTHING;
    for (k, slot) in (0..spare.len()).zip(spare.iter_mut()).rev() {
        best = if place(k) == around { *slot } else { pick(best, *slot) };
        *slot = best;
    }
    // And from its beginning on. The two that end where a place's neighbours do take in all of them.
    let mut best = NOTHING;
    for k in 0..len.saturating_add(around) {
        let own = k.checked_sub(radius).and_then(|i| line.get(i)).copied().unwrap_or(NOTHING);
        best = if place(k) == 0 { own } else { pick(best, own) };
        if let Some(i) = k.checked_sub(around)
            && let (Some(slot), Some(&other)) = (line.get_mut(i), spare.get(i))
        {
            *slot = pick(best, other);
        }
    }
}
