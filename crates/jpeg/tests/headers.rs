//! Every header check at its boundary: frames, scans, segments, Huffman tables, metadata; the
//! colour-space rules; four-component output; a scan that runs out of data. Inputs are `cjpeg`
//! output with one field changed, or JPEGs written here byte by byte.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: built inputs (and a thread feeding cjpeg's pipe), where a failure is a test failure"
)]

use paranoid_jpeg::{
    ColorSpace, Component, Density, Error, Info, Limits, Scale, Transform, decode, decode_metered,
    planes, probe,
};
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;

fn cjpeg(width: u32, height: u32, args: &[&str]) -> Vec<u8> {
    let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
    for i in 0..width * height {
        ppm.extend_from_slice(&[(i * 7) as u8, (i * 13 + 50) as u8, (i / 3) as u8]);
    }
    run("cjpeg", args, ppm)
}

/// `tool`'s output for `input`, which it must accept (djpeg exits 2 after a mere warning, as for
/// an unknown Adobe flag).
fn run(tool: &str, args: &[&str], input: Vec<u8>) -> Vec<u8> {
    let mut child = Command::new(tool)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("cjpeg and djpeg (the build container has them)");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(matches!(out.status.code(), Some(0 | 2)), "{tool}: {:?}", out.status);
    out.stdout
}

/// The offset of the payload of the first `marker` segment.
fn payload_at(jpeg: &[u8], marker: u8) -> usize {
    jpeg.windows(2).position(|w| w == [0xFF, marker]).unwrap() + 4
}

/// `jpeg` with the bytes at `at` (from the payload of the first `marker`) replaced.
fn patched(jpeg: &[u8], marker: u8, at: usize, bytes: &[u8]) -> Vec<u8> {
    let mut out = jpeg.to_vec();
    let start = payload_at(jpeg, marker) + at;
    out[start..start + bytes.len()].copy_from_slice(bytes);
    out
}

fn full(jpeg: &[u8]) -> Result<paranoid_jpeg::Image, Error> {
    decode(jpeg, Scale::Full, Transform::Auto, false, Limits::default())
}

fn corrupt(r: &Result<impl std::fmt::Debug, Error>) -> bool {
    matches!(r, Err(Error::Corrupt(_)))
}

fn unsupported(r: &Result<impl std::fmt::Debug, Error>) -> bool {
    matches!(r, Err(Error::Unsupported(_)))
}

#[test]
fn frame_header_checks_hold_at_their_bounds() {
    // SOF0 payload: precision, height (2), width (2), count, then 3 bytes a component.
    let jpeg = cjpeg(16, 16, &["-sample", "2x2"]);
    let sof = 0xC0;
    assert!(unsupported(&probe(&patched(&jpeg, sof, 0, &[12]), Limits::default())), "12-bit");
    assert!(
        unsupported(&probe(&patched(&jpeg, sof, 1, &[0, 0]), Limits::default())),
        "height 0: DNL"
    );
    assert!(corrupt(&probe(&patched(&jpeg, sof, 3, &[0, 0]), Limits::default())), "width 0");
    assert!(unsupported(&probe(&patched(&jpeg, sof, 5, &[0]), Limits::default())), "no components");
    assert!(unsupported(&probe(&patched(&jpeg, sof, 5, &[5]), Limits::default())), "5 components");
    // The first component's sampling factors: 0 and 5 are out, 4 is in (4×1 + 1 + 1 = 6 blocks).
    assert!(corrupt(&probe(&patched(&jpeg, sof, 7, &[0x02]), Limits::default())), "h 0");
    assert!(corrupt(&probe(&patched(&jpeg, sof, 7, &[0x52]), Limits::default())), "h 5");
    assert!(corrupt(&probe(&patched(&jpeg, sof, 7, &[0x20]), Limits::default())), "v 0");
    assert!(corrupt(&probe(&patched(&jpeg, sof, 7, &[0x25]), Limits::default())), "v 5");
    assert!(probe(&patched(&jpeg, sof, 7, &[0x41]), Limits::default()).is_ok(), "h 4");
    // 4×3 + 1 + 1 = 14 blocks in an MCU: more than 10.
    assert!(corrupt(&probe(&patched(&jpeg, sof, 7, &[0x43]), Limits::default())), "14 blocks");
    // 4×2 + 1 + 1 = 10 is allowed exactly (B.2.3).
    let ten = patched(&jpeg, sof, 7, &[0x42]);
    assert!(probe(&ten, Limits::default()).is_ok(), "10 blocks");
    assert!(corrupt(&probe(&patched(&jpeg, sof, 8, &[4]), Limits::default())), "table 4");
    assert!(probe(&patched(&jpeg, sof, 8, &[3]), Limits::default()).is_ok(), "table 3");
    // The second component given the first's identifier.
    // One component alone may be sampled 4×4: the 10-block limit is for interleaved MCUs.
    let grey = cjpeg(16, 16, &["-grayscale"]);
    assert!(full(&patched(&grey, sof, 7, &[0x44])).is_ok(), "a lone component 4×4");
    // Sampling factors whose ratio is not whole (3 to 2): libjpeg cannot upsample them either.
    let three = cjpeg(48, 16, &["-sample", "3x1"]);
    assert!(unsupported(&full(&patched(&three, sof, 10, &[0x21]))), "3 to 2");
    let id = jpeg[payload_at(&jpeg, sof) + 6];
    assert!(corrupt(&probe(&patched(&jpeg, sof, 9, &[id]), Limits::default())), "duplicate id");
    // Fewer component bytes than the count: the segment shortened by moving its length.
    let mut short = jpeg.clone();
    let len_at = payload_at(&jpeg, sof) - 2;
    short[len_at + 1] -= 3;
    assert!(probe(&short, Limits::default()).is_err(), "a short frame header");
}

