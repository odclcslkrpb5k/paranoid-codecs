//! Films of `libvpx` with each of its tools, against what `FFmpeg`'s own decoder makes of them.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made films, where a failure is a test failure"
)]

mod vpx;

use paranoid_vp8::{Limits, Run};
use std::sync::atomic::AtomicBool;
use vpx::{Asked, Drawn, film, plain, wanted};

fn check(asked: Asked) {
    let samples = film(asked);
    let wanted = wanted(asked, &samples);
    let mut run = Run::new(Limits::default());
    let mut shown = 0;
    for sample in &samples {
        let said = run.push(sample).unwrap();
        assert_eq!(said.shows, said.sound, "{asked:?}");
        shown += usize::from(said.shows);
    }
    assert_eq!(shown, asked.count, "{asked:?}");
    let go = AtomicBool::new(false);
    let mut own = Vec::new();
    for at in 0..samples.len() {
        let Some(picture) = run.picture(at, |at| &samples[at], &go).unwrap() else { continue };
        assert!(picture.complete, "{asked:?} {at}");
        let from = own.len();
        plain(&picture, &mut own);
        assert!(own.get(from..) == wanted.get(from..own.len()), "{asked:?}: sample {at}");
    }
    assert_eq!(own.len(), wanted.len(), "{asked:?}");
}

/// Something of all: two passes, hidden pictures.
const PLAIN: Asked = Asked {
    drawn: Drawn::Waves,
    size: (178, 144),
    coarse: 30,
    count: 10,
    by: (3, 1),
    more: "-lag-in-frames 8 -auto-alt-ref 1 -cpu-used 0",
};

/// All filters between samples and both of edges.
#[test]
fn all_versions() {
    for more in ["-profile:v 0", "-profile:v 1", "-profile:v 2", "-profile:v 3"] {
        for (drawn, coarse) in
            [(Drawn::Waves, 12), (Drawn::Noise, 40), (Drawn::Noise, 4), (Drawn::Soft, 50)]
        {
            check(Asked { drawn, coarse, more, by: (5, 3), ..PLAIN });
        }
    }
}

/// (Two tests, so that they run at the same time.)
fn tools(drawn: Drawn) {
    for more in [
        PLAIN.more,
        "-slices 2",
        "-slices 4",
        "-slices 8 -error-resilient 1",
        "-error-resilient default+partitions",
        "-sharpness 3",
        "-sharpness 7",
        "-static-thresh 1000",
        "-screen-content-mode 1 -deadline realtime -cpu-used 5 -lag-in-frames 0",
        "-deadline best -lag-in-frames 9 -auto-alt-ref 1 -arnr-maxframes 5 -arnr-strength 3",
        "-deadline realtime -cpu-used 8 -qmin 4 -qmax 56 -b:v 200k",
        "-g 3",
    ] {
        check(Asked { drawn, more, ..PLAIN });
    }
}

#[test]
fn all_tools() {
    tools(Drawn::Waves);
}

#[test]
fn all_tools_on_letters() {
    tools(Drawn::Screen);
}

/// Frames that end in the middle of a square, and ones smaller than what filters and vectors reach over.
#[test]
fn all_sizes() {
    for size in [(1, 1), (2, 9), (8, 8), (9, 7), (17, 33), (65, 63), (63, 66), (130, 5), (3, 200)] {
        for coarse in [20, 55] {
            check(Asked { size, coarse, by: (5, 7), count: 5, ..PLAIN });
        }
    }
}
