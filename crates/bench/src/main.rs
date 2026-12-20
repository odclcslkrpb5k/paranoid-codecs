//! The speed comparison's harness (docs/plan.md §7). `tools/speed` runs it under callgrind, one
//! decode a process, so the instruction count is the decode's (plus a constant start-up).
//!
//! ```text
//! paranoid-codecs-bench decode <ours|jdec> <eighths: 1|2|4|8> FILE   one decode; prints a summary
//! paranoid-codecs-bench synthetic WIDTH HEIGHT SEED                 a PPM on stdout
//! paranoid-codecs-bench sampling FILE                               "2x2,1x1,1x1" and the like
//! ```
//!
//! `jdec` is jpeg-decoder 0.3.2 with default features off and `platform_independent` on (its
//! scalar build, no `unsafe` SIMD: docs/plan.md §7); asked for the
//! same output size, it picks the same DCT scale. Both produce interleaved RGB (or grey).
#![expect(
    clippy::disallowed_methods,
    clippy::print_stderr,
    reason = "a command-line harness: it reads the file it is given and prints its result"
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

fn run(args: &[String]) -> Result<Vec<u8>, String> {
    match args {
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
