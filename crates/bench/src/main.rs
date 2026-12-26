//! The speed comparison's harness (docs/plan.md §7). `tools/speed` runs it under callgrind, one
//! decode a process, so the instruction count is the decode's (plus a constant start-up).
//!
//! ```text
//! paranoid-codecs-bench decode <ours|jdec> <eighths: 1|2|4|8> FILE   one decode; prints a summary
//! paranoid-codecs-bench synthetic WIDTH HEIGHT SEED                 a PPM on stdout
//! paranoid-codecs-bench sampling FILE                               "2x2,1x1,1x1" and the like
//! paranoid-codecs-bench png <ours|crate> FILE                       one PNG decode (EXPAND, STRIP_16)
//! paranoid-codecs-bench gif <ours|crate> FILE                       every GIF frame, as RGBA
//! paranoid-codecs-bench png-fixture KIND W H SEED                   a PNG on stdout (KIND: rgb,
//!     rgba, grey, grey16, palette, screenshot, screenshot-palette, screenshot-palette4)
//! paranoid-codecs-bench gif-fixture KIND W H SEED                   a GIF on stdout
//! paranoid-codecs-bench png-from-pnm FILE [rgba|grey16|avg]         a binary PPM or PGM as a PNG
//!     (`rgba`: a PPM as RGBA, every pixel opaque; `grey16`: a PGM at 16 bits, each byte doubled;
//!     `avg`: every row Avg-filtered, as ImageMagick writes some photos)
//! ```
//!
//! For PNG and GIF, `crate` is the png 0.18.1 or gif 0.14.2 crate, as Cartouche calls it today;
//! their encoders write the fixtures (png's default `Balanced` compression and adaptive filters,
//! as a photo or screenshot tool would leave them). `png-from-pnm` writes a real photograph the
//! same way: an encoder's adaptive filters choose mostly Paeth on one, which the synthetic photos
//! do not show.
//!
//! `jdec` is jpeg-decoder 0.3.2 with default features off and `platform_independent` on (its
//! scalar build, no `unsafe` SIMD: docs/plan.md §7); asked for the
//! same output size, it picks the same DCT scale. Both produce interleaved RGB (or grey).
#![expect(
    clippy::disallowed_methods,
    clippy::print_stderr,
    reason = "a command-line harness: it reads the file it is given and prints its result"
)]
#![expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::chunks_exact_to_as_chunks,
    clippy::items_after_statements,
    reason = "fixture generation in a harness (never shipped): synthetic pixels, where a mistake is a wrong fixture, not a hazard"
)]

use std::io::Write as _;
use std::process::ExitCode;

/// A summary of decoded samples: size and a checksum, so neither decode can be optimised away
/// and both can be compared.
fn summary(width: u32, height: u32, samples: &[u8]) -> String {
    let sum = samples.iter().fold(0u64, |acc, &s| acc.wrapping_mul(31).wrapping_add(u64::from(s)));
    format!("{width}x{height} {} bytes, checksum {sum:016x}", samples.len())
}

fn decode(decoder: &str, eighths: u32, data: &[u8]) -> Result<String, String> {
    let scale = match eighths {
        1 => paranoid_jpeg::Scale::Eighth,
        2 => paranoid_jpeg::Scale::Quarter,
        4 => paranoid_jpeg::Scale::Half,
        8 => paranoid_jpeg::Scale::Full,
        _ => return Err(format!("no scale of {eighths}/8")),
    };
    match decoder {
        "ours" => {
            let limits = paranoid_jpeg::Limits::default();
            let image =
                paranoid_jpeg::decode(data, scale, paranoid_jpeg::Transform::Auto, false, limits)
                    .map_err(|e| e.to_string())?;
            let size = image.raster.size();
            Ok(summary(size.width(), size.height(), image.raster.samples()))
        }
        #[cfg(feature = "threads")]
        "ours-threads" => {
            // Four threads: Cartouche's comparison machines have at least four cores.
            let threads = std::num::NonZeroUsize::new(4).ok_or("four is not zero")?;
            let image = paranoid_jpeg::decode_metered_threads(
                data,
                scale,
                paranoid_jpeg::Transform::Auto,
                false,
                paranoid_jpeg::Limits::default(),
                &mut 0,
                threads,
            )
            .map_err(|e| e.to_string())?;
            let size = image.raster.size();
            Ok(summary(size.width(), size.height(), image.raster.samples()))
        }
        "jdec" => {
            let mut d = jpeg_decoder::Decoder::new(data);
            d.read_info().map_err(|e| e.to_string())?;
            let info = d.info().ok_or("no info")?;
            let (w, h) = scale.output_size(u32::from(info.width), u32::from(info.height));
            let fit = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
            let (w, h) = d.scale(fit(w), fit(h)).map_err(|e| e.to_string())?;
            let pixels = d.decode().map_err(|e| e.to_string())?;
            Ok(summary(u32::from(w), u32::from(h), &pixels))
        }
        _ => Err(format!("no decoder {decoder}: ours or jdec")),
    }
}

