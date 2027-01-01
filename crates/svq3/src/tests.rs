//! Films drawn by lot, each picture compared to the last bit with what `FFmpeg` reads; and pictures in any order, with parts of a film lost, damaged or refused.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: made films and a program known to be good, where a failure is a test failure"
)]

use crate::made::{Asked, Lot, PLAINEST, filled, film, said};
use crate::{Error, Limits, Needs, Picture, Run, Said};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Nobody says that a picture is wanted no more.
static GO: AtomicBool = AtomicBool::new(false);
/// How many pixels a picture of most of these films has.
const PIXELS: u64 = 64 * 48;

type Film = (Vec<u8>, Vec<Vec<u8>>);

/// All samples given, whatever is said of them.
fn given((setup, samples): &Film, limits: Limits) -> Run {
    let mut run = Run::new(limits, (0, 0), setup).unwrap();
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

/// A film as AVI, which `FFmpeg` reads with what is said of it.
fn avi(size: (u32, u32), (setup, samples): &Film) -> Vec<u8> {
    let chunk = |name: &[u8], own: &[u8]| {
        let mut all = [name, &(own.len() as u32).to_le_bytes(), own].concat();
        all.resize(all.len().next_multiple_of(2), 0);
        all
    };
    let list = |name: &[u8], own: &[u8]| chunk(b"LIST", &[name, own].concat());
    let numbers = |all: &[u32]| all.iter().flat_map(|own| own.to_le_bytes()).collect::<Vec<_>>();
    let ((width, height), count) = (size, samples.len() as u32);
    let head = numbers(&[40_000, 0, 0, 0, count, 0, 1, 0, width, height, 0, 0, 0, 0]);
    let mut stream = b"vidsSVQ3".to_vec();
    stream.extend(numbers(&[0, 0, 0, 1, 25, 0, count, 0, u32::MAX, 0, 0, height << 16 | width]));
    let mut form = numbers(&[40 + setup.len() as u32, width, height, 24 << 16 | 1]);
    form.extend(b"SVQ3");
    form.extend(numbers(&[0, 0, 0, 0, 0]));
    form.extend(setup);
    let stream = list(b"strl", &[chunk(b"strh", &stream), chunk(b"strf", &form)].concat());
    let heads = list(b"hdrl", &[chunk(b"avih", &head), stream].concat());
    let all: Vec<_> = samples.iter().flat_map(|own| chunk(b"00dc", own)).collect();
    chunk(b"RIFF", &[b"AVI ", &heads[..], &list(b"movi", &all)].concat())
}

/// The pictures of a film as `FFmpeg` reads them, as they are seen, one after the other.
fn theirs(asked: Asked, film: &Film) -> Vec<u8> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let at = |end| {
        let folder = std::env::temp_dir();
        folder.join(format!("svq3-{}-{own}.{end}", std::process::id()))
    };
    let (from, to) = (at("avi"), at("yuv"));
    std::fs::write(&from, avi(asked.size, film)).unwrap();
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "warning", "-nostdin", "-y", "-cpuflags", "0"])
        .args(["-threads", "1", "-f", "avi", "-i"])
        .arg(&from)
        .args(["-fps_mode", "passthrough", "-f", "rawvideo"])
        .arg(&to)
        .output()
        .unwrap();
    let out = std::fs::read(&to).unwrap_or_default();
    let _gone = std::fs::remove_file(&from);
    let _gone = std::fs::remove_file(&to);
    assert!(ended.status.success(), "{}", String::from_utf8_lossy(&ended.stderr));
    out
}

/// All pictures of a film as they are seen, each whole.
fn ours(film: &Film) -> Vec<Picture> {
    let run = given(film, Limits::default());
    let mut to = vec![None; film.1.len()];
    for (at, own) in all(film).into_iter().enumerate() {
        to[run.place(at).unwrap_or(film.1.len() - 1)] = own;
    }
    to.into_iter().map(Option::unwrap).inspect(|own| assert!(own.complete)).collect()
}

/// How many samples of brightness and of colours are not as `FFmpeg` has them.
fn other(asked: Asked) -> [usize; 2] {
    let film = film(asked);
    let theirs = theirs(asked, &film);
    let mut rest = &theirs[..];
    let mut count = [0; 2];
    for own in ours(&film) {
        for (number, plane) in own.planes.iter().enumerate() {
            let theirs = rest.split_off(..plane.samples.len()).unwrap();
            let off = plane.samples.iter().zip(theirs).filter(|(one, two)| one != two).count();
            count[number.min(1)] += off;
        }
    }
    assert!(rest.is_empty(), "{asked:?}");
    count
}