#[test]
fn limits_hold_exactly_at_their_values() {
    let jpeg = cjpeg(40, 30, &[]);
    let at = |side: u32, pixels: u64| {
        probe(&jpeg, Limits { max_side: side, max_pixels: pixels, ..Limits::default() })
    };
    assert!(at(40, 1200).is_ok(), "exactly the limits");
    assert!(at(39, 1200).is_err(), "width over max_side");
    assert!(at(40, 1199).is_err(), "pixels over max_pixels");
    let tall = cjpeg(30, 40, &[]);
    assert!(
        probe(&tall, Limits { max_side: 39, max_pixels: 10_000, ..Limits::default() }).is_err(),
        "height over max_side"
    );
    assert!(
        probe(&tall, Limits { max_side: 40, max_pixels: 10_000, ..Limits::default() }).is_ok(),
        "height at max_side"
    );
}

#[test]
fn scan_header_checks_hold_at_their_bounds() {
    // SOS payload: count, 2 bytes a component, then Ss, Se, Ah/Al.
    let sequential = cjpeg(16, 16, &["-sample", "2x2"]);
    let sos = 0xDA;
    assert!(corrupt(&full(&patched(&sequential, sos, 0, &[0]))), "no components");
    assert!(corrupt(&full(&patched(&sequential, sos, 0, &[5]))), "5 components");
    assert!(corrupt(&full(&patched(&sequential, sos, 1, &[0x77]))), "a component the frame lacks");
    let first = sequential[payload_at(&sequential, sos) + 1];
    assert!(corrupt(&full(&patched(&sequential, sos, 3, &[first]))), "a component twice");
    // (What a sequential scan says of its coefficients is not gone by: see the conformance tests.)
    let params = 1 + 3 * 2;
    // A progressive file's first scan is DC (0..0) over all three components: its bounds.
    let progressive = cjpeg(16, 16, &["-progressive"]);
    assert!(full(&progressive).is_ok());
    assert!(
        corrupt(&full(&patched(&progressive, sos, params + 1, &[1]))),
        "a DC scan to 1, interleaved"
    );
    assert!(
        corrupt(&full(&patched(&progressive, sos, params, &[1]))),
        "an AC scan over three components"
    );
    assert!(corrupt(&full(&patched(&progressive, sos, params + 2, &[0x0E]))), "Al 14");
    assert!(full(&patched(&progressive, sos, params + 2, &[0x0D])).is_ok(), "Al 13");
    assert!(corrupt(&full(&patched(&progressive, sos, params + 2, &[0xE0]))), "Ah 14");
}

/// The offset of the payload of the `n`th (from 0) `marker` segment.
fn nth_payload(jpeg: &[u8], marker: u8, n: usize) -> usize {
    let mut at = 0;
    for _ in 0..=n {
        at += jpeg[at..].windows(2).position(|w| w == [0xFF, marker]).unwrap() + 2;
    }
    at + 2
}

#[test]
fn progressive_ac_scans_are_checked_too() {
    // libjpeg's progressive script: scan 0 is DC for all components; scan 1 is luma AC 1..5.
    let jpeg = cjpeg(16, 16, &["-progressive"]);
    let ac = nth_payload(&jpeg, 0xDA, 1);
    assert_eq!(jpeg[ac], 1, "one component");
    let params = ac + 3;
    let with = |at: usize, v: u8| {
        let mut out = jpeg.clone();
        out[at] = v;
        out
    };
    assert!(full(&jpeg).is_ok());
    // A scan refused after another has decoded is passed over, and the image is not whole.
    assert!(!full(&with(params + 1, 0)).unwrap().complete, "Se below Ss");
    assert!(!full(&with(params + 1, 64)).unwrap().complete, "Se 64");
    assert!(full(&with(params + 1, 63)).is_ok(), "Se 63");
}

