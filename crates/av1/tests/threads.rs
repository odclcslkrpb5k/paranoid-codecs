//! Reading on threads (the `threads` feature) gives exactly what reading on one gives: the same picture or error, and the same
//! work, for frames of one tile and of many, with all that tiles hand on to the frame; damaged ones included, whatever the limits.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made frames and their comparison, where a failure is a test failure"
)]

mod aom;

use aom::{Asked, Drawn, film, frame};
use paranoid_av1::{
    Choice, Decoder, Error, Limits, Picture, Run, decode_choice, decode_choice_threads,
};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, Ordering};

const PLAIN: Asked =
    Asked { drawn: Drawn::Waves, size: (420, 260), layout: 0, depth: 8, coarse: 40, more: "" };

/// What one thread gives, and its work, after more gave the same.
fn agrees(name: &str, data: &[u8], limits: Limits) -> (Result<Picture, Error>, u64) {
    let mut one = 0;
    let alone = decode_choice(data, Choice::default(), limits, &mut one);
    for threads in [1, 2, 3, 5] {
        let (mut work, count) = (0, NonZeroUsize::new(threads).unwrap());
        let found = decode_choice_threads(data, Choice::default(), limits, &mut work, count);
        assert!(found == alone, "{name} on {threads} threads is another, or another error");
        assert_eq!(work, one, "{name} on {threads} threads: work");
    }
    (alone, one)
}

/// As it is, cut short, with a byte changed here and there, and with too little work.
fn agrees_always(asked: Asked) {
    let (name, data, limits) = (format!("{asked:?}"), frame(asked), Limits::default());
    let (whole, work) = agrees(&name, &data, limits);
    assert!(whole.unwrap().complete, "{name}");
    let (found, _) = agrees(&name, &data, Limits { max_work: work - 1, ..limits });
    assert_eq!(found, Err(Error::WorkLimit), "{name}");
    let mut damaged = 0;
    for part in 1..8 {
        let at = data.len() * part / 8;
        let (cut, _) = agrees(&format!("{name} cut at {at}"), &data[..at], limits);
        let mut other = data.clone();
        other[at] ^= 0x55;
        let (changed, _) = agrees(&format!("{name} changed at {at}"), &other, limits);
        for found in [cut, changed] {
            damaged += u32::from(found.is_ok_and(|own| !own.complete));
        }
    }
    assert!(damaged > 0, "{name}: no picture was damaged");
}

/// All of them, some at once.
fn checks(all: &[Asked]) {
    #[expect(clippy::disallowed_methods, reason = "a test, of many frames")]
    std::thread::scope(|scope| {
        for part in all.chunks(all.len().div_ceil(6)) {
            #[expect(clippy::disallowed_methods, reason = "a test, of many frames")]
            scope.spawn(|| part.iter().for_each(|&asked| agrees_always(asked)));
        }
    });
}

#[test]
fn threads_change_nothing_but_time() {
    let mut all = Vec::new();
    for (layout, depth) in [(0, 8), (1, 8), (2, 10), (3, 8), (0, 12)] {
        for more in [
            "--sb-size=64",
            "--tile-columns=2 --tile-rows=1 --sb-size=64",
            "--tile-columns=1 --tile-rows=2 --sb-size=64 --enable-restoration=1 --cpu-used=3",
            "--tile-columns=1 --sb-size=128 --deltaq-mode=2 --delta-lf-mode=1",
        ] {
            all.push(Asked { layout, depth, more, ..PLAIN });
        }
    }
    for more in [
        "--tile-columns=2 --superres-mode=1 --superres-denominator=13 --superres-kf-denominator=13 --enable-restoration=1 --sb-size=64",
        "--tile-columns=1 --tile-rows=1 --film-grain-test=5 --sb-size=64",
        "--tile-columns=1 --tile-rows=1 --aq-mode=1 --sb-size=64",
    ] {
        all.push(Asked { more, ..PLAIN });
        all.push(Asked { more, drawn: Drawn::Noise, size: (421, 259), ..PLAIN });
    }
    // (Each tile unlike the others.)
    let more = "--tile-columns=2 --tile-rows=2 --sb-size=64";
    all.push(Asked { drawn: Drawn::Noise, coarse: 10, more, ..PLAIN });
    let more = "--tune-content=screen --sb-size=64 --tile-columns=1 --tile-rows=1 --cpu-used=4";
    for coarse in [0, 25] {
        all.push(Asked { drawn: Drawn::Screen, coarse, more, ..PLAIN });
    }
    all.push(Asked { drawn: Drawn::Colours, more, ..PLAIN });
    checks(&all);
}

