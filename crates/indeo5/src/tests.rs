//! Films drawn by lot, each picture compared to the last bit with what `FFmpeg` reads; and pictures in any order, with parts of a film lost, damaged or refused.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: made films and a program known to be good, where a failure is a test failure"
)]

use crate::frame::{Plane, light};
use crate::head::BANDS;
use crate::made::{Asked, Lot, Out, PLAINEST, film};
use crate::moved::{Place, add};
use crate::tables::{BLOCKS, END, HEADS, TOLD, USUAL, runs};
use crate::{Error, Info, Limits, Needs, Picture, Run, Said};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Nobody says that a picture is wanted no more.
static GO: AtomicBool = AtomicBool::new(false);
/// How many pixels a picture of most of these films has.
const PIXELS: u64 = 64 * 48;

type Film = Vec<Vec<u8>>;

/// All samples given, whatever is said of them.
fn given(film: &Film, limits: Limits) -> Run {
    let mut run = Run::new(limits);
    for sample in film {
        let _said = run.push(sample);
        assert!(run.spent() <= limits.max_work);
    }
    assert_eq!(run.len(), film.len());
    run
}

fn get(run: &mut Run, film: &Film, at: usize) -> Result<Option<Picture>, Error> {
    run.picture(at, |at| &film[at], &GO)
}

/// All pictures, as far as there are any.
fn all(film: &Film) -> Vec<Option<Picture>> {
    let mut run = given(film, Limits::default());
    (0..film.len()).map(|at| get(&mut run, film, at).unwrap_or_default()).collect()
}

/// A film as AVI, which `FFmpeg` reads with what is said of it.
fn avi(asked: Asked, samples: &Film) -> Vec<u8> {
    let (size, name) = (asked.size, if asked.is_old { b"IV41" } else { b"IV50" });
    let chunk = |name: &[u8], own: &[u8]| {
        let mut all = [name, &(own.len() as u32).to_le_bytes(), own].concat();
        all.resize(all.len().next_multiple_of(2), 0);
        all
    };
    let list = |name: &[u8], own: &[u8]| chunk(b"LIST", &[name, own].concat());
    let numbers = |all: &[u32]| all.iter().flat_map(|own| own.to_le_bytes()).collect::<Vec<_>>();
    let ((width, height), count) = (size, samples.len() as u32);
    let head = numbers(&[40_000, 0, 0, 0, count, 0, 1, 0, width, height, 0, 0, 0, 0]);
    let mut stream = [b"vids", &name[..]].concat();
    stream.extend(numbers(&[0, 0, 0, 1, 25, 0, count, 0, u32::MAX, 0, 0, height << 16 | width]));
    let mut form = numbers(&[40, width, height, 24 << 16 | 1]);
    form.extend(name);
    form.extend(numbers(&[0, 0, 0, 0, 0]));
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
        folder.join(format!("indeo5-{}-{own}.{end}", std::process::id()))
    };
    let (from, to) = (at("avi"), at("yuv"));
    std::fs::write(&from, avi(asked, film)).unwrap();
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

/// How many samples of brightness and of colours are not as `FFmpeg` has them.
fn other(asked: Asked) -> [usize; 2] {
    let film = film(asked);
    let theirs = theirs(asked, &film);
    let mut rest = &theirs[..];
    let mut count = [0; 2];
    for (own, kind) in all(&film).into_iter().zip(asked.kinds.chars()) {
        assert_eq!(own.is_none(), kind == '-', "{asked:?}");
        let Some(own) = own else { continue };
        assert!(own.complete, "{asked:?}");
        for (number, plane) in own.planes.iter().enumerate() {
            let Some(theirs) = rest.split_off(..plane.samples.len()) else {
                return [usize::MAX; 2];
            };
            let off = plane.samples.iter().zip(theirs).filter(|(one, two)| one != two).count();
            count[number.min(1)] += off;
        }
    }
    assert!(rest.is_empty(), "{asked:?}");
    count
}

