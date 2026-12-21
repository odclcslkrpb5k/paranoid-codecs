//! From component planes to a raster (docs/plan.md §4.2): each plane upsampled to the output
//! size, then the components interleaved, converted to RGB or CMYK if asked.
//!
//! Upsampling and colour conversion are libjpeg-turbo's, computed the same way, so that our
//! output equals `djpeg`'s: the "fancy" triangle filters (jdsample.c: h2v1, h1v2, h2v2) where
//! libjpeg-turbo uses them, replication elsewhere; YCbCr to RGB through the fixed-point tables
//! of jdcolor.c.

use crate::decoder::{Decoded, Plane, ceil_u64};
use crate::{ColorSpace, Error, Image, Scale, Transform, push, repeated};
use paranoid_pixels::{Channels, Raster, Size};
use std::sync::atomic::{AtomicBool, Ordering};

/// How a plane becomes output rows: libjpeg-turbo's choice (jdsample.c, `jinit_upsampler`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Method {
    Full,
    H2V1Fancy,
    H1V2Fancy,
    H2V2Fancy,
    /// Each sample repeated `h` times across and `v` times down.
    Replicate {
        h: usize,
        v: usize,
    },
}

/// Output rows from the planes: upsampling and colour conversion, row by row, each row
/// depending only on the planes (read-only), so bands of rows are independent.
struct Fill<'s, 'p> {
    sources: &'s [Source<'p>],
    space: Option<ColorSpace>,
    components: usize,
    width: usize,
    ycc: &'s Ycc,
}

impl Fill<'_, '_> {
    /// Output rows from `first`, as many as whole rows fit in `samples`.
    fn rows(&self, first: usize, samples: &mut [u8]) -> Result<(), Error> {
        let (components, width, ycc) = (self.components, self.width, self.ycc);
        // A row of samples for each component (at most 4), and a row of sums.
        let mut rows = [const { Vec::new() }; 4];
        for row in rows.iter_mut().take(components) {
            *row = repeated(width.saturating_add(1), 0u8)?;
        }
        let mut scratch = Vec::new();
        scratch.try_reserve_exact(width).map_err(|_e| Error::OutOfMemory)?;
        let row_len = width.saturating_mul(components).max(1);
        // Counted by hand: an open range carries an overflow panic.
        let mut y = first;
        for out in samples.chunks_exact_mut(row_len) {
            let mut views: [&[u8]; 4] = [&[]; 4];
            for ((src, buf), view) in self.sources.iter().zip(rows.iter_mut()).zip(views.iter_mut())
            {
                *view = upsampled(src, y, buf, &mut scratch);
            }
            match (self.space, views.get(..components).unwrap_or_default()) {
                (Some(ColorSpace::YCbCr), &[r0, r1, r2]) => {
                    ycc_row(r0, r1, r2, out.as_chunks_mut::<3>().0);
                }
                (Some(ColorSpace::Ycck), &[r0, r1, r2, r3]) => {
                    // jdcolor.c `ycck_cmyk_convert`: CMY = 255 - RGB, K as stored.
                    let pixels = r0.iter().zip(r1).zip(r2).zip(r3);
                    for (px, (((&l, &cb), &cr), &k)) in
                        out.as_chunks_mut::<4>().0.iter_mut().zip(pixels)
                    {
                        let [r, g, b] = ycc.rgb(l, cb, cr);
                        *px = [!r, !g, !b, k];
                    }
                }
                (_, &[r0]) => {
                    for (px, &v) in out.iter_mut().zip(r0) {
                        *px = v;
                    }
                }
                (_, all) => {
                    for (c, row) in (0..components).zip(all) {
                        for (px, &v) in
                            out.iter_mut().skip(c).step_by(components.max(1)).zip(row.iter())
                        {
                            *px = v;
                        }
                    }
                }
            }
            y = y.saturating_add(1);
        }
        Ok(())
    }
}

/// A plane, sized and ready to upsample.
struct Source<'a> {
    plane: &'a Plane,
    /// The samples that hold image data across and down (`downsampled_width` and `_height`).
    width: usize,
    height: usize,
    method: Method,
}

impl<'a> Source<'a> {
    /// Input row `y`, clamped to the rows that hold data (libjpeg's context rows repeat the
    /// first and last).
    fn row(&self, y: usize) -> &'a [u8] {
        let y = y.min(self.height.saturating_sub(1));
        let start = y.saturating_mul(self.plane.stride);
        self.plane.samples.get(start..start.saturating_add(self.width)).unwrap_or_default()
    }
}

