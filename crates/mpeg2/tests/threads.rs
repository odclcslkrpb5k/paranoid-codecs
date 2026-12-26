//! Threads (the `threads` feature) change nothing but time: neither pictures, whole or damaged, nor errors, nor the work.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made films, where a failure is a test failure"
)]

mod made;

use made::{Asked, Lot, film};
use paranoid_mpeg2::{Error, Limits, Picture, Run};
use std::num::NonZeroUsize;
use std::sync::atomic::AtomicBool;

type All = Vec<(Result<Option<Picture>, Error>, u64)>;

fn all(samples: &[Vec<u8>], threads: usize, limits: Limits) -> All {
    let mut run = Run::new(limits).on_threads(NonZeroUsize::new(threads).unwrap());
    for sample in samples {
        let _said = run.push(sample);
    }
    let go = AtomicBool::new(false);
    let get = |at| (run.picture(at, |at| &samples[at], &go), run.spent());
    (0..samples.len()).map(get).collect()
}

#[test]
fn threads_change_nothing_but_time() {
    let mut lot = Lot::new(3);
    let mut damaged = 0;
    for seed in 1..10 {
        let (size, is_two) = ((320, 32 * (1 + u32::try_from(seed).unwrap())), seed != 5);
        let fields = if is_two { 2 } else { 0 };
        let mut samples = film(Asked { seed, is_two, size, fields, ..Asked::default() });
        for is_changed in [false, true] {
            if is_changed {
                for sample in &mut samples {
                    let long = u32::try_from(sample.len()).unwrap();
                    let at = usize::try_from(long / 8 + lot.below(long / 2)).unwrap();
                    sample[at] ^= 0x55;
                }
            }
            let alone = all(&samples, 1, Limits::default());
            let whole = |own: &&(Result<Option<Picture>, Error>, u64)| {
                own.0.as_ref().is_ok_and(|own| own.as_ref().is_some_and(|own| own.complete))
            };
            let count = alone.iter().filter(whole).count();
            damaged += alone.len() - count;
            assert!(is_changed || count == alone.len());
            for threads in [2, 3, 7, 40] {
                assert!(all(&samples, threads, Limits::default()) == alone, "{seed} {threads}");
            }
        }
        let few = Limits { max_work: 1 << 21, ..Limits::default() };
        assert!(all(&samples, 3, few) == all(&samples, 1, few), "{seed}");
    }
    assert!(damaged > 30, "{damaged}");
}