/// How a film of this seed is asked for.
fn drawn(seed: u64) -> Asked {
    let of = |many: u64| usize::try_from(seed % many).unwrap();
    let is_split = seed % 3 == 1;
    Asked {
        seed,
        // (Nor has it an odd size there.)
        size: if is_split {
            [(64, 48), (100, 36), (176, 144), (190, 142), (416, 52), (16, 16), (8, 6), (2, 90)]
        } else {
            [(64, 48), (100, 36), (176, 144), (189, 141), (418, 52), (16, 16), (7, 5), (1, 90)]
        }[of(8)],
        // (`FFmpeg` refuses an `S` in others.)
        kinds: if is_split {
            ["WLSCLSLC", "WCCCLC", "WWLSW", "WLLLL", "WSSSCSS"][of(5)]
        } else {
            [PLAINEST.kinds, "WCCCLC", "WWLCW", "WLLLL"][of(4)]
        },
        split: if is_split { 1 + u8::from(seed.is_multiple_of(2)) } else { 0 },
        empty: [20, 5, 80][of(7) % 3],
        moved: [70, 100, 20][of(13) % 3],
        values: [6, 40, 2][of(11) % 3],
        size_of: [60, 8, 500][of(17) % 3],
        far: [12, 60, 3][of(19) % 3],
        // (Its picture is another one there: see the README.)
        skips_second: is_split,
        ..PLAINEST
    }
}