fn method(decoded: &Decoded, plane: &Plane, width: usize, fancy: bool) -> Result<Method, Error> {
    // libjpeg's row groups: input h·size/min samples become max_h output samples.
    let h_in = plane.h.saturating_mul(plane.block_size).checked_div(decoded.min_size).unwrap_or(0);
    let v_in = plane.v.saturating_mul(plane.block_size).checked_div(decoded.min_size).unwrap_or(0);
    let (h_out, v_out) = (decoded.max_h, decoded.max_v);
    let double = |i: usize| i.saturating_mul(2);
    Ok(if h_in == h_out && v_in == v_out {
        Method::Full
    } else if double(h_in) == h_out && v_in == v_out {
        if fancy && width > 2 { Method::H2V1Fancy } else { Method::Replicate { h: 2, v: 1 } }
    } else if h_in == h_out && double(v_in) == v_out && fancy {
        Method::H1V2Fancy
    } else if double(h_in) == h_out && double(v_in) == v_out {
        if fancy && width > 2 { Method::H2V2Fancy } else { Method::Replicate { h: 2, v: 2 } }
    } else if h_in > 0 && v_in > 0 && h_out.is_multiple_of(h_in) && v_out.is_multiple_of(v_in) {
        Method::Replicate {
            h: h_out.checked_div(h_in).unwrap_or(1),
            v: v_out.checked_div(v_in).unwrap_or(1),
        }
    } else {
        return Err(Error::Unsupported("fractional sampling factors"));
    })
}

/// Output row `y` of `src`: the plane's own row where it is full size, else upsampled into
/// `buf`.
fn upsampled<'a>(
    src: &Source<'a>,
    y: usize,
    buf: &'a mut [u8],
    scratch: &mut Vec<u32>,
) -> &'a [u8] {
    if src.method == Method::Full {
        return src.row(y);
    }
    upsample(src, y, buf, scratch);
    buf
}

/// Output row `y` of `src`, upsampled into `out`.
fn upsample(src: &Source<'_>, y: usize, out: &mut [u8], scratch: &mut Vec<u32>) {
    match src.method {
        Method::Full => copy_row(src.row(y), out),
        Method::H2V1Fancy => h2v1(src.row(y), out),
        Method::H1V2Fancy => {
            let (row, bias) = if y.is_multiple_of(2) { (y / 2, 1) } else { (y / 2, 2) };
            let near =
                if y.is_multiple_of(2) { row.saturating_sub(1) } else { row.saturating_add(1) };
            v_fancy(src.row(row), src.row(near), bias, out);
        }
        Method::H2V2Fancy => {
            let row = y / 2;
            let near =
                if y.is_multiple_of(2) { row.saturating_sub(1) } else { row.saturating_add(1) };
            h2v2(src.row(row), src.row(near), out, scratch);
        }
        Method::Replicate { h, v } => {
            let input = src.row(y.checked_div(v).unwrap_or(0));
            for (x, slot) in (0..out.len()).zip(out.iter_mut()) {
                *slot = input.get(x.checked_div(h).unwrap_or(0)).copied().unwrap_or(0);
            }
        }
    }
}

fn copy_row(input: &[u8], out: &mut [u8]) {
    for (slot, &v) in out.iter_mut().zip(input) {
        *slot = v;
    }
}

fn u(v: u8) -> u32 {
    u32::from(v)
}

/// A filter's result as a sample. The filters' results never exceed 255 (weighted averages of
/// samples, rounded down within range); the mask makes that plain to the compiler, so no
/// saturating check is left.
fn byte(v: u32) -> u8 {
    u8::try_from(v & 0xFF).unwrap_or(u8::MAX)
}

/// `(a × m + b + bias) >> shift`: the filters' one formula, on sums of 8-bit samples that
/// cannot overflow (wrapping arithmetic, so the build keeps no overflow check either).
fn blend(a: u32, m: u32, b: u32, bias: u32, shift: u32) -> u32 {
    a.wrapping_mul(m).wrapping_add(b).wrapping_add(bias) >> shift
}

