//! From strips and tiles to the image: each unpacked, its samples made 8 bits and put in their
//! place, its colours made grey, RGB or CMYK.

use crate::ifd::{Field, Fields, Order};
use crate::layout::{Alpha, Chunks, Compression, Layout, Photometric};
use crate::unpack::{self, Unpacked};
use crate::{Channels, Deep, DeepImage, Error, Image, Limits, Meter, Raster, Size, zeroed};

/// Units of work a sample of the image: put in its place, and its colour converted.
const SAMPLE_WORK: u64 = 3;
/// Units of work a strip or tile looked up, there or not.
const LOOKUP_WORK: u64 = 32;
/// Units of work a palette entry.
const ENTRY_WORK: u64 = 4;

/// A sample of `bits` bits, sample `i` of `row`, as stored; `None` past its end.
#[inline]
fn stored(row: &[u8], i: usize, bits: u8, order: Order) -> Option<u16> {
    match bits {
        8 => row.get(i).map(|&b| u16::from(b)),
        16 => row.as_chunks::<2>().0.get(i).map(|&pair| order.u16(pair)),
        // 1, 2 or 4 bits, the first in the high ones.
        _ => {
            let bits = usize::from(bits);
            let at = i.saturating_mul(bits);
            let byte = u16::from(*row.get(at / 8)?);
            let shift = 8usize.saturating_sub(at % 8).saturating_sub(bits);
            let mask = 0xFFu16.wrapping_shr(u32::try_from(8usize.saturating_sub(bits)).ok()?);
            Some(byte.wrapping_shr(u32::try_from(shift).ok()?) & mask)
        }
    }
}

/// A stored sample of 8 or 16 bits as 8, rounded as libtiff does.
#[inline]
fn eight(v: u16, bits: u8) -> u8 {
    let v = if bits == 16 {
        u16::try_from(u32::from(v).saturating_add(128) / 257).unwrap_or(255)
    } else {
        v
    };
    u8::try_from(v).unwrap_or(u8::MAX)
}

/// A row of 16-bit samples as 8 bits each.
fn halve_depth(to: &mut [u8], row: &[u8], order: Order) {
    for (to, &pair) in to.iter_mut().zip(row.as_chunks::<2>().0) {
        *to = eight(order.u16(pair), 16);
    }
}

/// A row of samples of `BITS` bits, `N` in a byte and the first in the high ones, as 8 bits each.
fn spread<const BITS: u32, const N: usize>(to: &mut [u8], row: &[u8]) {
    let full = u8::MAX.wrapping_shr(8u32.wrapping_sub(BITS));
    let scale = u8::MAX.checked_div(full).unwrap_or(1);
    let pixels = |to: &mut [u8], byte: u8| {
        let mut left = byte;
        for to in to {
            *to = left.wrapping_shr(8u32.wrapping_sub(BITS)).wrapping_mul(scale);
            left = left.wrapping_shl(BITS);
        }
    };
    let (whole, rest) = to.as_chunks_mut::<N>();
    let last = row.get(whole.len());
    for (to, &byte) in whole.iter_mut().zip(row) {
        pixels(to, byte);
    }
    if let Some(&byte) = last {
        pixels(rest, byte);
    }
}

/// The palette's colours, one for each index `bits` bits can say (`ColorMap`: every red, every
/// green, every blue, 16 bits each). As libtiff reads it: the high byte of each, or the value
/// itself when every one is below 256, as old writers had it.
fn palette(map: Option<Field<'_>>, bits: u8, meter: &mut Meter) -> Result<Vec<[u8; 3]>, Error> {
    let map = map.ok_or(Error::Corrupt("a palette image without its palette"))?;
    let entries = 1usize.checked_shl(u32::from(bits)).unwrap_or(0);
    if map.len() < entries.saturating_mul(3) {
        return Err(Error::Corrupt("a palette of too few colours"));
    }
    meter.spend(u64::try_from(entries).unwrap_or(u64::MAX).saturating_mul(ENTRY_WORK))?;
    let value = |i: usize| map.get(i).unwrap_or(0);
    let narrow = (0..entries.saturating_mul(3)).all(|i| value(i) < 256);
    let byte = |v: u64| {
        let v = if narrow { v } else { v.wrapping_shr(8) };
        u8::try_from(v & 0xFF).unwrap_or(0)
    };
    let mut colours = Vec::new();
    colours.try_reserve_exact(entries).map_err(|_e| Error::OutOfMemory)?;
    for i in 0..entries {
        let green = i.saturating_add(entries);
        let blue = green.saturating_add(entries);
        colours.push([byte(value(i)), byte(value(green)), byte(value(blue))]);
    }
    Ok(colours)
}

