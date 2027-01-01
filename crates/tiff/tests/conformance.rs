//! Conformance with libtiff (docs/plan.md §4.1f): pages written by it in every layout, compression
//! and byte order, decoded by us to the samples it was given, and to the pixels it shows.
//!
//! The reference runs in the build container, compiled from tools/reference/tiff.c, on files this
//! test makes: never on untrusted data.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: synthetic pages and their comparison, where a failure is a test failure"
)]

#[expect(dead_code, reason = "this file takes every page from libtiff")]
mod common;

use common::{Spec, read, samples, write};
use paranoid_tiff::{Colour, Deep, DeepImage, Image, Limits, decode, decode_deep, probe};

/// A kind of pixel: bits, samples, photometric, what `ExtraSamples` says.
type Kind = (usize, usize, u16, Option<u16>);

const KINDS: [Kind; 25] = [
    (1, 1, 0, None),
    (1, 1, 1, None),
    (2, 1, 1, None),
    (4, 1, 0, None),
    (8, 1, 0, None),
    (8, 1, 1, None),
    (16, 1, 1, None),
    (8, 2, 1, Some(2)),
    (8, 3, 2, None),
    (16, 3, 2, None),
    (8, 4, 2, Some(1)),
    (8, 4, 2, Some(2)),
    (8, 4, 2, Some(0)),
    (16, 4, 2, Some(2)),
    (8, 4, 5, None),
    (16, 4, 5, None),
    (8, 5, 5, Some(1)),
    (8, 5, 5, Some(2)),
    (16, 5, 5, Some(2)),
    (8, 5, 5, Some(0)),
    (1, 1, 3, None),
    (2, 1, 3, None),
    (4, 1, 3, None),
    (8, 1, 3, None),
    (16, 1, 3, None),
];

/// The palette tools/reference/tiff.c writes.
fn palette(i: u16, bits: usize) -> [u8; 3] {
    let (i, last) = (u32::from(i), (1u32 << bits) - 1);
    let wide = [i * 65535 / last, 65535 - (i * 40503) % 65536, (i * 25173) % 65536];
    wide.map(|v| (v >> 8) as u8)
}

/// What the page's samples should come out as, worked out here pixel by pixel.
fn expected(values: &[u16], (bits, count, photometric, extra): Kind) -> Vec<u8> {
    let max = (1u32 << bits) - 1;
    // To the nearest of 256 steps.
    let eight = |v: u16| ((u32::from(v) * 255 * 2 + max) / (max * 2)) as u8;
    let mut out = Vec::new();
    for pixel in values.chunks(count) {
        if photometric == 3 {
            out.extend(palette(pixel[0], bits));
            continue;
        }
        let colours = [1, 1, 3, 1, 0, 4][usize::from(photometric)];
        let kept = if matches!(extra, Some(1 | 2)) { colours + 1 } else { colours };
        let mut pixel: Vec<u8> = pixel[..kept].iter().map(|&v| eight(v)).collect();
        if photometric == 0 {
            pixel[0] = !pixel[0];
        }
        if extra == Some(1) {
            let a = u32::from(pixel[colours]);
            for c in &mut pixel[..colours] {
                *c = (u32::from(*c) * 255 + a / 2).checked_div(a).unwrap_or(0).min(255) as u8;
            }
        }
        out.extend(pixel);
    }
    out
}

/// The same of 16 bits: as they are stored, where they are and are no palette's.
fn expected_deep(values: &[u16], kind: Kind) -> Vec<u16> {
    let (bits, count, photometric, extra) = kind;
    if bits < 16 || photometric == 3 {
        return Deep::widened(&expected(values, kind)).unwrap();
    }
    let colours = if photometric == 2 {
        3
    } else if photometric == 5 {
        4
    } else {
        1
    };
    let kept = if matches!(extra, Some(1 | 2)) { colours + 1 } else { colours };
    assert_ne!(extra, Some(1), "none of 16 bits here is multiplied");
    values.chunks(count).flat_map(|pixel| &pixel[..kept]).copied().collect()
}

fn all_of_deep(image: &DeepImage) -> Vec<u16> {
    let inks = image.deep.samples();
    let Some(alpha) = &image.alpha else { return inks.to_vec() };
    inks.chunks(4).zip(alpha).flat_map(|(inks, own)| [inks, &[*own]].concat()).collect()
}

/// All samples of the image: of CMYK, with the alpha that is kept beside it put back after each pixel.
fn all_of(image: &Image) -> Vec<u8> {
    let inks = image.raster.samples();
    let Some(alpha) = &image.alpha else { return inks.to_vec() };
    assert_eq!((image.colour, inks.len()), (Colour::Cmyk, alpha.len() * 4));
    inks.chunks(4).zip(alpha).flat_map(|(inks, own)| [inks, &[*own]].concat()).collect()
}

/// Our image as libtiff's RGBA would be, when it is opaque and not CMYK.
fn opaque(image: &Image) -> Option<Vec<u8>> {
    let channels = image.raster.channels();
    if channels.alpha() || image.colour == Colour::Cmyk {
        return None;
    }
    let pixels = image.raster.samples().chunks(channels.count());
    Some(pixels.flat_map(|p| [p[0], p[p.len() / 2], p[p.len() - 1], 255]).collect())
}

