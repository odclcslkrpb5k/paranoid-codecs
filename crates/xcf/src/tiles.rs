//! Pixels are in tiles of 64 by 64, each packed by itself.

use crate::curve::{Curves, to_light};
use crate::file::{Colours, Document, Layer, Number, Packing, Reader};
use crate::{Error, Meter, many};
use paranoid_pixels::{Shade, from_half};

/// A tile's side.
pub(crate) const SIDE: usize = 64;
/// Units of work a pixel of a tile unpacked, a byte of it, and a colour's three samples brought to light.
const PIXEL_WORK: u64 = 8;
const BYTE_WORK: u64 = 1;
const LIGHT_WORK: u64 = 24;

/// Red, green and blue as light, and alpha.
pub(crate) type Pixel = [f32; 4];

/// What tiles are unpacked into.
pub(crate) struct Room {
    bytes: Vec<u8>,
    /// All first bytes of the pixels, then all second ones, and so on, as runs have them.
    planes: Vec<u8>,
    samples: Vec<f32>,
}

/// What is worked out once for a picture: each byte as light, and sRGB's curve.
pub(crate) struct Tables {
    light: [f32; 256],
    pub(crate) curves: Curves,
}

/// What is done with a row of pixels, and where in the band it is.
pub(crate) type Act<'a> = dyn FnMut((usize, usize), &[Pixel]) + 'a;

/// A row found in a tile: where in the band it is, its samples if they were asked for, and its bytes.
#[derive(Clone, Copy)]
struct Found<'a> {
    x: usize,
    y: usize,
    samples: &'a [f32],
    bytes: &'a [u8],
}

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
    /// Whether its samples are wanted as numbers.
    numbers: bool,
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
        let (bytes, planes) = (many(most * 8, 0u8)?, many(most * 8, 0u8)?);
        Ok(Self { bytes, planes, samples: many(most, 0.0)? })
    }
}

impl Tables {
    /// `curves` is whether there is much to do with them: to make their tables takes some 70 microseconds.
    pub(crate) fn new(curves: bool) -> Result<Self, Error> {
        let mut light = [0.0; 256];
        for (v, slot) in (0u8..=255).zip(&mut light) {
            *slot = to_light(f32::from(v) / 255.0);
        }
        Ok(Self { light, curves: if curves { Curves::new()? } else { Curves::default() } })
    }

    fn look(&self, v: u8) -> f32 {
        self.light.get(usize::from(v)).copied().unwrap_or(0.0)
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
    fn sheet(&self, at: usize, layer: &Layer, each: usize, numbers: bool) -> Option<Sheet> {
        let mut reader = Reader::new(self.data, at, self.wide());
        let (width, height, bytes) = (reader.long()?, reader.long()?, whole(reader.long()?));
        let level = reader.place()?;
        let mut level = Reader::new(self.data, level, self.wide());
        let known = level.long()? == width && level.long()? == height;
        let good =
            (width, height) == layer.size && bytes == self.number.bytes().saturating_mul(each);
        let (width, height) = (whole(width), whole(height));
        (known && good).then(|| Sheet { width, height, each, bytes, places: level.at(), numbers })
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
            Packing::Runs => {
                let planes = room.planes.get_mut(..len).unwrap_or_default();
                planes.fill(0);
                let known = runs(data, planes, count);
                weave(planes, out, count);
                known
            }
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
        if sheet.numbers {
            self.numbers(sheet, count, room);
        }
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
            Number::Half => each!(u16, 2, |v: u16| finite(from_half(v))),
            Number::Float => each!(f32, 4, finite),
            Number::Double => each!(f64, 8, |v: f64| finite(to_single(v))),
        }
    }

