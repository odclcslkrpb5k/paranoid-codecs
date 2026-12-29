//! Pictures of a film in any order, with parts of it lost, damaged or refused.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made films, where a failure is a test failure"
)]

mod made;

use made::real::Real;
use made::{Asked, Lot, film, real};
use paranoid_mpeg4::{Error, Limits, Needs, Picture, Run, Said};
use std::sync::atomic::AtomicBool;

/// Nobody says that a picture is wanted no more.
static GO: AtomicBool = AtomicBool::new(false);
const SOUND: Said = Said { shows: true, sound: true, begins: false };

/// All samples given, whatever is said of them.
fn given(samples: &[Vec<u8>], limits: Limits) -> Run {
    let mut run = Run::new(limits);
    for sample in samples {
        let _said = run.push(sample);
    }
    assert_eq!(run.len(), samples.len());
    run
}

fn get(run: &mut Run, samples: &[Vec<u8>], at: usize) -> Result<Option<Picture>, Error> {
    run.picture(at, |at| &samples[at], &GO)
}

fn all(samples: &[Vec<u8>]) -> Vec<Picture> {
    let mut run = given(samples, Limits::default());
    (0..samples.len()).map(|at| get(&mut run, samples, at).unwrap().unwrap()).collect()
}

#[test]
fn any_order_gives_the_same() {
    for (seed, has_fields, warp) in [(1, true, 1), (2, false, 2), (3, false, 3)] {
        let kinds = "IPBBSBBIBBPBBPIP";
        let samples = film(Asked { seed, has_fields, warp: (warp, 2), kinds, ..Asked::default() });
        let whole = all(&samples);
        assert!(whole.iter().all(|own| own.complete));
        // Room for the three that one needs at most, and for more.
        for frames in [3, 5, 100] {
            let limits = Limits { max_pixels: 96 * 64 * frames, ..Limits::default() };
            let mut run = given(&samples, limits);
            let mut lot = Lot::new(seed);
            let back = (0..samples.len()).rev();
            let drawn: Vec<_> = (0..60).map(|_| lot.below(16)).collect();
            for at in back.chain(drawn.into_iter().map(|at| usize::try_from(at).unwrap())) {
                let own = get(&mut run, &samples, at).unwrap().unwrap();
                assert!(own == whole[at], "{at} with room for {frames}");
                assert!(run.held() <= limits.max_pixels);
            }
        }
        // And no room for them.
        let mut run = given(&samples, Limits { max_pixels: 96 * 64 * 2, ..Limits::default() });
        let own = get(&mut run, &samples, 2);
        assert_eq!(own, Err(Error::TooLarge { width: 96, height: 64 }));
        assert!(get(&mut run, &samples, 0).is_ok());
    }
}

#[test]
fn only_what_is_needed_is_decoded() {
    let samples = film(Asked { kinds: "IPBBPBBIBBP", ..Asked::default() });
    let mut run = given(&samples, Limits::default());
    let frame = 96 * 64;
    let needs = |run: &Run, at| run.needs(at).unwrap().unwrap();
    // (Each on those before it that others are made of.)
    let counts: Vec<_> = (0..11).map(|at| needs(&run, at).frames).collect();
    assert_eq!(counts, [1, 2, 3, 3, 3, 4, 4, 1, 5, 5, 2]);
    assert_eq!(needs(&run, 5), Needs { frames: 4, pixels: 4 * frame });
    get(&mut run, &samples, 5).unwrap();
    assert_eq!((needs(&run, 5).frames, needs(&run, 6).frames, run.held()), (0, 1, 4 * frame));
    run.let_go(2 * frame);
    assert_eq!(run.held(), 2 * frame);
    assert_eq!(run.needs(11), Ok(None));
    assert_eq!(get(&mut run, &samples, 11), Ok(None));
}