/// Films of many sizes and kinds, of these seeds. (Each picture is one piece, as in all real films: `FFmpeg` makes blocks out of what is in other pieces too.)
fn same(seeds: std::ops::Range<u64>) {
    for seed in seeds {
        let of = |many: u64| usize::try_from(seed % many).unwrap();
        let asked = Asked {
            seed,
            size: [(64, 48), (96, 64), (40, 100), (320, 240), (18, 33)][of(5)],
            kinds: [PLAINEST.kinds, "IPPIPPPP", "IPBBBPBB", "IPBIPB"][of(4)],
            fine: [(true, true), (true, false), (false, true), (false, false)][of(7) % 4],
            has_scales: seed % 6 != 5,
            is_protected: seed % 3 == 1,
            piece: [(1000, false), (1000, true)][of(9) % 2],
            numbers: [(5, 40), (16, 7), (2, 300)][of(11) % 3],
            has_narrow: seed % 4 == 1,
        };
        assert_eq!(other(asked), [0, 0], "{asked:?}");
    }
}

#[test]
fn films_are_as_ffmpeg_has_them() {
    same(0..40);
}

#[test]
fn more_films_are_as_ffmpeg_has_them() {
    same(40..80);
}

/// Of colours two samples wide that are made of both others by their motions, `FFmpeg` 8.0.1 takes only one where both parts of a motion are halves. Here
/// they are the mean, as everywhere else.
#[test]
fn colours_of_narrow_parts_are_the_mean_of_both() {
    let asked = Asked { kinds: "IPBPB", has_narrow: true, ..PLAINEST };
    let count = (1..20)
        .map(|seed| other(Asked { seed, ..asked }))
        .reduce(|a, b| [a[0] + b[0], a[1] + b[1]]);
    let [light, colours] = count.unwrap();
    assert!(light == 0 && colours > 0, "{light} and {colours}");
}

