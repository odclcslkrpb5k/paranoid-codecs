//! Pixels being painted: RGBA, 8 bits each, colours multiplied by alpha.

use crate::Error;
use crate::colour::Colour;
use crate::gradient::Gradient;
use paranoid_vector::Meter;

/// Units of work a pixel painted, and one made or put on another layer.
const PAINT_WORK: u64 = 2;
const LAYER_WORK: u64 = 4;

#[derive(Debug)]
pub(crate) struct Canvas {
    width: usize,
    pixels: Vec<[u8; 4]>,
}

/// What is painted with.
#[derive(Debug)]
pub(crate) enum Source<'g> {
    Solid(Colour),
    /// A gradient, and its opacity of 255.
    Gradient(&'g Gradient, u8),
}

/// How much of each pixel may be painted, of 255.
#[derive(Debug)]
pub(crate) struct Mask {
    width: usize,
    shares: Vec<u8>,
}

/// `a` of `b`, both of 255.
pub(crate) fn part(a: u8, b: u8) -> u8 {
    let product = u32::from(a).wrapping_mul(u32::from(b)).wrapping_add(128);
    let part = product.wrapping_add(product.wrapping_shr(8)).wrapping_shr(8);
    u8::try_from(part & 0xFF).unwrap_or(u8::MAX)
}

/// `source` over `under`, both multiplied by their alpha.
#[inline]
fn over(source: [u8; 4], under: [u8; 4]) -> [u8; 4] {
    let left = 255u8.wrapping_sub(source[3]);
    let mut out = source;
    for (to, under) in out.iter_mut().zip(under) {
        *to = to.saturating_add(part(under, left));
    }
    out
}

/// Puts on each pixel of a row what `source` gives for its share. (It is asked for every pixel, those
/// without a share too.)
fn lay(
    row: &mut [[u8; 4]],
    shares: &[u8],
    clip: Option<&[u8]>,
    mut source: impl FnMut(u8) -> [u8; 4],
) {
    let mut put = |pixel: &mut [u8; 4], share: u8| {
        let source = source(share);
        *pixel = match source[3] {
            0 => *pixel,
            255 => source,
            _ => over(source, *pixel),
        };
    };
    if let Some(clip) = clip {
        for ((pixel, &share), &clip) in row.iter_mut().zip(shares).zip(clip) {
            put(pixel, part(share, clip));
        }
    } else {
        for (pixel, &share) in row.iter_mut().zip(shares) {
            put(pixel, share);
        }
    }
}

fn zeroed<T: Copy>(len: usize, zero: T) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    v.resize(len, zero);
    Ok(v)
}

fn spend(meter: &mut Meter, pixels: usize, units: u64) -> Result<(), Error> {
    let pixels = u64::try_from(pixels).unwrap_or(u64::MAX);
    Ok(meter.spend(pixels.saturating_mul(units))?)
}

impl Canvas {
    pub(crate) fn new((width, height): (usize, usize), meter: &mut Meter) -> Result<Self, Error> {
        let len = width.saturating_mul(height);
        spend(meter, len, LAYER_WORK)?;
        Ok(Self { width, pixels: zeroed(len, [0; 4])? })
    }

    /// Fills everything with `colour`, before anything is painted.
    pub(crate) fn ground(&mut self, colour: Colour, meter: &mut Meter) -> Result<(), Error> {
        spend(meter, self.pixels.len(), PAINT_WORK)?;
        let [r, g, b] = colour.rgb.map(|v| part(v, colour.alpha));
        self.pixels.fill([r, g, b, colour.alpha]);
        Ok(())
    }

