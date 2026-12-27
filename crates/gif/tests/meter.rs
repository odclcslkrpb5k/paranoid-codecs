//! The work meter against the clock (docs/plan.md §3), as for PNG: every class of input, ordinary
//! and hostile, timed in a release build (the gate runs this file with `--release`). None may take
//! more than 4 nanoseconds a unit, nor more than 4 times what an ordinary image does (noise, the
//! first). Cheaper than charged is no danger: a run of one colour is copied at memory's speed.
#![expect(
    clippy::unwrap_used,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
#[expect(dead_code, reason = "this file does not run the reference decoder")]
mod common;

use clock::Clock;
use common::{Image, gif, image_bytes, indices, palette, sub_blocks};
use paranoid_gif::{Frames, Limits};

fn image(width: u16, height: u16, data: Vec<u8>, sub_block: usize, reset: bool) -> Image {
    Image {
        left: 0,
        top: 0,
        width,
        height,
        interlace: false,
        local: None,
        control: None,
        min_code_size: 8,
        indices: data,
        sub_block,
        reset,
    }
}

/// Every image of `data` decoded: the units charged.
fn play(data: &[u8]) -> u64 {
    let mut frames = Frames::new(data, Limits::default()).unwrap();
    while let Some(frame) = frames.next_frame().unwrap() {
        std::hint::black_box(frame);
    }
    frames.spent()
}

fn per_unit(data: &[u8]) -> (f64, u64) {
    let mut best = f64::MAX;
    let mut units = 0;
    for _ in 0..5 {
        let start = Clock::now();
        units = play(data);
        best = best.min(start.elapsed().as_nanos() as f64);
    }
    (best / units as f64, units)
}

fn single(img: &Image) -> Vec<u8> {
    gif((img.width, img.height), Some((7, palette(256, 1))), 0, None, std::slice::from_ref(img))
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let side = 1024u16;
    let count = usize::from(side) * usize::from(side);
    let noise = indices(count, 256, 3);
    let mut interlaced = image(side, side, noise.clone(), 255, true);
    interlaced.interlace = true;

    // Only clear codes: 9 bits each at code size 8, for a one-pixel image.
    let mut clears = Vec::new();
    let mut bits = 0u64;
    let mut held = 0;
    for _ in 0..1_000_000 {
        bits |= 256 << held;
        held += 9;
        while held >= 8 {
            clears.push((bits & 0xFF) as u8);
            bits >>= 8;
            held -= 8;
        }
    }
    let mut clear_flood = b"GIF89a\x01\0\x01\0\0\0\0".to_vec();
    clear_flood.extend(image_bytes(&image(1, 1, vec![0], 255, true))[..10].iter());
    clear_flood.push(8);
    clear_flood.extend(sub_blocks(&clears, 255));
    clear_flood.push(0x3B);

    let tiny: Vec<Image> = (0..20_000).map(|_| image(1, 1, vec![7], 255, true)).collect();
    let mut comments = b"GIF89a\x01\0\x01\0\0\0\0".to_vec();
    for _ in 0..200_000 {
        comments.extend([0x21, 0xFE, 0]);
    }
    comments.extend(image_bytes(&image(1, 1, vec![0], 255, true)));
    comments.push(0x3B);

    let classes: Vec<(&str, Vec<u8>)> = vec![
        ("noise, 1024 square", single(&image(side, side, noise.clone(), 255, true))),
        ("one colour (long strings)", single(&image(side, side, vec![9; count], 255, true))),
        ("noise, table never cleared", single(&image(side, side, noise.clone(), 255, false))),
        ("noise, interlaced", single(&interlaced)),
        ("one-byte sub-blocks", single(&image(256, 256, indices(65_536, 256, 4), 1, true))),
        ("only clear codes", clear_flood),
        ("20 000 one-pixel images", gif((1, 1), Some((7, palette(256, 1))), 0, None, &tiny)),
        ("empty comment extensions", comments),
    ];
    let mut rates = Vec::new();
    for (name, data) in &classes {
        let (ns, units) = per_unit(data);
        eprintln!("{name:32} {units:>12} units {ns:>8.3} ns/unit");
        rates.push((ns, *name));
    }
    let ordinary = rates.first().unwrap().0;
    for (ns, name) in rates {
        assert!(ns <= ordinary * 4.0, "{name}: {ns:.3} ns/unit, an ordinary image {ordinary:.3}");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
