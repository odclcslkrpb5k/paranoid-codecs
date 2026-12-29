//! Pictures of a film in any order, with parts of it lost, damaged or refused.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made films, where a failure is a test failure"
)]

mod made;

use made::{Asked, FOURTH, Lot, THIRD, film, pieces, sample};
use paranoid_realvideo::{Error, Limits, Needs, Picture, Run, Said};
use std::sync::atomic::{AtomicBool, Ordering};

/// Nobody says that a picture is wanted no more.
static GO: AtomicBool = AtomicBool::new(false);
/// How many pixels a picture of these films has.
const PIXELS: u64 = 64 * 48;

type Film = (Vec<u8>, Vec<Vec<u8>>);

/// All samples given, whatever is said of them.
fn given((setup, samples): &Film, limits: Limits) -> Run {
    let mut run = Run::new(limits, setup).unwrap();
    for sample in samples {
        let _said = run.push(sample);
        assert!(run.spent() <= limits.max_work);
    }
    assert_eq!(run.len(), samples.len());
    run
}

fn get(run: &mut Run, film: &Film, at: usize) -> Result<Option<Picture>, Error> {
    run.picture(at, |at| &film.1[at], &GO)
}

/// All pictures, as far as there are any.
fn all(film: &Film) -> Vec<Option<Picture>> {
    let mut run = given(film, Limits::default());
    (0..film.1.len()).map(|at| get(&mut run, film, at).unwrap_or_default()).collect()
}

#[test]
fn any_order_gives_the_same() {
    for (seed, plain) in [(1, THIRD), (2, FOURTH), (3, THIRD), (4, FOURTH)] {
        let film = film(Asked { seed, ..plain });
        let whole = all(&film);
        assert!(
            whole.iter().flatten().all(|own| own.complete) && whole.iter().all(Option::is_some)
        );
        // Room for the three that one needs at most, and for more.
        for frames in [3, 5, 100] {
            let limits = Limits { max_pixels: PIXELS * frames, ..Limits::default() };
            let mut run = given(&film, limits);
            let mut lot = Lot::new(seed);
            let drawn: Vec<_> = (0..40).map(|_| usize::try_from(lot.below(11)).unwrap()).collect();
            for at in (0..11).rev().chain(drawn) {
                assert!(get(&mut run, &film, at).unwrap() == whole[at], "{at} with {frames}");
                assert!(run.held() <= limits.max_pixels);
            }
        }
        // And no room for them.
        let mut run = given(&film, Limits { max_pixels: PIXELS * 2, ..Limits::default() });
        let own = get(&mut run, &film, 2);
        assert_eq!(own, Err(Error::TooLarge { width: 64, height: 48 }));
        assert!(get(&mut run, &film, 0).is_ok());
    }
}

/// What the headers say, and what follows from that.
#[test]
fn only_what_is_needed_is_decoded() {
    for plain in [THIRD, FOURTH] {
        let film = film(Asked { kinds: "IPBBPBBIBBP", ..plain });
        let mut run = Run::new(Limits::default(), &film.0).unwrap();
        for (own, kind) in film.1.iter().zip("IPBBPBBIBBP".chars()) {
            let said = run.push(own).unwrap();
            assert_eq!(said, Said { shows: true, sound: true, begins: kind == 'I' });
        }
        let places: Vec<_> = (0..11).map(|at| run.place(at)).collect();
        let wanted = [0, 3, 1, 2, 6, 4, 5, 9, 7, 8].map(Some);
        assert_eq!((&places[..10], places[10]), (&wanted[..], None));
        let needs = |run: &Run, at| run.needs(at).unwrap().unwrap();
        // (Each on those before it that others are made of.)
        let counts: Vec<_> = (0..11).map(|at| needs(&run, at).frames).collect();
        assert_eq!(counts, [1, 2, 3, 3, 3, 4, 4, 1, 5, 5, 2]);
        assert_eq!(needs(&run, 5), Needs { frames: 4, pixels: 4 * PIXELS });
        get(&mut run, &film, 5).unwrap();
        assert_eq!((needs(&run, 5).frames, needs(&run, 6).frames), (0, 1));
        assert_eq!(run.held(), 4 * PIXELS);
        run.let_go(2 * PIXELS);
        assert_eq!(run.held(), 2 * PIXELS);
        assert_eq!((run.needs(11), get(&mut run, &film, 11)), (Ok(None), Ok(None)));
    }
}

