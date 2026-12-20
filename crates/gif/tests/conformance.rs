//! Conformance with giflib (docs/plan.md §4.4): GIFs written with every LZW code size,
//! interlacing, palette arrangement, graphic control, sub-block size and table behaviour, read
//! by giflib's `DGifSlurp` and by us. Every image's rectangle, palette, transparency, delay,
//! disposal and indices must be equal.
//!
//! The reference runs in the build container, compiled from tools/reference/gif-decode.c, on
//! images this test makes: never on untrusted data.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: synthetic images and their comparison, where a failure is a test failure"
)]

mod common;

use common::{Image, gif, giflib, indices, palette};
use paranoid_gif::{Dispose, Frames, Limits, probe};

/// Our reading of `data` against giflib's: every image equal.
fn compare(name: &str, data: &[u8]) {
    let reference = giflib(data).unwrap_or_else(|| panic!("{name}: giflib refused it"));
    let info = probe(data, Limits::default()).unwrap();
    assert_eq!((info.width, info.height), (reference.width, reference.height), "{name}");
    assert_eq!(info.background, reference.background, "{name}");
    assert_eq!(info.images, reference.images.len(), "{name}");
    assert_eq!(info.loops, reference.loops, "{name}");
    let mut frames = Frames::new(data, Limits::default()).unwrap();
    for (i, want) in reference.images.iter().enumerate() {
        let got = frames.next_frame().unwrap().unwrap_or_else(|| panic!("{name}: image {i}"));
        let r = got.rect;
        assert_eq!((r.left, r.top, r.width, r.height), want.rect, "{name}: image {i}");
        assert_eq!(got.interlaced, want.interlaced, "{name}: image {i}");
        assert_eq!(got.palette, want.palette, "{name}: image {i}");
        assert_eq!(got.transparent, want.transparent, "{name}: image {i}");
        assert_eq!(got.delay, want.delay, "{name}: image {i}");
        let dispose = match got.dispose {
            Dispose::Unspecified => 0,
            Dispose::Keep => 1,
            Dispose::Background => 2,
            Dispose::Previous => 3,
            Dispose::Reserved(n) => n,
        };
        assert_eq!(dispose, want.dispose, "{name}: image {i}");
        assert!(got.complete(), "{name}: image {i}");
        if got.indices != want.indices {
            let at = got.indices.iter().zip(&want.indices).position(|(a, b)| a != b);
            panic!("{name}: image {i}: indices differ, first at {at:?}");
        }
    }
    assert_eq!(frames.next_frame(), Ok(None), "{name}: images past giflib's");
}

#[test]
fn every_configuration_reads_as_giflib_reads_it() {
    let mut compared = 0;
    let mut seed = 0;
    for min_code_size in 2u8..=8 {
        let colours = 1usize << min_code_size;
        for &(width, height) in &[(1u16, 1u16), (3, 2), (8, 9), (17, 33), (64, 64), (300, 200)] {
            for interlace in [false, true] {
                for (sub_block, reset) in [(255, true), (1, false), (100, false), (7, true)] {
                    seed += 1;
                    let count = usize::from(width) * usize::from(height);
                    // Global palette, or a local one that overrides it.
                    let local = seed % 3 == 0;
                    let size = min_code_size - 1;
                    let image = Image {
                        left: 0,
                        top: 0,
                        width,
                        height,
                        interlace,
                        local: local.then(|| (size, palette(colours, seed + 1))),
                        control: (seed % 2 == 0).then_some((
                            (seed % 4) as u8,
                            seed % 5 == 0,
                            (seed * 7) as u16,
                            // Every third control has no transparent index (its byte
                            // still written, as 0).
                            (seed % 3 != 1).then_some((seed % colours as u32) as u8),
                        )),
                        min_code_size,
                        indices: indices(count, colours, seed),
                        sub_block,
                        reset,
                    };
                    let data = gif(
                        (width, height),
                        Some((size, palette(colours, seed))),
                        (seed % 7) as u8,
                        (seed % 4 == 1).then_some((seed % 3) as u16),
                        &[image],
                    );
                    let name = format!(
                        "code size {min_code_size}, {width}x{height}, interlace {interlace}, \
                         sub-blocks {sub_block}, resets {reset}, local {local}"
                    );
                    compare(&name, &data);
                    compared += 1;
                }
            }
        }
    }
    assert_eq!(compared, 7 * 6 * 2 * 4);
}

#[test]
fn animations_read_as_giflib_reads_them() {
    // Several images at offsets, each with its own control, some with local palettes, one
    // without any graphic control, on a screen with no global palette for the second file.
    for global in [true, false] {
        let mut images = Vec::new();
        for i in 0..6u16 {
            let (w, h) = (5 + i * 3, 4 + i);
            let size = (i % 3) as u8 + 1;
            let colours = 1usize << (size + 1);
            images.push(Image {
                left: i * 2,
                top: i,
                width: w,
                height: h,
                interlace: i % 2 == 1,
                local: (!global || i % 2 == 0).then(|| (size, palette(colours, u32::from(i)))),
                control: (i != 3).then_some((
                    u8::try_from(i % 4).unwrap_or(0),
                    false,
                    i * 10,
                    None,
                )),
                min_code_size: size + 1,
                indices: indices(usize::from(w) * usize::from(h), colours, u32::from(i) + 40),
                sub_block: 255,
                reset: true,
            });
        }
        let data = gif((40, 20), global.then(|| (2, palette(8, 9))), 0, Some(0), &images);
        compare(&format!("animation, global palette {global}"), &data);
    }
}