/// The fractional bits of the `YCbCr` factors below, as libtiff and libjpeg keep them.
const FRACTION: u32 = 16;
/// One, in those.
const ONE: i64 = 1 << FRACTION;

/// `YCbCr` to RGB as the page defines it (TIFF 6.0 §21): R = Y + `red`·Cr, B = Y + `blue`·Cb,
/// G = Y − `green_cb`·Cb − `green_cr`·Cr, after each is moved to its reference range.
struct YCbCr {
    red: i64,
    blue: i64,
    green_cb: i64,
    green_cr: i64,
    /// Each value of Y, Cb and Cr moved to its range: lumas to 0..=255, chromas about 0 to 127.
    moved: [[i64; 256]; 3],
}

impl YCbCr {
    fn new(fields: &Fields<'_>) -> Self {
        // CCIR 601's, the default, exactly as libjpeg rounds them.
        let mut this = Self {
            red: 91_881,
            blue: 116_130,
            green_cb: 22_554,
            green_cr: 46_802,
            moved: [[0; 256]; 3],
        };
        // Black and white of each.
        let mut reference = [(0i64, 255i64), (128, 255), (128, 255)];
        let fraction = |field: Option<Field<'_>>, i| {
            let (n, d) = field?.rational(i)?;
            i64::from(n).checked_mul(ONE)?.checked_div(i64::from(d))
        };
        let luma = [0, 1, 2].map(|i| fraction(fields.ycbcr_coefficients, i));
        // 0.299, 0.587 and 0.114 say what the default does.
        if let [Some(r), Some(g), Some(b)] = luma
            && (r, g, b) != (19_595, 38_469, 7471)
            && g > 0
            && r <= ONE
            && b <= ONE
        {
            this.red = ONE.saturating_sub(r).saturating_mul(2);
            this.blue = ONE.saturating_sub(b).saturating_mul(2);
            this.green_cr = r.saturating_mul(this.red).checked_div(g).unwrap_or(0);
            this.green_cb = b.saturating_mul(this.blue).checked_div(g).unwrap_or(0);
        }
        for (i, range) in [0usize, 2, 4].into_iter().zip(&mut reference) {
            let end = |i| fraction(fields.reference_black_white, i).map(|v| v / ONE);
            if let (Some(black), Some(white)) = (end(i), end(i.saturating_add(1)))
                && white > black
            {
                *range = (black, white);
            }
        }
        for ((moved, (black, white)), full) in
            this.moved.iter_mut().zip(reference).zip([255i64, 127, 127])
        {
            for (to, v) in moved.iter_mut().zip(0i64..) {
                let scaled = v.saturating_sub(black).saturating_mul(full);
                *to = scaled.checked_div(white.saturating_sub(black)).unwrap_or(0);
            }
        }
        this
    }

    fn rgb(&self, pixel: [u8; 3]) -> [u8; 3] {
        let mut own = [0i64; 3];
        for ((to, v), moved) in own.iter_mut().zip(pixel).zip(&self.moved) {
            *to = moved.get(usize::from(v)).copied().unwrap_or(0);
        }
        let [y, cb, cr] = own;
        let half = ONE / 2;
        let add = |v: i64| {
            let sum = y.saturating_add(v.saturating_add(half) >> FRACTION);
            u8::try_from(sum.clamp(0, 255)).unwrap_or(0)
        };
        let green = cb
            .saturating_mul(self.green_cb)
            .saturating_add(cr.saturating_mul(self.green_cr))
            .saturating_neg();
        [add(cr.saturating_mul(self.red)), add(green), add(cb.saturating_mul(self.blue))]
    }
}

