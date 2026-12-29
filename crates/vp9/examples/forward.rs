//! How long it takes to decode a film from its first picture on: `forward FILM.ivf COUNT FROM THREADS AHEAD [raw]`. Of so many samples it passes
//! over some first (what comes then has to begin anew), and has so many frames begun ahead. With `raw` the samples of all pictures are
//! written, as `ffmpeg -f rawvideo` does, for whoever compares them.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a tool for whoever works on this crate, whose input is its own"
)]

use paranoid_vp9::{Limits, Picture, Run, Samples};
use std::io::Write as _;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

/// So many pictures are held.
const HELD: u64 = 16;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let film = std::fs::read(&args[0]).unwrap();
    let [count, from, threads, ahead] =
        [1, 2, 3, 4].map(|i| args.get(i).map_or(i / 3, |own| own.parse::<usize>().unwrap()));
    let is_raw = args.get(5).is_some_and(|own| own == "raw");
    let all = samples(&film);
    let film = &all[from..];
    // (Room for as many pictures as a player may hold: so that memory is used again, and not always new.)
    let mut heads = Run::new(Limits::default());
    let mut largest = 0;
    for (own, which) in film.iter().zip(0..) {
        let _said = heads.push(own);
        let size =
            heads.header(which).map_or(0, |own| u64::from(own.width) * u64::from(own.height));
        largest = largest.max(size);
    }
    let max_pixels = largest * HELD;
    let run = Run::new(Limits { max_work: u64::MAX, max_pixels, ..Limits::default() });
    #[cfg(feature = "threads")]
    let run = run.on_threads(std::num::NonZeroUsize::new(threads).unwrap());
    #[cfg(not(feature = "threads"))]
    assert_eq!(threads, 1, "without the feature there is one");
    let mut run = run;
    run.read_ahead(ahead);
    let count = count.min(film.len());
    for own in film.iter().take(count + ahead) {
        let _said = run.push(own);
    }
    let (begun, stop) = (Instant::now(), AtomicBool::new(false));
    let mut times = Vec::new();
    for which in 0..count {
        let from = Instant::now();
        // (What comes is worth more than all that was shown.)
        let own = run
            .picture_by(
                which,
                |own| film[own],
                &stop,
                |own| if own >= which { 20_000 } else { 10_000 } - own.abs_diff(which) as u64,
            )
            .unwrap_or(None);
        times.push(from.elapsed().as_secs_f64() * 1000.0);
        if let Some(own) = own.filter(|_| is_raw) {
            write(&own);
        }
    }
    let all = begun.elapsed().as_secs_f64();
    let slowest = (0..count).max_by(|a, b| times[*a].total_cmp(&times[*b])).unwrap_or(0);
    times.sort_by(f64::total_cmp);
    let of = |part: usize| times[(count - 1) * part / 100];
    eprintln!(
        "{:.1} a second; ms: {:.1} half, {:.1} of 95, {:.1} most (picture {slowest})",
        count as f64 / all,
        of(50),
        of(95),
        of(100)
    );
}

fn write(own: &Picture) {
    let mut out = std::io::stdout().lock();
    for plane in &own.planes {
        match &plane.samples {
            Samples::Narrow(own) => out.write_all(own).unwrap(),
            Samples::Wide(own) => {
                let all: Vec<u8> = own.iter().flat_map(|own| own.to_le_bytes()).collect();
                out.write_all(&all).unwrap();
            }
        }
    }
}

/// The samples of a file of IVF, but for the last if it is cut off.
fn samples(film: &[u8]) -> Vec<&[u8]> {
    let mut all = Vec::new();
    let mut rest = film.strip_prefix(b"DKIF").unwrap().get(28..).unwrap();
    while let Some((head, after)) = rest.split_first_chunk::<12>() {
        let long = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
        let Some((own, after)) = after.split_at_checked(usize::try_from(long).unwrap()) else {
            break;
        };
        all.push(own);
        rest = after;
    }
    all
}