/// The three overlapping windows of `v`'s interior: values 0..n-2, 1..n-1 and 2..n (each n - 2
/// long), for the middle samples of a horizontal filter.
fn interior<T>(v: &[T]) -> (&[T], &[T], &[T]) {
    let n = v.len();
    let part = |a: usize, b: usize| v.get(a..b).unwrap_or_default();
    (part(0, n.saturating_sub(2)), part(1, n.saturating_sub(1)), part(2, n))
}

/// jdsample.c `h2v1_fancy_upsample`: each input sample becomes two, ¾ itself and ¼ its
/// neighbour, rounded alternately down and up. The middle samples run as one plain loop over
/// three offset slices, which the compiler vectorises; the two ends are as libjpeg writes them.
fn h2v1(input: &[u8], out: &mut [u8]) {
    let pairs = out.as_chunks_mut::<2>().0;
    let n = input.len();
    match input {
        [] => return,
        [v] => {
            if let Some(p) = pairs.first_mut() {
                *p = [*v, *v];
            }
            return;
        }
        [a, b, ..] => {
            if let Some(p) = pairs.first_mut() {
                *p = [*a, byte(blend(u(*a), 3, u(*b), 2, 2))];
            }
        }
    }
    let (left, here, right) = interior(input);
    let mid = pairs.get_mut(1..n.saturating_sub(1)).unwrap_or_default();
    for (p, ((&l, &h), &r)) in mid.iter_mut().zip(left.iter().zip(here).zip(right)) {
        *p = [byte(blend(u(h), 3, u(l), 1, 2)), byte(blend(u(h), 3, u(r), 2, 2))];
    }
    if let ([.., l, h], Some(p)) = (input, pairs.get_mut(n.saturating_sub(1))) {
        *p = [byte(blend(u(*h), 3, u(*l), 1, 2)), *h];
    }
}

/// jdsample.c `h1v2_fancy_upsample`: ¾ the nearer row and ¼ the farther, with libjpeg's
/// alternating rounding bias (1 above, 2 below).
fn v_fancy(row: &[u8], near: &[u8], bias: u32, out: &mut [u8]) {
    for ((slot, &a), &b) in out.iter_mut().zip(row).zip(near) {
        *slot = byte(blend(u(a), 3, u(b), bias, 2));
    }
}

/// jdsample.c `h2v2_fancy_upsample`: the vertical ¾/¼ blend first (column sums ×4), then the
/// horizontal one, with libjpeg's rounding (8 and 7, out of 16); the middle as one plain loop.
fn h2v2(row: &[u8], near: &[u8], out: &mut [u8], sums: &mut Vec<u32>) {
    sums.clear();
    sums.extend(row.iter().zip(near).map(|(&a, &b)| blend(u(a), 3, u(b), 0, 0)));
    let pairs = out.as_chunks_mut::<2>().0;
    let n = sums.len();
    match sums.as_slice() {
        [] => return,
        [t] => {
            if let Some(p) = pairs.first_mut() {
                *p = [byte(blend(*t, 4, 0, 8, 4)), byte(blend(*t, 4, 0, 7, 4))];
            }
            return;
        }
        [t, nx, ..] => {
            if let Some(p) = pairs.first_mut() {
                *p = [byte(blend(*t, 4, 0, 8, 4)), byte(blend(*t, 3, *nx, 7, 4))];
            }
        }
    }
    let (left, here, right) = interior(sums);
    let mid = pairs.get_mut(1..n.saturating_sub(1)).unwrap_or_default();
    for (p, ((&l, &t), &r)) in mid.iter_mut().zip(left.iter().zip(here).zip(right)) {
        *p = [byte(blend(t, 3, l, 8, 4)), byte(blend(t, 3, r, 7, 4))];
    }
    if let ([.., l, t], Some(p)) = (sums.as_slice(), pairs.get_mut(n.saturating_sub(1))) {
        *p = [byte(blend(*t, 3, *l, 8, 4)), byte(blend(*t, 4, 0, 7, 4))];
    }
}

/// jdmaster.c's sample range limit: `v` clamped to 0..=255, for `v` within -256..768 (a sample
/// plus a colour term, -179..434, always is), as a table built when compiling.
#[inline]
fn sample_limit(v: i32) -> u8 {
    #[expect(
        clippy::indexing_slicing,
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        clippy::cast_sign_loss,
        reason = "a const table: i < 1024, values 0..=255"
    )]
    static LIMIT: [u8; 1024] = {
        let mut t = [0u8; 1024];
        let mut i = 0;
        while i < 1024 {
            let v = i as i32 - 256;
            t[i] = if v < 0 {
                0
            } else if v > 255 {
                255
            } else {
                v as u8
            };
            i += 1;
        }
        t
    };
    let i = usize::try_from(v.wrapping_add(256) & 1023).unwrap_or(0);
    LIMIT.get(i).copied().unwrap_or(0)
}