/// A film that was played goes back from its end, with room for six. What was of no use for longest goes first; or what the caller says.
#[test]
fn what_is_kept_is_what_the_caller_wants() {
    let film = film(Asked { kinds: "IPBBPBBPBBPBBPBBPBBPBBPBBPBBPBB", ..FOURTH });
    let whole = all(&film);
    // (What was passed is worth less than what comes.)
    let near = |now: usize| {
        move |own: usize| {
            let far = u64::try_from(now.abs_diff(own)).unwrap();
            if own <= now { 2000 - far } else { 1000 - far }
        }
    };
    let count = |is_told: bool| {
        let mut run = given(&film, Limits::default());
        for at in 0..film.1.len() {
            get(&mut run, &film, at).unwrap();
        }
        run.set_max_pixels(6 * PIXELS);
        if is_told {
            run.let_go_by(6 * PIXELS, near(film.1.len() - 1));
        } else {
            run.let_go(6 * PIXELS);
        }
        let mut count = 0;
        for at in (0..film.1.len()).rev() {
            count += run.needs(at).unwrap().unwrap().frames;
            let data = |at: usize| &film.1[at][..];
            let own = if is_told {
                run.picture_by(at, data, &GO, near(at))
            } else {
                run.picture(at, data, &GO)
            };
            assert!(own.unwrap() == whole[at], "{at}");
            assert!(run.held() <= 6 * PIXELS);
        }
        count
    };
    let (used, told) = (count(false), count(true));
    assert!(told + 5 < used, "{told} and {used}");
}

#[test]
fn limits_hold() {
    let film = film(Asked { kinds: "IP", ..FOURTH });
    let plain = Limits::default();
    let refused = |limits| Run::new(limits, &film.0).unwrap().push(&film.1[0]);
    let large = Err(Error::TooLarge { width: 64, height: 48 });
    assert_eq!(refused(Limits { max_side: 63, ..plain }), large);
    assert!(refused(Limits { max_side: 64, ..plain }).is_ok());
    assert_eq!(refused(Limits { max_pixels: PIXELS - 1, ..plain }), large);
    assert_eq!(refused(Limits { max_work: 10, ..plain }), Err(Error::WorkLimit));
    let mut run = given(&film, plain);
    get(&mut run, &film, 1).unwrap();
    let work = run.spent();
    let mut run = given(&film, Limits { max_work: work, ..plain });
    assert!(get(&mut run, &film, 1).is_ok());
    let mut run = given(&film, Limits { max_work: work - 1, ..plain });
    assert_eq!(get(&mut run, &film, 1), Err(Error::WorkLimit));
    // (The first is kept, and the rest is within the limit.)
    assert!(get(&mut run, &film, 1).is_ok());
}

#[test]
fn it_stops_when_told() {
    let film = film(Asked { kinds: "IPB", ..FOURTH });
    let mut run = given(&film, Limits::default());
    let own = run.picture(2, |at| &film.1[at], &AtomicBool::new(true));
    assert_eq!((own, run.held()), (Err(Error::Stopped), 0));
    // Told while the second is read.
    let stop = AtomicBool::new(false);
    let data = |at: usize| {
        stop.store(at == 1, Ordering::Relaxed);
        &film.1[at][..]
    };
    assert_eq!(run.picture(2, data, &stop), Err(Error::Stopped));
    assert_eq!(run.held(), PIXELS);
    let whole = all(&film);
    let own = get(&mut run, &film, 2).unwrap();
    assert_eq!(own, whole[2]);
}

/// A lost sample, and what may be made of it, up to the next key and what is shown before that.
#[test]
fn a_lost_sample_leaves_doubt() {
    let mut film = film(Asked { kinds: "IPPBPIBP", ..THIRD });
    let whole = all(&film);
    film.1[1].clear();
    let mut run = Run::new(Limits::default(), &film.0).unwrap();
    let said: Vec<_> = film.1.iter().map(|own| run.push(own).ok().map(|own| own.sound)).collect();
    let (yes, no) = (Some(true), Some(false));
    assert_eq!(said, [yes, None, no, no, no, yes, no, yes]);
    let own = all(&film);
    assert!(own[1].is_none() && own[2..5].iter().flatten().all(|own| !own.complete));
    assert!([5, 7].iter().all(|at| own[*at] == whole[*at]));
}