#[test]
fn successive_approximation_is_bounded_at_thirteen() {
    let jpeg = cjpeg(16, 16, &["-progressive"]);
    let ahal = nth_payload(&jpeg, 0xDA, 1) + 5;
    let with = |v: u8| {
        let mut out = jpeg.clone();
        out[ahal] = v;
        out
    };
    // As the first scan, where a refusal is an error: a file of nothing else before it.
    let first = nth_payload(&jpeg, 0xDA, 0) + 1 + 3 * 2 + 2;
    let with_first = |v: u8| {
        let mut out = jpeg.clone();
        out[first] = v;
        out
    };
    assert!(!corrupt(&full(&with_first(0xD0))), "Ah 13");
    assert!(corrupt(&full(&with_first(0xE0))), "Ah 14");
    assert!(!full(&with(0xE0)).unwrap().complete, "a later scan");
}

#[test]
fn a_progressive_dc_difference_of_more_than_eleven_bits_is_damage() {
    // The first DC table's symbols all changed: 12 bits is damage, read as it stands; 16 is no
    // size, and no DC table has it.
    let jpeg = cjpeg(16, 16, &["-progressive"]);
    let dht = payload_at(&jpeg, 0xC4);
    assert_eq!(jpeg[dht] >> 4, 0, "a DC table first");
    let count: usize = jpeg[dht + 1..dht + 17].iter().map(|&c| usize::from(c)).sum();
    let mut bad = jpeg.clone();
    for symbol in &mut bad[dht + 17..dht + 17 + count] {
        *symbol = 12;
    }
    assert!(!full(&bad).unwrap().complete);
    for symbol in &mut bad[dht + 17..dht + 17 + count] {
        *symbol = 16;
    }
    assert!(corrupt(&full(&bad)));
}

#[test]
fn segment_and_marker_checks() {
    let jpeg = cjpeg(8, 8, &["-grayscale"]);
    // An empty APP segment (length 2) is fine; lengths 0 and 1 are not.
    let with = |len: [u8; 2]| [&jpeg[..2], &[0xFF, 0xE5, len[0], len[1]], &jpeg[2..]].concat();
    assert!(probe(&with([0, 2]), Limits::default()).is_ok());
    assert!(corrupt(&probe(&with([0, 1]), Limits::default())));
    assert!(corrupt(&probe(&with([0, 0]), Limits::default())));
    // EOI before any scan; DNL.
    let eoi = [&jpeg[..2], &[0xFF, 0xD9][..]].concat();
    assert!(corrupt(&probe(&eoi, Limits::default())));
    let dnl = [&jpeg[..2], &[0xFF, 0xDC, 0, 4, 0, 8], &jpeg[2..]].concat();
    assert!(unsupported(&probe(&dnl, Limits::default())));
    // A byte where a marker should be.
    let stray = [&jpeg[..2], &[0x00], &jpeg[2..]].concat();
    // Passed over, as libjpeg does, and nothing is lost by it.
    assert_eq!(full(&stray), full(&jpeg));
    assert!(full(&stray).unwrap().complete);
    // A second EXIF segment does not replace the first.
    let exif = |tag: &[u8]| [b"Exif\0\0".as_slice(), tag].concat();
    let seg = |p: &[u8]| {
        let len = (p.len() + 2) as u16;
        [&[0xFF, 0xE1], &len.to_be_bytes()[..], p].concat()
    };
    let two = [&jpeg[..2], &seg(&exif(b"first")), &seg(&exif(b"second")), &jpeg[2..]].concat();
    assert_eq!(probe(&two, Limits::default()).unwrap().exif.as_deref(), Some(&b"first"[..]));
    // XMP, in an APP1 of its own, before or after EXIF: the first packet, after its header.
    let xmp = |packet: &[u8]| [b"http://ns.adobe.com/xap/1.0/\0".as_slice(), packet].concat();
    let both = [
        &jpeg[..2],
        &seg(&xmp(b"<x:xmpmeta tiff:Orientation='8'/>")),
        &seg(&exif(b"tags")),
        &seg(&xmp(b"later")),
        &jpeg[2..],
    ]
    .concat();
    let info = probe(&both, Limits::default()).unwrap();
    assert_eq!(info.xmp.as_deref(), Some(&b"<x:xmpmeta tiff:Orientation='8'/>"[..]));
    assert_eq!(info.exif.as_deref(), Some(&b"tags"[..]));
    assert_eq!(probe(&jpeg, Limits::default()).unwrap().xmp, None);
}

