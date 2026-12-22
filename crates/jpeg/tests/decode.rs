//! What the decoder reports and refuses: probing, limits, truncation, damage, transforms.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: built inputs (and a thread feeding cjpeg's pipe), where a failure is a test failure"
)]

use paranoid_jpeg::{ColorSpace, Error, Limits, Scale, Transform, decode, decode_metered, probe};
use proptest::prelude::*;
use std::io::Write as _;
use std::process::{Command, Stdio};

fn cjpeg(width: u32, height: u32, args: &[&str]) -> Vec<u8> {
    let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
    for i in 0..width * height {
        ppm.extend_from_slice(&[(i * 7) as u8, (i * 13 + 50) as u8, (i / 3) as u8]);
    }
    let mut child = Command::new("cjpeg")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("cjpeg (the build container has it)");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(&ppm));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(out.status.success());
    out.stdout
}

/// `jpeg` with `segment` (marker and payload) inserted after SOI.
fn with_segment(jpeg: &[u8], marker: u8, payload: &[u8]) -> Vec<u8> {
    let len = u16::try_from(payload.len() + 2).unwrap().to_be_bytes();
    let mut out = jpeg[..2].to_vec();
    out.extend_from_slice(&[0xFF, marker, len[0], len[1]]);
    out.extend_from_slice(payload);
    out.extend_from_slice(&jpeg[2..]);
    out
}

fn full(jpeg: &[u8]) -> Result<paranoid_jpeg::Image, Error> {
    decode(jpeg, Scale::Full, Transform::Auto, false, Limits::default())
}

#[test]
fn probe_reads_the_frame_and_the_metadata() {
    let jpeg = cjpeg(33, 17, &["-sample", "2x1", "-progressive"]);
    let info = probe(&jpeg, Limits::default()).unwrap();
    assert_eq!((info.width, info.height), (33, 17));
    assert!(info.progressive);
    assert!(info.jfif);
    assert_eq!(info.components.len(), 3);
    assert_eq!((info.components[0].h, info.components[0].v), (2, 1));
    assert_eq!(info.color_space(), ColorSpace::YCbCr);
    assert_eq!((info.exif.as_deref(), info.icc.as_deref()), (None, None));
    // An ICC profile in three chunks, written out of order, comes back in order; EXIF's TIFF data
    // after its header.
    let chunk = |seq: u8, data: &[u8]| [b"ICC_PROFILE\0".as_slice(), &[seq, 3], data].concat();
    let mut tagged = with_segment(&jpeg, 0xE2, &chunk(2, b"middle-"));
    tagged = with_segment(&tagged, 0xE2, &chunk(3, b"end"));
    tagged = with_segment(&tagged, 0xE2, &chunk(1, b"start-"));
    tagged = with_segment(&tagged, 0xE1, b"Exif\0\0II*\0");
    let info = probe(&tagged, Limits::default()).unwrap();
    assert_eq!(info.icc.as_deref(), Some(&b"start-middle-end"[..]));
    assert_eq!(info.exif.as_deref(), Some(&b"II*\0"[..]));
    // A missing chunk: no profile rather than a wrong one.
    let partial = with_segment(&jpeg, 0xE2, &chunk(2, b"middle-"));
    assert_eq!(probe(&partial, Limits::default()).unwrap().icc, None);
    // Adobe's transform flag decides what three components are, unless there is a JFIF segment
    // (18 bytes after SOI, as cjpeg writes it).
    let bare = [&jpeg[..2], &jpeg[20..]].concat();
    assert!(!probe(&bare, Limits::default()).unwrap().jfif);
    let both = with_segment(&jpeg, 0xEE, b"Adobe\0\x64\0\0\0\0\0");
    assert_eq!(probe(&both, Limits::default()).unwrap().color_space(), ColorSpace::YCbCr);
    let adobe =
        |t: u8| with_segment(&bare, 0xEE, &[b'A', b'd', b'o', b'b', b'e', 0, 100, 0, 0, 0, 0, t]);
    assert_eq!(probe(&adobe(0), Limits::default()).unwrap().color_space(), ColorSpace::Rgb);
    assert_eq!(probe(&adobe(1), Limits::default()).unwrap().color_space(), ColorSpace::YCbCr);
    assert_eq!(
        probe(&cjpeg(9, 9, &["-rgb"]), Limits::default()).unwrap().color_space(),
        ColorSpace::Rgb
    );
}