/// A deterministic random sequence (xorshift64*).
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in 0..1.
    fn unit(&mut self) -> f64 {
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "53 random bits to a float"
        )]
        let v = (self.next() >> 11) as f64;
        v / f64::from(1u32 << 26) / f64::from(1u32 << 27)
    }
}

/// A synthetic photo-like image, as Cartouche's fixtures are (plasma plus noise): per channel,
/// value noise over five octaves (each a grid of random values, bilinearly interpolated, half
/// the weight of the last), plus per-pixel noise of ±12. Deterministic from `seed`.
fn synthetic(width: u32, height: u32, seed: u64) -> Vec<u8> {
    let mut rng = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    // Per channel and octave: a grid of (cells + 1)² random values.
    let octaves: Vec<Vec<(usize, Vec<f64>)>> = (0..3)
        .map(|_| {
            (0..5)
                .map(|o| {
                    let cells = 4usize << o;
                    let n = (cells + 1) * (cells + 1);
                    (cells, (0..n).map(|_| rng.unit()).collect())
                })
                .collect()
        })
        .collect();
    let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
    for y in 0..height {
        for x in 0..width {
            for channel in &octaves {
                let (mut value, mut weight, mut total) = (0.0, 1.0, 0.0);
                for (cells, grid) in channel {
                    let fx = f64::from(x) / f64::from(width)
                        * f64::from(u32::try_from(*cells).unwrap_or(u32::MAX));
                    let fy = f64::from(y) / f64::from(height)
                        * f64::from(u32::try_from(*cells).unwrap_or(u32::MAX));
                    let (cx, cy) = (fx.floor(), fy.floor());
                    let (tx, ty) = (fx - cx, fy - cy);
                    #[expect(
                        clippy::as_conversions,
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "a cell index within the grid"
                    )]
                    let (ix, iy) = (cx as usize, cy as usize);
                    let at =
                        |i: usize, j: usize| grid.get(j * (cells + 1) + i).copied().unwrap_or(0.0);
                    let top = at(ix, iy) * (1.0 - tx) + at(ix + 1, iy) * tx;
                    let bottom = at(ix, iy + 1) * (1.0 - tx) + at(ix + 1, iy + 1) * tx;
                    value += (top * (1.0 - ty) + bottom * ty) * weight;
                    total += weight;
                    weight *= 0.5;
                }
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_precision_loss,
                    reason = "a small integer"
                )]
                let noise = (rng.next() % 25) as f64 - 12.0;
                let v = (value / total * 255.0 + noise).clamp(0.0, 255.0);
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "clamped to 0..=255"
                )]
                out.push(v as u8);
            }
        }
    }
    out
}

/// The PNG decode Cartouche makes: palettes, low depths and `tRNS` expanded, 16 bits cut to 8.
fn png_decode(decoder: &str, data: &[u8]) -> Result<String, String> {
    match decoder {
        "ours" => {
            let image = paranoid_png::decode_metered(data, paranoid_png::Limits::default(), &mut 0)
                .map_err(|e| e.to_string())?;
            let size = image.raster.size();
            Ok(summary(size.width(), size.height(), image.raster.samples()))
        }
        "crate" => {
            let mut d = png::Decoder::new(std::io::Cursor::new(data));
            d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
            let mut reader = d.read_info().map_err(|e| e.to_string())?;
            let len = reader.output_buffer_size().ok_or("no buffer size")?;
            let mut buf = vec![0u8; len];
            let frame = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
            let samples = buf.get(..frame.buffer_size()).ok_or("short frame")?;
            Ok(summary(frame.width, frame.height, samples))
        }
        _ => Err(format!("no decoder {decoder}: ours or crate")),
    }
}

