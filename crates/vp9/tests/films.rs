//! Films of `libvpx` with each of its tools, against what `FFmpeg`'s own decoder makes of them.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made films, where a failure is a test failure"
)]

mod vpx;

use paranoid_vp9::{Limits, Run};
use std::sync::atomic::AtomicBool;
use vpx::{Asked, Drawn, film, plain, wanted};

fn check(asked: Asked) {
    let samples = film(asked);
    let wanted = wanted(asked, &samples);
    let mut run = Run::new(Limits::default());
    for sample in &samples {
        assert!(run.push(sample).unwrap().sound, "{asked:?}");
    }
    let go = AtomicBool::new(false);
    let mut own = Vec::new();
    for at in 0..samples.len() {
        let picture = run.picture(at, |at| &samples[at], &go).unwrap().unwrap();
        assert!(picture.complete, "{asked:?} {at}");
        let from = own.len();
        plain(&picture, &mut own);
        assert!(own.get(from..) == wanted.get(from..own.len()), "{asked:?}: picture {at}");
    }
    assert_eq!(own.len(), wanted.len(), "{asked:?}");
}

/// Something of all: two passes, hidden pictures, those made of two.
const PLAIN: Asked = Asked {
    drawn: Drawn::Waves,
    size: (178, 144),
    layout: 0,
    depth: 8,
    coarse: 30,
    count: 10,
    by: (3, 1),
    more: "-lag-in-frames 8 -auto-alt-ref 1 -cpu-used 1",
};

#[test]
fn all_layouts_and_depths() {
    for (layout, depth) in (0..4).flat_map(|layout| [8, 10, 12].map(|depth| (layout, depth))) {
        for (drawn, coarse) in [(Drawn::Waves, 12), (Drawn::Noise, 40), (Drawn::Noise, 1)] {
            check(Asked { layout, depth, drawn, coarse, count: 6, ..PLAIN });
        }
    }
}

/// (Three tests, so that they run at the same time.)
fn tools(drawn: Drawn, depth: u32) {
    for more in [
        "-lossless 1",
        "-tile-columns 1 -frame-parallel 1",
        "-tile-rows 2",
        "-aq-mode 1",
        // (Segments are only made of a film that may take so many bits. Which block is of which is told in the first frame, and then again in some.)
        "-aq-mode 2 -qmin 0 -qmax 63 -b:v 400k",
        "-aq-mode 3 -qmin 0 -qmax 63 -b:v 400k -deadline realtime -cpu-used 5 -lag-in-frames 0",
        "-error-resilient 1",
        "-sharpness 5",
        "-tune-content screen",
        "-cpu-used 0 -deadline best -lag-in-frames 9 -auto-alt-ref 1",
        "-deadline realtime -cpu-used 8",
        "-g 3",
    ] {
        // (Two columns of tiles need 512 samples.)
        let size = if more.contains("columns") { (520, 72) } else { PLAIN.size };
        let coarse = if more.contains("lossless") { 0 } else { PLAIN.coarse };
        check(Asked { drawn, size, depth, coarse, more, ..PLAIN });
    }
}

#[test]
fn all_tools() {
    tools(Drawn::Waves, 8);
}

#[test]
fn all_tools_on_letters() {
    tools(Drawn::Screen, 8);
}

#[test]
fn all_tools_with_ten_bits() {
    tools(Drawn::Waves, 10);
}

/// Frames that end in the middle of eight samples, and ones smaller than what filters and vectors reach over.
#[test]
fn all_sizes() {
    for size in [
        (1, 1),
        (2, 9),
        (8, 8),
        (9, 7),
        (17, 33),
        (65, 63),
        (63, 66),
        (130, 5),
        (3, 200),
        (132, 132),
    ] {
        let soft = Asked { drawn: Drawn::Soft, coarse: 50, ..PLAIN };
        check(Asked { size, count: 5, ..soft });
        for (layout, coarse) in (0..4).flat_map(|layout| [20, 55].map(|coarse| (layout, coarse))) {
            check(Asked { size, layout, coarse, by: (5, 7), count: 5, ..PLAIN });
        }
    }
}
