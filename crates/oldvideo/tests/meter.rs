//! The work meter against the clock (docs/plan.md §3), in a release build (the gate runs this file with `--release`). None may take more than 4 nanoseconds a
//! unit, neither when it is looked at nor when its picture is made.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

use paranoid_oldvideo::{Codec, Limits, Run, Setup};
use std::sync::atomic::AtomicBool;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// The sides of the pictures.
const SIDE: u16 = 512;

/// Each is done so many times at once: the clock is not finer than some milliseconds.
const TIMES: usize = 24;

/// A picture of Cinepak: one strip, with both books and squares.
fn cinepak(squares: &[u8]) -> Vec<u8> {
    let long = |own: usize| {
        let [_, own @ ..] = u32::try_from(own).unwrap().to_be_bytes();
        own
    };
    let part = |kind, own: &[u8]| [&[kind][..], &long(own.len() + 4), own].concat();
    let book = [90, 80, 70, 60, 5, 250].repeat(256);
    let all = [part(0x20, &book), part(0x22, &book), part(0x30, squares)].concat();
    let [high, low] = SIDE.to_be_bytes();
    let strip = [&[0x10][..], &long(all.len() + 12), &[0, 0, 0, 0, high, low, high, low], &all];
    [&[0, 0, 0, 0, 0, 0, 0, 0, 0, 1][..], &strip.concat()].concat()
}

/// One of Animation.
fn animation(line: &[u8]) -> Vec<u8> {
    let [high, low] = SIDE.to_be_bytes();
    [&[0, 0, 0, 0, 0, 8, 0, 0, 0, 0, high, low, 0, 0][..], &line.repeat(SIDE.into())].concat()
}

/// One of Flash Screen Video, whose squares of 16 by 16 pixels have these bytes each, stored as they are; or are not sent.
fn screen(form: &[u8], square: &[u8]) -> Vec<u8> {
    let long = u16::try_from(square.len()).unwrap();
    let mut sums = (1u32, 0u32);
    for byte in square {
        sums.0 = (sums.0 + u32::from(*byte)) % 65_521;
        sums.1 = (sums.1 + sums.0) % 65_521;
    }
    let sum = (sums.1 << 16 | sums.0).to_be_bytes();
    let head = [&[0x78, 1, 1][..], &long.to_le_bytes(), &(!long).to_le_bytes()].concat();
    let mut own = [form, &head, square, &sum].concat();
    if square.is_empty() {
        own.clear();
    }
    let own = [&u16::try_from(own.len()).unwrap().to_be_bytes()[..], &own].concat();
    let [high, low] = SIDE.to_be_bytes();
    let head = [high, low, high, low, 0];
    let head = if form.is_empty() { &head[..4] } else { &head[..] };
    [head, &own.repeat(usize::from(SIDE / 16).pow(2))].concat()
}

#[test]

fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    // (So many squares of 4 by 4.)
    let squares = usize::from(SIDE / 4).pow(2);
    let fine = [&[0xFF; 4][..], &[1; 128]].concat().repeat(squares / 32);
    let head = [0; 4];
    let all = [
        ("nothing", Codec::Rle, 8, vec![0, 1]),
        ("cinepak, one square", Codec::Cinepak, 24, cinepak(&[0].repeat(1 << 15))),
        ("cinepak, four", Codec::Cinepak, 24, cinepak(&fine)),
        (
            "video 1, eight colours",
            Codec::Video1,
            8,
            [0x5A, 0x9A, 1, 2, 3, 4, 5, 6, 7, 8].repeat(squares),
        ),
        ("video 1, 16 bits", Codec::Video1, 16, [0x5A, 0x5A, 1, 2, 3, 4].repeat(squares)),
        ("rle, one by one", Codec::Rle, 8, [[1, 7].repeat(512), vec![0, 0]].concat().repeat(512)),
        ("rle, 4 bits", Codec::Rle, 4, [[255, 0x17].repeat(3), vec![0, 0]].concat().repeat(512)),
        ("rle, far past the edge", Codec::Rle, 4, [255, 0x17].repeat(1 << 17)),
        ("rle, steps of nothing", Codec::Rle, 8, [0, 2, 0, 0].repeat(1 << 18)),
        (
            "animation, one by one",
            Codec::Animation,
            24,
            animation(&[&[1][..], &[1, 9, 8, 7].repeat(512), &[255]].concat()),
        ),
        ("animation, one bit", Codec::Animation, 1, animation(&[0x80, 0xE0, 0x55, 0x55])),
        (
            "animation, steps to and fro",
            Codec::Animation,
            8,
            animation(&[&[1][..], &[0, 2, 0, 0].repeat(512), &[255]].concat()),
        ),
        (
            "animation, over and over",
            Codec::Animation,
            8,
            animation(&[&[1][..], &[0x81, 1, 2, 3, 4, 0, 0].repeat(128), &[255]].concat()),
        ),
        (
            "video, four colours",
            Codec::Video,
            16,
            [&head[..], &[0xC0, 1, 2, 3, 4, 5, 6, 7, 8].repeat(squares)].concat(),
        ),
        ("video, sixteen", Codec::Video, 16, [&head[..], &[0x12; 32].repeat(squares)].concat()),
        (
            "graphics, two colours",
            Codec::Graphics,
            8,
            [&head[..], &[0x80, 1, 2, 3, 4].repeat(squares)].concat(),
        ),
        (
            "graphics, eight",
            Codec::Graphics,
            8,
            [&head[..], &[0xC0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 9, 9, 9, 9, 9].repeat(squares)].concat(),
        ),
        (
            "graphics, again and again",
            Codec::Graphics,
            8,
            [&head[..], &[0x60, 1, 0x60, 2], &[0x5F, 255].repeat(squares / 512)].concat(),
        ),
    ];
    let more = [
        ("screen, nothing sent", Codec::Screen, 24, screen(&[], &[])),
        ("screen, as it is", Codec::Screen, 24, screen(&[], &[7; 768])),
        ("screen 2, two bytes each", Codec::Screen2, 24, screen(&[0x10], &[0x85; 512])),
        ("screen 2, one", Codec::Screen2, 24, screen(&[0x10], &[5; 256])),
    ];
    let go = AtomicBool::new(false);
    for (name, codec, bits, own) in all.into_iter().chain(more) {
        let palette = (bits <= 8).then_some([[7; 3]; 256]);
        let (width, height) = (SIDE.into(), SIDE.into());
        let setup = Setup { codec, width, height, bits, palette };
        let (mut look, mut make) = (f64::MAX, f64::MAX);
        for _ in 0..4 {
            let mut run = Run::new(Limits::default(), &setup).unwrap();
            let (mut work, from) = (0, on_processor());
            for _ in 0..TIMES {
                run.push(&own).unwrap();
                work += run.spent();
            }
            look = look.min((on_processor() - from) / work as f64);
            let (mut work, from) = (0, on_processor());
            for _ in 0..TIMES {
                run.let_go(0);
                run.picture(0, |_| &own, &go).unwrap();
                work += run.spent();
            }
            make = make.min((on_processor() - from) / work as f64);
        }
        eprintln!("{name}: {look:.2} and {make:.2} ns a unit");
        assert!(look.max(make) <= 4.0, "{name}: {look:.2} and {make:.2} ns a unit");
    }
}