/// The TIFF decode Cartouche makes, for 8 bits a sample.
fn tiff_decode(decoder: &str, data: &[u8]) -> Result<String, String> {
    match decoder {
        "ours" => {
            let image =
                paranoid_tiff::decode_metered(data, paranoid_tiff::Limits::default(), &mut 0)
                    .map_err(|e| e.to_string())?;
            let size = image.raster.size();
            Ok(summary(size.width(), size.height(), image.raster.samples()))
        }
        "crate" => {
            let mut d = tiff::decoder::Decoder::new(std::io::Cursor::new(data))
                .map_err(|e| e.to_string())?
                .with_limits(tiff::decoder::Limits::unlimited());
            let (width, height) = d.dimensions().map_err(|e| e.to_string())?;
            let image = d.read_image().map_err(|e| e.to_string())?;
            let tiff::decoder::DecodingResult::U8(samples) = image else {
                return Err("not 8 bits a sample".to_owned());
            };
            Ok(summary(width, height, &samples))
        }
        _ => Err(format!("no decoder {decoder}: ours or crate")),
    }
}

/// An AVIF picture to show.
fn avif_decode(decoder: &str, data: &[u8]) -> Result<String, String> {
    if decoder != "ours" {
        return Err(format!("no decoder {decoder}: ours"));
    }
    let image = paranoid_avif::decode(data, paranoid_avif::Limits::default());
    let image = image.map_err(|e| e.to_string())?;
    let size = image.raster.size();
    Ok(summary(size.width(), size.height(), image.raster.samples()))
}

fn heic_decode(decoder: &str, data: &[u8]) -> Result<String, String> {
    if decoder != "ours" {
        return Err(format!("no decoder {decoder}: ours"));
    }
    let image = paranoid_heic::decode(data, paranoid_heic::Limits::default());
    let image = image.map_err(|e| e.to_string())?;
    let size = image.raster.size();
    Ok(summary(size.width(), size.height(), image.raster.samples()))
}

/// Every GIF frame as RGBA, as Cartouche reads an animation.
fn gif_decode(decoder: &str, data: &[u8]) -> Result<String, String> {
    let mut sum = 0u64;
    let mut frames = 0u32;
    match decoder {
        "ours" => {
            let mut f = paranoid_gif::Frames::new(data, paranoid_gif::Limits::default())
                .map_err(|e| e.to_string())?;
            while let Some(frame) = f.next_frame().map_err(|e| e.to_string())? {
                let rgba = frame.rgba().map_err(|e| e.to_string())?;
                sum = sum.wrapping_add(checksum(rgba.samples()));
                frames = frames.saturating_add(1);
            }
        }
        "crate" => {
            let mut options = gif::DecodeOptions::new();
            options.set_color_output(gif::ColorOutput::RGBA);
            let mut d = options.read_info(std::io::Cursor::new(data)).map_err(|e| e.to_string())?;
            while let Some(frame) = d.read_next_frame().map_err(|e| e.to_string())? {
                sum = sum.wrapping_add(checksum(&frame.buffer));
                frames = frames.saturating_add(1);
            }
        }
        _ => return Err(format!("no decoder {decoder}: ours or crate")),
    }
    Ok(format!("{frames} frames, checksum {sum:016x}"))
}

fn checksum(samples: &[u8]) -> u64 {
    samples.iter().fold(0u64, |acc, &s| acc.wrapping_mul(31).wrapping_add(u64::from(s)))
}

