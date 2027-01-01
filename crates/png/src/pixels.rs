//! Image data to samples: inflate, unfilter (§7.3, §9), Adam7 (§8.2), and the expansion libpng's
//! `png_set_expand` and `png_set_strip_16` make.

use crate::{
    Channels, ColourType, Deep, DeepImage, Error, FRAME_WORK, Header, Image, Meter, PIXEL_WORK,
    Parsed, Raster, SAMPLE_WORK, Size, UNFILTER_WORK, output_channels, push,
};
use std::num::NonZeroUsize;

/// Adam7's passes (§8.2): the first column and row of each, and its steps across and down.
const ADAM7: [(u32, u32, u32, u32); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

/// One pass of the image (the whole image when not interlaced).
#[derive(Clone, Copy, Debug)]
struct Pass {
    x0: usize,
    y0: usize,
    dx: usize,
    dy: usize,
    /// Its pixels across and down; either may be 0, and then the pass is empty.
    width: u32,
    height: u32,
}

/// Pixels of a pass across one axis: those of `0..side` at `first`, `first + step`, ...
fn pass_side(side: u32, first: u32, step: u32) -> u32 {
    side.checked_sub(first).map_or(0, |rest| rest.div_ceil(step.max(1)))
}

fn passes(header: Header, width: u32, height: u32) -> Result<Vec<Pass>, Error> {
    let to = |v: u32| usize::try_from(v).unwrap_or(usize::MAX);
    let mut passes = Vec::new();
    if !header.interlaced {
        push(&mut passes, Pass { x0: 0, y0: 0, dx: 1, dy: 1, width, height })?;
        return Ok(passes);
    }
    for &(x0, y0, dx, dy) in &ADAM7 {
        let pass = Pass {
            x0: to(x0),
            y0: to(y0),
            dx: to(dx),
            dy: to(dy),
            width: pass_side(width, x0, dx),
            height: pass_side(height, y0, dy),
        };
        // A pass with no columns is skipped; one with no rows contributes nothing anyway.
        if pass.width > 0 {
            push(&mut passes, pass)?;
        }
    }
    Ok(passes)
}

/// Bytes of a row of `width` pixels, without its filter byte.
fn row_bytes(header: Header, width: u32) -> Option<u64> {
    Some(u64::from(width).checked_mul(u64::from(header.pixel_bits()))?.div_ceil(8))
}

/// The Paeth predictor (§9.4): the left, upper or corner byte, whichever is nearest to
/// `left + up − corner`, ties going to left, then up. In `stb_image`'s form, which the png crate
/// also uses: with `t = 3·corner − left − up`, the answer is the larger of left and up when
/// `t` is at most the smaller, the smaller when the larger is at most `t`, and otherwise the
/// corner. Each byte's prediction waits on the byte to its left, so the chain's length sets the
/// speed of a Paeth row: this one is a subtraction, a minimum and maximum, two comparisons and
/// two selects, against three absolute differences and masks before (a real photograph, mostly
/// Paeth rows, unfiltered at about 4 ns a byte that way). Both selects compile to conditional
/// moves, not branches: a photo's choices are unpredictable. `tests/decode.rs` checks every one
/// of the 2^24 inputs against the specification's form.
#[inline]
fn paeth_wide(a16: i16, b16: i16, c16: i16) -> u8 {
    // At most 3·255 and at least −2·255: within an i16.
    let t = c16.wrapping_mul(3).wrapping_sub(a16).wrapping_sub(b16);
    let (lo, hi) = (a16.min(b16), a16.max(b16));
    let below = if hi <= t { lo } else { c16 };
    let chosen = if t <= lo { hi } else { below };
    // One of a, b or c: a byte.
    u8::try_from(chosen).unwrap_or(0)
}

/// Undoes filter `kind` on `line` (§9.2), the row above being `up` (zeros for a pass's first
/// row), with `bpp` bytes a complete pixel (1, 2, 3, 4, 6 or 8). False for an unknown filter type.
fn unfilter(kind: u8, up: &[u8], line: &mut [u8], bpp: usize) -> bool {
    // A pixel's size fixed at compile time: the left and corner pixels stay in registers and
    // each pixel's bytes are worked on together (about four times faster than a run-time size).
    match bpp {
        1 => unfilter_pixels::<1>(kind, up, line),
        2 => unfilter_pixels::<2>(kind, up, line),
        3 => unfilter_pixels::<3>(kind, up, line),
        4 => unfilter_pixels::<4>(kind, up, line),
        6 => unfilter_pixels::<6>(kind, up, line),
        _ => unfilter_pixels::<8>(kind, up, line),
    }
}

/// [`unfilter`] for pixels of `B` bytes. A row is a whole number of pixels (of one byte below
/// 8 bits a sample).
fn unfilter_pixels<const B: usize>(kind: u8, up: &[u8], line: &mut [u8]) -> bool {
    let pixels = line.as_chunks_mut::<B>().0;
    let above = up.as_chunks::<B>().0;
    match kind {
        0 => {}
        // Sub and Average as the png crate writes them: each pixel worked out whole into an
        // array and stored at once, the left pixel kept in registers. (Average at 2-byte pixels
        // took about four times as long written byte by byte through iterators.)
        1 => {
            let mut left = [0u8; B];
            for px in pixels {
                let mut next = *px;
                for (b, l) in next.iter_mut().zip(left) {
                    *b = b.wrapping_add(l);
                }
                *px = next;
                left = next;
            }
        }
        2 => {
            for (b, u) in pixels.as_flattened_mut().iter_mut().zip(up) {
                *b = b.wrapping_add(*u);
            }
        }
        3 => {
            let mut left = [0u8; B];
            for (px, u) in pixels.iter_mut().zip(above) {
                let mut next = *px;
                for ((b, l), u) in next.iter_mut().zip(left).zip(*u) {
                    let mean = (u16::from(l).wrapping_add(u16::from(u))) >> 1;
                    *b = b.wrapping_add(u8::try_from(mean).unwrap_or(0));
                }
                *px = next;
                left = next;
            }
        }
        4 => {
            // Left and corner kept as i16 from pixel to pixel (as the png crate does): no
            // widening on the chain, and a pixel's lanes in step, which the compiler can do
            // together.
            let (mut left, mut corner) = ([0i16; B], [0i16; B]);
            for (px, u) in pixels.iter_mut().zip(above) {
                let mut next = [0i16; B];
                for i in 0..B {
                    let (Some(b), Some(&l), Some(&c), Some(&up)) =
                        (px.get_mut(i), left.get(i), corner.get(i), u.get(i))
                    else {
                        continue;
                    };
                    *b = b.wrapping_add(paeth_wide(l, i16::from(up), c));
                    if let Some(n) = next.get_mut(i) {
                        *n = i16::from(*b);
                    }
                }
                left = next;
                corner = u.map(i16::from);
            }
        }
        _ => return false,
    }
    true
}

/// Turns stored pixels into output samples.
struct Expander {
    colour: ColourType,
    depth: u8,
    channels: usize,
    /// For indexed images: each index's RGBA (black, opaque past the palette, as libpng gives).
    lut: [[u8; 4]; 256],
    /// The `tRNS` key of grey or RGB, at the stored depth.
    key: Option<[u16; 3]>,
    /// For pixels of 1, 2 or 4 bits (indexed, or grey with no key): each stored byte's output,
    /// its 2, 4 or 8 pixels expanded in order (at most 8 RGBA pixels: 32 bytes). Empty
    /// otherwise ([`Expander::packed_ready`]).
    packed: [[u8; 32]; 256],
    packed_ready: bool,
}

impl Expander {
    fn new(p: &Parsed, channels: Channels) -> Self {
        // A fixed 256 entries, so a byte's index needs no bounds check.
        let mut lut = [[0, 0, 0, 255]; 256];
        if p.header.colour == ColourType::Indexed {
            for (slot, &[r, g, b]) in lut.iter_mut().zip(&p.palette) {
                *slot = [r, g, b, 255];
            }
            for (slot, &a) in lut.iter_mut().zip(&p.alphas) {
                if let Some(alpha) = slot.get_mut(3) {
                    *alpha = a;
                }
            }
        }
        let mut expander = Self {
            colour: p.header.colour,
            depth: p.header.depth,
            channels: channels.count(),
            lut,
            key: p.key,
            packed: [[0; 32]; 256],
            packed_ready: false,
        };
        expander.build_packed();
        expander
    }

    /// Fills [`Expander::packed`] when the pixels are 1, 2 or 4 bits and expand without a key:
    /// 256 entries once an image, so a row costs one fixed-size copy a stored byte, not a step
    /// per pixel (a 4-bit palette screenshot took 2.5 times the png crate's instructions before).
    fn build_packed(&mut self) {
        let shifts: &[u32] = match self.depth {
            1 => &[7, 6, 5, 4, 3, 2, 1, 0],
            2 => &[6, 4, 2, 0],
            4 => &[4, 0],
            _ => return,
        };
        let indexed = self.colour == ColourType::Indexed && matches!(self.channels, 3 | 4);
        let grey = self.colour == ColourType::Grey && self.key.is_none() && self.channels == 1;
        if !indexed && !grey {
            return;
        }
        let mask = u8::MAX.wrapping_shr(8u32.saturating_sub(u32::from(self.depth)));
        let mut packed = [[0u8; 32]; 256];
        let mut byte = 0u8;
        for entry in &mut packed {
            let mut pixels = entry.chunks_exact_mut(self.channels.max(1));
            for &shift in shifts {
                let v = byte.wrapping_shr(shift) & mask;
                let px = if indexed {
                    self.lut.get(usize::from(v)).copied().unwrap_or_default()
                } else {
                    [self.eight(u16::from(v)), 0, 0, 0]
                };
                if let Some(out) = pixels.next() {
                    for (o, p) in out.iter_mut().zip(px) {
                        *o = p;
                    }
                }
            }
            byte = byte.wrapping_add(1);
        }
        self.packed = packed;
        self.packed_ready = true;
    }

    /// Writes a row of packed pixels through [`Expander::packed`]: `OUT` output bytes for each
    /// stored byte, the last stored byte's pixels cut to the row's end.
    fn packed_row<const OUT: usize>(&self, line: &[u8], row: &mut [u8]) {
        let (whole, rest) = row.as_chunks_mut::<OUT>();
        let count = whole.len();
        for (out, &byte) in whole.iter_mut().zip(line) {
            let entry = self.packed.get(usize::from(byte));
            if let Some(src) = entry.and_then(|e| e.first_chunk::<OUT>()) {
                *out = *src;
            }
        }
        let last = line.get(count).and_then(|&b| self.packed.get(usize::from(b)));
        if let Some(src) = last.and_then(|e| e.get(..rest.len())) {
            copy_bytes(rest, src);
        }
    }

    /// A grey sample of fewer than 8 bits scaled to 8 (libpng's `png_do_expand`); 8 bits as is;
    /// 16 bits cut to the high byte (`png_do_strip_channel` of `png_set_strip_16`).
    fn eight(&self, v: u16) -> u8 {
        let scale: u8 = match self.depth {
            1 => 255,
            2 => 85,
            4 => 17,
            _ => 1,
        };
        if self.depth == 16 {
            u8::try_from(v >> 8).unwrap_or(u8::MAX)
        } else {
            u8::try_from(v).unwrap_or(u8::MAX).wrapping_mul(scale)
        }
    }

    /// Writes one pixel of stored samples `s` (the first [`Header::samples`] of them used).
    fn pixel(&self, s: [u16; 4], out: &mut [u8]) {
        let [s0, s1, s2, s3] = s;
        let transparent = |n: usize| {
            self.key.is_some_and(|k| k.iter().zip([s0, s1, s2]).take(n).all(|(k, v)| *k == v))
        };
        let px: [u8; 4] = match self.colour {
            ColourType::Indexed => self.lut.get(usize::from(s0)).copied().unwrap_or([0, 0, 0, 255]),
            ColourType::Grey => {
                let g = self.eight(s0);
                [g, if transparent(1) { 0 } else { 255 }, 0, 0]
            }
            ColourType::GreyAlpha => [self.eight(s0), self.eight(s1), 0, 0],
            ColourType::Rgb => {
                let a = if transparent(3) { 0 } else { 255 };
                [self.eight(s0), self.eight(s1), self.eight(s2), a]
            }
            ColourType::Rgba => [self.eight(s0), self.eight(s1), self.eight(s2), self.eight(s3)],
        };
        for (o, v) in out.iter_mut().zip(px) {
            *o = v;
        }
    }

    /// Writes a pass's unfiltered `line` into `row`, the output row it belongs to: its pixels at
    /// `x0`, `x0 + dx`, ...
    // (On its own: within its one caller its loops over a palette's pixels take half an instruction a pixel more.)
    #[inline(never)]
    fn put(&self, line: &[u8], width: usize, pass: Pass, row: &mut [u8]) {
        // Non-zero by type, so neither the chunking nor the stepping can panic.
        let channels = NonZeroUsize::new(self.channels).unwrap_or(NonZeroUsize::MIN);
        let dx = NonZeroUsize::new(pass.dx).unwrap_or(NonZeroUsize::MIN);
        let targets = row.chunks_exact_mut(channels.get()).skip(pass.x0).step_by(dx.get());
        match (self.depth, self.colour) {
            (8, ColourType::Grey | ColourType::GreyAlpha | ColourType::Rgb | ColourType::Rgba)
                if self.key.is_none() && pass.dx == 1 =>
            {
                // Stored as output: copied.
                for (o, v) in row.iter_mut().zip(line) {
                    *o = *v;
                }
            }
            // Not interlaced: whole rows of fixed-size pixels, with no stepping.
            (8, ColourType::Indexed) if pass.dx == 1 && self.channels == 3 => {
                for (out, &index) in row.as_chunks_mut::<3>().0.iter_mut().zip(line) {
                    let [r, g, b, _] =
                        self.lut.get(usize::from(index)).copied().unwrap_or_default();
                    *out = [r, g, b];
                }
            }
            (8, ColourType::Indexed) if pass.dx == 1 && self.channels == 4 => {
                for (out, &index) in row.as_chunks_mut::<4>().0.iter_mut().zip(line) {
                    *out = self.lut.get(usize::from(index)).copied().unwrap_or_default();
                }
            }
            (8, ColourType::Indexed) => {
                for (out, &index) in targets.zip(line) {
                    let px = self.lut.get(usize::from(index)).copied().unwrap_or([0, 0, 0, 255]);
                    for (o, v) in out.iter_mut().zip(px) {
                        *o = v;
                    }
                }
            }
            (16, ColourType::Grey | ColourType::GreyAlpha | ColourType::Rgb | ColourType::Rgba)
                if self.key.is_none() && pass.dx == 1 =>
            {
                // No key to compare at 16 bits: each sample's high byte is its output (libpng's
                // png_set_strip_16), with no per-pixel work (16-bit grey was 3.4 times the png
                // crate's time without this, Cartouche's measurement).
                for (o, &[high, _]) in row.iter_mut().zip(line.as_chunks::<2>().0) {
                    *o = high;
                }
            }
            // Pixels of a size fixed at compile time: no chunking that could be asked for 0.
            (8, _) => match self.channels_stored() {
                1 => self.each::<1>(line, targets),
                2 => self.each::<2>(line, targets),
                3 => self.each::<3>(line, targets),
                _ => self.each::<4>(line, targets),
            },
            (16, _) => match self.channels_stored() {
                1 => self.each::<2>(line, targets),
                2 => self.each::<4>(line, targets),
                3 => self.each::<6>(line, targets),
                _ => self.each::<8>(line, targets),
            },
            (1 | 2 | 4, _) if pass.dx == 1 && self.packed_ready => {
                match (self.depth, self.channels) {
                    (4, 1) => self.packed_row::<2>(line, row),
                    (4, 3) => self.packed_row::<6>(line, row),
                    (4, 4) | (1, 1) => self.packed_row::<8>(line, row),
                    (2, 1) => self.packed_row::<4>(line, row),
                    (2, 3) => self.packed_row::<12>(line, row),
                    (2, 4) => self.packed_row::<16>(line, row),
                    (1, 3) => self.packed_row::<24>(line, row),
                    _ => self.packed_row::<32>(line, row),
                }
            }
            _ => {
                // 1, 2 or 4 bits, grey or indexed: the samples of each byte, high bits first.
                let shifts: &[u32] = match self.depth {
                    1 => &[7, 6, 5, 4, 3, 2, 1, 0],
                    2 => &[6, 4, 2, 0],
                    _ => &[4, 0],
                };
                let mask = u8::MAX.wrapping_shr(8u32.saturating_sub(u32::from(self.depth)));
                let values = line
                    .iter()
                    .flat_map(|&b| shifts.iter().map(move |&s| b.wrapping_shr(s) & mask));
                let pixels = targets.zip(values.take(width));
                match (self.colour, self.key) {
                    (ColourType::Indexed, _) => {
                        for (out, v) in pixels {
                            let px =
                                self.lut.get(usize::from(v)).copied().unwrap_or([0, 0, 0, 255]);
                            for (o, p) in out.iter_mut().zip(px) {
                                *o = p;
                            }
                        }
                    }
                    (ColourType::Grey, None) => {
                        for (out, v) in pixels {
                            if let Some(o) = out.first_mut() {
                                *o = self.eight(u16::from(v));
                            }
                        }
                    }
                    _ => {
                        for (out, v) in pixels {
                            self.pixel([u16::from(v), 0, 0, 0], out);
                        }
                    }
                }
            }
        }
    }

    /// Writes each stored pixel of `N` bytes (8-bit samples, or 16-bit ones when the depth is
    /// 16) to its target.
    fn each<'o, const N: usize>(&self, line: &[u8], targets: impl Iterator<Item = &'o mut [u8]>) {
        for (out, px) in targets.zip(line.as_chunks::<N>().0) {
            let mut s = [0u16; 4];
            if self.depth == 16 {
                for (slot, pair) in s.iter_mut().zip(px.as_chunks::<2>().0) {
                    *slot = u16::from_be_bytes(*pair);
                }
            } else {
                for (slot, &b) in s.iter_mut().zip(px) {
                    *slot = u16::from(b);
                }
            }
            self.pixel(s, out);
        }
    }

    /// Samples a stored pixel.
    fn channels_stored(&self) -> usize {
        expander_channels(self.colour)
    }
}

