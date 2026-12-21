//! Conformance with libpng (docs/plan.md §4.3): `PngSuite`, and PNGs written in every colour type,
//! bit depth, interlace, filter and transparency, decoded by libpng (with `png_set_expand` and
//! `png_set_strip_16`) and by us. The samples must be equal, every one.
//!
//! The reference runs in the build container, compiled from tools/reference/png-decode.c, on
//! images this test makes and on the committed fixtures: never on untrusted data.
#![expect(
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::disallowed_methods,
    reason = "a test: synthetic images and their comparison, where a failure is a test failure"
)]

mod common;

use common::{Spec, libpng, png, samples_per_pixel, value};
use paranoid_png::{Limits, decode};

/// Our decode of `data` against libpng's: equal when libpng decodes it; when libpng fails, we
/// must fail too or say the image is incomplete. True when libpng decoded it.
fn compare(name: &str, data: &[u8]) -> bool {
    let ours = decode(data, Limits::default());
    match (libpng(data), ours) {
        (Some((w, h, c, samples)), Ok(image)) => {
            let size = image.raster.size();
            assert_eq!((size.width(), size.height()), (w, h), "{name}: size");
            assert_eq!(image.raster.channels().count(), c, "{name}: channels");
            assert!(image.complete, "{name}: libpng decodes it whole, we call it incomplete");
            if image.raster.samples() != samples.as_slice() {
                let at = image.raster.samples().iter().zip(&samples).position(|(a, b)| a != b);
                panic!("{name}: samples differ, first at byte {at:?}");
            }
            true
        }
        (Some(_), Err(e)) => panic!("{name}: libpng decodes it, we fail: {e}"),
        (None, Ok(image)) => {
            assert!(!image.complete, "{name}: libpng refuses it, we call it whole");
            false
        }
        (None, Err(_)) => false,
    }
}

#[test]
fn pngsuite_decodes_as_libpng_does() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pngsuite");
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "png"))
        .collect();
    names.sort();
    let mut decoded = 0;
    for path in &names {
        let data = std::fs::read(path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy();
        if compare(&name, &data) {
            decoded += 1;
        }
    }
    // PngSuite 2017-07-19: 176 images, of which 14 (x*.png) are deliberately broken.
    assert_eq!(names.len(), 176, "the fixtures");
    assert_eq!(decoded, 162, "images libpng decodes");
}

/// Every colour type and the depths it allows.
const LAYOUTS: &[(u8, &[u8])] =
    &[(0, &[1, 2, 4, 8, 16]), (2, &[8, 16]), (3, &[1, 2, 4, 8]), (4, &[8, 16]), (6, &[8, 16])];

/// Sizes: single pixels, sizes where Adam7 passes are empty, and larger odd ones.
const SIZES: &[(u32, u32)] = &[(1, 1), (2, 3), (5, 1), (1, 6), (9, 9), (17, 13), (33, 35)];

/// Filters: each alone, then all in turn.
const FILTERS: &[&[u8]] = &[&[0], &[1], &[2], &[3], &[4], &[0, 1, 2, 3, 4], &[4, 3, 2, 1]];

fn spec(colour: u8, depth: u8, (width, height): (u32, u32), seed: u32) -> Spec {
    let spp = samples_per_pixel(colour);
    let count = (width * height) as usize * spp;
    let samples: Vec<u16> = (0..count).map(|i| value(i, seed, depth)).collect();
    // A palette of every index but the last few, so some indices fall past it (black, opaque).
    let palette = if colour == 3 {
        let entries = (1usize << depth).saturating_sub(2).max(1);
        (0..entries)
            .map(|i| [(i * 37) as u8, (i * 91 + 7) as u8, (255usize.wrapping_sub(i * 13)) as u8])
            .collect()
    } else {
        Vec::new()
    };
    Spec {
        width,
        height,
        colour,
        depth,
        interlace: false,
        samples,
        palette,
        trns: None,
        filters: vec![0],
        idat_size: 1 << 20,
        extra: Vec::new(),
    }
}