/// A synthetic screenshot, RGB: flat panels in a few colours, thin borders, and rows of
/// text-like strokes (short dark runs on light ground), as desktop captures are.
fn screenshot(width: u32, height: u32, seed: u64) -> Vec<u8> {
    let mut rng = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    // The panels' colours, from common desktops: light greys, white, and dark themes' near-blacks.
    const PANELS: [[u8; 3]; 6] = [
        [246, 246, 246],
        [32, 33, 36],
        [230, 236, 245],
        [255, 255, 255],
        [60, 64, 72],
        [212, 220, 230],
    ];
    let (w, h) = (width as usize, height as usize);
    let mut out = vec![0u8; w * h * 3];
    // Panels: a grid of rectangles, each one colour.
    let cols = 7usize;
    let rows = 5usize;
    for (i, px) in out.chunks_exact_mut(3).enumerate() {
        let (x, y) = (i % w, i / w);
        let panel = (x * cols / w.max(1)) + (y * rows / h.max(1)) * cols;
        let colour = PANELS[panel % PANELS.len()];
        let border = x % (w / cols).max(1) == 0 || y % (h / rows).max(1) == 0;
        px.copy_from_slice(&if border { [180, 186, 196] } else { colour });
    }
    // Text: lines of glyph-like strokes in every panel.
    let mut y = 12usize;
    while y + 12 < h {
        let mut x = 8usize;
        while x + 8 < w {
            let word = 3 + (rng.next() % 9) as usize;
            for g in 0..word {
                let shape = rng.next();
                for gy in 0..10 {
                    for gx in 0..6 {
                        if (shape >> ((gy * 6 + gx) % 64)) & 1 == 1 && (gx == 0 || gy % 3 == 0) {
                            let at = ((y + gy) * w + x + g * 7 + gx) * 3;
                            if let Some(px) = out.get_mut(at..at + 3) {
                                px.copy_from_slice(&[24, 26, 30]);
                            }
                        }
                    }
                }
            }
            x += word * 7 + 9;
        }
        y += 18;
    }
    out
}

/// RGB samples of the photo-like image ([`synthetic`] without its PPM header).
fn photo(width: u32, height: u32, seed: u64) -> Vec<u8> {
    let ppm = synthetic(width, height, seed);
    let header = format!("P6\n{width} {height}\n255\n").len();
    ppm.get(header..).unwrap_or_default().to_vec()
}

/// RGB to a 3-3-2 palette index, and that palette.
fn quantise(rgb: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let indices =
        rgb.chunks_exact(3).map(|p| (p[0] & 0xE0) | ((p[1] & 0xE0) >> 3) | (p[2] >> 6)).collect();
    let palette = (0..=255u8).flat_map(|i| [i & 0xE0, (i << 3) & 0xE0, (i << 6) & 0xC0]).collect();
    (indices, palette)
}

fn png_fixture(kind: &str, width: u32, height: u32, seed: u64) -> Result<Vec<u8>, String> {
    let rgb = if kind.starts_with("screenshot") {
        screenshot(width, height, seed)
    } else {
        photo(width, height, seed)
    };
    let (colour, depth, samples, palette): (
        png::ColorType,
        png::BitDepth,
        Vec<u8>,
        Option<Vec<u8>>,
    ) = match kind {
        "rgb" | "screenshot" => (png::ColorType::Rgb, png::BitDepth::Eight, rgb, None),
        "rgba" => {
            let rgba = rgb
                .chunks_exact(3)
                .enumerate()
                .flat_map(|(i, p)| [p[0], p[1], p[2], (i % 251) as u8 | 0x80])
                .collect();
            (png::ColorType::Rgba, png::BitDepth::Eight, rgba, None)
        }
        "grey" => (
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            rgb.iter().step_by(3).copied().collect(),
            None,
        ),
        "grey16" => (
            png::ColorType::Grayscale,
            png::BitDepth::Sixteen,
            rgb.chunks_exact(3).flat_map(|p| [p[0], p[1]]).collect(),
            None,
        ),
        "palette" | "screenshot-palette" => {
            let (indices, palette) = quantise(&rgb);
            (png::ColorType::Indexed, png::BitDepth::Eight, indices, Some(palette))
        }
        "screenshot-palette4" => {
            // Sixteen colours, four bits a pixel (as Pillow writes a screenshot of few colours):
            // one bit of red, two of green, one of blue.
            let indices: Vec<u8> = rgb
                .chunks_exact(3)
                .map(|p| ((p[0] >> 7) << 3) | ((p[1] >> 6) << 1) | (p[2] >> 7))
                .collect();
            let packed = indices
                .chunks(width as usize)
                .flat_map(|row| {
                    row.chunks(2)
                        .map(|pair| (pair[0] << 4) | pair.get(1).copied().unwrap_or(0))
                        .collect::<Vec<u8>>()
                })
                .collect();
            let palette = (0..16u8)
                .flat_map(|i| [(i >> 3) * 255, ((i >> 1) & 3) * 85, (i & 1) * 255])
                .collect();
            (png::ColorType::Indexed, png::BitDepth::Four, packed, Some(palette))
        }
        _ => return Err(format!("no PNG fixture {kind}")),
    };
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, width, height);
        e.set_color(colour);
        e.set_depth(depth);
        if let Some(p) = palette {
            e.set_palette(p);
        }
        let mut w = e.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&samples).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// A binary PPM (`P6`) or PGM (`P5`) of 8-bit samples, as `djpeg` writes it, encoded as an RGB
