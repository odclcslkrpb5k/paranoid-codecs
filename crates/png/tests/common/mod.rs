//! Shared by the PNG tests: a PNG writer that controls every choice a decoder must handle (colour
//! type, depth, interlace, the filter of each row, how the data is split into chunks, APNG
//! frames), and libpng as the reference (tools/reference/png-decode.c, compiled here).
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::trivially_copy_pass_by_ref,
    clippy::match_same_arms,
    clippy::manual_midpoint,
    clippy::unwrap_in_result,
    clippy::manual_is_multiple_of,
    reason = "test helpers: synthetic images and a reference decoder, where a failure is a test failure; each test binary uses some of them"
)]

use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// A chunk: length, type, data, CRC.
pub(crate) fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = kind.to_vec();
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    out
}

/// CRC-32 written bit by bit: independent of the crate's table.
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut c = u32::MAX;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

/// An image to write: stored sample values (one per sample, at the stored depth), row by row.
#[derive(Clone, Debug)]
pub(crate) struct Spec {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// 0 grey, 2 RGB, 3 indexed, 4 grey and alpha, 6 RGBA.
    pub(crate) colour: u8,
    pub(crate) depth: u8,
    pub(crate) interlace: bool,
    pub(crate) samples: Vec<u16>,
    pub(crate) palette: Vec<[u8; 3]>,
    pub(crate) trns: Option<Vec<u8>>,
    /// The filter of each row, in the order rows are written (passes included), cycled.
    pub(crate) filters: Vec<u8>,
    /// The zlib stream is cut into IDAT chunks of this many bytes.
    pub(crate) idat_size: usize,
    /// Chunks put before IDAT.
    pub(crate) extra: Vec<Vec<u8>>,
}

pub(crate) fn samples_per_pixel(colour: u8) -> usize {
    match colour {
        0 | 3 => 1,
        4 => 2,
        2 => 3,
        6 => 4,
        _ => panic!("colour type {colour}"),
    }
}