#[test]
fn icc_chunks_must_be_numbered_one_to_their_count() {
    let jpeg = cjpeg(8, 8, &["-grayscale"]);
    let chunk = |seq: u8, of: u8| {
        let p = [b"ICC_PROFILE\0".as_slice(), &[seq, of], b"x"].concat();
        let len = (p.len() + 2) as u16;
        [&[0xFF, 0xE2], &len.to_be_bytes()[..], &p].concat()
    };
    let with = |chunks: &[Vec<u8>]| [&jpeg[..2], &chunks.concat(), &jpeg[2..]].concat();
    let icc = |chunks: &[Vec<u8>]| probe(&with(chunks), Limits::default()).unwrap().icc;
    assert_eq!(icc(&[chunk(1, 2), chunk(2, 2)]), Some(b"xx".to_vec()));
    assert_eq!(icc(&[chunk(1, 2), chunk(1, 2)]), None, "repeated");
    assert_eq!(icc(&[chunk(0, 1)]), None, "numbered from 0");
    assert_eq!(icc(&[chunk(1, 2), chunk(2, 3)]), None, "counts disagree");
    assert_eq!(icc(&[chunk(2, 2), chunk(3, 2)]), None, "a number past the count");
}

fn info(count: usize, adobe: Option<u8>, jfif: bool, ids: &[u8]) -> Info {
    Info {
        width: 8,
        height: 8,
        components: (0..count)
            .map(|i| Component {
                id: ids.get(i).copied().unwrap_or(i as u8 + 1),
                h: 1,
                v: 1,
                table: 0,
            })
            .collect(),
        progressive: false,
        adobe_transform: adobe,
        jfif,
        density: None,
        exif: None,
        xmp: None,
        icc: None,
    }
}

#[test]
fn colour_spaces_follow_libjpegs_rules() {
    assert_eq!(info(1, Some(1), true, b"").color_space(), ColorSpace::Grey);
    assert_eq!(info(3, None, true, b"").color_space(), ColorSpace::YCbCr);
    assert_eq!(info(3, Some(0), true, b"").color_space(), ColorSpace::YCbCr, "JFIF wins");
    assert_eq!(info(3, Some(0), false, b"").color_space(), ColorSpace::Rgb);
    assert_eq!(info(3, Some(1), false, b"RGB").color_space(), ColorSpace::YCbCr);
    assert_eq!(info(3, None, false, b"RGB").color_space(), ColorSpace::Rgb);
    assert_eq!(info(3, None, true, b"RGB").color_space(), ColorSpace::YCbCr, "JFIF wins");
    assert_eq!(info(3, None, false, b"ABC").color_space(), ColorSpace::YCbCr);
    assert_eq!(info(4, Some(2), false, b"").color_space(), ColorSpace::Ycck);
    assert_eq!(info(4, Some(0), false, b"").color_space(), ColorSpace::Cmyk);
    assert_eq!(info(4, None, false, b"").color_space(), ColorSpace::Cmyk);
    assert_eq!(info(4, Some(1), false, b"").color_space(), ColorSpace::Ycck, "assumed");
    assert_eq!(info(4, Some(9), true, b"").color_space(), ColorSpace::Ycck, "assumed");
    assert_eq!(info(2, None, false, b"").color_space(), ColorSpace::YCbCr);
}

/// A bit writer for hand-built entropy-coded data (stuffing 0xFF with 0x00).
#[derive(Default)]
struct BitWriter {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}

impl BitWriter {
    fn put(&mut self, value: u32, bits: u32) {
        for i in (0..bits).rev() {
            self.acc = (self.acc << 1) | ((value >> i) & 1);
            self.n += 1;
            if self.n == 8 {
                let byte = self.acc as u8;
                self.out.push(byte);
                if byte == 0xFF {
                    self.out.push(0);
                }
                self.acc = 0;
                self.n = 0;
            }
        }
    }

    fn finish(mut self) -> Vec<u8> {
        while self.n != 0 {
            self.put(1, 1);
        }
        self.out
    }
}