/// or grey PNG by the png crate (its defaults: `Balanced` compression, adaptive filters). With
/// `rgba`, a PPM becomes RGBA with every pixel opaque, as most RGBA photographs are; with
/// `grey16`, a PGM becomes 16-bit grey, each sample `v` as `v·257` (both bytes `v`); with `avg`,
/// every row is Avg-filtered (`magick`, through libpng, chose Avg for 1079 of 1080 rows of
/// one of Cartouche's photos).
fn png_from_pnm(data: &[u8], as_kind: &str) -> Result<Vec<u8>, String> {
    let ([magic, maximum], [width, height], samples) = pnm(data)?;
    let eight = png::BitDepth::Eight;
    let (colour, depth, samples) = match (magic, maximum, as_kind) {
        ("P6", "255", "" | "avg") => (png::ColorType::Rgb, eight, samples.to_vec()),
        ("P6", "255", "rgba") => (
            png::ColorType::Rgba,
            eight,
            samples.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        ),
        ("P5", "255", "") => (png::ColorType::Grayscale, eight, samples.to_vec()),
        ("P5", "255", "grey16") => (
            png::ColorType::Grayscale,
            png::BitDepth::Sixteen,
            samples.iter().flat_map(|&v| [v, v]).collect(),
        ),
        _ => return Err(format!("not an 8-bit P6 or P5, or not one as {as_kind}")),
    };
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, width, height);
        e.set_color(colour);
        e.set_depth(depth);
        if as_kind == "avg" {
            e.set_filter(png::Filter::Avg);
        }
        let mut w = e.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&samples).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// RGB or grey samples of 8 bits as a TIFF of the tiff crate's: `raw`, or by `lzw` or `deflate`
/// after horizontal differencing, as most writers have it.
fn tiff_file(
    grey: bool,
    [width, height]: [u32; 2],
    samples: &[u8],
    compression: &str,
) -> Result<Vec<u8>, String> {
    use tiff::encoder::{Compression, DeflateLevel, Predictor, TiffEncoder, colortype};
    let (compression, predictor) = match compression {
        "raw" => (Compression::Uncompressed, Predictor::None),
        "lzw" => (Compression::Lzw, Predictor::Horizontal),
        "deflate" => (Compression::Deflate(DeflateLevel::default()), Predictor::Horizontal),
        _ => return Err(format!("no compression {compression}: raw, lzw or deflate")),
    };
    let mut out = std::io::Cursor::new(Vec::new());
    let mut e = TiffEncoder::new(&mut out)
        .map_err(|e| e.to_string())?
        .with_compression(compression)
        .with_predictor(predictor);
    if grey {
        e.write_image::<colortype::Gray8>(width, height, samples)
    } else {
        e.write_image::<colortype::RGB8>(width, height, samples)
    }
    .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// A PNM's magic and maximum, its width and height, and its samples.
type Pnm<'a> = ([&'a str; 2], [u32; 2], &'a [u8]);

/// The header: magic, width, height and maximum value, separated by whitespace; then one
/// whitespace byte and the samples.
fn pnm(data: &[u8]) -> Result<Pnm<'_>, String> {
    let mut fields = Vec::new();
    let mut at = 0;
    while fields.len() < 4 {
        while data.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        let start = at;
        while data.get(at).is_some_and(|b| !b.is_ascii_whitespace()) {
            at += 1;
        }
        fields.push(std::str::from_utf8(&data[start..at]).map_err(|e| e.to_string())?);
    }
    let samples = data.get(at + 1..).ok_or("no samples")?;
    let n = |s: &str| s.parse::<u32>().map_err(|_e| format!("not a number: {s}"));
    Ok(([fields[0], fields[3]], [n(fields[1])?, n(fields[2])?], samples))
}

