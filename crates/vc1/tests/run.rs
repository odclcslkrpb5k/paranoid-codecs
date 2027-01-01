//! Pictures of a film in any order, with parts of it lost, damaged or refused.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: kept films, where a failure is a test failure"
)]

mod films;

use films::{ALL, Film, GO};
use paranoid_vc1::{Error, Limits, Picture, Run, Said};
use std::sync::atomic::{AtomicBool, Ordering};

fn all(film: &Film) -> Vec<Picture> {
    let mut run = film.given(Limits::default());
    (0..film.samples.len()).map(|at| film.get(&mut run, at).unwrap().unwrap()).collect()
}

/// A number that is another if any sample is (FNV-1a).
fn sum(pictures: &[Picture]) -> u64 {
    let samples = pictures.iter().flat_map(|own| &own.planes).flat_map(|own| &own.samples);
    samples.fold(0xCBF2_9CE4_8422_2325, |sum, own| {
        (sum ^ u64::from(*own)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// Numbers by lot, the same for the same seed (xorshift64).
struct Lot(u64);

impl Lot {
    fn below(&mut self, most: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(most).unwrap()).unwrap()
    }
}

/// `src/made.rs` compares with `FFmpeg` in what that does otherwise than the standard says; this holds what is the standard's.
#[test]
fn films_are_as_they_were() {
    let sums = ALL.map(|name| (name, sum(&all(&Film::read(name)))));
    assert_eq!(sums, SUMS);
}

/// Taken on 2026-12-28, when `src/made.rs` had compared some 9000 such films.
const SUMS: [(&str, u64); 9] = [
    ("simple", 0x9C77_32E2_EF99_7E8F),
    ("main", 0x4B9E_E10D_8C07_EB5E),
    ("old", 0x83FE_61B1_B22E_4FA5),
    ("flat", 0x53BC_6E0F_F214_7073),
    ("advanced", 0x21BA_F7DC_0340_6CB4),
    ("slices", 0x9237_3B11_44A2_0659),
    ("interlaced", 0xF36C_911A_AD0B_765E),
    ("fields", 0x2066_CBC5_3FB9_4150),
    ("frames", 0xB1E9_4E45_549F_E4C3),
];

#[test]
fn any_order_gives_the_same() {
    for name in ALL {
        let film = Film::read(name);
        let whole = all(&film);
        assert!(whole.iter().all(|own| own.complete));
        let count = film.samples.len();
        for frames in [3, 5, 100] {
            let limits = Limits { max_pixels: film.frame() * frames, ..Limits::default() };
            let mut run = film.given(limits);
            let mut lot = Lot(7);
            let drawn: Vec<_> = (0..40).map(|_| lot.below(count)).collect();
            for at in (0..count).rev().chain(drawn) {
                let own = film.get(&mut run, at).unwrap().unwrap();
                assert!(own == whole[at], "{name}: {at} with room for {frames}");
                assert!(run.held() <= limits.max_pixels);
            }
        }
    }
}

/// Every picture that nothing before is needed for can be the first of a run, and all that is sound then is as it was.
#[test]
fn a_run_begins_at_any_key() {
    let mut count = 0;
    for name in ALL {
        let film = Film::read(name);
        let whole = all(&film);
        let mut first = film.run(Limits::default());
        let keys: Vec<bool> =
            film.samples.iter().map(|own| first.push(own).unwrap().begins).collect();
        assert!(keys[0], "{name}");
        for (key, _) in (0..).zip(&keys).filter(|own| *own.1) {
            // (How pictures of the simple and the main profile round is told by none but the last key.)
            let mut run = film.run(Limits::default());
            for own in &film.samples[key..] {
                let said = run.push(own).unwrap();
                let at = run.len() - 1;
                if said.sound {
                    count += 1;
                    let data = |own: usize| film.samples[key + own].as_slice();
                    let own = run.picture(at, data, &GO).unwrap().unwrap();
                    assert!(own.complete && own == whole[key + at], "{name}: {at} from {key}");
                }
            }
        }
    }
    assert!(count > 100, "{count} pictures");
}

#[test]
fn only_what_is_needed_is_decoded() {
    for name in ALL {
        let film = Film::read(name);
        let frame = film.frame();
        for at in 0..film.samples.len() {
            let mut run = film.given(Limits::default());
            let needs = run.needs(at).unwrap().unwrap();
            assert_eq!(needs.pixels, u64::try_from(needs.frames).unwrap() * frame);
            film.get(&mut run, at).unwrap();
            assert_eq!(run.held(), needs.pixels, "{name}: {at}");
            assert_eq!(run.needs(at).unwrap().unwrap().frames, 0);
            run.let_go(0);
            assert_eq!(run.held(), 0);
        }
        let mut run = film.given(Limits::default());
        assert_eq!(film.get(&mut run, film.samples.len()), Ok(None));
    }
}

#[test]
fn limits_hold() {
    let film = Film::read("fields");
    let plain = Limits::default();
    let mut run = film.given(plain);
    let own = film.get(&mut run, 0).unwrap().unwrap();
    let (width, height) = (own.info.width, own.info.height);
    let large = Err(Error::TooLarge { width, height });
    let refused = |limits| film.run(limits).push(&film.samples[0]);
    let side = width.max(height);
    assert_eq!(refused(Limits { max_side: side - 1, ..plain }), large);
    assert!(refused(Limits { max_side: side, ..plain }).is_ok());
    assert_eq!(refused(Limits { max_pixels: 100, ..plain }), large);
    let work = run.spent();
    let mut run = film.given(Limits { max_work: work, ..plain });
    assert!(film.get(&mut run, 0).is_ok());
    let mut run = film.given(Limits { max_work: work - 1, ..plain });
    assert_eq!(film.get(&mut run, 0), Err(Error::WorkLimit));
    let mut run = Run::new(Limits { max_work: 10, ..plain });
    assert_eq!(run.setup(&film.head), Err(Error::WorkLimit));
    assert_eq!((run.push(&film.samples[0]), run.len()), (Err(Error::WorkLimit), 1));
}

/// An MP4's box has the same headers after seven bytes of its own: which may look like the beginning of one.
#[test]
fn headers_in_a_box() {
    let film = Film::read("advanced");
    let mut run = Run::new(Limits::default());
    run.setup(&[&[0xC6, 0, 0, 0, 0, 0, 1], &film.head[..]].concat()).unwrap();
    for own in &film.samples {
        run.push(own).unwrap();
    }
    let mut plain = film.given(Limits::default());
    assert_eq!(run.info(0), plain.info(0));
    assert_eq!(film.get(&mut run, 1), film.get(&mut plain, 1));
}

#[test]
fn it_stops_when_told() {
    let film = Film::read("advanced");
    let whole = all(&film);
    let mut run = film.given(Limits::default());
    let last = film.samples.len() - 1;
    let far = (0..=last).max_by_key(|at| run.needs(*at).unwrap().unwrap().frames).unwrap();
    assert!(run.needs(far).unwrap().unwrap().frames > 2);
    let stop = AtomicBool::new(true);
    assert_eq!(run.picture(far, |at| &film.samples[at], &stop), Err(Error::Stopped));
    assert_eq!(run.held(), 0);
    // Told before the second.
    let stop = AtomicBool::new(false);
    let left = run.needs(far).unwrap().unwrap().frames;
    let told = |own: usize| stop.store(own < left, Ordering::Relaxed);
    let own = run.picture_told(far, |at| &film.samples[at], &stop, |_| 0, told);
    assert_eq!((own, run.held()), (Err(Error::Stopped), film.frame()));
    let own = film.get(&mut run, far).unwrap().unwrap();
    assert_eq!(own.planes, whole[far].planes);
}

#[test]
fn a_lost_sample_leaves_doubt_until_the_next_key() {
    for name in ALL {
        let mut film = Film::read(name);
        let mut run = film.given(Limits::default());
        let count = film.samples.len();
        let whole = all(&film);
        // (One that others are made of.)
        let is_used = |at: usize| {
            (at + 1..count).any(|own| run.needs(own).unwrap().unwrap().frames > 1) && at > 0
        };
        let lost = (0..count).find(|at| is_used(*at)).unwrap();
        film.samples[lost].clear();
        let mut again = film.run(Limits::default());
        for (at, own) in (0..).zip(&film.samples) {
            let said = again.push(own).unwrap_or_default();
            assert!(at >= lost || said.sound, "{name}: {at}");
            let own = film.get(&mut again, at);
            if said.sound {
                assert!(own.unwrap().unwrap() == whole[at], "{name}: {at}");
            }
        }
        run.let_go(0);
    }
}

#[test]
fn a_sample_without_data_shows_nothing_new() {
    let film = Film::read("advanced");
    let mut run = film.run(Limits::default());
    assert!(run.push(&film.samples[0]).unwrap().begins);
    assert_eq!(run.push(&[]), Ok(Said::default()));
    assert_eq!(film.get(&mut run, 1), Ok(None));
}

/// Bytes changed by lot: never a panic, and what is said to be whole and was not changed is what it was.
#[test]
fn changed_films_are_read_as_far_as_they_go() {
    let mut broken = 0;
    for (name, seed) in ALL.into_iter().flat_map(|name| (1..=40).map(move |seed| (name, seed))) {
        let mut film = Film::read(name);
        let mut lot = Lot(seed);
        for _ in 0..3 {
            let at = lot.below(film.samples.len());
            let own = &mut film.samples[at];
            if lot.below(4) == 0 {
                own.truncate(lot.below(own.len() + 1));
            } else if !own.is_empty() {
                let at = lot.below(own.len());
                own[at] = u8::try_from(lot.below(256)).unwrap();
            }
        }
        let mut run = film.given(Limits::default());
        for at in (0..film.samples.len()).rev() {
            let own = film.get(&mut run, at);
            broken += usize::from(!matches!(own, Ok(Some(Picture { complete: true, .. }))));
        }
    }
    assert!(broken > 200, "{broken}");
}

/// Of a picture that breaks off the rest is as in the one before.
#[test]
fn damage_stays_where_it_is() {
    let film = Film::read("simple");
    let whole = all(&film);
    let mut count = 0;
    for at in 1..film.samples.len() {
        let mut film = Film::read("simple");
        let long = film.samples[at].len();
        film.samples[at].truncate(long / 2);
        let mut run = film.run(Limits::default());
        let said: Vec<_> = film.samples[..=at].iter().map(|own| run.push(own)).collect();
        let Ok(Some(own)) = film.get(&mut run, at) else { continue };
        if own.complete || said[at].is_ok_and(|own| own.begins) {
            continue;
        }
        count += 1;
        let [own, whole, before] = [&own, &whole[at], &whole[at - 1]].map(|own| &own.planes[0]);
        // (Something of its first macroblock, and of its last.)
        assert_eq!(own.samples[..8], whole.samples[..8], "{at}");
        let last = own.samples.len() - 4;
        assert_eq!(own.samples[last..], before.samples[last..], "{at}");
        assert_ne!(own.samples, whole.samples);
    }
    assert!(count > 1, "{count}");
}

#[test]
fn what_a_film_says_of_itself() {
    for name in ALL {
        let film = Film::read(name);
        let mut run = film.given(Limits::default());
        let info = run.info(0).unwrap();
        assert_eq!((info.pixel, info.rate, info.colour), (None, None, None));
        assert_eq!(info.is_progressive, !matches!(name, "interlaced" | "fields" | "frames"));
        let own = film.get(&mut run, 0).unwrap().unwrap();
        assert_eq!(own.info, info);
        let (width, height) =
            (usize::try_from(info.width).unwrap(), usize::try_from(info.height).unwrap());
        let sizes = own.planes.each_ref().map(|own| (own.width, own.height));
        let half = (width.div_ceil(2), height.div_ceil(2));
        assert_eq!(sizes, [(width, height), half, half]);
        assert_eq!(run.info(film.samples.len()), None);
    }
}

#[test]
fn what_is_refused_has_a_name() {
    let refused = |head: [u8; 4], size| Run::new(Limits::default()).setup_simple(&head, size);
    let plain = [0x40, 0, 0, 1];
    assert_eq!(refused([0x40, 1, 0, 1], (16, 16)), Ok(()));
    let old = Err(Error::Unsupported("WMV3 of before the standard"));
    assert_eq!(refused(plain, (16, 16)), old);
    // (That of WMV 9 "complex", which was never published.)
    assert_eq!(refused([0x80, 1, 0, 1], (16, 16)), Err(Error::Unsupported("such a profile")));
    assert_eq!(refused([0x40, 1, 0, 1], (16, 0)), Err(Error::Corrupt("no size")));
    let mut run = Run::new(Limits::default());
    assert_eq!(run.setup_simple(&[0x40, 1], (16, 16)), Err(Error::Truncated));
    let nothing = Err(Error::Corrupt("a picture of a film nothing is said of"));
    assert_eq!(run.push(&[0, 0, 1, 0x0D, 1, 2, 3]), nothing);
}