fn check(kind: Kind, size: (usize, usize), keys: &[&str], seed: u32) {
    let (bits, count, photometric, extra) = kind;
    let mut keys: Vec<String> = keys.iter().map(|&k| k.to_owned()).collect();
    keys.push(format!("photometric={photometric}"));
    keys.extend(extra.map(|e| format!("extra={e}")));
    let spec = Spec { width: size.0, height: size.1, bits, samples: count, keys };
    let values = samples(size.0 * size.1 * count, bits, seed);
    let data = write(&spec, &values).unwrap_or_else(|| panic!("libtiff will not write {spec:?}"));
    let image = decode(&data, Limits::default()).unwrap_or_else(|e| panic!("{spec:?}: {e}"));
    assert!(image.complete, "{spec:?}: incomplete");
    let info = probe(&data, Limits::default()).unwrap();
    assert_eq!((info.width as usize, info.height as usize), size, "{spec:?}");
    assert_eq!(
        (info.colour, info.alpha),
        (image.colour, image.raster.channels().alpha() || image.alpha.is_some())
    );
    assert!(all_of(&image) == expected(&values, kind), "{spec:?}: samples differ");
    let deep = decode_deep(&data, Limits::default(), &mut 0).unwrap();
    assert_eq!((deep.complete, deep.colour), (true, image.colour), "{spec:?}");
    assert!(all_of_deep(&deep) == expected_deep(&values, kind), "{spec:?}: deep samples differ");
    // libtiff refuses some of these as RGBA (palettes of 16 bits); where it does not, it agrees.
    // (Of 16-bit grey in a tile the page cuts off, libtiff 4.7.0 shows the wrong pixels: it steps over
    // the rest of the tile's row by bytes, not samples.)
    let misread = bits == 16 && count == 1 && spec.keys.iter().any(|k| k.starts_with("tile"));
    if let (Some(ours), Some(theirs)) = (opaque(&image), read(&data))
        && extra.is_none()
        && !misread
    {
        // Of 16-bit grey, unlike 16-bit colour, libtiff shows the high byte: ours is rounded.
        let step = u8::from(bits == 16 && count == 1);
        let near = ours.iter().zip(&theirs).all(|(a, b)| a.abs_diff(*b) <= step);
        assert!(near && ours.len() == theirs.len(), "{spec:?}: pixels differ from libtiff's");
    }
}

/// Strips of every kind of cut, and tiles.
const CUTS: [&str; 4] = ["rows=0", "rows=1", "rows=7", "tile=16"];

#[test]
fn every_kind_of_pixel_in_every_cut_comes_back() {
    let mut seed = 0;
    for kind in KINDS {
        for cut in CUTS {
            for size in [(1, 1), (37, 23), (16, 32)] {
                seed += 1;
                check(kind, size, &[cut, "compression=5"], seed);
            }
        }
    }
}

#[test]
fn every_compression_with_every_option_comes_back() {
    let mut seed = 1000;
    let plain = ["compression=1", "compression=32773", "compression=5", "compression=8"];
    for kind in
        [(1, 1, 1, None), (8, 1, 1, None), (8, 3, 2, None), (16, 3, 2, None), (8, 4, 5, None)]
    {
        for compression in plain {
            for mode in ["mode=wl", "mode=wb", "mode=w8", "mode=wb8"] {
                for option in ["order=1", "order=2", "planar=2", "predictor=2"] {
                    let differences = option == "predictor=2";
                    if (option == "planar=2" && kind.1 == 1)
                        || (differences
                            && (kind.0 < 8
                                || !["compression=5", "compression=8"].contains(&compression)))
                    {
                        continue;
                    }
                    for cut in ["rows=5", "tile=16"] {
                        seed += 1;
                        check(kind, (41, 19), &[compression, mode, option, cut], seed);
                    }
                }
            }
        }
    }
}

#[test]
fn fax_pages_come_back() {
    let mut seed = 2000;
    let variants: [&[&str]; 6] = [
        &["compression=2"],
        &["compression=3"],
        &["compression=3", "options=1"],
        &["compression=3", "options=4"],
        &["compression=3", "options=5"],
        &["compression=4"],
    ];
    for photometric in [0, 1] {
        for variant in variants {
            for order in ["order=1", "order=2"] {
                for cut in ["rows=0", "rows=9", "tile=32"] {
                    seed += 1;
                    let keys = [variant, &[order, cut]].concat();
                    check((1, 1, photometric, None), (101, 40), &keys, seed);
                }
            }
        }
    }
}

/// JPEG loses something, so what counts is libtiff's own decode, through libjpeg-turbo.
#[test]
fn jpeg_pages_show_what_libtiff_shows() {
    let mut checked = 0;
    for (count, photometric) in [(1usize, 1u16), (3, 2), (3, 6)] {
        for (h, v) in [(1, 1), (2, 1), (2, 2)] {
            for cut in ["rows=16", "rows=0", "tile=32"] {
                for planar in ["planar=1", "planar=2"] {
                    if (photometric != 6 && (h, v) != (1, 1))
                        || (planar == "planar=2" && photometric != 2)
                    {
                        continue;
                    }
                    let keys = [cut, planar, "compression=7"].map(str::to_owned).into_iter();
                    let more =
                        [format!("photometric={photometric}"), format!("h={h}"), format!("v={v}")];
                    let spec = Spec {
                        width: 75,
                        height: 50,
                        bits: 8,
                        samples: count,
                        keys: keys.chain(more).collect(),
                    };
                    let data = write(&spec, &samples(75 * 50 * count, 8, 5)).unwrap();
                    let image = decode(&data, Limits::default())
                        .unwrap_or_else(|e| panic!("{spec:?}: {e}"));
                    assert!(image.complete, "{spec:?}");
                    let theirs = read(&data).unwrap();
                    let ours = opaque(&image).unwrap();
                    let worst =
                        ours.iter().zip(&theirs).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                    assert_eq!(worst, 0, "{spec:?}: pixels differ from libtiff's");
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 18);
}