/// How many frames are decoded while a film goes back from its end, with room for so many, after it was played.
fn going_back(samples: &[Vec<u8>], whole: &[Picture], room: u64, is_told: bool) -> (usize, usize) {
    let frame = 96 * 64;
    let mut run = given(samples, Limits::default());
    for at in 0..samples.len() {
        get(&mut run, samples, at).unwrap();
    }
    // (What was passed is worth less than what comes.)
    let near = |now: usize| {
        move |own: usize| {
            let far = u64::try_from(now.abs_diff(own)).unwrap();
            if own <= now { 2000 - far } else { 1000 - far }
        }
    };
    run.set_max_pixels(room * frame);
    if is_told {
        run.let_go_by(room * frame, near(samples.len() - 1));
    } else {
        run.let_go(room * frame);
    }
    assert_eq!(run.held(), room * frame);
    let (mut all, mut most) = (0, 0);
    for at in (0..samples.len()).rev() {
        let frames = run.needs(at).unwrap().unwrap().frames;
        (all, most) = (all + frames, most.max(frames));
        let data = |at: usize| &samples[at][..];
        let own = if is_told {
            run.picture_by(at, data, &GO, near(at))
        } else {
            run.picture(at, data, &GO)
        };
        assert!(own.unwrap().unwrap() == whole[at], "{at}");
        assert!(run.held() <= room * frame);
    }
    (all, most)
}

/// A film that is played, and then goes back: the caller knows what comes next, and says so. What was of use longest ago comes first.
#[test]
fn what_is_kept_is_what_the_caller_wants() {
    let kinds = "IPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBB";
    let samples = film(Asked { kinds, ..Asked::default() });
    let whole = all(&samples);
    for (room, gain) in [(6, 30), (10, 20), (20, 5), (40, 0)] {
        let used = going_back(&samples, &whole, room, false);
        let told = going_back(&samples, &whole, room, true);
        // (Once for a long way it may be one more.)
        let is_better = told.0 + gain <= used.0 && told.1 <= used.1 + 1;
        assert!(is_better, "{room}: {told:?} and {used:?}");
    }
}

#[test]
fn limits_hold() {
    let samples = film(Asked { size: (96, 64), kinds: "IP", ..Asked::default() });
    let plain = Limits::default();
    let refused = |limits| Run::new(limits).push(&samples[0]);
    let large = Err(Error::TooLarge { width: 96, height: 64 });
    assert_eq!(refused(Limits { max_side: 95, ..plain }), large);
    assert!(refused(Limits { max_side: 96, ..plain }).is_ok());
    assert_eq!(refused(Limits { max_pixels: 96 * 64 - 1, ..plain }), large);
    let mut run = given(&samples, plain);
    get(&mut run, &samples, 1).unwrap();
    let work = run.spent();
    let mut run = given(&samples, Limits { max_work: work, ..plain });
    assert!(get(&mut run, &samples, 1).is_ok());
    let mut run = given(&samples, Limits { max_work: work - 1, ..plain });
    assert_eq!(get(&mut run, &samples, 1), Err(Error::WorkLimit));
    // (The first is kept, and the rest is within the limit.)
    assert!(get(&mut run, &samples, 1).is_ok());
    let headers = Limits { max_work: 10, ..plain };
    let mut run = Run::new(headers);
    assert_eq!(run.push(&samples[0]), Err(Error::WorkLimit));
    assert_eq!((run.len(), run.setup(&samples[0])), (1, Err(Error::WorkLimit)));
}

#[test]
fn it_stops_when_told() {
    let samples = film(Asked::default());
    let mut run = given(&samples, Limits::default());
    let stop = AtomicBool::new(true);
    assert_eq!(run.picture(2, |at| &samples[at], &stop), Err(Error::Stopped));
    assert_eq!(run.held(), 0);
    // Told while the second is read.
    let stop = AtomicBool::new(false);
    let data = |at: usize| {
        stop.store(at == 1, std::sync::atomic::Ordering::Relaxed);
        samples[at].as_slice()
    };
    assert_eq!(run.picture(2, data, &stop), Err(Error::Stopped));
    assert_eq!(run.held(), 96 * 64);
    assert_eq!(get(&mut run, &samples, 2).unwrap().unwrap(), all(&samples)[2]);
}

/// A group of pictures that is said to need nothing earlier, and does.
#[test]
fn a_closed_group_that_is_not() {
    let mut samples = film(Asked { kinds: "IPIBBP", seed: 2, skips: 0, ..Asked::default() });
    let whole = all(&samples);
    // (Its time is 0, and it is closed.)
    samples[2].splice(0..0, [0, 0, 1, 0xB3, 0, 0x10, 0x20]);
    let mut run = given(&samples, Limits::default());
    assert_eq!(run.needs(3).unwrap().unwrap().frames, 2);
    // It is made of the one before all the same, and that is there.
    let own = get(&mut run, &samples, 3).unwrap().unwrap();
    assert_eq!(own, whole[3]);
    assert_eq!(run.held(), 4 * 96 * 64);
}