/// Samples a stored pixel of `colour` has.
fn expander_channels(colour: ColourType) -> usize {
    match colour {
        ColourType::Grey | ColourType::Indexed => 1,
        ColourType::GreyAlpha => 2,
        ColourType::Rgb => 3,
        ColourType::Rgba => 4,
    }
}

/// The image of `raw` (inflated, `available` bytes of it real, the rest zero) unfiltered inside
/// it by [`unfilter_in_place`], and the rows done: those never reached are zero.
fn in_place(
    mut raw: Vec<u8>,
    size: Size,
    channels: Channels,
    available: usize,
    complete: bool,
    sixteen: bool,
) -> Result<(Image, usize), Error> {
    let too_large = Error::TooLarge { width: size.width(), height: size.height() };
    let stride =
        usize::try_from(size.width()).map_err(|_e| too_large)?.saturating_mul(channels.count());
    let rows = usize::try_from(size.height()).map_err(|_e| too_large)?;
    let done = if sixteen {
        strip_in_place(&mut raw, stride, rows, available, channels.count())?
    } else {
        unfilter_in_place(&mut raw, stride, rows, available, channels.count())
    };
    raw.truncate(done.saturating_mul(stride));
    raw.resize(stride.saturating_mul(rows), 0);
    let raster = Raster::new(size, channels, raw).map_err(|_e| too_large)?;
    Ok((Image { raster, complete: complete && done == rows }, done))
}

