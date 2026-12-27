//! Films made by lot: headers that say anything they can, and after them bits by chance, which is all kinds of squares, vectors and numbers, each as
//! often as the probabilities have it. Against what `libvpx` makes of them, as its decoder is what others are measured by. (Its encoder as `FFmpeg`
//! drives it makes no hidden frames, nor vectors that are turned round, nor segments that stay as they were.)
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made films, where a failure is a test failure"
)]

#[path = "vpx/lots.rs"]
mod made;
mod vpx;

use made::{Lot, Seen, frame};
use paranoid_vp8::{Limits, Run};
use std::sync::atomic::AtomicBool;
use vpx::{Asked, Drawn, plain, wanted_by};

/// As many bytes as a square may need: 400 numbers, of some 20 bits at the most.
const EACH: u32 = 1100;

/// A film in which `libvpx` leaves the colours of a square as they were in its memory: in version 3, where a vector just within what it allows is not
/// so any more when it is rounded to whole samples.
const ODD: u32 = 15;

fn check(seeds: std::ops::Range<u32>) {
    let mut seen = Seen::default();
    for seed in seeds {
        if seed == ODD {
            continue;
        }
        let mut lot = Lot::new(seed);
        let version = seed % 4;
        let size = (lot.below(90) + 1, lot.below(70) + 1);
        let mut samples = Vec::new();
        for at in 0..14 {
            let key = at == 0 || lot.once(12);
            samples.push(frame(&mut lot, key, version, size, &mut seen, EACH));
        }
        let asked = Asked { drawn: Drawn::Noise, size, coarse: 0, count: 0, by: (0, 0), more: "" };
        let wanted = wanted_by("libvpx", asked, &samples);
        let mut run = Run::new(Limits::default());
        for sample in &samples {
            let said = run.push(sample).unwrap();
            assert_eq!(said.shows, said.sound);
        }
        let (go, mut own) = (AtomicBool::new(false), Vec::new());
        for at in 0..samples.len() {
            let picture = run.picture(at, |at| &samples[at], &go).unwrap();
            let Some(picture) = picture else { continue };
            assert!(picture.complete, "{seed} {at}");
            let from = own.len();
            plain(&picture, &mut own);
            assert!(
                own.get(from..) == wanted.get(from..own.len()),
                "film {seed}, version {version}, {size:?}, sample {at}"
            );
        }
        assert_eq!(own.len(), wanted.len(), "{seed}");
    }
    assert!(
        seen.hidden > 9
            && seen.old_parts > 9
            && seen.later > 9
            && seen.swapped > 9
            && seen.passing > 9,
        "{seen:?}"
    );
}

#[test]
fn films_by_lot() {
    check(0..24);
}

#[test]
fn more_films_by_lot() {
    check(24..48);
}