/// Entered at the second key: what comes after it is as ever, but for what is shown before it.
#[test]
fn a_film_is_entered_at_a_key() {
    for plain in [THIRD, FOURTH] {
        let film = film(plain);
        let whole = all(&film);
        let part = (film.0.clone(), film.1[7..].to_vec());
        let own = all(&part);
        assert!(own[0] == whole[7] && own[3] == whole[10]);
        assert!(own[1..3].iter().flatten().all(|own| !own.complete));
    }
}

/// One that is lost leaves the others of its picture as they are; and what is made of it is not whole either.
#[test]
fn pieces_that_are_lost() {
    for plain in [THIRD, FOURTH] {
        let film = film(Asked { kinds: "IPPPIP", size: (64, 96), most: 3, ..plain });
        let whole = all(&film);
        let mut other = film.clone();
        let mut own = pieces(&other.1[1]);
        assert!(own.len() > 3);
        own.pop();
        other.1[1] = sample(&own);
        let found = all(&other);
        assert!(found[0] == whole[0] && found[4..] == whole[4..]);
        assert!(found[1..4].iter().flatten().all(|own| !own.complete));
        let first = |own: &Option<Picture>| own.as_ref().unwrap().planes[0].samples[..32].to_vec();
        assert_eq!(first(&found[1]), first(&whole[1]));
        // Without the first it is no picture.
        own.remove(0);
        let mut run = given(&film, Limits::default());
        let lost = Err(Error::Corrupt("a picture without its beginning"));
        assert_eq!(run.push(&sample(&own)), lost);
    }
}

/// Films have them, though `FFmpeg` 8.0.1 refuses those of the fourth version.
#[test]
fn a_picture_in_which_nothing_changed() {
    for plain in [THIRD, FOURTH] {
        let own = all(&film(Asked { kinds: "ISP", ..plain }));
        assert_eq!(own.iter().flatten().filter(|own| own.complete).count(), 3);
        assert_eq!(own[0], own[1]);
    }
}

/// Some films have pieces cut in two, or in three, wherever that was: what goes on has no head.
#[test]
fn pieces_that_go_on() {
    for plain in [THIRD, FOURTH] {
        for seed in 1..6 {
            let film = film(Asked { kinds: "IPB", seed, ..plain });
            let whole = all(&film);
            for picture in 0..3 {
                let mut own = pieces(&film.1[picture]);
                let first = own.remove(0);
                // (The first bit of a head is a nought.)
                let cuts: Vec<_> = (6..first.len()).filter(|at| first[*at] >= 128).collect();
                let Some([one, two]) = cuts.first_chunk() else { continue };
                let parts = [&first[..*one], &first[*one..*two], &first[*two..]];
                own.splice(0..0, parts.map(<[u8]>::to_vec));
                let mut other = film.clone();
                other.1[picture] = sample(&own);
                assert!(all(&other) == whole, "{seed}: {picture}");
            }
        }
    }
}

/// The same macroblocks told again and again: read once. One that ends where it begins has none.
#[test]
fn pieces_that_tell_the_same() {
    let film = film(Asked { kinds: "I", most: 6, ..FOURTH });
    let own = pieces(&film.1[0]);
    for (all_pieces, is_whole) in [
        (own.clone(), true),
        (vec![own[0].clone(); 2], false),
        (vec![own.clone(); 20].concat(), false),
    ] {
        let other = (film.0.clone(), vec![sample(&all_pieces)]);
        assert_eq!(all(&other)[0].as_ref().unwrap().complete, is_whole);
    }
    let twice = [vec![own[0].clone(); 200], own].concat();
    let is_same = all(&(film.0.clone(), vec![sample(&twice)])) == all(&film);
    assert!(is_same);
}

/// Where they begin is written in one order of bytes or the other.
#[test]
fn heads_of_pieces_in_both_orders() {
    let mut film = film(Asked { kinds: "I", most: 3, ..FOURTH });
    let whole = all(&film);
    for own in 0..=usize::from(film.1[0][0]) {
        film.1[0][1 + own * 8..][..4].reverse();
        film.1[0][5 + own * 8..][..4].reverse();
    }
    assert!(film.1[0][0] > 0 && all(&film) == whole);
}