/// Unfilters a non-interlaced image whose stored pixels are its output (8 bits a sample, no
/// palette, no key) inside `raw`, the inflated rows of `stride` bytes after each filter byte,
/// `available` of them real. Each row is unfiltered where it lies and moved down to
/// `y * stride`: the inflated data becomes the image, with no second image-sized buffer to
/// allocate, zero and fault in (about 19 ms of a 12 MP photo's decode, C6). The row above is
/// read where it was moved to, which is before the current row starts (`y * stride` is at most
/// `y * (stride + 1)`), so nothing not yet read is overwritten. Returns the rows done.
fn unfilter_in_place(
    raw: &mut [u8],
    stride: usize,
    rows: usize,
    available: usize,
    bpp: usize,
) -> usize {
    let filtered = stride.saturating_add(1);
    for y in 0..rows {
        let from = y.saturating_mul(filtered);
        let to = y.saturating_mul(stride);
        if from.saturating_add(filtered) > available {
            return y;
        }
        let Some((head, tail)) = raw.split_at_mut_checked(from) else { return y };
        let Some((&mut kind, line)) = tail.get_mut(..filtered).and_then(<[u8]>::split_first_mut)
        else {
            return y;
        };
        let up = match y.checked_sub(1) {
            Some(above) => head.get(above.saturating_mul(stride)..to).unwrap_or_default(),
            None => &[],
        };
        let ok = if up.is_empty() {
            unfilter_first(kind, line, bpp)
        } else {
            unfilter(kind, up, line, bpp)
        };
        if !ok {
            return y;
        }
        move_down(raw, from.saturating_add(1), to, stride);
    }
    rows
}

