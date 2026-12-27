//! Threads change when a picture is there, and nothing else.
#![expect(clippy::unwrap_used, reason = "a test: made films, where a failure is a test failure")]

mod films;

use films::{Lot, films};
use paranoid_h264::{Error, Limits, Picture, Run};
use std::num::NonZeroUsize;
use std::sync::atomic::AtomicBool;

type All = Vec<(Result<Option<Picture>, Error>, u64)>;

/// What is said of each picture, asked for in turn, and how much work it was.
fn all(samples: &[Vec<u8>], (threads, ahead): (usize, usize), limits: Limits) -> All {
    let mut run = Run::new(limits).on_threads(NonZeroUsize::new(threads).unwrap());
    run.read_ahead(ahead);
    for sample in samples {
        let _said = run.push(sample);
    }
    let go = AtomicBool::new(false);
    let one = |at| (run.picture(at, |at| samples.get(at).unwrap(), &go), run.spent());
    // (The last first: so that there is much to do at once.)
    (0..samples.len()).rev().map(one).collect()
}

#[test]
fn threads_change_nothing_but_time() {
    let mut lot = Lot(3);
    let (mut refused, mut damaged) = (0, 0);
    // (Five rounds, each with other damage.)
    let all_films = (0..5).flat_map(|_| films(""));
    for (mut film, turn) in all_films.zip(0..) {
        // Every second one is damaged; and every third may cost no more than so much.
        if turn % 2 == 1 {
            for _ in 0..3 {
                let at = lot.below(film.samples.len());
                let own = film.samples.get_mut(at).unwrap();
                let place = lot.below(own.len());
                *own.get_mut(place).unwrap() ^= 1 << lot.below(8);
            }
        }
        let max_work = if turn % 3 == 2 { 125_000 } else { 1 << 26 };
        let limits = Limits { max_side: 512, max_pixels: 1 << 18, max_work };
        let one = all(&film.samples, (1, 0), limits);
        refused += one.iter().filter(|own| own.0 == Err(Error::WorkLimit)).count();
        damaged +=
            one.iter().filter(|own| matches!(&own.0, Ok(Some(own)) if !own.complete)).count();
        for how in [(1, 3), (2, 0), (3, 1), (8, 7)] {
            let other = all(&film.samples, how, limits);
            // (Said in short: a picture has thousands of numbers.)
            let short = |own: &(Result<Option<Picture>, Error>, u64)| {
                (
                    own.0
                        .as_ref()
                        .map(|own| own.as_ref().map(|own| own.complete))
                        .map_err(|own| *own),
                    own.1,
                )
            };
            for ((own, other), at) in one.iter().zip(&other).rev().zip(0..) {
                let (own_, other_) = (short(own), short(other));
                assert!(own == other, "{} {at} by {how:?}: {own_:?}, {other_:?}", film.name);
            }
        }
    }
    assert!(refused > 50 && damaged > 100, "{refused} {damaged}");
}