#[test]
fn a_lost_sample_leaves_doubt_until_the_next_key() {
    let samples = film(Asked { kinds: "IPPBPIP", ..Asked::default() });
    let mut run = Run::new(Limits::default());
    let own = |run: &mut Run, at: usize| run.push(&samples[at]).unwrap();
    assert_eq!(own(&mut run, 0), Said { begins: true, ..SOUND });
    assert_eq!(own(&mut run, 1), SOUND);
    assert_eq!(run.push(&[]), Ok(Said::default()));
    for at in 2..5 {
        assert_eq!(own(&mut run, at), Said { sound: false, ..SOUND });
    }
    assert_eq!(own(&mut run, 5), Said { begins: true, ..SOUND });
    assert_eq!(own(&mut run, 6), SOUND);
}

/// Two pictures in one sample, and one later that says that there is none: each sample shows one, and when each is seen is known.
#[test]
fn two_pictures_in_one_sample() {
    let single = film(Asked { kinds: "IPBPBP", ..Asked::default() });
    let whole = all(&single);
    // (Those that say that there is none have the time of the one before them.)
    let none = |kinds| film(Asked { kinds, ..Asked::default() }).pop().unwrap();
    let packed = vec![
        single[0].clone(),
        [&single[1][..], &single[2]].concat(),
        none("IIN"),
        [&single[3][..], &single[4]].concat(),
        none("IIIIN"),
        single[5].clone(),
        none("IIIIIN"),
    ];
    let mut run = Run::new(Limits::default());
    for own in &packed {
        let said = run.push(own).unwrap();
        assert!(said.sound || !said.shows);
    }
    for (at, wanted) in whole.iter().enumerate() {
        assert!(get(&mut run, &packed, at).unwrap().unwrap() == *wanted, "{at}");
    }
    assert_eq!(get(&mut run, &packed, 6), Ok(None));
    let places: Vec<_> = (0..7).map(|at| run.place(at)).collect();
    assert_eq!(places, [Some(0), Some(2), Some(1), Some(4), Some(3), None, None]);
}

/// Of a packet that breaks off the rest is as before, and the next is read.
#[test]
fn damage_stays_where_it_is() {
    for is_apart in [false, true] {
        let asked = Asked { has_packets: true, is_apart, kinds: "IPPI", ..Asked::default() };
        let mut samples = film(asked);
        let whole = all(&samples);
        // (Some bytes in the middle are gone.)
        let middle = samples[1].len() / 2;
        samples[1][middle..middle + 8].fill(0xFF);
        let found = all(&samples);
        let is_whole: Vec<_> = found.iter().map(|own| own.complete).collect();
        assert_eq!(is_whole, [true, false, false, true]);
        let rows = |own: &Picture, from: usize| {
            own.planes[0].samples[from * 96..(from + 16) * 96].to_vec()
        };
        assert_eq!(rows(&found[1], 0), rows(&whole[1], 0));
        assert_ne!(found[1].planes[0], whole[1].planes[0]);
        assert_eq!(found[3], whole[3]);
    }
}

/// Bytes changed by lot: never a panic, and what is not whole says so, or is what it was.
#[test]
fn changed_films_are_read_as_far_as_they_go() {
    let mut lot = Lot::new(9);
    for seed in 1..=60 {
        let (is_apart, has_fields) = (seed % 3 == 1, seed % 3 == 2);
        let kinds = "IPBSB";
        let asked = Asked {
            seed,
            is_apart,
            is_two_way: is_apart,
            has_fields,
            has_packets: true,
            kinds,
            ..Asked::default()
        };
        let mut samples = film(asked);
        for _ in 0..4 {
            let sample = usize::try_from(lot.below(5)).unwrap();
            let at = lot.below(samples[sample].len().try_into().unwrap());
            samples[sample][usize::try_from(at).unwrap()] = lot.below(256).try_into().unwrap();
        }
        let mut run = given(&samples, Limits::default());
        for at in (0..samples.len()).rev() {
            let _own = get(&mut run, &samples, at);
        }
    }
}

#[test]
fn what_a_film_says_of_itself() {
    let samples = film(Asked { size: (90, 50), has_fields: true, ..Asked::default() });
    let mut run = given(&samples, Limits::default());
    let own = get(&mut run, &samples, 0).unwrap().unwrap();
    assert_eq!((own.info.width, own.info.height), (90, 50));
    assert_eq!((own.info.pixel, own.info.is_progressive), (Some((1, 1)), false));
    assert!(!own.motion.is_progressive);
    let sizes = own.planes.each_ref().map(|own| (own.width, own.height));
    assert_eq!(sizes, [(90, 50), (45, 25), (45, 25)]);
}