/// Where a strip or tile lies in the file: its bytes, as many as there are; `None` when it has
/// none.
fn bytes_of<'a>(
    data: &'a [u8],
    offsets: Field<'_>,
    counts: Option<Field<'_>>,
    i: usize,
) -> Option<&'a [u8]> {
    let place = |field: Field<'_>, i| field.get(i).and_then(|v| usize::try_from(v).ok());
    let from = place(offsets, i).filter(|&from| from > 0)?;
    let rest = data.get(from..)?;
    let len = match counts {
        Some(counts) => place(counts, i)?,
        // Left out by some old writers: to where the next one begins, or the end of the file.
        None => match place(offsets, i.saturating_add(1)) {
            Some(next) if next > from => next.saturating_sub(from),
            _ => rest.len(),
        },
    };
    Some(rest.get(..len).unwrap_or(rest)).filter(|bytes| !bytes.is_empty())
}

/// A sample of the image being made: of 8 bits, or of 16.
trait Sample: Copy + Default + Eq {
    /// White, and wholly opaque.
    const MOST: Self;

    /// What is as far from black as this is from white.
    fn inverted(self) -> Self;
    /// A colour that was multiplied by `alpha` when it was stored, as it was before, rounded.
    fn divided(self, alpha: Self) -> Self;
    /// Puts a strip or tile in its place ([`Canvas::place`]).
    fn place(
        canvas: &mut Canvas<'_, Self>,
        chunk: &Unpacked<'_>,
        at: (usize, usize),
        plane: Option<usize>,
    ) -> bool;
    /// Makes colours of a light one and two differences red, green and blue.
    fn convert(ycbcr: &YCbCr, colours: [Self; 3]) -> [Self; 3];
}

impl Sample for u8 {
    const MOST: Self = Self::MAX;

    fn inverted(self) -> Self {
        !self
    }

    fn divided(self, alpha: Self) -> Self {
        let alpha = u32::from(alpha);
        let scaled = u32::from(self).saturating_mul(255).saturating_add(alpha / 2);
        Self::try_from(scaled.checked_div(alpha).unwrap_or(0).min(255)).unwrap_or(Self::MAX)
    }

    fn place(
        canvas: &mut Canvas<'_, Self>,
        chunk: &Unpacked<'_>,
        at: (usize, usize),
        plane: Option<usize>,
    ) -> bool {
        canvas.place(chunk, at.0, at.1, plane)
    }

    fn convert(ycbcr: &YCbCr, colours: [Self; 3]) -> [Self; 3] {
        ycbcr.rgb(colours)
    }
}

/// Of pages that store 16 bits, and no palette's indices.
impl Sample for u16 {
    const MOST: Self = Self::MAX;

    fn inverted(self) -> Self {
        !self
    }

    fn divided(self, alpha: Self) -> Self {
        let alpha = u64::from(alpha);
        let scaled = u64::from(self).saturating_mul(65535).saturating_add(alpha / 2);
        Self::try_from(scaled.checked_div(alpha).unwrap_or(0).min(65535)).unwrap_or(Self::MAX)
    }

    fn place(
        canvas: &mut Canvas<'_, Self>,
        chunk: &Unpacked<'_>,
        (x, mut y): (usize, usize),
        plane: Option<usize>,
    ) -> bool {
        let order = canvas.layout.order;
        let samples = usize::from(canvas.layout.chunk_samples()).max(1);
        let channels = canvas.channels.max(1);
        let mut any = false;
        for row in chunk.data.chunks(chunk.stride.max(1)) {
            let Some(out) = canvas.row(x, y) else { break };
            y = y.saturating_add(1);
            any = true;
            // (A tile's row has as many pixels as it is wide; what is past the image's edge is left.)
            let pixels = out.chunks_exact_mut(channels);
            for (to, own) in pixels.zip(row.as_chunks::<2>().0.chunks(samples)) {
                let to = to.get_mut(plane.unwrap_or(0)..).unwrap_or_default();
                for (to, pair) in to.iter_mut().zip(own) {
                    *to = order.u16(*pair);
                }
            }
        }
        any
    }

    /// (There are none of 16 bits: [`Layout`] refuses them.)
    fn convert(_: &YCbCr, colours: [Self; 3]) -> [Self; 3] {
        colours
    }
}

/// The image being made.
struct Canvas<'l, T> {
    layout: &'l Layout,
    out: Vec<T>,
    width: usize,
    height: usize,
    channels: usize,
    palette: Vec<[u8; 3]>,
    ycbcr: Option<YCbCr>,
}