/// [`unfilter_in_place`] for 16-bit samples, each written as its high byte (libpng's
/// `png_set_strip_16`): `stride` output bytes a row, from `2 * stride` stored. The row above is
/// read where it was inflated, which no output row reaches but the first's (output row `y` ends
/// at `(y + 1) * stride`, and stored row `y` starts at `y * (2 * stride + 1) + 1`, no earlier
/// from the second row on). So the first row is unfiltered from a copy. No second image-sized
/// buffer: a 16-bit grey photo's page faults were twice the png crate's (Cartouche, 2026-12-21).
fn strip_in_place(
    raw: &mut [u8],
    stride: usize,
    rows: usize,
    available: usize,
    channels: usize,
) -> Result<usize, Error> {
    let stored = stride.saturating_mul(2);
    let filtered = stored.saturating_add(1);
    let bpp = channels.saturating_mul(2);
    // The first row, unfiltered, kept as the second's row above.
    let mut first = Vec::new();
    first.try_reserve_exact(stored).map_err(|_e| Error::OutOfMemory)?;
    for y in 0..rows {
        let from = y.saturating_mul(filtered);
        let to = y.saturating_mul(stride);
        if from.saturating_add(filtered) > available {
            return Ok(y);
        }
        let Some((head, tail)) = raw.split_at_mut_checked(from) else { return Ok(y) };
        let Some((&mut kind, line)) = tail.get_mut(..filtered).and_then(<[u8]>::split_first_mut)
        else {
            return Ok(y);
        };
        let ok = match y {
            0 => unfilter_first(kind, line, bpp),
            1 => unfilter(kind, &first, line, bpp),
            _ => {
                let above = from.saturating_sub(filtered).saturating_add(1);
                let up = head.get(above..from).unwrap_or_default();
                unfilter(kind, up, line, bpp)
            }
        };
        if !ok {
            return Ok(y);
        }
        let high = |samples: &[u8], out: &mut [u8]| {
            for (o, &[h, _]) in out.iter_mut().zip(samples.as_chunks::<2>().0) {
                *o = h;
            }
        };
        if y == 0 {
            first.extend_from_slice(line);
            let out = raw.get_mut(..stride).unwrap_or_default();
            high(&first, out);
        } else if let Some(out) = head.get_mut(to..to.saturating_add(stride)) {
            high(line, out);
        }
    }
    Ok(rows)
}

