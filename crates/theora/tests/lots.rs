//! Films by lot, against what `FFmpeg`'s own decoder makes of them.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made films, where a failure is a test failure"
)]

#[path = "made/lots.rs"]
mod lots;
mod made;

use lots::{Kind, Maker};
use made::{plain, run, wanted};
use paranoid_theora::Limits;
use std::sync::atomic::AtomicBool;

fn check(seed: u32, kind: Kind) {
    let (mut maker, mut packets) = Maker::new(seed, kind);
    packets.extend((0..6).map(|at| maker.frame(at % 4 == 0)));
    let samples = &packets[3..];
    let colours = ["yuv420p", "", "yuv422p", "yuv444p"];
    let wanted = wanted(colours[usize::try_from(kind.colours).unwrap()], &packets);
    let mut run = run(&packets, Limits::default());
    for sample in samples {
        run.push(sample).unwrap();
    }
    let mut own = Vec::new();
    for at in 0..samples.len() {
        let go = AtomicBool::new(false);
        let picture = run.picture(at, |at| &samples[at], &go).unwrap().unwrap();
        assert!(picture.complete, "{seed} {kind:?} {at}");
        let from = own.len();
        plain(&picture, &mut own);
        assert!(own.get(from..) == wanted.get(from..own.len()), "{seed} {kind:?}: sample {at}");
    }
    assert_eq!(own.len(), wanted.len(), "{seed} {kind:?}");
}

#[test]
fn films_by_lot() {
    for seed in 0..60 {
        let squares = [(5, 3), (2, 2), (9, 7), (4, 6)][usize::try_from(seed % 4).unwrap()];
        let colours = [0, 2, 3][usize::try_from(seed % 3).unwrap()];
        let many = [2, 3, 6][usize::try_from(seed / 3 % 3).unwrap()];
        check(seed, Kind { squares, colours, many });
    }
}