/// A row of YCbCr to RGB, as jdcolor.c's tables compute it, but by their formulas inline (each
/// table entry is `(FIX(k) × (c - 128) + ½) >> 16`, the same integers), so the loop is plain
/// arithmetic the compiler can vectorise; clamped to 0..=255 as the range limit does.
fn ycc_row(y: &[u8], cb: &[u8], cr: &[u8], out: &mut [[u8; 3]]) {
    let clamp = |v: i32| u8::try_from(v.clamp(0, 255)).unwrap_or(0);
    for (px, ((&l, &b), &r)) in out.iter_mut().zip(y.iter().zip(cb).zip(cr)) {
        let (l, b, r) =
            (i32::from(l), i32::from(b).wrapping_sub(128), i32::from(r).wrapping_sub(128));
        let red = FIX_1_40200.wrapping_mul(r).wrapping_add(ONE_HALF) >> SCALEBITS;
        let blue = FIX_1_77200.wrapping_mul(b).wrapping_add(ONE_HALF) >> SCALEBITS;
        let green = FIX_0_34414
            .wrapping_neg()
            .wrapping_mul(b)
            .wrapping_add(ONE_HALF)
            .wrapping_add(FIX_0_71414.wrapping_neg().wrapping_mul(r))
            >> SCALEBITS;
        *px =
            [clamp(l.wrapping_add(red)), clamp(l.wrapping_add(green)), clamp(l.wrapping_add(blue))];
    }
}

/// jdcolor.c's tables for YCbCr to RGB (`build_ycc_rgb_table`), in 16-bit fixed point:
/// R = Y + 1.402 Cr', G = Y - 0.34414 Cb' - 0.71414 Cr', B = Y + 1.772 Cb', Cb' = Cb - 128.
struct Ycc {
    cr_r: [i32; 256],
    cb_b: [i32; 256],
    cr_g: [i32; 256],
    cb_g: [i32; 256],
}

/// jdcolor.c's SCALEBITS, and FIX(x) = round(x × 2^16).
const SCALEBITS: u32 = 16;
const ONE_HALF: i32 = 1 << (SCALEBITS - 1);
const FIX_1_40200: i32 = 91881;
const FIX_1_77200: i32 = 116_130;
const FIX_0_71414: i32 = 46802;
const FIX_0_34414: i32 = 22554;

impl Ycc {
    fn new() -> Self {
        let mut t = Self { cr_r: [0; 256], cb_b: [0; 256], cr_g: [0; 256], cb_g: [0; 256] };
        for (i, x) in (0usize..256).zip(-128i32..128) {
            let set = |table: &mut [i32; 256], v: i32| {
                if let Some(slot) = table.get_mut(i) {
                    *slot = v;
                }
            };
            // x is -128..=127 and the multipliers below 2^17: the products are within ±2^24.
            set(&mut t.cr_r, FIX_1_40200.wrapping_mul(x).wrapping_add(ONE_HALF) >> SCALEBITS);
            set(&mut t.cb_b, FIX_1_77200.wrapping_mul(x).wrapping_add(ONE_HALF) >> SCALEBITS);
            set(&mut t.cr_g, FIX_0_71414.wrapping_neg().wrapping_mul(x));
            set(&mut t.cb_g, FIX_0_34414.wrapping_neg().wrapping_mul(x).wrapping_add(ONE_HALF));
        }
        t
    }

    /// One pixel to RGB, clamped as libjpeg's range limit does (its table: one load).
    fn rgb(&self, y: u8, cb: u8, cr: u8) -> [u8; 3] {
        let at = |t: &[i32; 256], i: u8| t.get(usize::from(i)).copied().unwrap_or(0);
        let y = i32::from(y);
        let clamp = sample_limit;
        [
            clamp(y.wrapping_add(at(&self.cr_r, cr))),
            clamp(y.wrapping_add(at(&self.cb_g, cb).wrapping_add(at(&self.cr_g, cr)) >> SCALEBITS)),
            clamp(y.wrapping_add(at(&self.cb_b, cb))),
        ]
    }
}