/// Copies `from` into `to`, one length wherever it is called, without `copy_from_slice`'s panic for
/// lengths that differ.
#[inline]
fn copy_bytes(to: &mut [u8], from: &[u8]) {
    for (t, f) in to.iter_mut().zip(from) {
        *t = *f;
    }
}

/// Moves the `len` bytes at `from` down to `to` (below `from`), the two possibly overlapping:
/// in pieces as long as the gap between them, so each piece's source lies past its destination
/// and no piece overwrites bytes not yet moved. No step can panic (`copy_within` could).
fn move_down(raw: &mut [u8], from: usize, to: usize, len: usize) {
    let gap = from.saturating_sub(to);
    if gap == 0 {
        return;
    }
    let mut done = 0usize;
    while done < len {
        let n = gap.min(len.saturating_sub(done));
        let source = from.saturating_add(done);
        let Some((head, tail)) = raw.split_at_mut_checked(source) else { return };
        let target = to.saturating_add(done);
        let (Some(t), Some(s)) = (head.get_mut(target..target.saturating_add(n)), tail.get(..n))
        else {
            return;
        };
        copy_bytes(t, s);
        done = done.saturating_add(n);
    }
}

/// [`unfilter`] for an image's first row, whose row above is zeros: Up is none, Average halves
/// the left pixel, Paeth takes the left pixel. Saves a zeroed row the width of the image.
fn unfilter_first(kind: u8, line: &mut [u8], bpp: usize) -> bool {
    match kind {
        2 => true,
        3 | 4 => {
            for i in bpp..line.len() {
                let left = line.get(i.wrapping_sub(bpp)).copied().unwrap_or(0);
                let add = if kind == 3 { left >> 1 } else { left };
                if let Some(b) = line.get_mut(i) {
                    *b = b.wrapping_add(add);
                }
            }
            true
        }
        _ => unfilter(kind, &[], line, bpp),
    }
}