/// Films of many sizes and kinds, of these seeds.
fn same(seeds: std::ops::Range<u64>) {
    for seed in seeds {
        assert_eq!(other(drawn(seed)), [0, 0], "{:?}", drawn(seed));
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

#[test]
fn any_order_gives_the_same() {
    for seed in 1..4 {
        let film = film(Asked { seed, ..PLAINEST });
        let whole = all(&film);
        assert!(whole.iter().all(|own| own.as_ref().is_some_and(|own| own.complete)));
        // Room for the two that one needs at most, and for more.
        for frames in [2, 5, 100] {
            let limits = Limits { max_pixels: PIXELS * frames, ..Limits::default() };
            let mut run = given(&film, limits);
            let mut lot = Lot::new(seed);
            let drawn: Vec<_> = (0..40).map(|_| lot.below(8) as usize).collect();
            for at in (0..8).rev().chain(drawn) {
                assert!(get(&mut run, &film, at).unwrap() == whole[at], "{at} with {frames}");
                assert!(run.held() <= limits.max_pixels);
            }
        }
        // And no room for them.
        let mut run = given(&film, Limits { max_pixels: PIXELS, ..Limits::default() });
        let own = get(&mut run, &film, 2);
        assert_eq!(own, Err(Error::TooLarge { width: 64, height: 48 }));
        assert!(get(&mut run, &film, 0).is_ok());
    }
}

/// What the headers say, and what follows from that.
#[test]
fn only_what_is_needed_is_decoded() {
    let film = film(Asked { kinds: "WCLLCLWLC", ..PLAINEST });
    let mut run = Run::new(Limits::default());
    for (own, kind) in film.iter().zip("WCLLCLWLC".chars()) {
        let said = run.push(own).unwrap();
        assert_eq!(said, Said { shows: true, sound: true, begins: kind == 'W' });
    }
    let needs = |run: &Run, at| run.needs(at).unwrap().unwrap();
    // (Nothing is made of a `L`.)
    let counts: Vec<_> = (0..9).map(|at| needs(&run, at).frames).collect();
    assert_eq!(counts, [1, 2, 3, 3, 3, 4, 1, 2, 2]);
    assert_eq!(needs(&run, 5), Needs { frames: 4, pixels: 4 * PIXELS });
    get(&mut run, &film, 5).unwrap();
    assert_eq!((needs(&run, 5).frames, needs(&run, 4).frames), (0, 0));
    assert_eq!(run.held(), 4 * PIXELS);
    run.let_go(2 * PIXELS);
    assert_eq!(run.held(), 2 * PIXELS);
    assert_eq!((run.needs(9), get(&mut run, &film, 9)), (Ok(None), Ok(None)));
    assert_eq!((run.info(8), run.info(9)), (Some(Info { width: 64, height: 48 }), None));
}

/// A film that was played goes back from its end, with room for six. What was of no use for longest goes first; or what the caller says.
#[test]
fn what_is_kept_is_what_the_caller_wants() {
    let film = film(Asked { kinds: "WCCCCCCCCCCCCCCCCCCCCCCCCCCCCC", ..PLAINEST });
    let whole = all(&film);
    // (Of those before it every fifth, and those next to it, are worth keeping.)
    let near = |now: usize| {
        move |own: usize| {
            if own <= now && own.is_multiple_of(5) { 5000 } else { 1000 - now.abs_diff(own) as u64 }
        }
    };
    let count = |is_told: bool| {
        let mut run = given(&film, Limits { max_pixels: 8 * PIXELS, ..Limits::default() });
        let mut count = 0;
        for at in (0..film.len()).chain((0..film.len()).rev()) {
            count += run.needs(at).unwrap().unwrap().frames;
            let data = |at: usize| &film[at][..];
            let own = if is_told {
                run.picture_by(at, data, &GO, near(at))
            } else {
                run.picture(at, data, &GO)
            };
            assert!(own.unwrap() == whole[at], "{at}");
            assert!(run.held() <= 8 * PIXELS);
        }
        run.let_go_by(2 * PIXELS, near(0));
        assert!(run.held() <= 2 * PIXELS);
        count
    };
    let (used, told) = (count(false), count(true));
    assert!(told + 5 < used, "{told} and {used}");
}

#[test]
fn limits_hold() {
    let film = film(Asked { kinds: "WC", ..PLAINEST });
    let plain = Limits::default();
    let first = |limits| Run::new(limits).push(&film[0]).map(|_| ());
    let large = Err(Error::TooLarge { width: 64, height: 48 });
    assert_eq!(first(Limits { max_side: 63, ..plain }), large);
    assert_eq!(first(Limits { max_side: 64, ..plain }), Ok(()));
    assert_eq!(first(Limits { max_pixels: PIXELS - 1, ..plain }), large);
    assert_eq!(first(Limits { max_work: 10, ..plain }), Err(Error::WorkLimit));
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
    let film = film(Asked { kinds: "WCL", ..PLAINEST });
    let mut run = given(&film, Limits::default());
    let own = run.picture(2, |at| &film[at], &AtomicBool::new(true));
    assert_eq!((own, run.held()), (Err(Error::Stopped), 0));
    // Told while the second is read.
    let stop = AtomicBool::new(false);
    let data = |at: usize| {
        stop.store(at == 1, Ordering::Relaxed);
        &film[at][..]
    };
    assert_eq!(run.picture(2, data, &stop), Err(Error::Stopped));
    assert_eq!(run.held(), PIXELS);
    let whole = all(&film);
    let own = get(&mut run, &film, 2).unwrap();
    assert_eq!(own, whole[2]);
}
/// A lost sample, and what may be made of it, up to the next that stands alone.
#[test]
fn a_lost_sample_leaves_doubt() {
    let mut film = film(Asked { kinds: "WSLCSLWC", split: 1, ..PLAINEST });
    let whole = all(&film);
    film[1].clear();
    let mut run = Run::new(Limits::default());
    let said: Vec<_> = film.iter().map(|own| run.push(own).ok().map(|own| own.sound)).collect();
    let (yes, no) = (Some(true), Some(false));
    // (Nobody knows what kind it was: it may have been one that the fourth is made of.)
    assert_eq!(said, [yes, None, no, no, no, no, yes, yes]);
    let own = all(&film);
    assert!(own[1].is_none() && own[2..6].iter().flatten().all(|own| !own.complete));
    assert_eq!(own[6..], whole[6..]);
    // (But the fourth is as it was: it is made of the first.)
    let light = |own: &Option<Picture>| own.as_ref().unwrap().planes[0].clone();
    assert_eq!(light(&own[3]), light(&whole[3]));
    let mut run = Run::new(Limits::default());
    let none = Err(Error::Corrupt("a film that does not begin"));
    assert_eq!((run.push(&film[2]), run.push(&film[6]).is_ok()), (none, true));
}

/// One that is cut off: the rest is as in the picture before; or grey, in one that needs no other.
#[test]
fn pictures_that_end_early() {
    let film = film(Asked { kinds: "WCCW", ..PLAINEST });
    let whole = all(&film);
    let row = |own: &Option<Picture>, plane: usize, row: usize| {
        let own = &own.as_ref().unwrap().planes[plane];
        own.samples[row * own.width..][..own.width].to_vec()
    };
    let mut other = film.clone();
    let long = other[1].len();
    other[1].truncate(long / 2);
    let found = all(&other);
    assert!(found[0] == whole[0] && found[3] == whole[3]);
    assert!(found[1..3].iter().flatten().all(|own| !own.complete));
    // (The colours come last.)
    assert_eq!(row(&found[1], 1, 0), row(&whole[0], 1, 0));
    assert_eq!(row(&found[1], 0, 0), row(&whole[1], 0, 0));
    let mut other = film.clone();
    let long = other[0].len();
    other[0].truncate(long / 2);
    let found = all(&other);
    assert_eq!(row(&found[0], 1, 0), [128; 16]);
    assert!(!found[0].as_ref().unwrap().complete);
}

/// Heads that are none, or that nobody has, bit by bit.
#[test]
fn heads_that_are_none() {
    let push = |parts: &[(u32, u32)], more: usize| {
        let mut out = Out::default();
        for &(own, bits) in [(0x1F, 5), (0, 3), (0, 8)].iter().chain(parts) {
            out.put(own, bits);
        }
        let mut own = out.done();
        own.resize(own.len() + more, 0);
        let mut run = Run::new(Limits::default());
        run.push(&own).map(|_| run.info(0).map(|own| (own.width, own.height)))
    };
    let of = |parts: &[(u32, u32)]| push(parts, 40);
    // No levels, the second of the sizes, and the usual blocks.
    let usual = [(0, 8), (0, 3), (1, 4), (0, 6), (6, 6)];
    let size = Ok(Some((320, 240)));
    assert_eq!((of(&usual), push(&usual, 2)), (size, Err(Error::Truncated)));
    let rest = [(0, 3), (1, 4), (0, 6), (6, 6)];
    let with = |first: &[(u32, u32)]| of(&[first, &rest].concat());
    assert_eq!(with(&[(0x40, 8), (2, 2)]), Err(Error::Unsupported("pictures in slices")));
    assert_eq!(with(&[(0x40, 8), (3, 2)]), size);
    assert_eq!(with(&[(0x21, 8), (77, 16), (0xABCD, 32)]), size);
    for levels in [2, 3, 4, 5] {
        let own = of(&[(0, 8), (levels, 3), (1, 4)]);
        assert_eq!(own, Err(Error::Unsupported("more bands than six")));
    }
    assert_eq!(of(&[(0, 8), (0, 3), (12, 4)]), Err(Error::Corrupt("a size")));
    for (height, width) in [(0, 16), (16, 0)] {
        let own = of(&[(0, 8), (0, 3), (15, 4), (height, 13), (width, 13)]);
        assert_eq!(own, Err(Error::Corrupt("a picture without a size")));
    }
    let blocks = |light, colours| of(&[(0, 8), (0, 3), (1, 4), (light, 6), (colours, 6)]);
    let other = Error::Unsupported("another transform than the usual one");
    assert_eq!((blocks(8, 6), blocks(0, 14)), (Err(other), Err(other)));
    assert_eq!(blocks(16, 6), Err(Error::Corrupt("a head")));
    for (light, colours) in [(0, 0), (0, 2), (0, 4), (2, 6), (4, 6)] {
        assert_eq!(blocks(light, colours), Err(Error::Unsupported("blocks of this size")));
    }
    let split = [(0, 8), (1, 3), (1, 4), (0, 6), (0, 6), (2, 6), (0, 6), (4, 6)];
    assert_eq!(of(&split), Err(Error::Unsupported("bands with blocks of several kinds")));
    // What begins no picture, and kinds that there are none of.
    let first = |own: u8| Run::new(Limits::default()).push(&[own, 0, 0, 0, 0, 0]);
    assert_eq!(first(0x1E), Err(Error::Corrupt("a sample without a picture")));
    assert_eq!(first(0xBF), Err(Error::Corrupt("a kind of picture")));
    assert_eq!(Run::new(Limits::default()).push(&[]), Err(Error::Truncated));
}

/// Heads with more in them than is known are read as those without.
#[test]
fn what_nobody_knows_is_passed_over() {
    for split in 0..3 {
        let film = film(Asked { has_more: true, split, ..PLAINEST });
        assert!(all(&film).iter().flatten().all(|own| own.complete));
    }
}

/// A picture of one value, 10 by 7, whose first band has a sum: that is over what is to be seen only.
#[test]
fn a_band_has_to_have_its_sum() {
    let symbols = runs(USUAL);
    let find = |own: [u8; 2]| symbols.iter().position(|found| *found == own).unwrap() as u32;
    let picture = |sum: Option<u32>| {
        let mut out = Out::default();
        for (own, bits) in [(0x1F, 5), (0, 11), (0, 8), (0, 3), (15, 4), (7, 13), (10, 13)] {
            out.put(own, bits);
        }
        out.put(0, 6).put(6, 6).whole().put(0, 24).whole().put(0, 16);
        // The first band: no flags, perhaps a sum, the lowest step; one head, and 5 in its first block.
        out.put(0, 8).put(sum.is_some().into(), 1);
        if let Some(sum) = sum {
            out.put(sum, 16);
        }
        out.put(0, 5).whole().put(0, 2).whole().put(1 << 1, 5).whole();
        out.code(BLOCKS[7], find([0, 9]));
        out.code(BLOCKS[7], find([END, 0]));
        out.whole();
        for _ in 0..2 {
            out.put(0, 8).put(0, 6).whole().put(0, 2).whole().put(0, 2).whole();
        }
        all(&vec![out.done()]).remove(0).unwrap()
    };
    let value = i32::from(picture(None).planes[0].samples[0]) - 128;
    assert!(value > 2);
    let sum = value.cast_unsigned() * 70;
    let whole = |sum| picture(sum).planes[0].samples == [u8::try_from(value + 128).unwrap(); 70];
    assert!(whole(None) && whole(Some(sum)));
    assert_eq!(
        [None, Some(sum), Some(sum + 1)].map(|sum| picture(sum).complete),
        [true, true, false]
    );
}

/// Bands of what is high downwards and to the right are treated alike: a picture on its side is made of those on theirs. (`FFmpeg` has it otherwise for
/// the first of them, and agrees on the second.)
#[test]
fn a_picture_on_its_side() {
    const SIDE: usize = 12;
    let mut lot = Lot::new(5);
    let bands: [Plane; BANDS] = std::array::from_fn(|_| Plane {
        width: SIDE,
        height: SIDE,
        samples: (0..SIDE * SIDE).map(|_| lot.below(160) as i16 - 80).collect(),
    });
    let turned = |own: &[i16]| -> Vec<i16> {
        (0..SIDE * SIDE).map(|at| own[at % SIDE * SIDE + at / SIDE]).collect()
    };
    let other: [Plane; BANDS] = std::array::from_fn(|at| Plane {
        width: SIDE,
        height: SIDE,
        samples: turned(&bands[[0, 2, 1, 3, 4, 5][at]].samples),
    });
    let (one, two) = (light(&bands, (24, 24)).unwrap(), light(&other, (24, 24)).unwrap());
    for at in 0..24 * 24 {
        assert_eq!(one.samples[at], two.samples[at % 24 * 24 + at / 24], "{at}");
    }
}

/// With all four bands it is as `FFmpeg` has it in every row where that does not add more.
#[test]
fn split_films_are_as_ffmpeg_has_them_in_every_other_row() {
    for seed in 0..6 {
        let asked = Asked { seed, split: 1, kinds: "WSCL", ..PLAINEST };
        let film = film(asked);
        let theirs = theirs(asked, &film);
        let pictures = theirs.as_chunks::<{ 64 * 48 * 9 / 8 }>().0;
        assert_eq!(pictures.len(), 4);
        for (own, theirs) in all(&film).iter().zip(pictures) {
            let own = &own.as_ref().unwrap().planes;
            for row in (0..48).step_by(2) {
                assert_eq!(own[0].samples[row * 64..][..64], theirs[row * 64..][..64], "{row}");
            }
            assert_eq!([&own[1].samples[..], &own[2].samples].concat(), theirs[64 * 48..]);
        }
    }
}

/// A sample that has no picture: the one before it stays, and is what the next is made of.
#[test]
fn a_sample_may_have_none() {
    let film = film(Asked { kinds: "WC-C", ..PLAINEST });
    let mut run = Run::new(Limits::default());
    let shows: Vec<_> = film.iter().map(|own| run.push(own).unwrap().shows).collect();
    assert_eq!(shows, [true, true, false, true]);
    assert_eq!((get(&mut run, &film, 2), run.info(2)), (Ok(None), None));
    assert_eq!(run.needs(3).unwrap().unwrap().frames, 3);
    assert!(get(&mut run, &film, 3).unwrap().unwrap().complete);
}

/// Motions that lead out of the picture find what is at its edge.
#[test]
fn what_lies_outside_is_as_the_edge() {
    let asked = Asked { kinds: "WCCC", is_inside: false, far: 60, moved: 100, ..PLAINEST };
    for seed in 1..5 {
        for split in 0..3 {
            let own = all(&film(Asked { seed, split, ..asked }));
            assert!(own.iter().flatten().all(|own| own.complete) && own.len() == 4);
        }
    }
    let past = Plane { width: 8, height: 8, samples: (0..64).collect() };
    for (motion, has_halves, first, last) in [
        ([0, 0], false, 0, 63),
        ([-100, -100], false, 0, 0),
        ([100, 100], false, 63, 63),
        ([-3, 100], false, 7, 39),
        // (Between the first two of a row, of a column, and of all four: what is left is dropped.)
        ([0, 1], true, 0, 63),
        ([1, 0], true, 4, 63),
        ([1, 1], true, 4, 63),
        ([-1, 3], true, 1, 59),
    ] {
        let mut block = [[0; 8]; 8];
        add(&mut block, &past, Place { x: 0, y: 0, motion, has_halves });
        assert_eq!((block[0][0], block[7][7]), (first, last), "{motion:?}");
    }
}

/// Nothing that means anything: it ends, and is not whole.
#[test]
fn pictures_of_any_bytes() {
    for bytes in [[0xFFu8; 2], [0x5A, 0x93], [0xC6, 0x2D]] {
        let mut film = film(Asked { kinds: "WCCL", ..PLAINEST });
        for (own, head) in film.iter_mut().zip([17, 3, 3, 3]) {
            own.truncate(head);
            own.extend(bytes.repeat(20));
        }
        let own = all(&film);
        assert!(own.iter().flatten().all(|own| !own.complete) && own.len() == 4);
    }
}

#[test]
fn films_that_are_damaged() {
    let mut lot = Lot::new(9);
    let mut below = |own: usize| lot.below(own as u32) as usize;
    for asked in [PLAINEST, Asked { far: 32, split: 1, ..PLAINEST }] {
        let film = film(asked);
        for _ in 0..100 {
            let mut other = film.clone();
            let sample = below(other.len());
            let own = &mut other[sample];
            for _ in 0..=below(3) {
                let at = below(own.len());
                own[at] ^= 1 << below(8);
            }
            if below(4) == 0 {
                own.truncate(below(own.len()));
            }
            assert_eq!(all(&other).len(), 8);
        }
    }
}

/// How a film of Indeo 4 of this seed is asked for.
fn drawn_old(seed: u64) -> Asked {
    let kinds = ["WLSSLLSS", "WWLWSL-S", "WLLLL", "WSSSSS"][(seed % 4) as usize];
    Asked { is_old: true, kinds, skips_second: false, split: (seed % 3 == 1).into(), ..drawn(seed) }
}

#[test]
fn old_films_are_as_ffmpeg() {
    for seed in 0..40 {
        let asked = drawn_old(seed);
        assert_eq!(other(asked), [0; 2], "{asked:?}");
    }
}

/// The same film in both: what one reads, the other does not go on from.
#[test]
fn films_of_both_do_not_mix() {
    let (new, old) = (film(PLAINEST), film(Asked { is_old: true, kinds: "WSLS", ..PLAINEST }));
    let none = Err(Error::Corrupt("a film that does not begin"));
    let mut run = Run::new(Limits::default());
    assert!(run.push(&old[0]).is_ok());
    assert_eq!(run.push(&new[1]), none);
    assert!(run.push(&new[0]).is_ok());
    // (Here it is not as large as it says, or its blocks are not known: it is read, and not whole.)
    assert!(run.push(&old[1]).is_ok());
    let all = [&old[0], &new[1], &new[0], &old[1]];
    assert!(!run.picture(3, |at| all[at], &GO).unwrap().unwrap().complete);
}

/// Heads of Indeo 4 that are none, or that nobody has, part by part.
#[test]
fn old_heads_that_are_none() {
    let push = |parts: &[(u32, u32)]| {
        let mut out = Out::default();
        out.put(0x3_FFF8, 18);
        for &(own, bits) in parts {
            out.put(own, bits);
        }
        let mut own = out.done();
        own.resize(own.len() + 40, 0);
        let mut run = Run::new(Limits::default());
        run.push(&own).map(|_| run.info(0).map(|own| (own.width, own.height)))
    };
    // No clear places, a mark, how long, a lock; the second of the sizes; no slices, and light and colours in a band each.
    let usual = [(0, 3), (0, 4), (1, 3), (0, 1), (0, 2), (3, 2), (3, 2), (0, 15)];
    let with = |at: usize, own: (u32, u32)| {
        let mut all = usual;
        all[at] = own;
        push(&all)
    };
    let size = Ok(Some((320, 240)));
    assert_eq!((push(&usual), with(0, (1, 3)), with(1, (1, 4))), (size, size, size));
    assert_eq!((with(0, (5, 3)), with(0, (6, 3))), (Ok(None), Ok(None)));
    assert_eq!(with(0, (3, 3)), Err(Error::Unsupported("pictures made of two others")));
    assert_eq!(with(0, (7, 3)), Err(Error::Corrupt("a kind of picture")));
    assert_eq!(with(1, (2, 4)), Err(Error::Corrupt("a head")));
    let more = [(0, 3), (0, 4), (7, 3), (0, 32)];
    assert_eq!(push(&more), Err(Error::Corrupt("a picture without a size")));
    assert_eq!(with(3, (1 | 9 << 1 | 15 << 5, 9)), size);
    assert_eq!(with(3, (1 | 7 << 1 | 9 << 5, 9)), size);
    for own in [6 << 1 | 9 << 5, 7 << 1 | 8 << 5] {
        assert_eq!(with(3, (1 | own, 9)), Err(Error::Unsupported("pictures in slices")));
    }
    for own in 1..4 {
        assert_eq!(with(4, (own, 2)), Err(Error::Unsupported("colours of this size")));
    }
    assert_eq!(with(5, (2 | 0xFF << 2, 10)), size);
    for (at, own) in [(5, 0), (5, 1), (5, 2 | 0xFE << 2), (6, 0), (6, 1), (6, 2 | 0xFF << 2)] {
        assert_eq!(
            with(at, (own, 10)),
            Err(Error::Unsupported("more bands than six")),
            "{at} {own}"
        );
    }
    assert_eq!(
        Run::new(Limits::default()).push(&[0xF8, 0xFF, 2]),
        Err(Error::Corrupt("a sample without a picture"))
    );
}

/// Where blocks are of rows or columns only, each that stands alone goes on from the value of the one before: films say so by their sums.
#[test]
fn what_is_first_goes_on_from_block_to_block() {
    let symbols = runs(USUAL);
    let find = |own: [u8; 2]| symbols.iter().position(|found| *found == own).unwrap() as u32;
    for (turn, order, way) in [(1, 3, 0), (2, 2, 1), (3, 2, 2), (0, 0, 3)] {
        let mut out = Out::default();
        out.put(0x3_FFF8, 18).put(0, 7).put(7, 3).put(16, 16).put(16, 16).put(0, 3).put(15, 4);
        out.put(0, 15).whole();
        // Steps of 1: four blocks with one head, of which the first and the last have a number in the first place: 100 and -40.
        out.put(0, 21).put(turn, 5).put(order, 4).put(0, 5).put(0, 3).whole();
        let mut body = Out::default();
        body.put(0b10010, 5);
        body.code(HEADS[7], 0);
        body.whole();
        for own in [100, -40i32] {
            body.code(BLOCKS[7], find([TOLD, 0]));
            let own = if own > 0 { own * 2 - 1 } else { -own * 2 }.cast_unsigned();
            body.code(BLOCKS[7], 0);
            body.code(BLOCKS[7], own & 63);
            body.code(BLOCKS[7], own >> 6);
            body.code(BLOCKS[7], find([END, 0]));
        }
        let body = body.done();
        out.put(2, 2).put(body.len() as u32 + 2, 8).whole();
        for own in body {
            out.put(own.into(), 8);
        }
        for plane in 1..3 {
            out.put(plane, 2).put(0, 9).put(2, 2).put(0, 7).put(0, 1).put(11, 5).put(5, 4);
            out.put(0, 5).put(0, 3).whole().put(2, 2).put(3, 8).whole().put(0, 2).whole();
        }
        let own = all(&vec![out.done()]).remove(0).unwrap();
        assert!(own.complete);
        let light = &own.planes[0].samples;
        let first = [0, 8, 128, 136].map(|at| i32::from(light[at]) - 128);
        let least = [(25, 15), (25, 15), (100, 60), (12, 7)][way];
        assert_eq!(first, [least.0, least.0, least.0, least.1], "{turn}");
    }
}