impl<T: Sample> Canvas<'_, T> {
    /// The output from pixel (`x`, `y`) to the end of its row.
    fn row(&mut self, x: usize, y: usize) -> Option<&mut [T]> {
        if y >= self.height {
            return None;
        }
        let start = y.saturating_mul(self.width);
        let from = start.saturating_add(x).saturating_mul(self.channels);
        let to = start.saturating_add(self.width).saturating_mul(self.channels);
        self.out.get_mut(from..to)
    }

    /// Converts the colours of the whole image, once every sample is in its place.
    fn finish(&mut self) {
        if let Some(ycbcr) = self.ycbcr.take() {
            for pixel in self.out.chunks_exact_mut(self.channels.max(1)) {
                if let Some(colours) = pixel.first_chunk_mut::<3>() {
                    *colours = T::convert(&ycbcr, *colours);
                }
            }
        }
        if self.layout.photometric == Photometric::WhiteIsZero {
            if self.channels == 1 {
                for grey in &mut self.out {
                    *grey = grey.inverted();
                }
            } else {
                for pixel in self.out.chunks_exact_mut(self.channels.max(1)) {
                    if let Some(grey) = pixel.first_mut() {
                        *grey = grey.inverted();
                    }
                }
            }
        }
        if self.layout.alpha == Some(Alpha { associated: true }) {
            for pixel in self.out.chunks_exact_mut(self.channels.max(1)) {
                // (Opaque, a colour is stored as it is.)
                if let Some((&mut alpha, colours)) = pixel.split_last_mut()
                    && alpha != T::MOST
                {
                    for colour in colours {
                        *colour = colour.divided(alpha);
                    }
                }
            }
        }
    }
}

impl Canvas<'_, u8> {
    /// Puts a strip or tile in its place, its first pixel at (`x`, `y`); in planes of their own,
    /// `plane` is the sample it holds. True when some pixel was put.
    fn place(&mut self, chunk: &Unpacked<'_>, x: usize, y: usize, plane: Option<usize>) -> bool {
        if self.layout.subsampling != (1, 1) {
            return self.place_subsampled(chunk, x, y);
        }
        // (JPEG's are 8 bits whatever the page: Layout::bits refuses others.)
        let (bits, order) = (self.layout.bits, self.layout.order);
        let samples = usize::from(self.layout.chunk_samples());
        let channels = self.channels;
        let chunk_width = usize::try_from(self.layout.chunk_width).unwrap_or(usize::MAX);
        let across = chunk_width.saturating_mul(channels);
        let palette = std::mem::take(&mut self.palette);
        // The common layouts, whose samples lie as the image's do: a row at a time.
        let alike = plane.is_none() && samples == channels && palette.is_empty();
        let coloured = samples == 1 && !palette.is_empty();
        let mut any = false;
        let mut y = y;
        for row in chunk.data.chunks(chunk.stride.max(1)) {
            let Some(out) = self.row(x, y) else { break };
            y = y.saturating_add(1);
            any = true;
            let width = out.len().min(across);
            let Some(out) = out.get_mut(..width) else { break };
            match bits {
                8 if alike => {
                    for (to, &from) in out.iter_mut().zip(row) {
                        *to = from;
                    }
                    continue;
                }
                16 if alike => {
                    halve_depth(out, row, order);
                    continue;
                }
                1 if alike => {
                    spread::<1, 8>(out, row);
                    continue;
                }
                2 if alike => {
                    spread::<2, 4>(out, row);
                    continue;
                }
                4 if alike => {
                    spread::<4, 2>(out, row);
                    continue;
                }
                8 if coloured => {
                    for (to, &v) in out.as_chunks_mut::<3>().0.iter_mut().zip(row) {
                        *to = palette.get(usize::from(v)).copied().unwrap_or_default();
                    }
                    continue;
                }
                _ => {}
            }
            let pixels = out.chunks_exact_mut(channels.max(1));
            // Counted by hand: `enumerate` carries an overflow panic.
            let mut at = 0usize;
            for pixel in pixels {
                if let Some(plane) = plane {
                    let Some(v) = stored(row, at, bits, order) else { break };
                    if let Some(to) = pixel.get_mut(plane) {
                        *to = eight(v, bits);
                    }
                } else if palette.is_empty() {
                    let mut sample = at;
                    for to in pixel {
                        if let Some(v) = stored(row, sample, bits, order) {
                            *to = eight(v, bits);
                        }
                        sample = sample.saturating_add(1);
                    }
                } else {
                    let Some(v) = stored(row, at, bits, order) else { break };
                    let colour = palette.get(usize::from(v)).copied().unwrap_or_default();
                    for (to, from) in pixel.iter_mut().zip(colour) {
                        *to = from;
                    }
                }
                at = at.saturating_add(samples);
            }
        }
        self.palette = palette;
        any
    }

    /// [`Canvas::place`] for subsampled `YCbCr`: blocks of lumas, each with a Cb and a Cr after it,
    /// which every pixel of the block takes (as libtiff has it).
    fn place_subsampled(&mut self, chunk: &Unpacked<'_>, x: usize, y: usize) -> bool {
        let to = |v: u32| usize::try_from(v).unwrap_or(1).max(1);
        let (h, v) = (to(self.layout.subsampling.0), to(self.layout.subsampling.1));
        let lumas = h.saturating_mul(v);
        let size = lumas.saturating_add(2);
        let across = to(self.layout.chunk_width).div_ceil(h);
        let mut any = false;
        let mut top = y;
        for blocks in chunk.data.chunks(across.saturating_mul(size).max(1)) {
            let mut left = x;
            for block in blocks.chunks_exact(size.max(1)) {
                let Some((luma, &[cb, cr])) = block.split_last_chunk::<2>() else { break };
                let mut row = top;
                for lumas in luma.chunks(h.max(1)) {
                    let channels = self.channels;
                    let Some(out) = self.row(left, row) else { break };
                    any = true;
                    for (pixel, &luma) in out.chunks_exact_mut(channels.max(1)).zip(lumas) {
                        for (to, from) in pixel.iter_mut().zip([luma, cb, cr]) {
                            *to = from;
                        }
                    }
                    row = row.saturating_add(1);
                }
                left = left.saturating_add(h);
            }
            top = top.saturating_add(v);
        }
        any
    }
}