/// A baseline 8×8 JPEG with `dcs.len()` components (1×1 sampling, quantisation all ones), one
/// block each, holding only a DC coefficient. Each component predicts its DC from its own last
/// (F.2.2.1), so its one block codes the whole value: 32..=255, categories 6 to 8. `adobe` adds
/// an APP14 segment with that transform flag.
fn dc_only(dcs: &[u32], adobe: Option<u8>) -> Vec<u8> {
    let seg = |marker: u8, p: &[u8]| {
        let len = (p.len() + 2) as u16;
        [&[0xFF, marker], &len.to_be_bytes()[..], p].concat()
    };
    let mut out = vec![0xFF, 0xD8];
    if let Some(t) = adobe {
        out.extend(seg(0xEE, &[b'A', b'd', b'o', b'b', b'e', 0, 100, 0, 0, 0, 0, t]));
    }
    out.extend(seg(0xDB, &[[0u8].as_slice(), &[1u8; 64]].concat()));
    let n = dcs.len() as u8;
    let mut sof = vec![8, 0, 8, 0, 8, n];
    for i in 0..n {
        sof.extend_from_slice(&[i + 1, 0x11, 0]);
    }
    out.extend(seg(0xC0, &sof));
    // DC table 0: three codes of length 2, "00", "01", "10", for categories 6, 7, 8. AC table 0:
    // one code, "0", for EOB.
    let mut dc_counts = [0u8; 16];
    dc_counts[1] = 3;
    out.extend(seg(0xC4, &[&[0x00][..], &dc_counts, &[6, 7, 8]].concat()));
    let mut ac_counts = [0u8; 16];
    ac_counts[0] = 1;
    out.extend(seg(0xC4, &[&[0x10][..], &ac_counts, &[0]].concat()));
    let mut sos = vec![n];
    for i in 0..n {
        sos.extend_from_slice(&[i + 1, 0x00]);
    }
    sos.extend_from_slice(&[0, 63, 0]);
    out.extend(seg(0xDA, &sos));
    let mut bits = BitWriter::default();
    for &dc in dcs {
        let (code, category) = match dc {
            32..=63 => (0b00, 6),
            64..=127 => (0b01, 7),
            128..=255 => (0b10, 8),
            _ => panic!("a test DC outside 32..=255: {dc}"),
        };
        bits.put(code, 2);
        bits.put(dc, category);
        bits.put(0, 1);
    }
    out.extend(bits.finish());
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

/// The sample a lone DC coefficient gives through the 8×8 IDCT: 128 + DC / 8, rounded.
fn level(dc: u32) -> u8 {
    u8::try_from(128 + (dc + 4) / 8).unwrap()
}

#[test]
fn four_components_come_out_as_cmyk_inverted_or_converted_from_ycck() {
    // Each component a constant block; DCs 40, 80, 120, 160 (differences of 40).
    let dcs = [40, 80, 120, 160];
    let expected: Vec<u8> = dcs.iter().map(|&d| level(d)).collect();
    let cmyk = dc_only(&dcs, None);
    let image = full(&cmyk).unwrap();
    assert!(image.complete);
    assert_eq!(image.color_space, ColorSpace::Cmyk);
    assert_eq!(&image.raster.samples()[..4], &expected[..]);
    assert!(image.raster.samples().chunks(4).all(|p| p == expected), "every pixel the same");
    // Inverted, as Adobe's CMYK is stored.
    let inverted = decode(&cmyk, Scale::Full, Transform::Auto, true, Limits::default()).unwrap();
    let flipped: Vec<u8> = expected.iter().map(|v| 255 - v).collect();
    assert_eq!(&inverted.raster.samples()[..4], &flipped[..]);
    // As YCCK: Y = 133, Cb = 138, Cr = 143 to RGB by jdcolor.c's tables, then CMY = 255 - RGB.
    let ycck = dc_only(&dcs, Some(2));
    let converted = full(&ycck).unwrap();
    assert_eq!(converted.color_space, ColorSpace::Cmyk);
    let (y, cb, cr) =
        (i32::from(expected[0]), i32::from(expected[1]) - 128, i32::from(expected[2]) - 128);
    let r = y + ((91_881 * cr + 32_768) >> 16);
    let g = y + ((-22_554 * cb - 46_802 * cr + 32_768) >> 16);
    let b = y + ((116_130 * cb + 32_768) >> 16);
    let cmy: Vec<u8> =
        [r, g, b].iter().map(|&v| 255 - u8::try_from(v.clamp(0, 255)).unwrap()).collect();
    assert_eq!(&converted.raster.samples()[..4], &[cmy[0], cmy[1], cmy[2], expected[3]][..]);
    // Raw: YCCK left as coded; forced: four components always YCCK.
    let raw = decode(&ycck, Scale::Full, Transform::None, false, Limits::default()).unwrap();
    assert_eq!(raw.color_space, ColorSpace::Ycck);
    assert_eq!(&raw.raster.samples()[..4], &expected[..]);
    let forced = decode(&cmyk, Scale::Full, Transform::Force, false, Limits::default()).unwrap();
    assert_eq!(forced.raster.samples(), converted.raster.samples());
}

/// The 4-component rule against djpeg itself, which prints CMYK as RGB: files that differ only in
/// Adobe's transform flag come out alike from it exactly when they do from us.
#[test]
fn four_components_with_any_adobe_flag_are_what_djpeg_takes_them_for() {
    let flags = [None, Some(0), Some(1), Some(2), Some(3)];
    let decoded = flags.map(|flag| {
        let jpeg = dc_only(&[40, 80, 120, 160], flag);
        (run("djpeg", &["-pnm"], jpeg.clone()), full(&jpeg).unwrap().raster.into_samples())
    });
    for (a, (theirs_a, ours_a)) in flags.iter().zip(&decoded) {
        for (b, (theirs_b, ours_b)) in flags.iter().zip(&decoded) {
            assert_eq!(theirs_a == theirs_b, ours_a == ours_b, "Adobe {a:?} and {b:?}");
        }
    }
    assert_ne!(decoded[1].0, decoded[3].0, "djpeg tells CMYK from YCCK");
}

#[test]
fn a_dc_difference_of_more_than_eleven_bits_is_damage() {
    // The DC table's first symbol (category 6, code "00") changed: to 12, too wide; to 11, the
    // most a DC difference has; to 16, no size at all. The block's data has bits enough for each.
    let mut jpeg = dc_only(&[40], None);
    let end = jpeg.len() - 2;
    jpeg.splice(end - 1..end, [0x00, 0x00]);
    let dht = jpeg.windows(2).position(|w| w == [0xFF, 0xC4]).unwrap();
    let mut bad = jpeg.clone();
    bad[dht + 4 + 17] = 12;
    assert!(!full(&bad).unwrap().complete);
    bad[dht + 4 + 17] = 11;
    assert!(full(&bad).unwrap().complete);
    bad[dht + 4 + 17] = 16;
    assert!(corrupt(&full(&bad)));
}

#[test]
fn huffman_tables_that_cannot_be_are_refused() {
    let jpeg = dc_only(&[40], None);
    let dht = jpeg.windows(2).position(|w| w == [0xFF, 0xC4]).unwrap();
    // Three codes of length 1, and the three of length 2 after them: more than fit.
    let mut bad = jpeg.clone();
    bad[dht + 5] = 3;
    assert!(full(&bad).is_err());
    // Five codes of length 2: only four fit.
    let mut bad = jpeg.clone();
    bad[dht + 6] = 5;
    assert!(full(&bad).is_err());
}

#[test]
fn a_scan_that_runs_out_of_data_is_incomplete_though_the_file_ends_well() {
    for args in [&["-sample", "2x2"][..], &["-progressive"][..]] {
        let jpeg = cjpeg(64, 64, args);
        assert!(full(&jpeg).unwrap().complete);
        // The first scan's entropy-coded data cut to a third, the rest of the file kept: no
        // marker is missing, only data.
        let start = payload_at(&jpeg, 0xDA) + usize::from(jpeg[payload_at(&jpeg, 0xDA) - 1]) - 2;
        let end = start
            + jpeg[start..]
                .windows(2)
                .position(|w| w[0] == 0xFF && w[1] != 0 && !(0xD0..=0xD7).contains(&w[1]))
                .unwrap();
        let cut = [&jpeg[..start + (end - start) / 3], &jpeg[end..]].concat();
        let image = full(&cut).unwrap();
        assert!(!image.complete, "{args:?}");
    }
}

#[test]
fn errors_say_what_happened() {
    assert_eq!(Error::Truncated.to_string(), "the JPEG data is truncated");
    assert_eq!(Error::Unsupported("x").to_string(), "unsupported JPEG: x");
    assert_eq!(Error::Corrupt("y").to_string(), "corrupt JPEG: y");
    assert_eq!(
        Error::TooLarge { width: 2, height: 3 }.to_string(),
        "a 2×3 JPEG is larger than the limits allow"
    );
}

/// Each scan of `jpeg`: where its SOS marker starts, and where its data ends.
fn scan_spans(jpeg: &[u8]) -> Vec<(usize, usize)> {
    let ends =
        |i: usize| jpeg[i] == 0xFF && jpeg[i + 1] != 0 && !(0xD0..=0xD7).contains(&jpeg[i + 1]);
    (0..jpeg.len() - 1)
        .filter(|&i| jpeg[i..i + 2] == [0xFF, 0xDA])
        .map(|i| (i, (i + 2..jpeg.len() - 1).find(|&j| ends(j)).unwrap()))
        .collect()
}

#[test]
fn a_scan_needs_exactly_the_tables_it_reads() {
    // Table 3 is never defined. A sequential scan reads both of its tables: naming it for either is
    // an error, the first scan being all there is.
    let sequential = cjpeg(24, 24, &["-grayscale"]);
    assert!(corrupt(&full(&patched(&sequential, 0xDA, 2, &[0x30]))), "DC");
    assert!(corrupt(&full(&patched(&sequential, 0xDA, 2, &[0x03]))), "AC");
    // A progressive image's scans, whole: DC; bands; refinements of both.
    let jpeg = cjpeg(24, 24, &["-grayscale", "-progressive"]);
    let whole = full(&jpeg).unwrap();
    let mut kinds = [0; 4];
    for (start, _) in scan_spans(&jpeg) {
        let (tables, dc, refines) = (start + 6, jpeg[start + 7] == 0, jpeg[start + 9] >> 4 > 0);
        for (selector, reads) in [(0x30u8, dc && !refines), (0x03, !dc)] {
            let mut data = jpeg.clone();
            data[tables] = selector;
            let got = full(&data);
            if reads && start == scan_spans(&jpeg)[0].0 {
                assert!(corrupt(&got), "the first scan, {selector:x}");
            } else {
                let got = got.unwrap();
                assert_eq!(got.complete, !reads, "DC {dc}, refines {refines}, {selector:x}");
                assert_eq!(got.raster == whole.raster, !reads, "DC {dc}, refines {refines}");
            }
        }
        kinds[usize::from(dc) * 2 + usize::from(refines)] += 1;
    }
    assert!(kinds.iter().all(|&n| n > 0), "every kind of scan was tried: {kinds:?}");
}

#[test]
fn a_lost_scan_costs_itself_and_no_other() {
    let jpeg = cjpeg(40, 40, &["-grayscale", "-progressive"]);
    let scans = scan_spans(&jpeg);
    let (start, end) = scans[1];
    // Refused by its header (Se past 63): as if it were not there, but for `complete`.
    let mut refused = jpeg.clone();
    refused[start + 8] = 64;
    let without = [&jpeg[..start], &jpeg[end..]].concat();
    let (refused, without) = (full(&refused).unwrap(), full(&without).unwrap());
    assert_eq!(refused.raster, without.raster);
    assert!(!refused.complete);
    // The scans after it still count.
    let cut = [&jpeg[..end], &[0xFF, 0xD9]].concat();
    assert_ne!(refused.raster, full(&cut).unwrap().raster);
    // Its marker gone: what is left of it is stray, which is noticed, after the first scan.
    // Stuffed zeros alone are stray too. Before the first scan stray bytes cost nothing.
    let whole = full(&jpeg).unwrap();
    for stray in [&[7u8, 7][..], &[0xFF, 0x00], &[0xFF, 0x00, 0xFF, 0x00]] {
        let after = full(&[&jpeg[..start], stray, &jpeg[start..]].concat()).unwrap();
        assert_eq!((after.complete, &after.raster), (false, &whole.raster), "{stray:?}");
        let first = scans[0].0;
        let before = full(&[&jpeg[..first], stray, &jpeg[first..]].concat()).unwrap();
        assert_eq!((before.complete, &before.raster), (true, &whole.raster), "{stray:?}");
    }
    // Fill before a marker is not stray.
    let filled = full(&[&jpeg[..start], &[0xFF; 3], &jpeg[start..]].concat()).unwrap();
    assert!(filled.complete);
}

/// What a decode reports is exactly what the README says each step costs, worked out here from the
/// file: a charge lost or misplaced shows, where a test of bounds would not.
#[test]
fn the_work_reported_is_the_sum_of_its_steps() {
    let progressive = cjpeg(64, 48, &["-grayscale", "-progressive"]);
    // Whole, and ended after its second scan: whole, it has as many first scans of a band as
    // refinements, and charges swapped between the two would balance.
    let end = scan_spans(&progressive)[1].1;
    let two_scans = [&progressive[..end], &[0xFF, 0xD9]].concat();
    for (name, jpeg, progressive) in [
        ("sequential", cjpeg(64, 48, &["-grayscale"]), false),
        ("progressive", progressive, true),
        ("two scans", two_scans, true),
    ] {
        // 64 by 48 grey: 48 blocks.
        let blocks = 48u64;
        let tables = jpeg.windows(2).filter(|w| *w == [0xFF, 0xC4]).count() as u64;
        for (scale, side) in
            [(Scale::Eighth, 1u64), (Scale::Quarter, 2), (Scale::Half, 4), (Scale::Full, 8)]
        {
            let samples = blocks * side * side;
            // Bytes, twice; tables; the plane and the output allocated, a unit for 64 bytes each;
            // the output converted, 4 a sample; every inverse DCT, 4 a sample.
            let mut expected =
                jpeg.len() as u64 * 2 + tables * 4096 + samples / 64 * 2 + samples * 4 * 2;
            if progressive {
                // The coefficients, 128 bytes a block; each block read again for its DCT.
                expected += blocks * 128 / 64 + blocks * 16;
            }
            for (start, _) in scan_spans(&jpeg) {
                let (band, refines) = (jpeg[start + 7] > 0, jpeg[start + 9] >> 4 > 0);
                expected += match (progressive && band, refines) {
                    // At 1/8 only DC counts: bands are not read.
                    (true, _) if side == 1 => 0,
                    (true, true) => blocks * 64,
                    _ => blocks * 16,
                };
            }
            let run = |max_work: u64| {
                let mut work = 0;
                let limits = Limits { max_work, ..Limits::default() };
                let result =
                    decode_metered(&jpeg, scale, Transform::Auto, false, limits, &mut work);
                (result.map(drop), work)
            };
            assert_eq!(run(u64::MAX), (Ok(()), expected), "{name} at {scale:?}");
            // An allowance of exactly that is enough; one less is not.
            assert_eq!(run(expected).0, Ok(()));
            assert_eq!(run(expected - 1).0, Err(Error::WorkLimit));
        }
    }
}

/// The density is the first JFIF segment's, as stated, if it is one.
#[test]
fn a_density_is_told_as_it_is_stated() {
    let jpeg = cjpeg(8, 8, &[]);
    let density = |jpeg: &[u8]| probe(jpeg, Limits::default()).unwrap().density;
    let with = |own: &[u8; 5]| patched(&jpeg, 0xE0, 7, own);
    assert_eq!(density(&with(&[1, 1, 44, 0, 72])), Some(Density { x: 300, y: 72, unit: 1 }));
    assert_eq!(density(&with(&[2, 0, 118, 0, 118])), Some(Density { x: 118, y: 118, unit: 2 }));
    assert_eq!(density(&with(&[0, 0, 2, 0, 1])), Some(Density { x: 2, y: 1, unit: 0 }));
    for bad in [[1, 0, 0, 0, 72], [1, 0, 72, 0, 0], [3, 0, 72, 0, 72]] {
        assert_eq!(density(&with(&bad)), None, "{bad:?}");
        // Another after it says nothing.
        let mut two = with(&bad);
        let segment = with(&[1, 0, 72, 0, 72])[2..20].to_vec();
        two.splice(20..20, segment);
        assert_eq!(density(&two), None, "{bad:?}");
    }
    // Without the segment there is none.
    let mut bare = jpeg.clone();
    bare.drain(2..20);
    let info = probe(&bare, Limits::default()).unwrap();
    assert_eq!((info.jfif, info.density), (false, None));
}

#[test]
fn tables_that_are_left_out_are_the_usual_ones() {
    // `cjpeg` uses them unless it is told otherwise: so without them it is the same image.
    let own = cjpeg(70, 50, &["-quality", "95"]);
    let whole = full(&own).unwrap();
    let mut bare = own[..2].to_vec();
    let mut at = 2;
    while own[at + 1] != 0xDA {
        let long = usize::from(u16::from_be_bytes([own[at + 2], own[at + 3]])) + 2;
        if own[at + 1] != 0xC4 {
            bare.extend_from_slice(&own[at..at + long]);
        }
        at += long;
    }
    bare.extend_from_slice(&own[at..]);
    assert!(bare.len() + 400 < own.len());
    assert_eq!(full(&bare), Ok(whole));
}

#[test]
fn planes_stop_when_nobody_wants_them() {
    // It is heard within a scan: those after it are not begun.
    let own = cjpeg(640, 480, &["-sample", "2x2", "-progressive"]);
    let limits = Limits::default();
    let (mut whole, mut stopped) = (0, 0);
    let made = planes(&own, limits, &mut whole, &AtomicBool::new(false), Vec::new());
    let made = made.unwrap().unwrap();
    let sizes: Vec<_> = made.planes.iter().map(|own| (own.width, own.height)).collect();
    assert_eq!((made.complete, sizes), (true, vec![(640, 480), (320, 240), (320, 240)]));
    let made = planes(&own, limits, &mut stopped, &AtomicBool::new(true), Vec::new());
    assert_eq!(made, Ok(None));
    assert!(stopped * 4 < whole, "{stopped} of {whole}");
}
