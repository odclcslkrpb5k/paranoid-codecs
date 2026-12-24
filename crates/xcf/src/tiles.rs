//! Pixels are in tiles of 64 by 64, each packed by itself.

use crate::file::{Colours, Document, Layer, Number, Packing, Reader};
use crate::{Error, Meter, many};

/// A tile's side.
pub(crate) const SIDE: usize = 64;
/// Units of work a pixel of a tile unpacked, a byte of it, and a colour's three samples brought to light.
const PIXEL_WORK: u64 = 8;
const BYTE_WORK: u64 = 1;
const LIGHT_WORK: u64 = 24;

/// Red, green and blue as light, and alpha.
pub(crate) type Pixel = [f32; 4];

/// Light, from as it is stored in sRGB.
pub(crate) fn to_light(v: f32) -> f32 {
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// What tiles are unpacked into, and what is known beforehand.
pub(crate) struct Room {
    bytes: Vec<u8>,
    samples: Vec<f32>,
    light: [f32; 256],
}

/// What is done with a row found: with what each byte is as light, where in the band it is (column and row),
/// its samples, and its bytes.
type Act<'a> = dyn FnMut(&[f32; 256], usize, usize, &[f32], &[u8]) + 'a;

/// Tiles of one layer or mask.
#[derive(Clone, Copy)]
struct Sheet {
    width: usize,
    height: usize,
    /// Samples a pixel, and bytes.
    each: usize,
    bytes: usize,
    /// Where the places of the tiles are.
    places: usize,
}

/// A band of the picture: its first row, how many rows, and how wide it is.
#[derive(Clone, Copy)]
pub(crate) struct Band {
    pub(crate) top: usize,
    pub(crate) rows: usize,
    pub(crate) width: usize,
}

/// A part of a band: columns from one to another, and rows.
#[derive(Clone, Copy)]
pub(crate) struct Part {
    pub(crate) left: usize,
    pub(crate) right: usize,
    pub(crate) first: usize,
    pub(crate) last: usize,
}

impl Part {
    pub(crate) fn pixels(&self) -> usize {
        let wide = self.right.saturating_sub(self.left);
        wide.saturating_mul(self.last.saturating_sub(self.first))
    }
}

fn whole(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

/// Where something from `at` on, `len` long, is within 0 to `most` when 0 is `from`: its beginning there, its
/// end, and how much of it is before that.
fn overlap(at: i32, len: usize, from: usize, most: usize) -> (usize, usize, usize) {
    let long = |v: usize| i64::try_from(v).unwrap_or(i64::MAX);
    let start = i64::from(at).saturating_sub(long(from));
    let end = start.saturating_add(long(len)).clamp(0, long(most));
    let begin = start.clamp(0, long(most));
    let before = begin.saturating_sub(start);
    let size = |v: i64| usize::try_from(v).unwrap_or(0);
    (size(begin), size(end).max(size(begin)), size(before))
}

impl Room {
    pub(crate) fn new() -> Result<Self, Error> {
        let most = SIDE * SIDE * 4;
        let mut light = [0.0; 256];
        for (v, slot) in (0u8..=255).zip(&mut light) {
            *slot = to_light(f32::from(v) / 255.0);
        }
        Ok(Self { bytes: many(most * 8, 0u8)?, samples: many(most, 0.0)?, light })
    }
}

/// What of a layer is in a band.
pub(crate) fn part_of(layer: &Layer, band: Band) -> Part {
    let (left, right, _) = overlap(layer.at.0, whole(layer.size.0), 0, band.width);
    let (first, last, _) = overlap(layer.at.1, whole(layer.size.1), band.top, band.rows);
    Part { left, right, first, last }
}

impl Document<'_> {
    /// Finds the tiles of a layer or its mask.
    fn sheet(&self, at: usize, layer: &Layer, each: usize) -> Option<Sheet> {
        let mut reader = Reader::new(self.data, at, self.wide());
        let (width, height, bytes) = (reader.long()?, reader.long()?, whole(reader.long()?));
        let level = reader.place()?;
        let mut level = Reader::new(self.data, level, self.wide());
        let known = level.long()? == width && level.long()? == height;
        let good =
            (width, height) == layer.size && bytes == self.number.bytes().saturating_mul(each);
        let (width, height) = (whole(width), whole(height));
        (known && good).then(|| Sheet { width, height, each, bytes, places: level.at() })
    }

    /// Unpacks one tile into numbers from 0 to 1; whether all of it was there.
    fn tile(
        &self,
        sheet: Sheet,
        (column, row): (usize, usize),
        room: &mut Room,
        meter: &mut Meter,
    ) -> Result<(usize, bool), Error> {
        let side = |of: usize, i: usize| of.saturating_sub(i.saturating_mul(SIDE)).min(SIDE);
        let count = side(sheet.width, column).saturating_mul(side(sheet.height, row));
        let len = count.saturating_mul(sheet.bytes);
        meter.each(count, PIXEL_WORK)?;
        meter.each(len, BYTE_WORK)?;
        let out = room.bytes.get_mut(..len).unwrap_or_default();
        out.fill(0);
        let number = row.saturating_mul(sheet.width.div_ceil(SIDE)).saturating_add(column);
        let long = if self.wide() { 8 } else { 4 };
        let place = |number: usize| {
            let at = sheet.places.saturating_add(number.saturating_mul(long));
            Reader::new(self.data, at, self.wide()).place()
        };
        let own = place(number);
        // (Pixels nobody drew on may be left out, all of them.)
        let empty = own == Some(0) && place(0) == Some(0);
        // (Of a tile that is not there nothing is known, and it is clear.)
        let data = own.filter(|&at| at > 0).and_then(|at| self.data.get(at..)).unwrap_or_default();
        let known = match self.packing {
            Packing::None => {
                let data = data.get(..len).unwrap_or(data);
                for (slot, &v) in out.iter_mut().zip(data) {
                    *slot = v;
                }
                data.len()
            }
            Packing::Runs => runs(data, out, count, sheet.bytes),
            Packing::Zlib => {
                let mut work = 0;
                let options = paranoid_inflate::Options {
                    limit: len,
                    max_work: meter.max.saturating_sub(meter.spent),
                    reserve: len,
                    verify: false,
                    accept_raw: false,
                };
                let found = paranoid_inflate::zlib_with(data, options, &mut work);
                meter.spend(work)?;
                for (slot, &v) in out.iter_mut().zip(&found.data) {
                    *slot = v;
                }
                found.data.len()
            }
        };
        self.numbers(sheet, count, room);
        Ok((count, empty || known >= len))
    }

    /// Bytes to numbers.
    fn numbers(&self, sheet: Sheet, count: usize, room: &mut Room) {
        let samples = count.saturating_mul(sheet.each);
        let slots = room.samples.get_mut(..samples).unwrap_or_default().iter_mut();
        let bytes = &room.bytes;
        macro_rules! each {
            ($kind:ty, $size:literal, $to:expr) => {
                for (slot, own) in slots.zip(bytes.as_chunks::<$size>().0) {
                    let v = if self.ordered() {
                        <$kind>::from_be_bytes(*own)
                    } else {
                        <$kind>::from_le_bytes(*own)
                    };
                    *slot = $to(v);
                }
            };
        }
        match self.number {
            Number::Byte => {
                for (slot, &v) in slots.zip(bytes) {
                    *slot = f32::from(v) / 255.0;
                }
            }
            Number::Word => each!(u16, 2, |v: u16| f32::from(v) / 65_535.0),
            Number::Long => each!(u32, 4, |v: u32| to_single(f64::from(v) / 4_294_967_295.0)),
            Number::Half => each!(u16, 2, from_half),
            Number::Float => each!(f32, 4, |v: f32| if v.is_finite() { v } else { 0.0 }),
            Number::Double => each!(f64, 8, |v: f64| {
                let v = to_single(v);
                if v.is_finite() { v } else { 0.0 }
            }),
        }
    }

    /// Goes through the tiles that have a part of a sheet that is in a band, and gives each sample row found
    /// there to `act`.
    fn walk(
        &self,
        sheet: Sheet,
        (at, band, part): ((i32, i32), Band, Part),
        (room, meter): (&mut Room, &mut Meter),
        act: &mut Act<'_>,
    ) -> Result<bool, Error> {
        let (_, _, skip_x) = overlap(at.0, sheet.width, 0, band.width);
        let (_, _, skip_y) = overlap(at.1, sheet.height, band.top, band.rows);
        if part.pixels() == 0 {
            return Ok(true);
        }
        let wide = part.right.saturating_sub(part.left);
        let high = part.last.saturating_sub(part.first);
        // From where to where in the sheet itself.
        let (x0, x1) = (skip_x, skip_x.saturating_add(wide));
        let (y0, y1) = (skip_y, skip_y.saturating_add(high));
        let mut all = true;
        for row in y0 / SIDE..y1.div_ceil(SIDE) {
            for column in x0 / SIDE..x1.div_ceil(SIDE) {
                let (_, good) = self.tile(sheet, (column, row), room, meter)?;
                all &= good;
                let (left, top) = (column.saturating_mul(SIDE), row.saturating_mul(SIDE));
                let own = sheet.width.saturating_sub(left).min(SIDE);
                let from = x0.saturating_sub(left);
                let to = x1.saturating_sub(left).min(own);
                for y in y0.max(top)..y1.min(top.saturating_add(SIDE)) {
                    let start = y.saturating_sub(top).saturating_mul(own);
                    let (a, b) = (start.saturating_add(from), start.saturating_add(to));
                    let samples = room
                        .samples
                        .get(a.saturating_mul(sheet.each)..b.saturating_mul(sheet.each))
                        .unwrap_or_default();
                    let bytes = room
                        .bytes
                        .get(a.saturating_mul(sheet.bytes)..b.saturating_mul(sheet.bytes))
                        .unwrap_or_default();
                    let x = left.saturating_add(from).saturating_sub(x0).saturating_add(part.left);
                    let y = y.saturating_sub(y0).saturating_add(part.first);
                    act(&room.light, x, y, samples, bytes);
                }
            }
        }
        Ok(all)
    }

    /// Puts a layer's own pixels in their places in a band; whether all of them were there.
    pub(crate) fn pixels(
        &self,
        layer: &Layer,
        (band, part): (Band, Part),
        out: &mut [Pixel],
        (room, meter): (&mut Room, &mut Meter),
    ) -> Result<bool, Error> {
        let colours = if layer.colours == Colours::Rgb { 3 } else { 1 };
        let each = usize::from(layer.alpha).saturating_add(colours);
        let Some(sheet) = self.sheet(layer.pixels, layer, each) else { return Ok(false) };
        let bytes = self.number == Number::Byte;
        if self.seen && !bytes && layer.colours != Colours::Indexed {
            meter.each(part.pixels(), LIGHT_WORK)?;
        }
        self.walk(sheet, (layer.at, band, part), (room, meter), &mut |light, x, y, samples, raw| {
            let start = y.saturating_mul(band.width).saturating_add(x);
            let row = out.get_mut(start..).unwrap_or_default();
            let look = |v: u8| light.get(usize::from(v)).copied().unwrap_or(0.0);
            if layer.colours == Colours::Indexed {
                for (slot, own) in row.iter_mut().zip(raw.chunks_exact(each.max(1))) {
                    let (number, alpha) = match *own {
                        [number, alpha] => (number, alpha),
                        [number] => (number, 255),
                        _ => (0, 0),
                    };
                    let from = usize::from(number).saturating_mul(3);
                    let known = self.palette.get(from..).and_then(|rest| rest.first_chunk::<3>());
                    let [r, g, b] = known.copied().unwrap_or([0; 3]).map(look);
                    // (Of a palette's colours nothing is half clear.)
                    *slot = [r, g, b, if alpha > 127 { 1.0 } else { 0.0 }];
                }
            } else if self.seen && bytes {
                for (slot, own) in row.iter_mut().zip(raw.chunks_exact(each.max(1))) {
                    let ([r, g, b], alpha) = colour(own, 255);
                    *slot = [look(r), look(g), look(b), f32::from(alpha) / 255.0];
                }
            } else {
                for (slot, own) in row.iter_mut().zip(samples.chunks_exact(each.max(1))) {
                    let (rgb, alpha) = colour(own, 1.0);
                    let [r, g, b] = if self.seen { rgb.map(to_light) } else { rgb };
                    *slot = [r, g, b, alpha];
                }
            }
        })
    }

    /// Takes what a layer's mask hides from its alpha.
    pub(crate) fn mask(
        &self,
        (layer, at): (&Layer, usize),
        (band, part): (Band, Part),
        out: &mut [Pixel],
        (room, meter): (&mut Room, &mut Meter),
    ) -> Result<bool, Error> {
        let Some(sheet) = self.sheet(at, layer, 1) else { return Ok(false) };
        self.walk(sheet, (layer.at, band, part), (room, meter), &mut |_, x, y, samples, _| {
            let start = y.saturating_mul(band.width).saturating_add(x);
            let row = out.get_mut(start..).unwrap_or_default();
            for (slot, &v) in row.iter_mut().zip(samples) {
                slot[3] *= v;
            }
        })
    }
}

/// A pixel's colour, and its alpha or, if it has none, that of one that hides all.
fn colour<T: Copy + Default>(own: &[T], full: T) -> ([T; 3], T) {
    match *own {
        [v] => ([v; 3], full),
        [v, a] => ([v; 3], a),
        [r, g, b] => ([r, g, b], full),
        [r, g, b, a] => ([r, g, b], a),
        _ => Default::default(),
    }
}

fn to_single(v: f64) -> f32 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "`as` takes the nearest there is"
    )]
    let v = v as f32;
    v
}