/// A zeroed buffer of `len` bytes, failing instead of aborting when memory is short.
fn zeroed(len: usize) -> Result<Vec<u8>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    v.resize(len, 0);
    Ok(v)
}

/// What is stored of an image, inflated, and how it lies.
struct Stored {
    /// As long as it should be; what there is no data for is zero.
    raw: Vec<u8>,
    /// How much of it there is data for.
    available: usize,
    complete: bool,
    passes: Vec<Pass>,
    size: Size,
    channels: Channels,
    /// Samples of the whole image.
    out_len: usize,
}

/// Inflates `data` (the zlib stream of an image of `size`, in parts), paying first for all that is to be done with
/// it, the image's samples being of so many bytes.
fn stored(
    p: &Parsed,
    data: &[&[u8]],
    (width, height): (u32, u32),
    (damaged, sample): (bool, u64),
    meter: &mut Meter,
) -> Result<Stored, Error> {
    let too_large = Error::TooLarge { width, height };
    let header = p.header;
    let channels = output_channels(header.colour, p.info.transparency);
    let passes = passes(header, width, height)?;
    let mut raw_len = 0u64;
    for pass in &passes {
        let stride = row_bytes(header, pass.width).ok_or(too_large)?.saturating_add(1);
        raw_len = raw_len.saturating_add(stride.saturating_mul(u64::from(pass.height)));
    }
    let size = Size::new(width, height).ok_or(Error::Corrupt("an image of no pixels"))?;
    let out_len = size.pixels().saturating_mul(u64::try_from(channels.count()).unwrap_or(4));
    let compressed = data
        .iter()
        .fold(0u64, |sum, part| sum.saturating_add(u64::try_from(part.len()).unwrap_or(u64::MAX)));
    // All of it paid for before any of it is done (the deflate blocks as they are read).
    meter.inflate(compressed, raw_len)?;
    meter.spend(
        raw_len
            .saturating_mul(UNFILTER_WORK)
            .saturating_add(out_len.saturating_mul(SAMPLE_WORK).saturating_mul(sample))
            .saturating_add(size.pixels().saturating_mul(PIXEL_WORK))
            .saturating_add(FRAME_WORK),
    )?;
    let raw_len = usize::try_from(raw_len).map_err(|_e| too_large)?;
    let out_len = usize::try_from(out_len).map_err(|_e| too_large)?;

    // The image-data chunks as they lie in the file: inflated across them, not joined first.
    let decoded = meter.zlib(data, raw_len, true)?;
    let mut raw = decoded.data;
    // Rows wholly inside the inflated data are decoded; past them, nothing.
    let available = raw.len();
    let complete = available == raw_len && !damaged && !p.doubtful;
    raw.try_reserve_exact(raw_len.saturating_sub(available)).map_err(|_e| Error::OutOfMemory)?;
    raw.resize(raw_len, 0);
    Ok(Stored { raw, available, complete, passes, size, channels, out_len })
}