#[test]
fn scales_have_libjpegs_sizes_and_the_covering_one_is_the_smallest_that_covers() {
    assert_eq!(Scale::Eighth.output_size(17, 9), (3, 2));
    assert_eq!(Scale::Quarter.output_size(17, 9), (5, 3));
    assert_eq!(Scale::Half.output_size(17, 9), (9, 5));
    assert_eq!(Scale::Full.output_size(17, 9), (17, 9));
    assert_eq!(Scale::covering((6000, 4000), 700, 400), Scale::Eighth);
    assert_eq!(Scale::covering((6000, 4000), 751, 400), Scale::Quarter);
    assert_eq!(Scale::covering((6000, 4000), 3000, 2000), Scale::Half);
    assert_eq!(Scale::covering((6000, 4000), 3001, 10), Scale::Full);
    assert_eq!(Scale::covering((6000, 4000), 9000, 9000), Scale::Full, "an enlargement");
}

#[test]
fn what_is_not_decoded_is_refused_by_name() {
    let arithmetic = cjpeg(16, 16, &["-arithmetic"]);
    assert!(matches!(full(&arithmetic), Err(Error::Unsupported(_))));
    assert!(matches!(full(b"GIF89a"), Err(Error::Corrupt(_))));
    assert_eq!(full(&[0xFF, 0xD8]).err(), Some(Error::Truncated));
}

#[test]
fn limits_refuse_before_decoding() {
    let jpeg = cjpeg(40, 30, &[]);
    let small = Limits { max_side: 39, max_pixels: 1_000_000, ..Limits::default() };
    assert_eq!(probe(&jpeg, small).err(), Some(Error::TooLarge { width: 40, height: 30 }));
    let few = Limits { max_side: 1000, max_pixels: 1199, ..Limits::default() };
    assert!(matches!(
        decode(&jpeg, Scale::Eighth, Transform::Auto, false, few),
        Err(Error::TooLarge { .. })
    ));
    // A frame header claiming 65535 × 65535: refused at the default 200 MP, with nothing read.
    let mut huge = jpeg.clone();
    let sof = huge.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
    huge[sof + 5..sof + 9].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
    assert_eq!(full(&huge).err(), Some(Error::TooLarge { width: 65535, height: 65535 }));
}

#[test]
fn a_truncated_image_decodes_to_where_it_ends_and_says_so() {
    for args in [&[][..], &["-progressive"][..], &["-restart", "1"][..]] {
        let jpeg = cjpeg(64, 64, args);
        let whole = full(&jpeg).unwrap();
        assert!(whole.complete);
        // Every cut: an error inside the headers, an incomplete image after them; never a panic.
        for cut in (2..jpeg.len()).step_by(7) {
            match full(&jpeg[..cut]) {
                Ok(image) => {
                    assert!(!image.complete || cut >= jpeg.len() - 2, "{args:?} cut at {cut}");
                    assert_eq!(image.raster.size(), whole.raster.size());
                }
                Err(Error::Truncated | Error::Corrupt(_)) => {}
                Err(e) => panic!("{args:?} cut at {cut}: {e}"),
            }
        }
    }
}

#[test]
fn transforms_give_the_components_as_asked() {
    let jpeg = cjpeg(16, 16, &["-sample", "1x1", "-quality", "100"]);
    let rgb = full(&jpeg).unwrap();
    assert_eq!(rgb.color_space, ColorSpace::Rgb);
    let raw = decode(&jpeg, Scale::Full, Transform::None, false, Limits::default()).unwrap();
    assert_eq!(raw.color_space, ColorSpace::YCbCr);
    assert_ne!(raw.raster.samples(), rgb.raster.samples());
    // Forcing the transform on stored RGB treats it as YCbCr.
    let stored_rgb = cjpeg(16, 16, &["-rgb"]);
    let auto = full(&stored_rgb).unwrap();
    let forced =
        decode(&stored_rgb, Scale::Full, Transform::Force, false, Limits::default()).unwrap();
    assert_eq!(auto.color_space, ColorSpace::Rgb);
    assert_ne!(auto.raster.samples(), forced.raster.samples());
    // Inversion touches only four-component output.
    let inverted = decode(&jpeg, Scale::Full, Transform::Auto, true, Limits::default()).unwrap();
    assert_eq!(inverted.raster.samples(), rgb.raster.samples());
}

