//! Pixels being painted: RGBA, 8 bits each, colours multiplied by alpha.

use crate::Error;
use crate::blend::{Blend, mix};
use crate::colour::{Colour, byte};
use crate::effects::{Plane, nearest};
use crate::gradient::Gradient;
use paranoid_vector::{Meter, Point, Transform};

/// Units of work a part of a row painted, however short.
const ROW_WORK: u64 = 16;
/// Units of work a pixel painted; made or put on another layer; and blended with what is there.
const PAINT_WORK: u64 = 2;
const LAYER_WORK: u64 = 4;
const BLEND_WORK: u64 = 40;
/// Units a pixel painted with a pattern.
const PATTERN_WORK: u64 = 40;

/// A part of the picture, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Area {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
}

/// A number of pixels, no less than 0.
fn whole(v: f64) -> usize {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "`as` takes what is too large, less than 0 or no number for the nearest there is"
    )]
    let whole = v as usize;
    whole
}

impl Area {
    pub(crate) fn new((width, height): (usize, usize)) -> Self {
        Self { x: 0, y: 0, width, height }
    }

    /// The pixels that a box between two corners touches, of these.
    pub(crate) fn around(&self, low: Point, high: Point) -> Self {
        let span = |low: f64, high: f64, from: usize, len: usize| {
            let end = from.saturating_add(len);
            let low = whole(low.floor()).max(from).min(end);
            (low, whole(high.ceil()).max(low).min(end).saturating_sub(low))
        };
        let (x, width) = span(low.x, high.x, self.x, self.width);
        let (y, height) = span(low.y, high.y, self.y, self.height);
        Self { x, y, width, height }
    }

    /// The least that has both in it.
    pub(crate) fn around_both(&self, other: &Self) -> Self {
        let span = |a: usize, a_len: usize, b: usize, b_len: usize| {
            let from = a.min(b);
            let end = a.saturating_add(a_len).max(b.saturating_add(b_len));
            (from, end.saturating_sub(from))
        };
        let (x, width) = span(self.x, self.width, other.x, other.width);
        let (y, height) = span(self.y, self.height, other.y, other.height);
        Self { x, y, width, height }
    }

    /// What both have.
    pub(crate) fn within(&self, other: &Self) -> Self {
        let span = |a: usize, a_len: usize, b: usize, b_len: usize| {
            let from = a.max(b);
            let end = a.saturating_add(a_len).min(b.saturating_add(b_len));
            (from, end.saturating_sub(from))
        };
        let (x, width) = span(self.x, self.width, other.x, other.width);
        let (y, height) = span(self.y, self.height, other.y, other.height);
        Self { x, y, width, height }
    }

    fn pixels(&self) -> usize {
        self.width.saturating_mul(self.height)
    }

    /// The first pixel, across and down, and how many.
    pub(crate) fn sides(&self) -> ((usize, usize), (usize, usize)) {
        ((self.x, self.y), (self.width, self.height))
    }

    fn rows(&self) -> std::ops::Range<usize> {
        self.y..self.y.saturating_add(self.height)
    }

    /// Where `len` pixels of row `y` from `x` on, which are in it, are among all.
    fn place(&self, x: usize, y: usize, len: usize) -> std::ops::Range<usize> {
        let row = y.saturating_sub(self.y).saturating_mul(self.width);
        let from = row.saturating_add(x.saturating_sub(self.x));
        from..from.saturating_add(len)
    }

    /// The part of row `y` from `x` on, `len` long, that is in it: where it begins, and how long it is.
    fn part(&self, x: usize, y: usize, len: usize) -> Option<(usize, usize)> {
        let row = Self { x, y, width: len, height: 1 }.within(self);
        (row.pixels() > 0).then_some((row.x, row.width))
    }
}

#[derive(Debug)]
pub(crate) struct Canvas {
    area: Area,
    pixels: Vec<[u8; 4]>,
    /// The part something may have been painted on; all else is clear.
    used: Option<Area>,
}