/// Takes the fifth sample of each pixel out: what is left are the four of its inks.
fn taken_out<T: Sample>(all: &mut Vec<T>, pixels: usize) -> Result<Vec<T>, Error> {
    let mut alpha = zeroed(pixels)?;
    let mut inks = 0usize;
    for (to, from) in alpha.iter_mut().zip((0..usize::MAX).step_by(5)) {
        let own = all.get(from..).and_then(<[T]>::first_chunk::<5>).copied();
        let [own @ .., opaque] = own.unwrap_or_default();
        *to = opaque;
        if let Some(ink) = all.get_mut(inks..).and_then(<[T]>::first_chunk_mut::<4>) {
            *ink = own;
        }
        inks = inks.saturating_add(4);
    }
    all.truncate(inks);
    Ok(alpha)
}

/// A page whose samples are of a kind.
struct Page<T> {
    size: Size,
    channels: Channels,
    samples: Vec<T>,
    alpha: Option<Vec<T>>,
    complete: bool,
}

/// Decodes the page `fields` and `layout` describe.
pub(crate) fn image(
    data: &[u8],
    fields: &Fields<'_>,
    layout: &Layout,
    limits: Limits,
    meter: &mut Meter,
) -> Result<Image, Error> {
    let Page { size, channels, samples, alpha, complete } =
        samples::<u8>(data, fields, layout, limits, meter)?;
    let raster = Raster::new(size, channels, samples).map_err(|_e| layout.too_large())?;
    Ok(Image { raster, colour: layout.colour(), alpha, complete })
}

/// [`image`], with samples of 16 bits.
pub(crate) fn deep(
    data: &[u8],
    fields: &Fields<'_>,
    layout: &Layout,
    limits: Limits,
    meter: &mut Meter,
) -> Result<DeepImage, Error> {
    let colour = layout.colour();
    if layout.bits == 16 && layout.photometric != Photometric::Palette {
        let Page { size, channels, samples, alpha, complete } =
            samples::<u16>(data, fields, layout, limits, meter)?;
        let deep = Deep::new(size, channels, samples).map_err(|_e| layout.too_large())?;
        return Ok(DeepImage { deep, colour, alpha, complete });
    }
    let Image { raster, alpha, complete, .. } = image(data, fields, layout, limits, meter)?;
    let len = raster.samples().len().saturating_add(alpha.as_ref().map_or(0, Vec::len));
    meter.spend(u64::try_from(len).unwrap_or(u64::MAX))?;
    let wide = |own: &Vec<u8>| Deep::widened(own).map_err(|_e| Error::OutOfMemory);
    let alpha = alpha.as_ref().map(wide).transpose()?;
    let deep = Deep::of(&raster).map_err(|_e| Error::OutOfMemory)?;
    Ok(DeepImage { deep, colour, alpha, complete })
}