    /// Goes through the tiles that have a part of a sheet that is in a band, and gives each row found there to
    /// `act`.
    fn walk(
        &self,
        sheet: Sheet,
        (at, band, part): ((i32, i32), Band, Part),
        (room, meter): (&mut Room, &mut Meter),
        act: &mut dyn FnMut(Found<'_>),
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
                    act(Found { x, y, samples, bytes });
                }
            }
        }
        Ok(all)
    }

    /// Finds a layer's own pixels in a band, and gives each row there is of them in a tile to `act`, with where in
    /// the band it is; whether all of them were there.
    pub(crate) fn pixels(
        &self,
        layer: &Layer,
        (band, part): (Band, Part),
        (tables, room, meter): (&Tables, &mut Room, &mut Meter),
        act: &mut Act<'_>,
    ) -> Result<bool, Error> {
        let each = samples_of(layer);
        let raw = layer.colours == Colours::Indexed || self.seen && self.number == Number::Byte;
        let Some(sheet) = self.sheet(layer.pixels, layer, each, !raw) else { return Ok(false) };
        if self.seen && !raw {
            meter.each(part.pixels(), LIGHT_WORK)?;
        }
        let mut row = [[0.0; 4]; SIDE];
        self.walk(sheet, (layer.at, band, part), (room, meter), &mut |found| {
            let len = found.bytes.len().checked_div(sheet.bytes).unwrap_or(0);
            let row = row.get_mut(..len).unwrap_or_default();
            if layer.colours == Colours::Indexed {
                for (slot, own) in row.iter_mut().zip(found.bytes.chunks_exact(each.max(1))) {
                    let ([r, g, b], alpha) = self.indexed(own);
                    *slot =
                        [tables.look(r), tables.look(g), tables.look(b), f32::from(alpha) / 255.0];
                }
            } else if raw {
                colours(row, found.bytes, each, 255, |[r, g, b], alpha| {
                    [tables.look(r), tables.look(g), tables.look(b), f32::from(alpha) / 255.0]
                });
            } else if self.seen {
                colours(row, found.samples, each, 1.0, |rgb, alpha| {
                    let [r, g, b] = rgb.map(|v| tables.curves.to_light(v));
                    [r, g, b, alpha]
                });
            } else {
                colours(row, found.samples, each, 1.0, |[r, g, b], alpha| [r, g, b, alpha]);
            }
            act((found.x, found.y), row);
        })
    }

    /// Whether a layer's samples are those of the picture, if there is nothing else in it.
    pub(crate) fn is_plain(&self, layer: &Layer) -> bool {
        self.seen || layer.colours == Colours::Indexed
    }

    /// Puts the samples of a layer that [`Self::is_plain`] in a band, RGBA; whether all of them were there.
    pub(crate) fn bytes(
        &self,
        layer: &Layer,
        (band, part): (Band, Part),
        (room, meter): (&mut Room, &mut Meter),
        out: &mut [[u8; 4]],
    ) -> Result<bool, Error> {
        let each = samples_of(layer);
        let numbers = self.number != Number::Byte && layer.colours != Colours::Indexed;
        let Some(sheet) = self.sheet(layer.pixels, layer, each, numbers) else { return Ok(false) };
        self.walk(sheet, (layer.at, band, part), (room, meter), &mut |found| {
            let row = row_at(out, band, (found.x, found.y));
            // (What is not seen has no colour.)
            let seen = |[r, g, b]: [u8; 3], a: u8| if a == 0 { [0; 4] } else { [r, g, b, a] };
            if layer.colours == Colours::Indexed {
                for (slot, own) in row.iter_mut().zip(found.bytes.chunks_exact(each.max(1))) {
                    let (rgb, alpha) = self.indexed(own);
                    *slot = seen(rgb, alpha);
                }
            } else if numbers {
                colours(row, found.samples, each, 1.0, |rgb, a| {
                    seen(rgb.map(Shade::alpha), Shade::alpha(a))
                });
            } else {
                colours(row, found.bytes, each, 255, seen);
            }
        })
    }

    /// A colour of the palette. (Of those nothing is half clear.)
    fn indexed(&self, own: &[u8]) -> ([u8; 3], u8) {
        let (number, alpha) = match *own {
            [number, alpha] => (number, alpha),
            [number] => (number, 255),
            _ => (0, 0),
        };
        let from = usize::from(number).saturating_mul(3);
        let known = self.palette.get(from..).and_then(|rest| rest.first_chunk::<3>());
        (known.copied().unwrap_or([0; 3]), if alpha > 127 { 255 } else { 0 })
    }

    /// Takes what a layer's mask hides from its alpha.
    pub(crate) fn mask(
        &self,
        (layer, at): (&Layer, usize),
        (band, part): (Band, Part),
        out: &mut [Pixel],
        (room, meter): (&mut Room, &mut Meter),
    ) -> Result<bool, Error> {
        let Some(sheet) = self.sheet(at, layer, 1, true) else { return Ok(false) };
        self.walk(sheet, (layer.at, band, part), (room, meter), &mut |found| {
            let row = row_at(out, band, (found.x, found.y));
            for (slot, &v) in row.iter_mut().zip(found.samples) {
                slot[3] *= v;
            }
        })
    }
}