fn gif_fixture(kind: &str, width: u32, height: u32, seed: u64) -> Result<Vec<u8>, String> {
    let w = u16::try_from(width).map_err(|e| e.to_string())?;
    let h = u16::try_from(height).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let (_, palette) = quantise(&[]);
    {
        let mut e = gif::Encoder::new(&mut out, w, h, &palette).map_err(|e| e.to_string())?;
        let frames: Vec<Vec<u8>> = match kind {
            "photo" => vec![quantise(&photo(width, height, seed)).0],
            "screenshot" => vec![quantise(&screenshot(width, height, seed)).0],
            "animation" => {
                // 60 frames of the same scene with a moving block, each frame whole.
                let base = quantise(&photo(width, height, seed)).0;
                (0..60)
                    .map(|f| {
                        let mut frame = base.clone();
                        for y in 0..(height as usize / 4) {
                            for x in 0..(width as usize / 4) {
                                let at = (y + f * 3) * width as usize + x + f * 5;
                                if let Some(p) = frame.get_mut(at) {
                                    *p = 0xE0;
                                }
                            }
                        }
                        frame
                    })
                    .collect()
            }
            _ => return Err(format!("no GIF fixture {kind}")),
        };
        for indices in frames {
            let frame = gif::Frame {
                width: w,
                height: h,
                buffer: indices.into(),
                delay: 4,
                ..gif::Frame::default()
            };
            e.write_frame(&frame).map_err(|e| e.to_string())?;
        }
    }
    Ok(out)
}

fn run(args: &[String]) -> Result<Vec<u8>, String> {
    match args {
        [_, cmd, decoder, file]
            if ["png", "gif", "tiff", "avif", "heic"].contains(&cmd.as_str()) =>
        {
            let data = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            let line = match cmd.as_str() {
                "png" => png_decode(decoder, &data)?,
                "gif" => gif_decode(decoder, &data)?,
                "avif" => avif_decode(decoder, &data)?,
                "heic" => heic_decode(decoder, &data)?,
                _ => tiff_decode(decoder, &data)?,
            };
            Ok(format!("{line}\n").into_bytes())
        }
        [_, cmd, kind, w, h, seed] if cmd == "png-fixture" || cmd == "gif-fixture" => {
            let n = |s: &String| s.parse::<u32>().map_err(|_e| format!("not a number: {s}"));
            let (w, h, seed) = (n(w)?, n(h)?, u64::from(n(seed)?));
            if cmd == "png-fixture" {
                png_fixture(kind, w, h, seed)
            } else {
                gif_fixture(kind, w, h, seed)
            }
        }
        [_, cmd, compression, w, h, seed] if cmd == "tiff-screenshot" => {
            let n = |s: &String| s.parse::<u32>().map_err(|_e| format!("not a number: {s}"));
            let (w, h) = (n(w)?, n(h)?);
            tiff_file(false, [w, h], &screenshot(w, h, u64::from(n(seed)?)), compression)
        }
        [_, cmd, file, compression] if cmd == "tiff-from-pnm" => {
            let data = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            let ([magic, _], size, samples) = pnm(&data)?;
            tiff_file(magic == "P5", size, samples, compression)
        }
        [_, cmd, file, rest @ ..] if cmd == "png-from-pnm" && rest.len() <= 1 => {
            let data = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            png_from_pnm(&data, rest.first().map_or("", String::as_str))
        }
        [_, cmd, decoder, eighths, file] if cmd == "decode" => {
            let data = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            let eighths = eighths.parse().map_err(|_e| format!("not a scale: {eighths}"))?;
            Ok(format!("{}\n", decode(decoder, eighths, &data)?).into_bytes())
        }
        [_, cmd, w, h, seed] if cmd == "synthetic" => {
            let n = |s: &String| s.parse::<u32>().map_err(|_e| format!("not a number: {s}"));
            Ok(synthetic(n(w)?, n(h)?, u64::from(n(seed)?)))
        }
        [_, cmd, file] if cmd == "sampling" => {
            let data = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            let info = paranoid_jpeg::probe(&data, paranoid_jpeg::Limits::default())
                .map_err(|e| e.to_string())?;
            let s: Vec<String> =
                info.components.iter().map(|c| format!("{}x{}", c.h, c.v)).collect();
            Ok(format!("{}{}\n", s.join(","), if info.progressive { " progressive" } else { "" })
                .into_bytes())
        }
        _ => Err("usage: decode <ours|jdec> <1|2|4|8> FILE | synthetic W H SEED | sampling FILE"
            .to_owned()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match run(&args) {
        Ok(out) => {
            if std::io::stdout().write_all(&out).is_err() {
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("paranoid-codecs-bench: {e}");
            ExitCode::FAILURE
        }
    }
}