/// Decodes `data` (the zlib stream of an image of `size`, in parts), paying for it first: the
/// image, and how many rows of it (of every pass) decoded.
pub(crate) fn decode(
    p: &Parsed,
    data: &[&[u8]],
    size: (u32, u32),
    damaged: bool,
    meter: &mut Meter,
) -> Result<(Image, usize), Error> {
    let too_large = Error::TooLarge { width: size.0, height: size.1 };
    let header = p.header;
    let Stored { mut raw, available, complete, passes, size, channels, out_len } =
        stored(p, data, size, (damaged, 1), meter)?;
    if !header.interlaced
        && matches!(header.depth, 8 | 16)
        && p.key.is_none()
        && header.colour != ColourType::Indexed
        && channels.count() == expander_channels(header.colour)
    {
        return in_place(raw, size, channels, available, complete, header.depth == 16);
    }
    // An interlaced image's passes write all over it, so it starts zeroed. Otherwise rows come in
    // order: the output grows a row at a time, zeroed in cache just before the row is written,
    // not in a separate pass over the whole image.
    let mut out = if header.interlaced {
        zeroed(out_len)?
    } else {
        let mut out = Vec::new();
        out.try_reserve_exact(out_len).map_err(|_e| Error::OutOfMemory)?;
        out
    };
    let expander = Expander::new(p, channels);
    let out_stride = out_stride(size, channels);
    let (whole, done) = rows(header, &passes, (&mut raw, available), |line, pass, y| {
        let start = y.saturating_mul(out_stride);
        let end = start.saturating_add(out_stride);
        if out.len() < end {
            out.resize(end, 0);
        }
        if let Some(target) = out.get_mut(start..end) {
            let width = usize::try_from(pass.width).unwrap_or(usize::MAX);
            expander.put(line, width, pass, target);
        }
    })?;
    let complete = complete && whole;
    // Rows never reached are zero.
    out.resize(out_len, 0);
    let raster = Raster::new(size, channels, out).map_err(|_e| too_large)?;
    Ok((Image { raster, complete }, done))
}