/// What is painted with.
#[derive(Debug)]
pub(crate) enum Source<'g> {
    Solid(Colour),
    /// A gradient, and its opacity of 255.
    Gradient(&'g Gradient, u8),
    Pattern(&'g Pattern, u8),
}

/// A tile, to be laid over and over.
#[derive(Debug)]
pub(crate) struct Pattern {
    pub(crate) tile: Plane,
    /// From the picture's pixels to the tile's.
    pub(crate) back: Transform,
    /// It goes on beyond its edges, over and over; otherwise as its edges are.
    pub(crate) wraps: bool,
    /// Its pixels keep their edges when it is made larger.
    pub(crate) sharp: bool,
}

impl Pattern {
    /// Gives the colours of row `y` from `x` on, one after the other: each from the four pixels of the
    /// tile around its place, across the tile's edges too.
    fn row(&self, x: usize, y: usize) -> impl FnMut() -> [u8; 4] {
        let count = |v: usize| f64::from(u32::try_from(v).unwrap_or(u32::MAX));
        let size = (count(self.tile.width), count(self.tile.height));
        let mut place = Point::new(count(x) + 0.5, count(y) + 0.5);
        // Straight and of a size, a pixel is one of the tile's: edges stay as sharp as they are.
        let Transform { a, b, c, d, .. } = self.back;
        let same = |v: f64| (v - 1.0).abs() < 1e-4;
        let straight = self.sharp || (b == 0.0 && c == 0.0 && same(a) && same(d));
        move || {
            let p = self.back.apply(place);
            place.x += 1.0;
            let around = |v: f64, size: f64| {
                // (What is at an edge but for rounding is past it.)
                let v = if straight { (v + 1e-6).floor() } else { v - 0.5 };
                if !self.wraps {
                    let low = v.floor();
                    let held = |v: f64| nearest(v.min(size - 1.0).max(0.0));
                    return (held(low), held(low + 1.0), v - low);
                }
                let v = v - (v / size).floor() * size;
                let low = v.floor();
                let next = if low + 1.0 >= size { 0.0 } else { low + 1.0 };
                (nearest(if low >= size { 0.0 } else { low }), nearest(next), v - low)
            };
            let (left, right, across) = around(p.x, size.0);
            let (above, below, down) = around(p.y, size.1);
            if across == 0.0 && down == 0.0 {
                return self.tile.at(left, above);
            }
            let mut sum = [0.0; 4];
            for (x, y, share) in [
                (left, above, (1.0 - across) * (1.0 - down)),
                (right, above, across * (1.0 - down)),
                (left, below, (1.0 - across) * down),
                (right, below, across * down),
            ] {
                for (sum, v) in sum.iter_mut().zip(self.tile.at(x, y)) {
                    *sum += share * f64::from(v);
                }
            }
            sum.map(|v| byte(v / 255.0))
        }
    }
}

/// How much of each pixel shows, of 255; outside its area nothing.
#[derive(Debug)]
pub(crate) struct Mask {
    area: Area,
    shares: Vec<u8>,
}

/// How a layer is put on what is under it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct How<'m> {
    pub(crate) opacity: u8,
    pub(crate) blend: Blend,
    /// What of it shows: as far as all of these let it.
    pub(crate) through: [Option<&'m Mask>; 3],
}

/// `a` of `b`, both of 255.
pub(crate) fn part(a: u8, b: u8) -> u8 {
    let product = u32::from(a).wrapping_mul(u32::from(b)).wrapping_add(128);
    let part = product.wrapping_add(product.wrapping_shr(8)).wrapping_shr(8);
    u8::try_from(part & 0xFF).unwrap_or(u8::MAX)
}

/// Every other byte of a pixel.
const TWO: u32 = 0x00FF_00FF;

/// Two of a pixel's four as [`part`] has them, each with a byte above it to spare.
#[inline]
fn two_parts(v: u32, by: u8) -> u32 {
    // (Each product, with what is added, stays below 2^16.)
    let v = (v & TWO).wrapping_mul(u32::from(by)).wrapping_add(0x0080_0080);
    v.wrapping_add(v.wrapping_shr(8) & TWO).wrapping_shr(8) & TWO
}

/// Each of a pixel's four as [`part`] has it, two at a time.
#[inline]
pub(crate) fn times(pixel: [u8; 4], by: u8) -> [u8; 4] {
    let v = u32::from_le_bytes(pixel);
    (two_parts(v, by) | two_parts(v.wrapping_shr(8), by).wrapping_shl(8)).to_le_bytes()
}

/// A division by each alpha as a product and a shift by 24: exact for a byte times 255 and half the
/// alpha more, which is all that is divided so.
pub(crate) fn divisions() -> [u64; 256] {
    let mut shares = [0; 256];
    for (share, alpha) in shares.iter_mut().zip(0u64..) {
        *share = (1u64 << 24).checked_div(alpha).map_or(0, |share| share.saturating_add(1));
    }
    shares
}

/// `source` over `under`, both multiplied by their alpha.
#[inline]
pub(crate) fn over(source: [u8; 4], under: [u8; 4]) -> [u8; 4] {
    let left = 255u8.wrapping_sub(source[3]);
    let (source, under) = (u32::from_le_bytes(source), u32::from_le_bytes(under));
    let both = |source: u32, under: u32| {
        let sum = (source & TWO).wrapping_add(two_parts(under, left));
        // What is more than 255 is that.
        let more = sum & 0x0100_0100;
        (sum | more.wrapping_sub(more.wrapping_shr(8))) & TWO
    };
    let high = both(source.wrapping_shr(8), under.wrapping_shr(8)).wrapping_shl(8);
    (both(source, under) | high).to_le_bytes()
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

/// Puts one opaque colour on a row: at once where all of a pixel is covered, as most of a shape is.
fn lay_solid(row: &mut [[u8; 4]], shares: &[u8], colour: [u8; 4]) {
    let mut row = row;
    let mut shares = shares;
    while !shares.is_empty() {
        let len = shares.iter().take_while(|&&share| share == 255).count();
        let (inside, rest) = row.split_at_mut_checked(len).unwrap_or_default();
        inside.fill(colour);
        shares = shares.get(len..).unwrap_or_default();
        let edge = shares.iter().take_while(|&&share| share != 255).count();
        let (beside, after) = rest.split_at_mut_checked(edge).unwrap_or_default();
        for (pixel, &share) in beside.iter_mut().zip(shares) {
            if share != 0 {
                *pixel = over(times(colour, share), *pixel);
            }
        }
        row = after;
        shares = shares.get(edge..).unwrap_or_default();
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
    pub(crate) fn new(area: Area, meter: &mut Meter) -> Result<Self, Error> {
        spend(meter, area.pixels(), LAYER_WORK)?;
        Ok(Self { area, pixels: zeroed(area.pixels(), [0; 4])?, used: None })
    }

    /// One of these pixels, row by row: as many as the area has.
    pub(crate) fn of(area: Area, pixels: Vec<[u8; 4]>) -> Option<Self> {
        (pixels.len() == area.pixels()).then_some(Self { area, pixels, used: Some(area) })
    }

    pub(crate) fn into_pixels(self) -> Vec<[u8; 4]> {
        self.pixels
    }

    pub(crate) fn area(&self) -> Area {
        self.area
    }

    /// Notes that this part is painted on.
    fn use_part(&mut self, part: Area) {
        self.used = Some(self.used.map_or(part, |used| used.around_both(&part)));
    }

    /// Fills everything with `colour`, before anything is painted.
    pub(crate) fn ground(&mut self, colour: Colour, meter: &mut Meter) -> Result<(), Error> {
        spend(meter, self.pixels.len(), PAINT_WORK)?;
        let [r, g, b] = colour.rgb.map(|v| part(v, colour.alpha));
        self.pixels.fill([r, g, b, colour.alpha]);
        self.used = Some(self.area);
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
        let area = clip.map_or(self.area, |clip| clip.area.within(&self.area));
        let Some((from, len)) = area.part(x, y, shares.len()) else { return Ok(()) };
        let shares = shares.get(from.saturating_sub(x)..).unwrap_or_default();
        let shares = shares.get(..len).unwrap_or_default();
        let each = match source {
            Source::Solid(_) => PAINT_WORK,
            Source::Gradient(gradient, _) => gradient.pixel_work(),
            Source::Pattern(..) => PATTERN_WORK,
        };
        let pixels = u64::try_from(len).unwrap_or(u64::MAX);
        meter.spend(pixels.saturating_mul(each).saturating_add(ROW_WORK))?;
        self.use_part(Area { x: from, y, width: len, height: 1 });
        let row = self.pixels.get_mut(self.area.place(from, y, len)).unwrap_or_default();
        let clip = clip.map(|clip| clip.row(from, y, len));
        match source {
            Source::Solid(colour) => {
                let of = |share: u8| {
                    let alpha = part(share, colour.alpha);
                    let [red, green, blue] = colour.rgb.map(|v| part(v, alpha));
                    [red, green, blue, alpha]
                };
                let whole = of(255);
                if clip.is_none() && colour.alpha == 255 {
                    lay_solid(row, shares, whole);
                } else {
                    lay(row, shares, clip, |share| if share == 255 { whole } else { of(share) });
                }
            }
            Source::Gradient(gradient, opacity) => {
                let mut next = gradient.row(from, y);
                lay(row, shares, clip, |share| {
                    let (pixel, by) = (next(), part(share, *opacity));
                    if by == 255 { pixel } else { times(pixel, by) }
                });
            }
            Source::Pattern(pattern, opacity) => {
                let mut next = pattern.row(from, y);
                lay(row, shares, clip, |share| {
                    let (pixel, by) = (next(), part(share, *opacity));
                    if by == 255 { pixel } else { times(pixel, by) }
                });
            }
        }
        Ok(())
    }

    /// Puts `layer` on this one.
    pub(crate) fn put(
        &mut self,
        layer: &Self,
        how: &How<'_>,
        meter: &mut Meter,
    ) -> Result<(), Error> {
        let Some(used) = layer.used else { return Ok(()) };
        let mut area = used.within(&self.area);
        for mask in how.through.into_iter().flatten() {
            area = area.within(&mask.area);
        }
        let each = if how.blend == Blend::Normal { LAYER_WORK } else { BLEND_WORK };
        if area.pixels() == 0 {
            return Ok(());
        }
        spend(meter, area.pixels(), each)?;
        self.use_part(area);
        for y in area.rows() {
            let row = |of: &Area| of.place(area.x, y, area.width);
            let under = self.pixels.get_mut(row(&self.area)).unwrap_or_default();
            let above = layer.pixels.get(row(&layer.area)).unwrap_or_default();
            let through = how.through.map(|mask| mask.map(|mask| mask.row(area.x, y, area.width)));
            let plain = how.opacity == 255
                && how.blend == Blend::Normal
                && how.through.iter().all(Option::is_none);
            if plain {
                for (under, &pixel) in under.iter_mut().zip(above) {
                    match pixel[3] {
                        0 => {}
                        255 => *under = pixel,
                        _ => *under = over(pixel, *under),
                    }
                }
                continue;
            }
            for (i, (under, &pixel)) in (0..area.width).zip(under.iter_mut().zip(above)) {
                if pixel[3] == 0 {
                    continue;
                }
                let mut share = how.opacity;
                for mask in through.into_iter().flatten() {
                    share = part(share, mask.get(i).copied().unwrap_or(0));
                }
                let pixel = times(pixel, share);
                *under = if how.blend == Blend::Normal {
                    over(pixel, *under)
                } else {
                    mix(how.blend, pixel, *under)
                };
            }
        }
        Ok(())
    }

    /// What this lets through as a mask: its light, or its alpha alone.
    pub(crate) fn into_mask(
        self,
        light: impl Fn([u8; 4]) -> u8,
        meter: &mut Meter,
    ) -> Result<Mask, Error> {
        spend(meter, self.pixels.len(), LAYER_WORK.saturating_mul(4))?;
        let mut shares = zeroed(self.pixels.len(), 0u8)?;
        for (share, &pixel) in shares.iter_mut().zip(&self.pixels) {
            *share = light(pixel);
        }
        Ok(Mask { area: self.area, shares })
    }

    /// The samples with alpha straight.
    pub(crate) fn straight(self, meter: &mut Meter) -> Result<Vec<u8>, Error> {
        spend(meter, self.pixels.len(), LAYER_WORK)?;
        // (Where they are: a picture is most of the memory there is.)
        let mut pixels = self.pixels;
        let shares = divisions();
        for pixel in &mut pixels {
            let [red, green, blue, a] = *pixel;
            if a == 255 || a == 0 {
                continue;
            }
            let alpha = u64::from(a);
            let share = shares.get(usize::from(a)).copied().unwrap_or(0);
            let whole = |v: u8| {
                let v = u64::from(v).wrapping_mul(255).wrapping_add(alpha / 2);
                u8::try_from(v.wrapping_mul(share).wrapping_shr(24)).unwrap_or(u8::MAX)
            };
            *pixel = [whole(red), whole(green), whole(blue), a];
        }
        Ok(pixels.into_flattened())
    }
}

impl Mask {
    /// Lets nothing through yet.
    pub(crate) fn new(area: Area, meter: &mut Meter) -> Result<Self, Error> {
        spend(meter, area.pixels(), LAYER_WORK)?;
        Ok(Self { area, shares: zeroed(area.pixels(), 0)? })
    }

    pub(crate) fn area(&self) -> Area {
        self.area
    }

    /// A part of a row, which is in its area.
    fn row(&self, x: usize, y: usize, len: usize) -> &[u8] {
        self.shares.get(self.area.place(x, y, len)).unwrap_or_default()
    }

    /// Opens row `y` from `x` on by `shares`, where it is not open more already.
    pub(crate) fn open(&mut self, (x, y): (usize, usize), shares: &[u8]) {
        let Some((from, len)) = self.area.part(x, y, shares.len()) else { return };
        let place = self.area.place(from, y, len);
        let row = self.shares.get_mut(place).unwrap_or_default();
        let shares = shares.get(from.saturating_sub(x)..).unwrap_or_default();
        for (slot, &share) in row.iter_mut().zip(shares) {
            *slot = share.max(*slot);
        }
    }

    /// Opens as `other`, all of which is in its area, does.
    pub(crate) fn open_as(&mut self, other: &Self, meter: &mut Meter) -> Result<(), Error> {
        spend(meter, other.area.pixels(), LAYER_WORK)?;
        for y in other.area.rows() {
            self.open((other.area.x, y), other.row(other.area.x, y, other.area.width));
        }
        Ok(())
    }

    /// Lets through only what `other` does too.
    pub(crate) fn narrow(&mut self, other: &Self, meter: &mut Meter) -> Result<(), Error> {
        let area = self.area.within(&other.area);
        spend(meter, area.pixels(), LAYER_WORK)?;
        let mut shares = zeroed(area.pixels(), 0u8)?;
        for y in area.rows() {
            let to = shares.get_mut(area.place(area.x, y, area.width)).unwrap_or_default();
            let (a, b) = (self.row(area.x, y, area.width), other.row(area.x, y, area.width));
            for ((to, &a), &b) in to.iter_mut().zip(a).zip(b) {
                *to = part(a, b);
            }
        }
        *self = Self { area, shares };
        Ok(())
    }
}