/// The pictures of a film, and the work.
fn pictures(film: &[Vec<u8>], threads: usize) -> (Vec<Result<Option<Picture>, Error>>, u64) {
    let threads = NonZeroUsize::new(threads).unwrap();
    let mut decoder = Decoder::new(Limits::default()).on_threads(threads);
    let all = film.iter().map(|data| decoder.picture(data)).collect();
    (all, decoder.spent())
}

#[test]
fn films_are_the_same() {
    // (What a tile leaves is what the next frame begins with, and vectors are found from those of frames before.)
    for (drawn, layout, depth, more) in [
        (Drawn::Waves, 0, 8, "--cpu-used=4 --tile-columns=1 --tile-rows=1 --sb-size=64"),
        (Drawn::Waves, 2, 10, "--cpu-used=4 --tile-columns=2 --sb-size=64 --aq-mode=1"),
        (Drawn::Camera, 0, 8, "--cpu-used=4"),
    ] {
        let mut film = film(Asked { drawn, layout, depth, more, ..PLAIN }, 6);
        let alone = pictures(&film, 1);
        assert!(alone.0.iter().flatten().flatten().all(|own| own.complete), "{more}");
        assert!(alone.0.iter().flatten().flatten().count() == 6, "{more}");
        for threads in [2, 5] {
            assert!(pictures(&film, threads) == alone, "{more} on {threads} threads");
        }
        // And with a frame cut short, of which others are made.
        let half = film[1].len() / 2;
        film[1].truncate(half);
        assert!(pictures(&film, 3) == pictures(&film, 1), "{more}, damaged");
    }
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
                Ok(own) => assert!(own == wanted[which], "{name}: {which}, in time"),
                Err(why) => assert_eq!(why, Error::Stopped, "{name}: {which}"),
            }
        });
        // (What was begun by some threads is gone on with by others.)
        run.set_threads(NonZeroUsize::new(1 + turn % 4).unwrap());
        let own = run.picture(which, of, &AtomicBool::new(false));
        assert!(own == Ok(wanted[which].clone()), "{name}: {which}");
    }
}

#[test]
fn frames_begun_ahead_are_the_same() {
    for (drawn, layout, depth, more) in [
        (Drawn::Waves, 0, 8, "--cpu-used=4 --tile-columns=1 --tile-rows=1 --sb-size=64"),
        (Drawn::Waves, 3, 10, "--cpu-used=4 --sb-size=128 --enable-restoration=1"),
        (Drawn::Camera, 0, 8, "--cpu-used=4 --lag-in-frames=9 --film-grain-test=5"),
        // (Copies within a frame, and frames that are stretched, are made in one go.)
        (Drawn::Screen, 0, 8, "--cpu-used=4 --tune-content=screen --sb-size=64"),
        (Drawn::Camera, 0, 8, "--cpu-used=4 --superres-mode=1 --superres-denominator=13"),
    ] {
        let mut film = film(Asked { drawn, layout, depth, more, ..PLAIN }, 9);
        let forward: Vec<usize> = (0..film.len()).collect();
        let around = [8, 3, 7, 0, 5, 4, 8, 1];
        for is_damaged in [false, true] {
            if is_damaged {
                let half = film[2].len() / 2;
                film[2].truncate(half);
            }
            let alone = pictures(&film, 1).0;
            let alone: Vec<_> = alone.into_iter().map(Result::unwrap).collect();
            for (threads, ahead) in [(1, 0), (1, 3), (2, 0), (3, 2), (5, 4)] {
                let name = format!("{more}, {threads} threads, {ahead} ahead, {is_damaged}");
                in_order(&mut run(&film, threads, ahead), &film, &forward, &alone, &name);
                in_order(&mut run(&film, threads, ahead), &film, &around, &alone, &name);
            }
        }
    }
}

#[test]
fn a_decoder_says_how_many_threads_it_has() {
    let own = Decoder::new(Limits::default()).on_threads(NonZeroUsize::new(3).unwrap());
    assert!(format!("{own:?}").contains("threads: 3"), "{own:?}");
}
