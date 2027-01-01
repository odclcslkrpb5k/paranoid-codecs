//! Threads change when a picture is there, and nothing else.
#![expect(clippy::unwrap_used, reason = "a test: made films, where a failure is a test failure")]

mod x265;

use paranoid_hevc::{Error, Limits, Picture, Row, Run, Samples, Still, cut};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use x265::{Asked, Drawn, moving};

type All = Vec<(Result<Option<Picture>, Error>, u64)>;

/// How many pictures each film has: enough for some that are made of others, which are made of others.
const COUNT: usize = 9;

/// What is said of each picture, asked for in turn, and how much work it was.
fn all(samples: &[Vec<u8>], (threads, ahead): (usize, usize), limits: Limits) -> All {
    let mut run = Run::new(limits).on_threads(NonZeroUsize::new(threads).unwrap());
    run.read_ahead(ahead);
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
        layout: 1,
        depth: 8,
        coarse: 24,
        more: "--ctu 16 --bframes 3",
    };
    [
        plain,
        Asked { drawn: Drawn::Noise, more: "--ctu 32 --bframes 3 --slices 2", ..plain },
        Asked { depth: 10, more: "--ctu 64 --bframes 4 --weightb", ..plain },
        Asked { drawn: Drawn::Screen, layout: 3, more: "--ctu 16 --tskip --no-wpp", ..plain },
    ]
    .into_iter()
    .map(|asked| {
        let data = moving(asked, COUNT, (3, 1));
        cut(&data).map(<[u8]>::to_vec).collect()
    })
    .collect()
}

/// Numbers by chance, always the same.
fn lot() -> impl FnMut(usize) -> usize {
    let mut chance = 0x9E37_79B9u32;
    move |most: usize| {
        chance ^= chance << 13;
        chance ^= chance >> 17;
        chance ^= chance << 5;
        usize::try_from(chance).unwrap() % most
    }
}

/// Whether a picture that lies where it was decoded is as its copy.
fn is_same(still: &Still, whole: &Picture) -> bool {
    let sizes = (0..4).map(|plane| still.size(plane));
    let is_like = sizes.eq(whole.planes.iter().map(|own| (own.width, own.height)).chain([(0, 0)]));
    let rows = whole.planes.iter().zip(0..).all(|(own, plane)| match &own.samples {
        Samples::Narrow(all) => {
            all.chunks(own.width).zip(0..).all(|(row, y)| still.row(plane, y) == Row::Narrow(row))
        }
        Samples::Wide(all) => {
            all.chunks(own.width).zip(0..).all(|(row, y)| still.row(plane, y) == Row::Wide(row))
        }
    });
    let after = [still.row(0, still.size(0).1), still.row(3, 0)];
    let is_none = after.iter().all(|own| matches!(own, Row::Narrow([]) | Row::Wide([])));
    let own = (still.width, still.height, still.format, still.complete, still.planes());
    is_like
        && rows
        && is_none
        && own == (whole.width, whole.height, whole.format, whole.complete, whole.planes.len())
}

/// Several threads may read the rows of one picture at once, as a player does that paints on them.
#[test]
fn a_still_can_be_shared() {
    fn shared<T: Send + Sync>() {}
    shared::<Still>();
}

/// As a player asks: in the order in which pictures are shown, with some begun ahead of their time, now and then somewhere else; and it stops in
/// between, and goes on where it was.
#[test]
fn what_is_begun_ahead_is_as_if_it_were_not() {
    let mut below = lot();
    let mut stopped = 0;
    for film in &films() {
        let whole = all(film, (1, 0), Limits::default());
        let whole: Vec<_> = whole.into_iter().rev().map(|own| own.0.unwrap().unwrap()).collect();
        let pixels = u64::from(whole[0].width.next_multiple_of(16));
        let pixels = pixels * u64::from(whole[0].height.next_multiple_of(16));
        // (Room for what one needs, and not much more; and for all.)
        for (room, threads) in [(7, 2), (9, 4), (100, 3), (100, 8)] {
            let limits = Limits { max_pixels: pixels * room, ..Limits::default() };
            let mut run = Run::new(limits).on_threads(NonZeroUsize::new(threads).unwrap());
            run.read_ahead(1 + below(5));
            let mut order = Vec::new();
            for (sample, at) in film.iter().zip(0..) {
                order.push((run.push(sample).unwrap().turn, at));
            }
            order.sort_unstable();
            let mut next = 0;
            for _ in 0..40 {
                next = if below(8) == 0 { below(order.len()) } else { (next + 1) % order.len() };
                let at = order[next].1;
                // (And on another number of threads each time: what was begun by some is gone on with by others.)
                run.set_threads(NonZeroUsize::new(1 + below(threads)).unwrap());
                let mut again = below(3);
                loop {
                    let stop = AtomicBool::new(false);
                    let is_now = below(3);
                    let each = |left: usize| {
                        stop.store(again > 0 && left <= 1 + is_now, Ordering::Relaxed);
                    };
                    let data = |at: usize| film.get(at).map(Vec::as_slice).unwrap_or_default();
                    match run.still(at, data, &stop, |_| 0, each) {
                        Err(Error::Stopped) => {
                            stopped += 1;
                            again -= 1;
                        }
                        own => {
                            let own = own.unwrap().unwrap();
                            assert!(is_same(&own, &whole[at]), "{at}, {threads} in {room}");
                            break;
                        }
                    }
                    assert!(run.held() <= limits.max_pixels);
                }
                assert!(run.held() <= limits.max_pixels);
            }
        }
    }
    assert!(stopped > 20, "{stopped}");
}

#[test]
fn threads_change_nothing_but_time() {
    let mut below = lot();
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
        let one = all(&samples, (1, 0), limits);
        refused += one.iter().filter(|own| own.0 == Err(Error::WorkLimit)).count();
        damaged +=
            one.iter().filter(|own| matches!(&own.0, Ok(Some(own)) if !own.complete)).count();
        for how in [(1, 3), (2, 0), (3, 1), (8, 7)] {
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
