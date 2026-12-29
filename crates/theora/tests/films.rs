//! Films of `libtheora`, against what `FFmpeg`'s own decoder makes of them.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made films, where a failure is a test failure"
)]

mod made;

use made::{Asked, Drawn, film, plain, run, wanted};
use paranoid_theora::Limits;
use std::sync::atomic::AtomicBool;

fn check(asked: Asked) {
    let packets = film(asked);
    let samples = &packets[3..];
    let wanted = wanted(asked.colours, &packets);
    let mut run = run(&packets, Limits::default());
    assert_eq!((run.head().width, run.head().height), asked.size);
    for sample in samples {
        let said = run.push(sample).unwrap();
        assert!(said.shows && said.sound, "{asked:?}");
    }
    let go = AtomicBool::new(false);
    let mut own = Vec::new();
    for at in 0..samples.len() {
        let picture = run.picture(at, |at| &samples[at], &go).unwrap().unwrap();
        assert!(picture.complete, "{asked:?} {at}");
        // (`FFmpeg` shows nothing for those that say that all is as it was.)
        if samples[at].is_empty() {
            continue;
        }
        let from = own.len();
        plain(&picture, &mut own);
        assert!(own.get(from..) == wanted.get(from..own.len()), "{asked:?}: sample {at}");
    }
    assert_eq!(own.len(), wanted.len(), "{asked:?}");
}

const PLAIN: Asked = Asked {
    drawn: Drawn::Waves,
    size: (178, 144),
    colours: "yuv420p",
    good: 6,
    count: 10,
    by: (3, 1),
    more: "-g 100",
};

/// Each kind of colours, from the worst to the best there is.
#[test]
fn all_colours() {
    for colours in ["yuv420p", "yuv422p", "yuv444p"] {
        for (drawn, good) in [
            (Drawn::Waves, 0),
            (Drawn::Waves, 7),
            (Drawn::Noise, 3),
            (Drawn::Noise, 10),
            (Drawn::Soft, 2),
            (Drawn::Screen, 9),
        ] {
            check(Asked { drawn, colours, good, by: (5, 3), ..PLAIN });
        }
    }
}

/// Little that changes, much, and frames that begin anew.
#[test]
fn all_tools() {
    for drawn in [Drawn::Waves, Drawn::Screen, Drawn::Soft] {
        for (by, more) in [
            ((0, 0), "-g 100"),
            ((1, 0), "-g 100 -speed_level 0"),
            ((40, 23), "-g 100"),
            ((3, 1), "-g 3 -speed_level 2"),
            ((2, 5), "-g 100 -b:v 300k"),
        ] {
            check(Asked { drawn, by, more, ..PLAIN });
        }
    }
}

/// Frames that end in the middle of a square.
#[test]
fn all_sizes() {
    for size in [(18, 18), (18, 34), (66, 62), (130, 18), (48, 200), (34, 98)] {
        for colours in ["yuv420p", "yuv422p", "yuv444p"] {
            check(Asked { size, colours, good: 5, by: (5, 7), count: 5, ..PLAIN });
        }
    }
}

/// So large, with so little that changes, that runs of squares of which nothing is told are as long as one can be.
#[test]
fn a_large_film_of_little() {
    let large = Asked { size: (3840, 2160), count: 3, by: (1, 0), good: 2, ..PLAIN };
    check(Asked { drawn: Drawn::Spot, ..large });
}