    /// Paints `source` on row `y` from `x` on, by `shares` and what `clip` lets through.
    pub(crate) fn paint(
        &mut self,
        (x, y): (usize, usize),
        shares: &[u8],
        source: &Source<'_>,
        clip: Option<&Mask>,
        meter: &mut Meter,
    ) -> Result<(), paranoid_vector::Error> {
        let each = match source {
            Source::Solid(_) => PAINT_WORK,
            Source::Gradient(gradient, _) => gradient.pixel_work(),
        };
        meter.spend(u64::try_from(shares.len()).unwrap_or(u64::MAX).saturating_mul(each))?;
        let from = y.saturating_mul(self.width).saturating_add(x);
        let to = from.saturating_add(shares.len());
        let row = self.pixels.get_mut(from..to).unwrap_or_default();
        let clip = clip.map(|clip| clip.shares.get(from..to).unwrap_or_default());
        match source {
            Source::Solid(colour) => lay(row, shares, clip, |share| {
                let alpha = part(share, colour.alpha);
                let [red, green, blue] = colour.rgb.map(|v| part(v, alpha));
                [red, green, blue, alpha]
            }),
            Source::Gradient(gradient, opacity) => {
                let mut next = gradient.row(x, y);
                lay(row, shares, clip, |share| {
                    let by = part(share, *opacity);
                    next().map(|v| part(v, by))
                });
            }
        }
        Ok(())
    }

    /// Puts `layer`, of the same size, on this one with `opacity`.
    pub(crate) fn put(
        &mut self,
        layer: &Self,
        opacity: u8,
        clip: Option<&Mask>,
        meter: &mut Meter,
    ) -> Result<(), Error> {
        spend(meter, self.pixels.len(), LAYER_WORK)?;
        let put = |under: &mut [u8; 4], &pixel: &[u8; 4], opacity: u8| {
            if pixel[3] > 0 && opacity > 0 {
                *under = over(pixel.map(|v| part(v, opacity)), *under);
            }
        };
        if let Some(clip) = clip {
            for ((under, pixel), &clip) in
                self.pixels.iter_mut().zip(&layer.pixels).zip(&clip.shares)
            {
                put(under, pixel, part(opacity, clip));
            }
        } else {
            for (under, pixel) in self.pixels.iter_mut().zip(&layer.pixels) {
                put(under, pixel, opacity);
            }
        }
        Ok(())
    }

    /// The samples with alpha straight.
    pub(crate) fn straight(self, meter: &mut Meter) -> Result<Vec<u8>, Error> {
        spend(meter, self.pixels.len(), LAYER_WORK)?;
        let mut out = Vec::new();
        out.try_reserve_exact(self.pixels.len().saturating_mul(4))
            .map_err(|_e| Error::OutOfMemory)?;
        for [r, g, b, a] in self.pixels {
            let alpha = u32::from(a);
            let whole = |v: u8| {
                let v = u32::from(v).saturating_mul(255).saturating_add(alpha / 2);
                u8::try_from(v.checked_div(alpha).unwrap_or(0)).unwrap_or(u8::MAX)
            };
            let pixel = if a == 255 { [r, g, b, a] } else { [whole(r), whole(g), whole(b), a] };
            out.extend_from_slice(&pixel);
        }
        Ok(out)
    }
}

impl Mask {
    /// Lets nothing through yet.
    pub(crate) fn new((width, height): (usize, usize), meter: &mut Meter) -> Result<Self, Error> {
        let len = width.saturating_mul(height);
        spend(meter, len, LAYER_WORK)?;
        Ok(Self { width, shares: zeroed(len, 0)? })
    }

    /// Opens row `y` from `x` on by `shares`, as far as `within` is open.
    pub(crate) fn open(&mut self, (x, y): (usize, usize), shares: &[u8], within: Option<&Self>) {
        let from = y.saturating_mul(self.width).saturating_add(x);
        let to = from.saturating_add(shares.len());
        let row = self.shares.get_mut(from..to).unwrap_or_default();
        for (slot, &share) in row.iter_mut().zip(shares) {
            *slot = share.max(*slot);
        }
        let around = within.and_then(|mask| mask.shares.get(from..to));
        for (slot, &around) in row.iter_mut().zip(around.unwrap_or_default()) {
            *slot = part(*slot, around);
        }
    }
}
