//! Threads change when a picture is there, and nothing else.
#![expect(clippy::unwrap_used, reason = "a test: made films, where a failure is a test failure")]

mod vpx;

use paranoid_vp9::{Error, Limits, Picture, Run};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use vpx::{Asked, Drawn, film};

type All = Vec<(Result<Option<Picture>, Error>, u64)>;

/// How many pictures each film has: enough for some that are made of others, which are made of others.
const COUNT: usize = 9;

/// What is said of each picture, asked for in turn, and how much work it was.
fn all(samples: &[Vec<u8>], threads: usize, limits: Limits) -> All {
    let mut run = Run::new(limits).on_threads(NonZeroUsize::new(threads).unwrap());
    for sample in samples {
        let _said = run.push(sample);
    }
    let go = AtomicBool::new(false);
    let one = |at: usize| {
        let data = |at: usize| samples.get(at).map(Vec::as_slice).unwrap_or_default();
        (run.picture(at, data, &go), run.spent())
    };
    // (The last first: so that there is much to do at once.)
    (0..samples.len()).rev().map(one).collect()
}

fn films() -> Vec<Vec<Vec<u8>>> {
    let plain = Asked {
        drawn: Drawn::Waves,
        size: (200, 136),
        layout: 0,
        depth: 8,
        coarse: 30,
        count: COUNT,
        by: (3, 1),
        more: "-lag-in-frames 8 -auto-alt-ref 1 -cpu-used 2",
    };
    [
        plain,
        // (Two columns of tiles: they are read at the same time.)
        Asked { drawn: Drawn::Noise, size: (512, 72), more: "-tile-columns 1", ..plain },
        Asked { depth: 10, layout: 2, ..plain },
        Asked { drawn: Drawn::Screen, layout: 3, more: "-tile-rows 1", ..plain },
    ]
    .map(film)
    .into()
}

#[test]
fn threads_change_nothing_but_time() {
    let mut chance = 0x9E37_79B9u32;
    let mut below = |most: usize| {
        chance ^= chance << 13;
        chance ^= chance >> 17;
        chance ^= chance << 5;
        usize::try_from(chance).unwrap() % most
    };
    let (mut refused, mut damaged) = (0, 0);
    let films = films();
    // (Six rounds, each with other damage.)
    let turns = (0..6).flat_map(|_| &films).zip(0..);
    for (film, turn) in turns {
        let mut samples = film.clone();
        // Every second one is damaged; and every third may cost no more than so much.
        if turn % 2 == 1 {
            for _ in 0..3 {
                let own = below(samples.len());
                let own = &mut samples[own];
                let place = below(own.len());
                own[place] ^= 1 << below(8);
            }
        }
        let max_work = if turn % 3 == 2 { 1 << 21 } else { 1 << 30 };
        let limits = Limits { max_side: 512, max_pixels: 1 << 19, max_work };
        let one = all(&samples, 1, limits);
        refused += one.iter().filter(|own| own.0 == Err(Error::WorkLimit)).count();
        damaged +=
            one.iter().filter(|own| matches!(&own.0, Ok(Some(own)) if !own.complete)).count();
        for how in [2, 3, 8] {
            let other = all(&samples, how, limits);
            for ((own, other), at) in one.iter().zip(&other).rev().zip(0..) {
                // (Said in short: a picture has thousands of numbers.)
                let short = |own: &Result<Option<Picture>, Error>| {
                    own.as_ref().map(|own| own.as_ref().map(|own| own.complete)).map_err(|own| *own)
                };
                assert!(
                    own == other,
                    "film {turn}, {at} by {how:?}: {:?} {}, {:?} {}",
                    short(&own.0),
                    own.1,
                    short(&other.0),
                    other.1
                );
            }
        }
    }
    assert!(refused > 20 && damaged > 20, "{refused} {damaged}");
}

/// A run with the headers of all samples; those that cannot be read count all the same.
fn run(film: &[Vec<u8>], threads: usize, ahead: usize) -> Run {
    let mut run = Run::new(Limits::default()).on_threads(NonZeroUsize::new(threads).unwrap());
    run.read_ahead(ahead);
    for own in film {
        let _said = run.push(own);
    }
    run
}

/// All pictures in some order, the same as `wanted`; and each is asked for a first time by one who wants it no more some time later, on a thread of
/// its own: whatever is left then must not be missing after.
fn in_order(
    run: &mut Run,
    film: &[Vec<u8>],
    order: &[usize],
    wanted: &[Option<Picture>],
    name: &str,
) {
    let of = |which: usize| film.get(which).map_or(&[][..], |own| &own[..]);
    for (turn, &which) in order.iter().enumerate() {
        let stop = AtomicBool::new(false);
        #[expect(clippy::disallowed_methods, reason = "a test: someone who wants it no more")]
        std::thread::scope(|scope| {
            #[expect(clippy::disallowed_methods, reason = "a test: someone who wants it no more")]
            scope.spawn(|| {
                std::thread::sleep(std::time::Duration::from_micros(
                    u64::try_from(turn).unwrap() % 7 * 300,
                ));
                stop.store(true, Ordering::Relaxed);
            });
            match run.picture(which, of, &stop) {
                Ok(own) => assert!(Some(&own) == wanted.get(which), "{name}: {which}, in time"),
                Err(why) => assert_eq!(why, Error::Stopped, "{name}: {which}"),
            }
        });
        // (What was begun by some threads is gone on with by others.)
        run.set_threads(NonZeroUsize::new(1 + turn % 4).unwrap());
        let own = run.picture(which, of, &AtomicBool::new(false));
        assert!(own.ok().as_ref() == wanted.get(which), "{name}: {which}");
    }
}

#[test]
fn frames_begun_ahead_are_the_same() {
    for (film, turn) in films().into_iter().zip(0..) {
        let mut film = film;
        let count = film.len();
        let forward: Vec<usize> = (0..count).collect();
        let around = [count - 1, 3, 7, 0, 5, 4, count - 1, 1];
        for is_damaged in [false, true] {
            if is_damaged {
                let half = film[2].len() / 2;
                film[2].truncate(half);
            }
            let alone = all(&film, 1, Limits::default()).into_iter().rev();
            let alone: Vec<_> = alone.map(|own| own.0.unwrap()).collect();
            for (threads, ahead) in [(1, 0), (1, 3), (2, 0), (3, 2), (5, 4)] {
                let name = format!("{turn}, {threads} threads, {ahead} ahead, {is_damaged}");
                in_order(&mut run(&film, threads, ahead), &film, &forward, &alone, &name);
                in_order(&mut run(&film, threads, ahead), &film, &around, &alone, &name);
            }
        }
    }
}