/// A `tRNS` chunk for `spec`: a few palette alphas, or the key of the first pixel.
fn transparency(spec: &Spec) -> Option<Vec<u8>> {
    match spec.colour {
        3 => Some((0..spec.palette.len().min(5)).map(|i| (i * 60) as u8).collect()),
        0 => Some(spec.samples[0].to_be_bytes().to_vec()),
        2 => Some(spec.samples[..3].iter().flat_map(|v| v.to_be_bytes()).collect()),
        _ => None,
    }
}

/// Bits of a `tRNS` key above the image's depth are passed over, as libpng does. Until 2026-12-21
/// such a key matched nothing.
#[test]
fn a_key_with_bits_above_the_depth_matches_by_its_low_bits() {
    for (colour, depth) in [(0, 1), (0, 2), (0, 4), (0, 8), (0, 16), (2, 8), (2, 16)] {
        for interlace in [false, true] {
            let mut s = spec(colour, depth, (17, 13), 3);
            s.interlace = interlace;
            s.trns = transparency(&s);
            let clean = decode(&png(&s), Limits::default()).unwrap();
            let alpha = clean.raster.channels().count();
            assert!(clean.raster.samples().chunks(alpha).any(|p| p[alpha - 1] == 0));
            // The least bit above the depth, and all of them; at 16 bits there are none.
            for high in [1u32 << depth, 0xFFFF << depth] {
                let high = ((high & 0xFFFF) as u16).to_be_bytes();
                let mut dirty = s.clone();
                for pair in dirty.trns.as_mut().unwrap().chunks_mut(2) {
                    pair[0] |= high[0];
                    pair[1] |= high[1];
                }
                let name = format!("colour {colour} depth {depth} interlace {interlace} {high:?}");
                let data = png(&dirty);
                assert!(compare(&name, &data), "{name}: libpng refused it");
                assert_eq!(decode(&data, Limits::default()).unwrap(), clean, "{name}");
            }
        }
    }
}

/// Image data with no zlib header: refused by libpng, and not called whole by us. Until 2026-12-21
/// it decoded as raw deflate, which only PDF readers accept.
#[test]
fn image_data_without_a_zlib_header_is_not_whole() {
    let s = spec(2, 8, (9, 9), 4);
    let data = common::filtered(&s, 9, 9, &s.samples);
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    file.extend(common::ihdr(&s, 9, 9));
    file.extend(common::chunk(b"IDAT", &miniz_oxide::deflate::compress_to_vec(&data, 6)));
    file.extend(common::chunk(b"IEND", &[]));
    assert!(!compare("raw deflate", &file));
    let ours = decode(&file, Limits::default()).unwrap();
    assert!(ours.raster.samples().iter().all(|&v| v == 0), "nothing decoded");
}

#[test]
fn every_configuration_decodes_as_libpng_does() {
    let mut compared = 0;
    let mut seed = 1;
    for &(colour, depths) in LAYOUTS {
        for &depth in depths {
            for &size in SIZES {
                for (f, filters) in FILTERS.iter().enumerate() {
                    for interlace in [false, true] {
                        seed += 1;
                        let mut s = spec(colour, depth, size, seed);
                        s.interlace = interlace;
                        s.filters = filters.to_vec();
                        // Alternate: tRNS or not, one IDAT or many small ones.
                        if f % 2 == 1 {
                            s.trns = transparency(&s);
                        }
                        if f % 3 == 2 {
                            s.idat_size = 7;
                        }
                        let name = format!(
                            "colour {colour} depth {depth} {size:?} filters {filters:?} \
                             interlace {interlace} tRNS {} IDAT size {}",
                            s.trns.is_some(),
                            s.idat_size
                        );
                        assert!(compare(&name, &png(&s)), "{name}: libpng refused it");
                        compared += 1;
                    }
                }
            }
        }
    }
    assert_eq!(compared, 15 * SIZES.len() * FILTERS.len() * 2);
}