/// Adam7's passes: first column, first row, steps.
pub(crate) const ADAM7: [(u32, u32, u32, u32); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

/// The pixels (x, y) of each pass, in the order they are stored.
pub(crate) fn pass_pixels(width: u32, height: u32, interlace: bool) -> Vec<Vec<Vec<(u32, u32)>>> {
    let passes: Vec<(u32, u32, u32, u32)> =
        if interlace { ADAM7.to_vec() } else { vec![(0, 0, 1, 1)] };
    passes
        .into_iter()
        .map(|(x0, y0, dx, dy)| {
            (y0..height)
                .step_by(dy as usize)
                .map(|y| (x0..width).step_by(dx as usize).map(|x| (x, y)).collect::<Vec<_>>())
                .filter(|row: &Vec<(u32, u32)>| !row.is_empty())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Packs a row of stored sample values at `depth`.
fn pack(values: &[u16], depth: u8) -> Vec<u8> {
    match depth {
        16 => values.iter().flat_map(|v| v.to_be_bytes()).collect(),
        8 => values.iter().map(|&v| v as u8).collect(),
        d => {
            let mut out = vec![0u8; (values.len() * d as usize).div_ceil(8)];
            for (i, &v) in values.iter().enumerate() {
                let bit = i * d as usize;
                out[bit / 8] |= (v as u8) << (8 - d as usize - bit % 8);
            }
            out
        }
    }
}

/// The Paeth predictor as the specification writes it (§9.4).
pub(crate) fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) =
        ((p - i16::from(a)).abs(), (p - i16::from(b)).abs(), (p - i16::from(c)).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Filters `row` with `kind`, the row above being `up` (zeros for a pass's first row).
fn filter(kind: u8, row: &[u8], up: &[u8], bpp: usize) -> Vec<u8> {
    let left = |i: usize| if i >= bpp { row[i - bpp] } else { 0 };
    let corner = |i: usize| if i >= bpp { up[i - bpp] } else { 0 };
    let mut out = vec![kind];
    for i in 0..row.len() {
        let predicted = match kind {
            0 => 0,
            1 => left(i),
            2 => up[i],
            3 => ((u16::from(left(i)) + u16::from(up[i])) / 2) as u8,
            4 => paeth(left(i), up[i], corner(i)),
            _ => 0,
        };
        out.push(row[i].wrapping_sub(predicted));
    }
    out
}

/// The filtered image data (before compression) of `spec`'s samples for an image of `width` by
/// `height` whose samples are `samples`.
pub(crate) fn filtered(spec: &Spec, width: u32, height: u32, samples: &[u16]) -> Vec<u8> {
    let spp = samples_per_pixel(spec.colour);
    let bpp = (spp * spec.depth as usize).div_ceil(8).max(1);
    let mut out = Vec::new();
    let mut row_index = 0usize;
    for pass in pass_pixels(width, height, spec.interlace) {
        let mut up: Option<Vec<u8>> = None;
        for row in pass {
            let values: Vec<u16> = row
                .iter()
                .flat_map(|&(x, y)| {
                    let at = (y as usize * width as usize + x as usize) * spp;
                    samples[at..at + spp].to_vec()
                })
                .collect();
            let packed = pack(&values, spec.depth);
            let zeros = vec![0u8; packed.len()];
            let kind = spec.filters[row_index % spec.filters.len()];
            out.extend(filter(kind, &packed, up.as_deref().unwrap_or(&zeros), bpp));
            up = Some(packed);
            row_index += 1;
        }
    }
    out
}

/// The IHDR chunk of `spec`.
pub(crate) fn ihdr(spec: &Spec, width: u32, height: u32) -> Vec<u8> {
    let mut data = width.to_be_bytes().to_vec();
    data.extend_from_slice(&height.to_be_bytes());
    data.extend_from_slice(&[spec.depth, spec.colour, 0, 0, u8::from(spec.interlace)]);
    chunk(b"IHDR", &data)
}

/// The chunks between IHDR and the image data: palette, transparency, extras.
pub(crate) fn before_data(spec: &Spec) -> Vec<u8> {
    let mut out = Vec::new();
    for extra in &spec.extra {
        out.extend_from_slice(extra);
    }
    if !spec.palette.is_empty() {
        out.extend(chunk(b"PLTE", &spec.palette.concat()));
    }
    if let Some(t) = &spec.trns {
        out.extend(chunk(b"tRNS", t));
    }
    out
}

/// The zlib stream of `spec`'s image data, cut into pieces of `spec.idat_size`.
pub(crate) fn compressed_parts(
    spec: &Spec,
    width: u32,
    height: u32,
    samples: &[u16],
) -> Vec<Vec<u8>> {
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&filtered(spec, width, height, samples), 6);
    z.chunks(spec.idat_size.max(1)).map(<[u8]>::to_vec).collect()
}

/// A whole PNG of `spec`.
pub(crate) fn png(spec: &Spec) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend(ihdr(spec, spec.width, spec.height));
    out.extend(before_data(spec));
    for part in compressed_parts(spec, spec.width, spec.height, &spec.samples) {
        out.extend(chunk(b"IDAT", &part));
    }
    out.extend(chunk(b"IEND", &[]));
    out
}

/// A deterministic sample value at `depth` for sample `i` of an image (seeded).
pub(crate) fn value(i: usize, seed: u32, depth: u8) -> u16 {
    let mut s = (i as u32).wrapping_mul(2_654_435_761) ^ seed.wrapping_mul(40_503);
    s ^= s >> 15;
    s = s.wrapping_mul(2_246_822_519);
    s ^= s >> 13;
    // Smooth runs (which filters predict) mixed with noise.
    let smooth = ((i / 7) as u32).wrapping_mul(37);
    let v = if s % 3 == 0 { s >> 7 } else { smooth };
    (v & ((1u32 << depth) - 1)) as u16
}

/// The libpng reference, compiled once per test binary.
fn reference() -> &'static PathBuf {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    BINARY.get_or_init(|| {
        let source =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/reference/png-decode.c");
        let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("png-decode-{}", std::process::id()));
        let status = Command::new("cc")
            .arg("-O1")
            .arg("-o")
            .arg(&out)
            .arg(&source)
            .arg("-lpng")
            .status()
            .unwrap_or_else(|e| panic!("cannot run cc (the build container has it): {e}"));
        assert!(status.success(), "the libpng reference did not compile");
        out
    })
}

/// libpng's decode of `data`: width, height, channels and samples; `None` when libpng fails.
pub(crate) fn libpng(data: &[u8]) -> Option<(u32, u32, usize, Vec<u8>)> {
    let mut child = Command::new(reference())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = data.to_vec();
    #[expect(clippy::disallowed_methods, reason = "a test feeding the reference's pipe")]
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output().unwrap();
    // libpng may stop reading early: a broken pipe is not a failure of the test.
    let _ignored = writer.join().unwrap();
    if !out.status.success() {
        assert_eq!(out.status.code(), Some(2), "the reference crashed");
        return None;
    }
    let newline = out.stdout.iter().position(|&b| b == b'\n').unwrap();
    let header = std::str::from_utf8(&out.stdout[..newline]).unwrap();
    let fields: Vec<u64> = header.split(' ').map(|f| f.parse().unwrap()).collect();
    Some((
        fields[0] as u32,
        fields[1] as u32,
        fields[2] as usize,
        out.stdout[newline + 1..].to_vec(),
    ))
}