/// The planes of `decoded`, upsampled to the output size and interleaved, converted as
/// `transform` and `invert` say.
pub(crate) fn assemble(
    decoded: &mut Decoded,
    scale: Scale,
    transform: Transform,
    invert: bool,
    threads: usize,
) -> Result<Image, Error> {
    let output = decoded.output.take();
    let decoded = &*decoded;
    let info = &decoded.info;
    let eighths = u64::try_from(scale.eighths()).unwrap_or(8);
    let side = |n: u32| u64::from(n).saturating_mul(eighths).div_ceil(8);
    let (out_w, out_h) = (side(info.width), side(info.height));
    let out_size = Size::new(u32::try_from(out_w).unwrap_or(0), u32::try_from(out_h).unwrap_or(0))
        .ok_or(Error::Corrupt("an empty image"))?;
    let (width, height) =
        (usize::try_from(out_w).unwrap_or(0), usize::try_from(out_h).unwrap_or(0));
    // libjpeg-turbo uses the fancy filters only above 1/8 scale.
    let fancy = decoded.min_size > 1;
    let (iw, ih) = (u64::from(info.width), u64::from(info.height));
    let (max_h, max_v) =
        (u64::try_from(decoded.max_h).unwrap_or(1), u64::try_from(decoded.max_v).unwrap_or(1));
    let mut sources = Vec::new();
    for plane in &decoded.planes {
        // jdmaster.c: downsampled_width = ceil(width × h × size / (max_h × 8)).
        let block = u64::try_from(plane.block_size).unwrap_or(8);
        let h = u64::try_from(plane.h).unwrap_or(1);
        let v = u64::try_from(plane.v).unwrap_or(1);
        let dw = ceil_u64(iw.saturating_mul(h).saturating_mul(block), max_h.saturating_mul(8));
        let dh = ceil_u64(ih.saturating_mul(v).saturating_mul(block), max_v.saturating_mul(8));
        let (dw, dh) = (usize::try_from(dw).unwrap_or(0), usize::try_from(dh).unwrap_or(0));
        let method = method(decoded, plane, dw, fancy)?;
        push(&mut sources, Source { plane, width: dw.min(plane.stride), height: dh, method })?;
    }
    let components = sources.len();
    let space = match (transform, components) {
        (Transform::None, _) | (_, 1 | 2) => None,
        (Transform::Auto, _) => Some(info.color_space()),
        (Transform::Force, 3) => Some(ColorSpace::YCbCr),
        (Transform::Force, _) => Some(ColorSpace::Ycck),
    };
    let ycc = Ycc::new();
    let channels = Channels::new(u8::try_from(components).unwrap_or(4), false)
        .ok_or(Error::Unsupported("other than 1 to 4 components"))?;
    let too_large = Error::TooLarge { width: info.width, height: info.height };
    let len = paranoid_pixels::sample_len(out_size, channels).map_err(|_e| too_large)?;
    let ready = output.filter(|ready| ready.len() == len);
    let mut samples = match ready {
        Some(ready) => ready,
        None => repeated(len, 0u8)?,
    };
    let row_len = width.saturating_mul(components).max(1);
    let fill = Fill { sources: &sources, space, components, width, ycc: &ycc };
    let band_rows = height.div_ceil(threads.max(1)).max(1);
    // Set by a band that could not have its row buffers; read once every band is done.
    let short = AtomicBool::new(false);
    crate::bands(&mut samples, band_rows.saturating_mul(row_len), |index, out| {
        if fill.rows(index.saturating_mul(band_rows), out).is_err() {
            short.store(true, Ordering::Relaxed);
        }
    });
    if short.into_inner() {
        return Err(Error::OutOfMemory);
    }
    if invert && components == 4 {
        for s in &mut samples {
            *s = !*s;
        }
    }
    let raster = Raster::new(out_size, channels, samples).map_err(|_e| Error::Corrupt("raster"))?;
    let color_space = match (space, components) {
        (Some(ColorSpace::YCbCr), 3) => ColorSpace::Rgb,
        (Some(ColorSpace::Ycck), 4) => ColorSpace::Cmyk,
        _ => info.color_space(),
    };
    Ok(Image { raster, color_space, complete: decoded.complete })
}