/// A program changed what the header says of the time and left the pictures as they were.
#[test]
fn times_longer_than_the_header_says() {
    let samples = film(Asked { kinds: "IPBPBBP", is_apart: true, ..Asked::default() });
    let whole = all(&samples);
    let mut changed = samples;
    let bits: String = changed[0]
        .iter()
        .flat_map(|own| (0..8).rev().map(move |bit| if own >> bit & 1 == 1 { '1' } else { '0' }))
        .collect();
    // (A second is 25 parts, between two bits that are 1; and then 5, for which 3 bits do.)
    assert!(bits.contains("100000000000110011"));
    let bits = bits.replacen("100000000000110011", "100000000000001011", 1);
    let bits = bits.as_bytes().chunks(8);
    changed[0] = bits.map(|own| own.iter().fold(0, |all, bit| all << 1 | (bit - b'0'))).collect();
    let found = all(&changed);
    assert!(
        found.iter().zip(&whole).all(|(own, whole)| own.complete && own.planes == whole.planes)
    );
}

/// `RealVideo` 2 with pictures between others.
const REAL: Real = Real {
    seed: 3,
    size: (96, 64),
    kinds: "IPBBPBBIBBPBBP",
    version: 0x2020_1002,
    has_long: true,
    other: None,
};

/// All pictures of a film of `RealVideo`, as far as there are any.
fn all_real(setup: &[u8], samples: &[Vec<u8>]) -> Vec<Option<Picture>> {
    let mut run = Run::real(Limits::default(), setup).unwrap();
    for sample in samples {
        let _said = run.push(sample);
        assert!(run.spent() <= Limits::default().max_work);
    }
    let of = |run: &mut Run, at| get(run, samples, at).unwrap_or_default();
    (0..samples.len()).map(|at| of(&mut run, at)).collect()
}

#[test]
fn real_films_in_any_order() {
    let first = Real { kinds: "IPPPIPPPPPPIPP", version: 0x1000_3001, ..REAL };
    for asked in [REAL, first, Real { version: 0x2010_0001, ..first }] {
        let (setup, samples) = real::film(asked);
        let whole = all_real(&setup, &samples);
        assert!(whole.iter().flatten().all(|own| own.complete));
        let mut run = Run::real(Limits::default(), &setup).unwrap();
        for (sample, kind) in samples.iter().zip(asked.kinds.chars()) {
            let said = run.push(sample).unwrap();
            assert_eq!((said.shows, said.sound), (true, true));
            assert_eq!(said.begins, kind == 'I', "{asked:?}: {}", run.len());
        }
        for at in (0..samples.len()).rev() {
            assert!(get(&mut run, &samples, at).unwrap() == whole[at], "{asked:?}: {at}");
        }
        // Entered at the second key.
        let key = asked.kinds.rfind('I').unwrap();
        let mut run = Run::real(Limits::default(), &setup).unwrap();
        for (at, kind) in (0..).zip(asked.kinds.chars()).skip(key) {
            let said = run.push(&samples[at]).unwrap();
            // (Those right after it are made of one before it, too.)
            let is_early = kind == 'B' && at < key + 3;
            assert_eq!(said.sound, !is_early, "{asked:?}: {at}");
            let own = get(&mut run, &samples[key..], at - key).unwrap();
            assert!(is_early || own == whole[at], "{asked:?}: {at}");
        }
    }
}

/// The pieces of a sample: where they begin, after what is said of them.
fn pieces(sample: &[u8]) -> (usize, Vec<usize>) {
    let count = usize::from(sample[0]) + 1;
    let of = |at: usize| u32::from_le_bytes(sample[at * 8 + 5..][..4].try_into().unwrap());
    (1 + count * 8, (0..count).map(|at| usize::try_from(of(at)).unwrap()).collect())
}

