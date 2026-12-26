//! How long it takes until a picture of a film is there, for `tools/seek`. `seek clip PPM WIDTH HEIGHT COUNT` writes a film
//! to encode (Y4M): a photo under a hand-held camera that turns to the side. `seek FILM.obu THREADS` measures.
//! `seek forward FILM.obu COUNT` only decodes so many pictures, for a profile.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::print_stdout,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::many_single_char_names,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a tool for whoever works on this crate, whose input is its own"
)]

use paranoid_av1::{Decoder, Limits, Run};
use std::io::Write as _;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == "clip" {
        let of = |i: usize| args[i].parse::<usize>().unwrap();
        clip(&std::fs::read(&args[1]).unwrap(), (of(2), of(3)), of(4));
    } else if args[0] == "forward" {
        // (For a profile: so many pictures, one after the other.)
        let film = std::fs::read(&args[1]).unwrap();
        let mut decoder = Decoder::new(Limits::default());
        for own in samples(&film).iter().take(args[2].parse().unwrap()) {
            assert!(decoder.picture(own).unwrap().is_some());
        }
    } else {
        measure(&std::fs::read(&args[0]).unwrap(), args[1].parse().unwrap());
    }
}

fn clip(ppm: &[u8], (w, h): (usize, usize), count: usize) {
    let mut parts = ppm.splitn(4, u8::is_ascii_whitespace);
    let mut next = || str::from_utf8(parts.next().unwrap()).unwrap().parse::<usize>();
    assert!(next().is_err());
    let (wide, high) = (next().unwrap(), next().unwrap());
    let all = &ppm[ppm.len() - wide * high * 3..];
    let mut out = std::io::stdout().lock();
    writeln!(out, "YUV4MPEG2 W{w} H{h} F30:1 Ip A1:1 C420jpeg").unwrap();
    let mut chance = 1u32;
    for i in 0..count {
        let t = i as f32 / count as f32;
        let (sway, nod) = ((i as f32 * 0.31).sin() * 3.0, (i as f32 * 0.23).cos() * 2.0);
        let x = t * (wide - w - 16) as f32 + sway + 8.0;
        let y = (high - h) as f32 / 2.0 + nod;
        // Between pixels, and with a sensor's noise.
        let mut at = |px: usize, py: usize, c: usize| {
            let (fx, fy) = (x + px as f32, y + py as f32);
            let (ix, iy, dx, dy) = (fx as usize, fy as usize, fx.fract(), fy.fract());
            let one = |x: usize, y: usize| f32::from(all[(y * wide + x) * 3 + c]);
            let top = one(ix, iy) * (1.0 - dx) + one(ix + 1, iy) * dx;
            let low = one(ix, iy + 1) * (1.0 - dx) + one(ix + 1, iy + 1) * dx;
            chance = chance.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            top * (1.0 - dy) + low * dy + (chance >> 16 & 7) as f32 - 3.5
        };
        let mut planes = [vec![0u8; w * h], vec![0; w * h / 4], vec![0; w * h / 4]];
        for py in 0..h {
            for px in 0..w {
                let [r, g, b] = [0, 1, 2].map(|c| at(px, py, c));
                let light = 0.299 * r + 0.587 * g + 0.114 * b;
                planes[0][py * w + px] = light as u8;
                if px % 2 == 0 && py % 2 == 0 {
                    planes[1][py / 2 * (w / 2) + px / 2] = ((b - light) * 0.564 + 128.0) as u8;
                    planes[2][py / 2 * (w / 2) + px / 2] = ((r - light) * 0.713 + 128.0) as u8;
                }
            }
        }
        out.write_all(b"FRAME\n").unwrap();
        for plane in &planes {
            out.write_all(plane).unwrap();
        }
    }
}

/// The samples of a file of units: each begins with one of kind 2, which is 0x12 0x00.
fn samples(film: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut at = 0;
    while at < film.len() {
        if film[at] >> 3 & 15 == 2 {
            starts.push(at);
        }
        let (mut long, mut shift) = (0usize, 0);
        at += 1 + usize::from(film[at] >> 2 & 1);
        loop {
            let byte = film[at];
            long |= usize::from(byte & 127) << shift;
            (at, shift) = (at + 1, shift + 7);
            if byte < 128 {
                break;
            }
        }
        at += long;
    }
    starts.push(film.len());
    starts.windows(2).map(|own| &film[own[0]..own[1]]).collect()
}

fn said(name: &str, mut all: Vec<f64>) {
    all.sort_by(f64::total_cmp);
    let at = |part: usize| all[(all.len() - 1) * part / 100];
    println!(
        "{name:34} {:4} times: half {:7.1} ms, 95% {:7.1}, all {:7.1}",
        all.len(),
        at(50),
        at(95),
        at(100)
    );
}

fn measure(film: &[u8], threads: usize) {
    let all = samples(film);
    let count = all.len();
    let limits = Limits { max_work: u64::MAX, ..Limits::default() };
    let go = AtomicBool::new(false);
    let ms = |since: Instant| since.elapsed().as_secs_f64() * 1000.0;
    let new = || {
        let run = Run::new(limits);
        #[cfg(feature = "threads")]
        let run = run.on_threads(std::num::NonZeroUsize::new(threads).unwrap());
        run
    };
    let read = || {
        let mut run = new();
        for own in &all {
            assert!(run.push(own).is_ok());
        }
        run
    };
    println!("{count} pictures, {threads} threads");
    let begun = Instant::now();
    let mut run = read();
    println!("headers of all {:.2} ms", ms(begun));
    let time = |run: &mut Run, which: usize| {
        let begun = Instant::now();
        assert!(run.picture(which, |i| all[i], &go).unwrap().is_some());
        ms(begun)
    };
    // From the first to the last, by the decoder that only goes forward, and by this one.
    let decoder = Decoder::new(limits);
    #[cfg(feature = "threads")]
    let decoder = decoder.on_threads(std::num::NonZeroUsize::new(threads).unwrap());
    let mut decoder = decoder;
    let part = count.min(60);
    let begun = Instant::now();
    for own in &all[..part] {
        assert!(decoder.picture(own).is_ok());
    }
    println!("one after the other, Decoder {:.1} ms a picture", ms(begun) / part as f64);
    said("one after the other", (0..part).map(|i| time(&mut run, i)).collect());
    // Anywhere, with nothing there yet; and then again anywhere, one after the other.
    let places = [97, 33, 71, 12, 55].map(|v| v * (count - 1) / 100);
    said("anywhere, cold", places.iter().map(|&i| time(&mut read(), i)).collect());
    let mut chance = 11usize;
    let mut any = || {
        chance = (chance * 1_103_515_245 + 12_345) % (1 << 31);
        (chance >> 8) % count
    };
    let _first = time(&mut run, count - 1);
    said("anywhere, once it was all read", (0..20).map(|_| time(&mut run, any())).collect());
    said("one back, from the end", (1..40).map(|i| time(&mut run, count - 1 - i)).collect());
    said("dragged back, by 7", (1..20).map(|i| time(&mut run, count - 1 - i * 7)).collect());
    said("dragged on, by 7", (0..20).map(|i| time(&mut run, i * 7)).collect());
}