/// Samples a pixel of a layer has.
fn samples_of(layer: &Layer) -> usize {
    let colours = if layer.colours == Colours::Rgb { 3 } else { 1 };
    usize::from(layer.alpha).saturating_add(colours)
}

/// What there is of a band from a place in it on.
pub(crate) fn row_at<T>(all: &mut [T], band: Band, (x, y): (usize, usize)) -> &mut [T] {
    let start = y.saturating_mul(band.width).saturating_add(x);
    all.get_mut(start..).unwrap_or_default()
}

/// Makes something of each pixel's colour and its alpha or, if it has none, that of one that hides all.
fn colours<T: Copy, U>(
    row: &mut [U],
    own: &[T],
    each: usize,
    full: T,
    make: impl Fn([T; 3], T) -> U,
) {
    macro_rules! all {
        ($size:literal, $own:pat => $rgb:expr, $alpha:expr) => {
            for (slot, &$own) in row.iter_mut().zip(own.as_chunks::<$size>().0) {
                *slot = make($rgb, $alpha);
            }
        };
    }
    match each {
        1 => all!(1, [v] => [v; 3], full),
        2 => all!(2, [v, a] => [v; 3], a),
        3 => all!(3, [r, g, b] => [r, g, b], full),
        _ => all!(4, [r, g, b, a] => [r, g, b], a),
    }
}

/// (What is endless or no number is nothing.)
fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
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

/// Undoes GIMP's runs: all first bytes of a tile's `count` pixels, then all second, and so on. How many bytes it had.
fn runs(data: &[u8], planes: &mut [u8], count: usize) -> usize {
    let mut rest = data;
    let mut known = 0usize;
    for plane in planes.chunks_exact_mut(count.max(1)) {
        let mut left = plane;
        while !left.is_empty() {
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
            // (One that is longer than its plane ends with it.)
            let all = std::mem::take(&mut left);
            let most = len.min(all.len());
            let (slots, others) = all.split_at_mut_checked(most).unwrap_or_default();
            left = others;
            if same {
                let Some((&v, after)) = rest.split_first() else { return known };
                rest = after;
                slots.fill(v);
            } else {
                let (own, after) = rest.split_at_checked(len).unwrap_or((rest, &[]));
                rest = after;
                for (slot, &v) in slots.iter_mut().zip(own) {
                    *slot = v;
                }
                if own.len() < len {
                    return known.saturating_add(own.len().min(slots.len()));
                }
            }
            known = known.saturating_add(slots.len());
        }
    }
    known
}

/// Puts planes of `count` bytes together: a pixel's bytes one after the other.
fn weave(planes: &[u8], out: &mut [u8], count: usize) {
    let mut each = planes.chunks_exact(count.max(1));
    let bytes = each.len();
    let mut next = || each.next().unwrap_or_default();
    match bytes {
        3 => {
            let (a, b, c) = (next(), next(), next());
            for (slot, ((&a, &b), &c)) in
                out.as_chunks_mut::<3>().0.iter_mut().zip(a.iter().zip(b).zip(c))
            {
                *slot = [a, b, c];
            }
        }
        4 => {
            let (a, b, c, d) = (next(), next(), next(), next());
            let all = a.iter().zip(b).zip(c.iter().zip(d));
            for (slot, ((&a, &b), (&c, &d))) in out.as_chunks_mut::<4>().0.iter_mut().zip(all) {
                *slot = [a, b, c, d];
            }
        }
        _ => {
            for (first, plane) in (0..bytes).zip(each) {
                for (slot, &v) in out.iter_mut().skip(first).step_by(bytes).zip(plane) {
                    *slot = v;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::runs;

    #[test]
    fn runs_say_how_much_there_was() {
        // Two planes of 5: 5 of the same, and 5 as they are.
        let data = [4, 7, 251, 1, 2, 3, 4, 5];
        for (len, known) in [(8, 10), (7, 9), (4, 6), (3, 5), (2, 5), (1, 0), (0, 0)] {
            let mut planes = [0; 10];
            assert_eq!(runs(&data[..len], &mut planes, 5), known, "{len}");
            let whole = [7, 7, 7, 7, 7, 1, 2, 3, 4, 5];
            assert!(planes[..known] == whole[..known] && planes[known..].iter().all(|&v| v == 0));
        }
    }
}
