//! The work meter against the clock (docs/plan.md §3): every kind of input, ordinary and
//! hostile, must cost about the same time per unit charged, so that an allowance means the same
//! thing whatever spends it. Each class is timed in a release build (the gate runs this file with
//! `--release`); the dearest must be within 16 times the cheapest in nanoseconds per unit, and none
//! may cost more than 4 ns a unit.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
#[expect(dead_code, reason = "this file does not run the reference decoder")]
mod common;

use clock::Clock;
use common::{Spec, chunk, compressed_parts, filtered, ihdr, png, samples_per_pixel, value};
use paranoid_png::{Frames, Limits, decode_metered};

fn image(colour: u8, depth: u8, width: u32, height: u32, interlace: bool) -> Spec {
    let count = (width * height) as usize * samples_per_pixel(colour);
    Spec {
        width,
        height,
        colour,
        depth,
        interlace,
        samples: (0..count).map(|i| value(i, 11, depth)).collect(),
        palette: if colour == 3 { (0..=255u8).map(|i| [i, !i, i / 2]).collect() } else { vec![] },
        trns: None,
        filters: vec![0, 1, 2, 3, 4],
        idat_size: 1 << 20,
        extra: Vec::new(),
    }
}

/// Bits written least significant first, as deflate packs them.
#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    bit: u32,
}

impl Bits {
    fn put(&mut self, value: u32, count: u32) {
        for i in 0..count {
            if self.bit == 0 {
                self.out.push(0);
            }
            *self.out.last_mut().unwrap() |= (((value >> i) & 1) as u8) << self.bit;
            self.bit = (self.bit + 1) % 8;
        }
    }
}

/// A zlib stream of `blocks` empty dynamic-Huffman blocks (each about 11 bytes and three tables
/// built), then `data` in a stored block.
fn dynamic_flood(blocks: usize, data: &[u8]) -> Vec<u8> {
    // The order code-length code lengths are sent in (RFC 1951 §3.2.7).
    const ORDER: [usize; 18] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1];
    let mut b = Bits::default();
    for _ in 0..blocks {
        b.put(0, 1); // not final
        b.put(2, 2); // dynamic
        b.put(0, 5); // 257 literal/length codes
        b.put(0, 5); // 1 distance code
        b.put(14, 4); // 18 code-length code lengths
        for symbol in ORDER {
            // Symbols 1 and 18 get 1-bit codes: 1 is "0", 18 is "1".
            b.put(u32::from(symbol == 1 || symbol == 18), 3);
        }
        // Literal 0 and end-of-block get length 1, everything between none; one distance code.
        b.put(0, 1); // length 1 (literal 0)
        b.put(1, 1);
        b.put(127, 7); // 138 zeros
        b.put(1, 1);
        b.put(106, 7); // 117 zeros
        b.put(0, 1); // length 1 (end of block)
        b.put(0, 1); // length 1 (the distance code)
        b.put(1, 1); // end of block: the second of two 1-bit codes
    }
    b.put(1, 1); // final
    b.put(0, 2); // stored
    let mut out = vec![0x78, 0x01];
    out.extend(b.out);
    let len = data.len() as u16;
    out.extend(len.to_le_bytes());
    out.extend((!len).to_le_bytes());
    out.extend(data);
    out.extend(paranoid_inflate::adler32(data).to_be_bytes());
    out
}

/// A PNG of `spec` whose image data is `stream`, in chunks of `size` bytes.
fn with_stream(spec: &Spec, stream: &[u8], size: usize) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend(ihdr(spec, spec.width, spec.height));
    for part in stream.chunks(size) {
        out.extend(chunk(b"IDAT", part));
    }
    out.extend(chunk(b"IEND", &[]));
    out
}

/// An APNG of `frames` frames of one pixel each, after a 1-pixel default image.
fn tiny_frames(frames: u32) -> Vec<u8> {
    let s = image(2, 8, 1, 1, false);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend(ihdr(&s, 1, 1));
    out.extend(chunk(b"acTL", &[frames.to_be_bytes(), 0u32.to_be_bytes()].concat()));
    let part = compressed_parts(&s, 1, 1, &s.samples).concat();
    out.extend(chunk(b"IDAT", &part));
    let mut seq = 0u32;
    for _ in 0..frames {
        let mut fctl = seq.to_be_bytes().to_vec();
        for v in [1u32, 1, 0, 0] {
            fctl.extend(v.to_be_bytes());
        }
        fctl.extend([0, 1, 0, 10, 0, 0]);
        out.extend(chunk(b"fcTL", &fctl));
        let mut fdat = (seq + 1).to_be_bytes().to_vec();
        fdat.extend(&part);
        out.extend(chunk(b"fdAT", &fdat));
        seq += 2;
    }
    out.extend(chunk(b"IEND", &[]));
    out
}