/// A number of 16 bits (IEEE 754's binary16).
fn from_half(v: u16) -> f32 {
    let (exponent, part) = (u32::from(v.wrapping_shr(10) & 31), u32::from(v & 0x3FF));
    let size = match exponent {
        0 => f32::from(v & 0x3FF) / 16_777_216.0,
        // (What is endless or no number is nothing.)
        31 => 0.0,
        _ => f32::from_bits(exponent.wrapping_add(112).wrapping_shl(23) | part.wrapping_shl(13)),
    };
    if v & 0x8000 == 0 { size } else { -size }
}

/// Undoes GIMP's runs: all first bytes of a tile's pixels, then all second, and so on. How many bytes it had.
fn runs(data: &[u8], out: &mut [u8], count: usize, bytes: usize) -> usize {
    let mut rest = data;
    let mut known = 0usize;
    for plane in 0..bytes {
        let mut slots = out.iter_mut().skip(plane).step_by(bytes.max(1)).take(count);
        let mut left = count;
        while left > 0 {
            let Some((&how, after)) = rest.split_first() else { return known };
            rest = after;
            // Up to 127 and one of the same, or so many as they are; more have a length of their own.
            let same = how < 128;
            let mut len = if same {
                usize::from(how).saturating_add(1)
            } else {
                256usize.saturating_sub(how.into())
            };
            if matches!(how, 127 | 128) {
                let Some((&two, after)) = rest.split_first_chunk::<2>() else { return known };
                (len, rest) = (usize::from(u16::from_be_bytes(two)), after);
            }
            if same {
                let Some((&v, after)) = rest.split_first() else { return known };
                rest = after;
                for slot in slots.by_ref().take(len) {
                    *slot = v;
                }
            } else {
                let (own, after) = rest.split_at_checked(len).unwrap_or((rest, &[]));
                rest = after;
                for (&v, slot) in own.iter().zip(slots.by_ref()) {
                    *slot = v;
                }
                if own.len() < len {
                    return known.saturating_add(own.len().min(left));
                }
            }
            known = known.saturating_add(len.min(left));
            left = left.saturating_sub(len);
        }
    }
    known
}