/// One that is lost leaves the others of its picture as they are; and what is made of it is not whole either.
#[test]
fn real_pieces_that_are_lost() {
    for version in [0x1000_3001, 0x2010_0001] {
        let asked = Real { kinds: "IPPPPPIPP", size: (176, 144), version, ..REAL };
        let mut lost = 0;
        for seed in 1..8 {
            let (setup, samples) = real::film(Real { seed, ..asked });
            let whole = all_real(&setup, &samples);
            let mut other = samples.clone();
            let (start, all) = pieces(&other[2]);
            if all.len() < 2 {
                continue;
            }
            lost += 1;
            // The last piece, up to the end: its head says of no macroblock that is there.
            let from = start + all[all.len() - 1];
            other[2].truncate(from + 1);
            let own = all_real(&setup, &other);
            let of = |at: usize| own[at].as_ref().unwrap();
            assert!(of(1).complete && own[..2] == whole[..2]);
            assert!((2..6).all(|at| !of(at).complete), "{version:x} {seed}");
            assert!(own[6..] == whole[6..], "{version:x} {seed}");
            let line = |own: &Picture| own.planes[0].samples[..8].to_vec();
            assert_eq!(line(of(2)), line(whole[2].as_ref().unwrap()), "{version:x} {seed}");
        }
        assert!(lost > 2);
    }
}

#[test]
fn real_films_that_are_damaged() {
    let mut lot = Lot::new(9);
    let mut below = |own: usize| usize::try_from(lot.below(u32::try_from(own).unwrap())).unwrap();
    let old = Real { kinds: "IPPPIPPP", version: 0x1000_3001, ..REAL };
    for asked in [REAL, old, Real { other: Some((64, 48)), ..REAL }] {
        let (setup, samples) = real::film(asked);
        for _ in 0..60 {
            let mut other = samples.clone();
            let sample = below(other.len());
            let own = &mut other[sample];
            for _ in 0..=below(3) {
                let at = below(own.len());
                own[at] ^= 1 << below(8);
            }
            if below(4) == 0 {
                own.truncate(below(own.len()));
            }
            let all = all_real(&setup, &other);
            assert_eq!(all.len(), samples.len());
        }
    }
}

/// The same macroblocks told by each of 256 pieces: read twice at most, and so the work that is said before is all there is.
#[test]
fn real_pieces_that_tell_the_same() {
    let (setup, samples) = real::film(Real { size: (16, 16), kinds: "I", ..REAL });
    let (start, _) = pieces(&samples[0]);
    let own = &samples[0][start..];
    let made = |count: u8| {
        let mut sample = vec![count - 1];
        for at in 0..usize::from(count) {
            sample.extend([1, 0, 0, 0]);
            sample.extend(u32::try_from(at * own.len()).unwrap().to_le_bytes());
        }
        sample.extend(own.repeat(count.into()));
        vec![sample]
    };
    for (count, is_whole) in [(1, true), (2, true), (3, false), (255, false)] {
        let all = all_real(&setup, &made(count));
        assert_eq!(all[0].as_ref().unwrap().complete, is_whole, "{count}");
    }
}

#[test]
fn real_setups() {
    let (setup, samples) = real::film(REAL);
    let new = |setup: &[u8]| Run::real(Limits::default(), setup).map(|_| ());
    assert_eq!(new(&setup), Ok(()));
    for long in 0..34 {
        assert_eq!(new(&setup[..long]), Err(Error::Truncated), "{long}");
    }
    let with = |version: u32| {
        let mut own = setup.clone();
        own[30..34].copy_from_slice(&version.to_be_bytes());
        own
    };
    assert_eq!(new(&with(0x1000_2000)), Err(Error::Unsupported("motions that overlap")));
    let other = Err(Error::Unsupported("another version of RealVideo"));
    assert_eq!((new(&with(0x3000_0000)), new(&with(0))), (other, other));
    // One that has none between others has no such picture, and one of too many samples is refused.
    let (early, mut own) = real::film(Real { version: 0x2010_0001, kinds: "IP", ..REAL });
    let mut run = Run::real(Limits::default(), &early).unwrap();
    assert!(run.push(&own[0]).is_ok());
    let (start, _) = pieces(&own[1]);
    own[1][start] |= 0xC0;
    assert_eq!(run.push(&own[1]), Err(Error::Corrupt("no picture")));
    let small = Limits { max_side: 90, ..Limits::default() };
    let large = Err(Error::TooLarge { width: 96, height: 64 });
    assert_eq!(Run::real(small, &setup).unwrap().push(&samples[0]), large);
    // A size of which the film does not say.
    let (setup, samples) = real::film(Real { other: Some((64, 48)), ..REAL });
    let mut run = Run::real(Limits::default(), &setup[..34]).unwrap();
    let said: Vec<_> = samples.iter().map(|own| run.push(own)).collect();
    let none = Err(Error::Corrupt("a size that is not told"));
    assert!(said[..7].iter().all(Result::is_ok) && said[7..].iter().all(|own| *own == none));
}