#[test]
fn any_order_gives_the_same() {
    for seed in 1..4 {
        let film = film(Asked { seed, ..PLAINEST });
        let whole = all(&film);
        assert!(whole.iter().all(|own| own.as_ref().is_some_and(|own| own.complete)));
        // Room for the three that one needs at most, and for more.
        for frames in [3, 5, 100] {
            let limits = Limits { max_pixels: PIXELS * frames, ..Limits::default() };
            let mut run = given(&film, limits);
            let mut lot = Lot::new(seed);
            let drawn: Vec<_> = (0..40).map(|_| lot.below(12) as usize).collect();
            for at in (0..12).rev().chain(drawn) {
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
    let film = film(Asked { kinds: "IPBBPBBIBBP", ..PLAINEST });
    let mut run = Run::new(Limits::default(), (0, 0), &film.0).unwrap();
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

/// A film that was played goes back from its end, with room for six. What was of no use for longest goes first; or what the caller says.
#[test]
fn what_is_kept_is_what_the_caller_wants() {
    let film = film(Asked { kinds: "IPBBPBBPBBPBBPBBPBBPBBPBBPBBPBB", ..PLAINEST });
    let whole = all(&film);
    // (What was passed is worth less than what comes.)
    let near = |now: usize| {
        move |own: usize| {
            let far = now.abs_diff(own) as u64;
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
    let film = film(Asked { kinds: "IP", ..PLAINEST });
    let plain = Limits::default();
    let new = |limits| Run::new(limits, (0, 0), &film.0).map(|_| ());
    let large = Err(Error::TooLarge { width: 64, height: 48 });
    assert_eq!(new(Limits { max_side: 63, ..plain }), large);
    assert_eq!(new(Limits { max_side: 64, ..plain }), Ok(()));
    assert_eq!(new(Limits { max_pixels: PIXELS - 1, ..plain }), large);
    let mut run = Run::new(Limits { max_work: 10, ..plain }, (0, 0), &film.0).unwrap();
    assert_eq!(run.push(&film.1[0]), Err(Error::WorkLimit));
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
    let film = film(Asked { kinds: "IPB", ..PLAINEST });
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
    let mut film = film(Asked { kinds: "IPPBPIBP", ..PLAINEST });
    let whole = all(&film);
    film.1[1].clear();
    let mut run = Run::new(Limits::default(), (0, 0), &film.0).unwrap();
    let said: Vec<_> = film.1.iter().map(|own| run.push(own).ok().map(|own| own.sound)).collect();
    let (yes, no) = (Some(true), Some(false));
    assert_eq!(said, [yes, None, no, no, no, yes, no, yes]);
    let own = all(&film);
    assert!(own[1].is_none() && own[2..5].iter().flatten().all(|own| !own.complete));
    assert!([5, 7].iter().all(|at| own[*at] == whole[*at]));
}

/// One that is cut off: what was told is as it is, and the rest as in the picture before; or as the line above, in one that needs no other.
#[test]
fn pieces_that_are_lost() {
    for has_place in [false, true] {
        let asked = Asked { kinds: "IPPPIP", piece: (3, has_place), ..PLAINEST };
        let film = film(asked);
        let whole = all(&film);
        let mut other = film.clone();
        let long = other.1[1].len();
        other.1[1].truncate(long - 1);
        let found = all(&other);
        assert!(found[0] == whole[0] && found[4..] == whole[4..]);
        assert!(found[1..4].iter().flatten().all(|own| !own.complete));
        let of = |own: &Option<Picture>, row: usize| {
            let own = own.as_ref().unwrap();
            own.planes[0].samples[row * 64..][..64].to_vec()
        };
        assert_eq!(of(&found[1], 0), of(&whole[1], 0));
        assert_eq!(of(&found[1], 47)[48..], of(&whole[0], 47)[48..]);
        let mut other = film.clone();
        let long = other.1[0].len();
        other.1[0].truncate(long - 1);
        let found = all(&other);
        assert_eq!(of(&found[0], 47)[48..], of(&whole[0], 31)[48..]);
    }
}

/// Without its first piece the others are as they were: nothing in them is made of it.
#[test]
fn pieces_stand_for_themselves() {
    for seed in 1..30 {
        let mut film = film(Asked { seed, kinds: "I", piece: (3, true), ..PLAINEST });
        let whole = all(&film)[0].clone().unwrap();
        let sample = &mut film.1[0];
        // (Its length is in as many bytes as its first says.)
        let many = usize::from(sample[0] >> 5);
        let long = sample[1..=many].iter().fold(0, |sum, own| sum << 8 | usize::from(*own));
        *sample = sample.split_off(1 + many + long);
        let own = all(&film)[0].clone().unwrap();
        assert!(whole.complete && !own.complete);
        // The first has three macroblocks at most, and a row four.
        for (own, whole) in own.planes.iter().zip(&whole.planes) {
            let rows = own.width * own.height / 3;
            assert!(own.samples[rows..] == whole.samples[rows..], "{seed}");
        }
        assert!(own.planes[0] != whole.planes[0], "{seed}");
    }
}

/// The same macroblocks told again: read once, and then it is not sound.
#[test]
fn pieces_that_tell_the_same() {
    let mut film = film(Asked { kinds: "I", piece: (1000, true), ..PLAINEST });
    let whole = all(&film)[0].clone().unwrap();
    film.1[0] = film.1[0].repeat(20);
    let own = all(&film)[0].clone().unwrap();
    assert!(own.planes == whole.planes && !own.complete);
}

#[test]
fn what_is_said_of_a_film() {
    let new = |size, setup: &[u8]| {
        let run = Run::new(Limits::default(), size, setup)?;
        Ok((run.info().width, run.info().height))
    };
    let own = said(Asked { size: (60, 44), ..PLAINEST });
    assert_eq!(new((0, 0), &own), Ok((60, 44)));
    // (With what is around it in a file.)
    assert_eq!(new((9, 9), &[b"\0\0\0\x15SMI ", &own[..]].concat()), Ok((60, 44)));
    // Without it, as the file says.
    assert_eq!(new((9, 8), b"SEQ"), Ok((9, 8)));
    let none = Err(Error::Corrupt("a film without a size"));
    assert_eq!(new((0, 8), &[]), none);
    for (number, size) in
        [(160, 120), (128, 96), (176, 144), (352, 288), (704, 576), (240, 180), (320, 240)]
            .into_iter()
            .enumerate()
    {
        let own = [b"SEQH\0\0\0\x02", &[(number as u8) << 5, 0][..]].concat();
        assert_eq!(new((0, 0), &own), Ok(size));
    }
    let own = said(Asked { is_protected: true, ..PLAINEST });
    assert_eq!(new((0, 0), &own), Ok((64, 48)));
    assert_eq!(new((0, 0), &own[..24]), Err(Error::Corrupt("its mark")));
}

/// Heads that are none.
#[test]
fn what_is_said_of_a_picture() {
    let film = film(Asked { kinds: "I", ..PLAINEST });
    let push = |own: &[u8]| {
        let mut run = Run::new(Limits::default(), (0, 0), &film.0).unwrap();
        run.push(own).map(|own| own.begins)
    };
    assert_eq!(push(&film.1[0]), Ok(true));
    assert_eq!(push(&[0xFF, 0]), Err(Error::Truncated));
    assert_eq!(push(&[0x21]), Err(Error::Truncated));
    assert_eq!(push(&[0x21, 1, 0x40]), Err(Error::Truncated));
    assert_eq!(push(&[0x01, 9, 9, 9, 9, 9]), Err(Error::Truncated));
    assert_eq!(push(&[0x23, 4, 9, 9, 9, 9]), Err(Error::Corrupt("the version of a piece")));
    let none = Err(Error::Corrupt("the kind of a picture"));
    assert_eq!(push(&[0x21, 4, 0b0000_1111, 9, 9, 9]), none);
}

/// Nothing that means anything: it ends, and is not whole.
#[test]
fn pictures_of_any_bytes() {
    for bytes in [[0u8; 2], [0xFF; 2], [0x5A, 0x93], [0xC6, 0x2D]] {
        let own = all(&filled(Asked { piece: (1, true), ..PLAINEST }, &bytes.repeat(50), 3));
        assert!(own.iter().flatten().all(|own| !own.complete) && own.len() == 12);
    }
}

#[test]
fn films_that_are_damaged() {
    let mut lot = Lot::new(9);
    let mut below = |own: usize| lot.below(own as u32) as usize;
    for asked in [PLAINEST, Asked { piece: (5, true), has_narrow: true, ..PLAINEST }] {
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
            assert_eq!(all(&other).len(), 12);
        }
    }
}