/// A small valid JPEG per configuration, made once.
fn samples() -> &'static [Vec<u8>] {
    static SAMPLES: std::sync::OnceLock<Vec<Vec<u8>>> = std::sync::OnceLock::new();
    SAMPLES.get_or_init(|| {
        vec![
            cjpeg(24, 16, &["-sample", "2x2"]),
            cjpeg(24, 16, &["-progressive"]),
            cjpeg(24, 16, &["-restart", "1b", "-sample", "2x1"]),
            cjpeg(24, 16, &["-grayscale", "-optimize"]),
        ]
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn a_damaged_jpeg_never_panics(which in 0usize..4, flips in proptest::collection::vec((any::<usize>(), any::<u8>()), 1..16), scale in 0usize..4) {
        let mut data = samples()[which].clone();
        let len = data.len();
        for (at, byte) in flips {
            data[at % len] = byte;
        }
        let scale = [Scale::Eighth, Scale::Quarter, Scale::Half, Scale::Full][scale];
        let limits = Limits { max_side: 4096, max_pixels: 1 << 22, ..Limits::default() };
        if let Ok(image) = decode(&data, scale, Transform::Auto, false, limits) {
            let info = probe(&data, limits).unwrap();
            let (w, h) = scale.output_size(info.width, info.height);
            prop_assert_eq!((image.raster.size().width(), image.raster.size().height()), (w, h));
        }
    }
}

/// The first scan of `jpeg` (its SOS segment and entropy-coded data), and where it starts and
/// ends.
fn first_scan(jpeg: &[u8]) -> (usize, usize) {
    let start = (2..jpeg.len() - 1).find(|&i| jpeg[i] == 0xFF && jpeg[i + 1] == 0xDA).unwrap();
    let header = usize::from(u16::from_be_bytes([jpeg[start + 2], jpeg[start + 3]]));
    let mut end = start + 2 + header;
    while !(jpeg[end] == 0xFF && jpeg[end + 1] != 0x00 && !(0xD0..=0xD7).contains(&jpeg[end + 1])) {
        end += 1;
    }
    (start, end)
}

#[test]
fn scans_visit_no_more_blocks_than_the_limits_allow() {
    // A progressive image whose first (DC) scan is repeated 3000 times: each repeat visits
    // every block for a few bytes of data, and decodes to the same image.
    let jpeg = cjpeg(256, 256, &["-progressive"]);
    let (start, end) = first_scan(&jpeg);
    let mut hostile = jpeg[..end].to_vec();
    for _ in 0..3000 {
        hostile.extend_from_slice(&jpeg[start..end]);
    }
    hostile.extend_from_slice(&jpeg[end..]);
    let metered = |data: &[u8], limits: Limits| {
        let mut work = 0;
        let result = decode_metered(data, Scale::Full, Transform::Auto, false, limits, &mut work);
        (result, work)
    };
    let (whole, plain) = metered(&jpeg, Limits::default());
    let whole = whole.unwrap();
    let (repeated, work) = metered(&hostile, Limits::default());
    assert_eq!(repeated.unwrap().raster, whole.raster);
    // 256×256 at 4:2:0 is 1536 blocks a pass: each repeat is counted as at least that many
    // visits.
    assert!(work >= plain + 3000 * 1536 * 16, "{work} against {plain}");
    // An allowance of twice the untouched image's work stops it, and says what it spent.
    let limits = Limits { max_work: plain * 2, ..Limits::default() };
    let (stopped, spent) = metered(&hostile, limits);
    assert_eq!(stopped.unwrap_err(), Error::WorkLimit);
    // Past the allowance by at most one step: the largest here is the walk over all the data.
    let step = u64::try_from(hostile.len()).unwrap() * 2;
    assert!(spent > plain * 2 && spent <= plain * 2 + step, "{spent}");
    // The untouched image fits in it.
    assert_eq!(metered(&jpeg, limits).0.unwrap().raster, whole.raster);
}

#[test]
fn a_decode_that_fails_late_still_reports_its_work() {
    // The same repeated scans, then a Huffman table of a class that does not exist, which costs
    // the image nothing but its completeness: the allowance is a unit short, and the decode
    // fails after all the scans. The work they took is still reported.
    let jpeg = cjpeg(256, 256, &["-progressive"]);
    let (start, end) = first_scan(&jpeg);
    let mut hostile = jpeg[..end].to_vec();
    for _ in 0..1000 {
        hostile.extend_from_slice(&jpeg[start..end]);
    }
    hostile.extend_from_slice(&[0xFF, 0xC4, 0x00, 0x13, 0x20]);
    hostile.extend_from_slice(&[0; 16]);
    hostile.extend_from_slice(&[0xFF, 0xD9]);
    let metered = |limits: Limits| {
        let mut work = 0;
        (decode_metered(&hostile, Scale::Full, Transform::Auto, false, limits, &mut work), work)
    };
    let (damaged, whole_work) = metered(Limits::default());
    assert!(!damaged.unwrap().complete);
    let (result, work) = metered(Limits { max_work: whole_work - 1, ..Limits::default() });
    assert_eq!(result.unwrap_err(), Error::WorkLimit);
    assert_eq!(work, whole_work);
    assert!(work >= 1000 * 1536 * 16, "{work}");
}