fn samples<T: Sample>(
    data: &[u8],
    fields: &Fields<'_>,
    layout: &Layout,
    limits: Limits,
    meter: &mut Meter,
) -> Result<Page<T>, Error> {
    let too_large = layout.too_large();
    let size = Size::new(layout.width, layout.height).ok_or(Error::Corrupt("no pixels"))?;
    let colours = match layout.colour() {
        crate::Colour::Grey => 1u8,
        crate::Colour::Rgb => 3,
        crate::Colour::Cmyk => 4,
    };
    let count = colours.saturating_add(u8::from(layout.alpha.is_some()));
    // (A raster has four samples a pixel at the most: the alpha of CMYK is taken out at the end.)
    let is_apart = count > 4;
    let channels = Channels::new(count.min(4), layout.alpha.is_some() && !is_apart)
        .ok_or(Error::Unsupported("a layout of samples"))?;
    let len = paranoid_pixels::sample_len(size, channels).map_err(|_e| too_large)?;
    let pixels = if is_apart { len / 4 } else { 0 };
    let len = len.checked_add(pixels).ok_or(too_large)?;
    meter.spend(u64::try_from(len).unwrap_or(u64::MAX).saturating_mul(SAMPLE_WORK))?;
    // Some writers of tiles use the strips' tags for where they are.
    let (offsets, counts) = if layout.chunks == Chunks::Tiles && fields.tile_offsets.is_some() {
        (fields.tile_offsets, fields.tile_byte_counts)
    } else {
        (fields.strip_offsets, fields.strip_byte_counts)
    };
    let offsets = offsets.ok_or(Error::Corrupt("no strips or tiles"))?;
    let palette = if layout.photometric == Photometric::Palette {
        palette(fields.color_map, layout.bits, meter)?
    } else {
        Vec::new()
    };
    // JPEG's colours, when it holds them all, are converted by its decoder.
    let stored_ycbcr = layout.photometric == Photometric::YCbCr
        && (layout.compression != Compression::Jpeg || layout.planar);
    let mut canvas = Canvas {
        layout,
        out: zeroed(len)?,
        width: usize::try_from(layout.width).map_err(|_e| too_large)?,
        height: usize::try_from(layout.height).map_err(|_e| too_large)?,
        channels: usize::from(count),
        palette,
        ycbcr: stored_ycbcr.then(|| YCbCr::new(fields)),
    };
    let tables = fields.jpeg_tables.map_or(&[][..], |f| f.raw());
    // A plane each for the samples kept; those past them are not looked at.
    // (A palette's index is one plane, whatever is beside it.)
    let coloured = layout.photometric == Photometric::Palette;
    let planes = if layout.planar && !coloured { usize::from(count) } else { 1 };
    let (mut whole, mut any, mut i) = (true, false, 0usize);
    for plane in 0..planes {
        for down in 0..layout.down() {
            let y = down.saturating_mul(layout.chunk_height);
            for across in 0..layout.across() {
                meter.spend(LOOKUP_WORK)?;
                let packed = bytes_of(data, offsets, counts, i);
                i = i.saturating_add(1);
                let Some(packed) = packed else {
                    whole = false;
                    continue;
                };
                let rows = layout.chunk_rows(y);
                let chunk = unpack::chunk(packed, tables, layout, rows, limits, meter)?;
                whole &= chunk.whole;
                let x = usize::try_from(across.saturating_mul(layout.chunk_width));
                let at = (x.unwrap_or(usize::MAX), usize::try_from(y).unwrap_or(usize::MAX));
                any |= T::place(&mut canvas, &chunk, at, (planes > 1).then_some(plane));
            }
        }
    }
    if !any {
        return Err(Error::Corrupt("no strip or tile gives any pixels"));
    }
    canvas.finish();
    let alpha = if is_apart { Some(taken_out(&mut canvas.out, pixels)?) } else { None };
    Ok(Page { size, channels, samples: canvas.out, alpha, complete: whole })
}