#[test]
fn films_that_are_damaged() {
    let mut lot = Lot::new(9);
    let mut below = |own: usize| usize::try_from(lot.below(u32::try_from(own).unwrap())).unwrap();
    for asked in [THIRD, FOURTH, Asked { other: Some((32, 64)), ..THIRD }] {
        let film = film(asked);
        for _ in 0..100 {
            let mut other = film.clone();
            let sample = below(other.1.len());
            let own = &mut other.1[sample];
            for _ in 0..=below(3) {
                let at = below(own.len());
                own[at] ^= 1 << below(8);
            }
            if below(4) == 0 {
                own.truncate(below(own.len()));
            }
            assert_eq!(all(&other).len(), 11);
        }
    }
}

/// `RealVideo` 4 has numbers for common sizes, and tells others in fours.
#[test]
fn sizes() {
    let film = film(Asked { kinds: "I", ..FOURTH });
    // (The first 26 bits of a head, and then its sizes.)
    let size = |own: &[(u32, u32)]| {
        let mut bits: Vec<u32> = vec![0; 26];
        for (value, count) in own {
            bits.extend((0..*count).rev().map(|at| value >> at & 1));
        }
        bits.resize(26 + 600, 0);
        let fold = |own: &[u32]| own.iter().fold(0, |all, bit| all << 1 | *bit);
        let head = bits.chunks(8).map(|own| u8::try_from(fold(own)).unwrap()).collect();
        let mut run = Run::new(Limits::default(), &film.0).unwrap();
        run.push(&sample(&[head])).map(|_| run.info(0).map(|own| (own.width, own.height)).unwrap())
    };
    // Measured: the area that `FFmpeg` 8.0.1 gives for each, with the other side told as 16.
    for (number, wide) in (0..).zip([160, 172, 240, 320, 352, 640, 704]) {
        assert_eq!(size(&[(number, 3), (0, 3)]), Ok((wide, 120)));
    }
    for (number, high) in (0..).zip([120, 132, 144, 240, 288, 480]) {
        assert_eq!(size(&[(0, 3), (number, 3)]), Ok((160, high)));
    }
    for (number, high) in (12..).zip([180, 360, 576]) {
        assert_eq!(size(&[(0, 3), (number, 4)]), Ok((160, high)));
    }
    assert_eq!(size(&[(7, 3), (255, 8), (3, 8), (15, 4), (9, 8)]), Ok((1032, 36)));
    let none = Err(Error::Corrupt("macroblocks outside the picture"));
    assert_eq!(size(&[(7, 3), (0, 8), (0, 3)]), none);
    let mut long = vec![(255, 8); 70];
    long.insert(0, (7, 3));
    assert_eq!(size(&long), Err(Error::Corrupt("a size without end")));
}

#[test]
fn what_is_said_of_a_film() {
    let film = film(Asked { size: (60, 44), kinds: "I", ..THIRD });
    let new = |setup: &[u8]| Run::new(Limits::default(), setup).map(|_| ());
    assert_eq!(new(&film.0), Ok(()));
    for long in 0..28 {
        assert_eq!(new(&film.0[..long]), Err(Error::Truncated), "{long}");
    }
    let mut other = film.0.clone();
    other[11] = b'1';
    assert_eq!(new(&other), Err(Error::Unsupported("another version of RealVideo")));
    let own = all(&film)[0].clone().unwrap();
    assert_eq!((own.info.width, own.info.height, own.info.pixel), (60, 44, None));
    let sizes = own.planes.each_ref().map(|own| (own.width, own.height, own.samples.len()));
    assert_eq!(sizes, [(60, 44, 2640), (30, 22, 660), (30, 22, 660)]);
}

/// All pictures are to be seen as large as the film; and one can have a number for a size of which nothing is said.
#[test]
fn pictures_of_another_size() {
    let film = film(Asked { kinds: "IPIP", other: Some((32, 64)), ..THIRD });
    let run = given(&film, Limits::default());
    let shape = |at| run.info(at).map(|own| (own.width, own.height, own.pixel)).unwrap();
    assert_eq!(shape(1), (64, 48, None));
    assert_eq!(shape(3), (32, 64, Some((64 * 64, 48 * 32))));
    let short = (film.0[..34].to_vec(), film.1);
    let mut run = Run::new(Limits::default(), &short.0).unwrap();
    let said: Vec<_> = short.1.iter().map(|own| run.push(own).is_ok()).collect();
    assert_eq!(said, [true, true, false, false]);
}