/// How many samples a row of the image has.
fn out_stride(size: Size, channels: Channels) -> usize {
    usize::try_from(size.width()).unwrap_or(usize::MAX).saturating_mul(channels.count())
}

/// Takes the filters off each row there is data for, of every pass, and gives it with its pass and the row of the
/// image that it belongs to. Whether that were all rows, and how many.
fn rows(
    header: Header,
    passes: &[Pass],
    (raw, available): (&mut [u8], usize),
    mut put: impl FnMut(&[u8], Pass, usize),
) -> Result<(bool, usize), Error> {
    let too_large = Error::TooLarge { width: header.width, height: header.height };
    let mut complete = true;
    let bpp = usize::from(header.pixel_bits().div_ceil(8)).max(1);
    let widest = passes.iter().map(|pass| pass.width).max().unwrap_or(0);
    let widest_row = row_bytes(header, widest).ok_or(too_large)?;
    let zeros = zeroed(usize::try_from(widest_row).map_err(|_e| too_large)?)?;

    let mut rest = raw;
    let mut consumed = 0usize;
    let mut done = 0usize;
    'passes: for &pass in passes {
        let stride = usize::try_from(row_bytes(header, pass.width).ok_or(too_large)?)
            .map_err(|_e| too_large)?;
        let mut up: &[u8] = zeros.get(..stride).unwrap_or_default();
        let mut y = pass.y0;
        for _ in 0..pass.height {
            let Some((row, tail)) =
                std::mem::take(&mut rest).split_at_mut_checked(stride.saturating_add(1))
            else {
                complete = false;
                break 'passes;
            };
            rest = tail;
            consumed = consumed.saturating_add(row.len());
            if consumed > available {
                complete = false;
                break 'passes;
            }
            let Some((&mut kind, line)) = row.split_first_mut() else { break 'passes };
            if !unfilter(kind, up, line, bpp) {
                complete = false;
                break 'passes;
            }
            put(line, pass, y);
            up = line;
            done = done.saturating_add(1);
            y = y.saturating_add(pass.dy);
        }
    }
    Ok((complete, done))
}

/// [`decode`], of 16 bits stored, with samples as they are.
pub(crate) fn decode_deep(
    p: &Parsed,
    data: &[&[u8]],
    size: (u32, u32),
    damaged: bool,
    meter: &mut Meter,
) -> Result<(DeepImage, usize), Error> {
    let too_large = Error::TooLarge { width: size.0, height: size.1 };
    let header = p.header;
    let Stored { mut raw, available, complete, passes, size, channels, out_len } =
        stored(p, data, size, (damaged, 2), meter)?;
    let mut out = Vec::new();
    out.try_reserve_exact(out_len).map_err(|_e| Error::OutOfMemory)?;
    out.resize(out_len, 0u16);
    let out_stride = out_stride(size, channels);
    let samples = expander_channels(header.colour).max(1);
    let (whole, done) = rows(header, &passes, (&mut raw, available), |line, pass, y| {
        let start = y.saturating_mul(out_stride);
        let Some(row) = out.get_mut(start..start.saturating_add(out_stride)) else { return };
        let targets = row.chunks_exact_mut(channels.count().max(1));
        let targets = targets.skip(pass.x0).step_by(pass.dx.max(1));
        for (to, own) in targets.zip(line.as_chunks::<2>().0.chunks_exact(samples)) {
            for (to, pair) in to.iter_mut().zip(own) {
                *to = u16::from_be_bytes(*pair);
            }
            if let Some(key) = p.key
                && let Some((alpha, colours)) = to.split_last_mut()
            {
                *alpha = if colours.iter().zip(key).all(|(own, key)| *own == key) {
                    0
                } else {
                    u16::MAX
                };
            }
        }
    })?;
    let deep = Deep::new(size, channels, out).map_err(|_e| too_large)?;
    Ok((DeepImage { deep, complete: complete && whole }, done))
}