/// One class's decode: the units it was charged.
type Run = Box<dyn Fn() -> u64>;

/// Nanoseconds per unit of work for `run`, which returns the units it was charged: the best of
/// five runs.
fn per_unit(run: &dyn Fn() -> u64) -> (f64, u64) {
    let mut best = f64::MAX;
    let mut units = 0;
    for _ in 0..5 {
        let start = Clock::now();
        units = run();
        best = best.min(start.elapsed().as_nanos() as f64);
    }
    (best / units as f64, units)
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let limits = Limits::default();
    let decode = |data: Vec<u8>| {
        move || {
            let mut work = 0;
            let image = decode_metered(&data, limits, &mut work).unwrap();
            std::hint::black_box(image);
            work
        }
    };
    let one = image(0, 8, 1, 1, false);
    let one_raw = [0u8, 77];
    let mut flood = Vec::new();
    flood.extend(ihdr(&one, 1, 1));
    for _ in 0..200_000 {
        flood.extend(chunk(b"tEXt", b""));
    }
    let mut bomb = one.clone();
    let mut iccp = b"p\0\0".to_vec();
    iccp.extend(miniz_oxide::deflate::compress_to_vec_zlib(&vec![0u8; 64 << 20], 9));
    bomb.extra = vec![chunk(b"iCCP", &iccp)];
    let mut tiny_chunks = image(2, 8, 256, 256, false);
    tiny_chunks.idat_size = 1;
    let frames = tiny_frames(20_000);
    // Stored deflate blocks (compression level 0): since the inflate rewrite each costs about a
    // copy, but every byte is still charged as inflated (Cartouche, 2026-12-21).
    let stored_spec = image(6, 8, 1024, 1024, false);
    let raw = filtered(&stored_spec, 1024, 1024, &stored_spec.samples);
    let stored =
        with_stream(&stored_spec, &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 0), 1 << 16);

    let classes: Vec<(&str, Run)> = vec![
        ("RGB, 8 bits, 1024 square", Box::new(decode(png(&image(2, 8, 1024, 1024, false))))),
        ("indexed, 8 bits", Box::new(decode(png(&image(3, 8, 1024, 1024, false))))),
        ("RGBA, 8 bits, stored blocks", Box::new(decode(stored))),
        ("grey, 1 bit, interlaced", Box::new(decode(png(&image(0, 1, 2048, 2048, true))))),
        ("RGBA, 16 bits, interlaced", Box::new(decode(png(&image(6, 16, 512, 512, true))))),
        ("one-byte IDAT chunks", Box::new(decode(png(&tiny_chunks)))),
        (
            "empty dynamic blocks",
            Box::new(decode(with_stream(&one, &dynamic_flood(100_000, &one_raw), 1 << 20))),
        ),
        (
            "empty ancillary chunks",
            Box::new(decode({
                let mut d = b"\x89PNG\r\n\x1a\n".to_vec();
                d.extend(&flood[..]);
                d.extend(chunk(b"IDAT", &compressed_parts(&one, 1, 1, &one.samples).concat()));
                d.extend(chunk(b"IEND", &[]));
                d
            })),
        ),
        ("an ICC profile bomb", Box::new(decode(png(&bomb)))),
        (
            "20 000 one-pixel APNG frames",
            Box::new(move || {
                let mut played = Frames::new(&frames, limits).unwrap();
                while let Some(f) = played.next_frame().unwrap() {
                    std::hint::black_box(f);
                }
                played.spent()
            }),
        ),
    ];
    let mut rates = Vec::new();
    for (name, run) in &classes {
        let (ns, units) = per_unit(run.as_ref());
        eprintln!("{name:32} {units:>12} units {ns:>8.3} ns/unit");
        rates.push((ns, *name));
    }
    let (cheapest, _) =
        rates.iter().copied().fold((f64::MAX, ""), |a, b| if b.0 < a.0 { b } else { a });
    for ((first, name), (_, run)) in rates.into_iter().zip(&classes) {
        // What is too dear is timed again after a while: it stays so, unless it was the machine that was busy.
        let mut ns = first;
        for _ in 0..6 {
            if ns <= (cheapest * 16.0).min(4.0) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
            ns = ns.min(per_unit(run.as_ref()).0);
        }
        assert!(ns <= cheapest * 16.0, "{name}: {ns:.3} ns/unit, the cheapest {cheapest:.3}");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
