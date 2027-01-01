//! Threads change when a picture is there, and nothing else.
#![expect(clippy::unwrap_used, reason = "a test: made films, where a failure is a test failure")]

mod films;

use films::{Lot, films};
use paranoid_h264::{Error, Limits, Picture, Row, Run, Samples, Still};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, Ordering};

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

/// Whether a picture that lies where it was decoded is as its copy.
fn is_same(still: &Still, whole: &Picture) -> bool {
    let rows = whole.planes.iter().zip(0..).all(|(own, plane)| {
        let wide = own.width.max(1);
        still.size(plane) == (own.width, own.height)
            && match &own.samples {
                Samples::Narrow(all) => all
                    .chunks(wide)
                    .zip(0..)
                    .all(|(row, y)| still.row(plane, y) == Row::Narrow(row)),
                Samples::Wide(all) => {
                    all.chunks(wide).zip(0..).all(|(row, y)| still.row(plane, y) == Row::Wide(row))
                }
            }
    });
    let after = [still.row(0, still.size(0).1), still.row(3, 0)];
    let is_none = after.iter().all(|own| matches!(own, Row::Narrow([]) | Row::Wide([])));
    let own = (&still.info, still.fields, still.complete, still.planes(), still.size(3));
    let other = (&whole.info, whole.fields, whole.complete, whole.planes.len(), (0, 0));
    rows && is_none && own == other
}

/// Several threads may read the rows of one picture at once, as a player does that paints on them.
#[test]
fn a_still_can_be_shared() {
    fn shared<T: Send + Sync>() {}
    shared::<Still>();
}

/// As a player asks: one after the other, with some begun ahead of their time, now and then somewhere else; and it stops in between, and goes on
/// where it was.
#[test]
fn what_is_begun_ahead_is_as_if_it_were_not() {
    let mut lot = Lot(7);
    let mut stopped = 0;
    for film in &films("") {
        let whole = all(&film.samples, (1, 0), Limits::default());
        let whole: Vec<_> = whole.into_iter().rev().map(|own| own.0).collect();
        // (Room for what one needs, and not much more; and for all. A frame is 96 by 64.)
        for (room, threads) in [(18, 2), (20, 4), (100, 3), (100, 8)] {
            let limits = Limits { max_pixels: 96 * 64 * room, ..Limits::default() };
            let mut run = Run::new(limits).on_threads(NonZeroUsize::new(threads).unwrap());
            run.read_ahead(1 + lot.below(5));
            for sample in &film.samples {
                let _said = run.push(sample);
            }
            let mut at = 0;
            for _ in 0..12 {
                let count = film.samples.len();
                at = if lot.below(5) == 0 { lot.below(count) } else { (at + 1) % count };
                // (And on another number of threads each time: what was begun by some is gone on with by others.)
                run.set_threads(NonZeroUsize::new(1 + lot.below(threads)).unwrap());
                let mut again = lot.below(3);
                loop {
                    let stop = AtomicBool::new(false);
                    let is_now = lot.below(3);
                    let each = |left: usize| {
                        stop.store(again > 0 && left <= 1 + is_now, Ordering::Relaxed);
                    };
                    let data = |at: usize| film.samples.get(at).unwrap().as_slice();
                    let own = run.still(at, data, &stop, |_| 0, each);
                    assert!(run.held() <= limits.max_pixels);
                    if own.as_ref().err() == Some(&Error::Stopped) {
                        stopped += 1;
                        again -= 1;
                        continue;
                    }
                    let is_like = match (&own, whole.get(at).unwrap()) {
                        (Ok(Some(own)), Ok(Some(whole))) => is_same(own, whole),
                        (Ok(None), Ok(None)) => true,
                        (Err(own), Err(whole)) => own == whole,
                        _ => false,
                    };
                    assert!(is_like, "{} {at}, {threads} in {room}: {own:?}", film.name);
                    break;
                }
            }
        }
    }
    assert!(stopped > 100, "{stopped}");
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

/// What is shown where a picture is damaged hangs on little that was read before the damage: so this takes many films that are, of pairs of
/// macroblocks that may be of fields, whose slices are read apart.
#[test]
fn damaged_pairs_are_the_same_read_apart() {
    let mut lot = Lot(5);
    let mut damaged = 0;
    for mut film in (0..40).flat_map(|_| films("fields")) {
        for sample in &mut film.samples {
            let place = lot.below(sample.len());
            *sample.get_mut(place).unwrap() ^= 1 << lot.below(8);
        }
        let one = all(&film.samples, (1, 0), Limits::default());
        damaged +=
            one.iter().filter(|own| matches!(&own.0, Ok(Some(own)) if !own.complete)).count();
        let other = all(&film.samples, (2, 0), Limits::default());
        for ((own, other), at) in one.iter().zip(&other).rev().zip(0..) {
            assert!(own == other, "{} {at}", film.name);
        }
    }
    assert!(damaged > 1000, "{damaged}");
}
