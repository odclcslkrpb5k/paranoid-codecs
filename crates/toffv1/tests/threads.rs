//! On threads the same is written.

use paranoid_toffv1::{Colours, Encoder, Info, Plane, Samples, Ways};
use std::num::NonZeroUsize;
use std::sync::atomic::AtomicBool;

#[test]
fn threads_change_nothing() {
    let info = Info { width: 300, height: 200, depth: 12, colours: Colours::Rgb, has_alpha: false };
    let all: Vec<u16> =
        (0u16..60_000).map(|own| own.wrapping_mul(40_503) >> (own / 6000 + 4)).collect();
    let plane = Plane { samples: Samples::More(&all), pitch: 300 };
    let go = AtomicBool::new(false);
    for slices in [None, Some((1, 1)), Some((3, 5)), Some((32, 32))] {
        let encoder = Encoder::new(info, &Ways { slices }).unwrap();
        let one = encoder.picture(&[plane; 3], &go).unwrap();
        for threads in [2, 3, 7, 100] {
            let encoder = encoder.clone().on_threads(NonZeroUsize::new(threads).unwrap());
            assert_eq!(encoder.picture(&[plane; 3], &go).as_ref(), Ok(&one), "{threads}");
        }
    }
}
