//! Films drawn by lot, each picture compared to the last bit with what `FFmpeg` reads; and pictures in any order, with parts of a film lost, damaged or refused.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: made films and a program known to be good, where a failure is a test failure"
)]

use crate::made::{self, Asked, Lot, PLAINEST, film};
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
fn avi(size: (u32, u32), samples: &Film) -> Vec<u8> {
    let chunk = |name: &[u8], own: &[u8]| {
        let mut all = [name, &(own.len() as u32).to_le_bytes(), own].concat();
        all.resize(all.len().next_multiple_of(2), 0);
        all
    };
    let list = |name: &[u8], own: &[u8]| chunk(b"LIST", &[name, own].concat());
    let numbers = |all: &[u32]| all.iter().flat_map(|own| own.to_le_bytes()).collect::<Vec<_>>();
    let ((width, height), count) = (size, samples.len() as u32);
    let head = numbers(&[40_000, 0, 0, 0, count, 0, 1, 0, width, height, 0, 0, 0, 0]);
    let mut stream = b"vidsIV32".to_vec();
    stream.extend(numbers(&[0, 0, 0, 1, 25, 0, count, 0, u32::MAX, 0, 0, height << 16 | width]));
    let mut form = numbers(&[40, width, height, 24 << 16 | 1]);
    form.extend(b"IV32");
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
        folder.join(format!("indeo3-{}-{own}.{end}", std::process::id()))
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

/// How many samples of brightness and of colours are not as `FFmpeg` has them.
fn other(asked: Asked) -> [usize; 2] {
    let film = film(asked);
    let theirs = theirs(asked, &film);
    let mut rest = &theirs[..];
    let mut count = [0; 2];
    for own in all(&film) {
        let own = own.unwrap();
        assert!(own.complete, "{asked:?}");
        for (number, plane) in own.planes.iter().enumerate() {
            let theirs = rest.split_off(..plane.samples.len()).unwrap();
            let off = plane.samples.iter().zip(theirs).filter(|(one, two)| one != two).count();
            count[number.min(1)] += off;
        }
    }
    assert!(rest.is_empty(), "{asked:?}");
    count
}

/// Films of many sizes and kinds, of these seeds.
fn same(seeds: std::ops::Range<u64>) {
    for seed in seeds {
        let of = |many: u64| usize::try_from(seed % many).unwrap();
        let ways = [PLAINEST.ways, &[0, 11], &[10], &[1, 4], &[3]][of(17) % 5];
        // (The tables after the first 16: in cells with a motion `FFmpeg` changes the picture before for them, unless there are two.)
        let is_second = seed % 8 == 1 || ways == [1, 4] && seed % 2 == 0;
        let asked = Asked {
            seed,
            size: [(64, 48), (100, 36), (176, 144), (188, 140), (420, 52), (16, 16), (640, 20)]
                [of(7)],
            kinds: if seed % 8 == 1 { "III" } else { [PLAINEST.kinds, "IPPPPP", "IIBPB"][of(3)] },
            cut: [60, 90, 20][of(11) % 3],
            empty: [30, 5, 80][of(5) % 3],
            moved: [70, 100, 20][of(13) % 3],
            ways,
            first: if is_second { 16 } else { 0 },
            far: [20, 127, 2][of(19) % 3],
            codes: [248, 20][of(2)],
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
    let film = film(Asked { kinds: "IPBBPBIBP", ..PLAINEST });
    let mut run = Run::new(Limits::default());
    for (own, kind) in film.iter().zip("IPBBPBIBP".chars()) {
        let said = run.push(own).unwrap();
        assert_eq!(said, Said { shows: true, sound: true, begins: kind == 'I' });
    }
    let needs = |run: &Run, at| run.needs(at).unwrap().unwrap();
    // (Nothing is made of a `B`.)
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
    let film = film(Asked { kinds: "IPPPPPPPPPPPPPPPPPPPPPPPPPPPPP", ..PLAINEST });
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
    let film = film(Asked { kinds: "IP", ..PLAINEST });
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
    let film = film(Asked { kinds: "IPB", ..PLAINEST });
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

/// A lost sample, and what may be made of it, up to the next key.
#[test]
fn a_lost_sample_leaves_doubt() {
    let mut film = film(Asked { kinds: "IPPBIBP", ..PLAINEST });
    let whole = all(&film);
    film[1].clear();
    let mut run = Run::new(Limits::default());
    let said: Vec<_> = film.iter().map(|own| run.push(own).ok().map(|own| own.sound)).collect();
    let (yes, no) = (Some(true), Some(false));
    assert_eq!(said, [yes, None, no, no, yes, yes, yes]);
    let own = all(&film);
    assert!(own[1].is_none() && own[2..4].iter().flatten().all(|own| !own.complete));
    assert_eq!(own[4..], whole[4..]);
    // One that does not begin with a key has no size.
    let mut run = Run::new(Limits::default());
    let none = Err(Error::Corrupt("a film that does not begin"));
    assert_eq!((run.push(&film[2]), run.push(&film[4]).is_ok()), (none, true));
}

/// One that is cut off: what was told is as it is, and the rest as in the picture before; or grey, in one that needs no other.
#[test]
fn pictures_that_end_early() {
    let film = film(Asked { kinds: "IPPI", ..PLAINEST });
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
    // (How light it is comes last.)
    assert_eq!(row(&found[1], 1, 0), row(&whole[1], 1, 0));
    assert_eq!(row(&found[1], 0, 47), row(&whole[0], 0, 47));
    let mut other = film.clone();
    let long = other[0].len();
    other[0].truncate(long / 2);
    assert_eq!(row(&all(&other)[0], 0, 47), [128; 64]);
}

/// Heads that are none, by what one byte or some are instead.
#[test]
fn heads_that_are_none() {
    let plain = film(Asked { kinds: "I", ..PLAINEST }).remove(0);
    let push = |own: &[u8]| Run::new(Limits::default()).push(own).map(|own| own.begins);
    let with = |at: usize, own: &[u8]| {
        let mut film = plain.clone();
        film[at..][..own.len()].copy_from_slice(own);
        push(&film)
    };
    assert_eq!(push(&plain), Ok(true));
    assert_eq!(with(0, &[1]), Err(Error::Corrupt("a head that does not fit its sum")));
    assert_eq!(with(16, &[33]), Err(Error::Unsupported("another version")));
    assert_eq!(with(18, &[7]), Err(Error::Unsupported("samples of 8 bits")));
    assert_eq!(with(18, &[0x15]), Err(Error::Unsupported("motions of halves of samples")));
    assert_eq!(with(18, &[0x25]), Err(Error::Unsupported("motions of halves of samples")));
    for side in [0, 12, 49, 644] {
        let side = u16::to_le_bytes(side);
        assert_eq!(with(28, &side), Err(Error::Corrupt("a size that there is not")));
        assert_eq!(with(30, &side), Err(Error::Corrupt("a size that there is not")));
    }
    assert_eq!(with(28, &[0xE4, 1]), Err(Error::Corrupt("a size that there is not")));
    for at in [32, 36, 40] {
        assert_eq!(with(at, &[47, 0]), Err(Error::Corrupt("a plane that lies outside")));
        assert_eq!(with(at, &[0, 0, 1]), Err(Error::Corrupt("a plane that lies outside")));
    }
    for long in [0, 15, 23, 63] {
        assert_eq!(push(&plain[..long]), Err(Error::Truncated));
    }
}

/// A sample that has no picture: the one before it stays, and is what the next is made of.
#[test]
fn a_sample_may_have_none() {
    let film = film(Asked { kinds: "IP-P", ..PLAINEST });
    let mut run = Run::new(Limits::default());
    let shows: Vec<_> = film.iter().map(|own| run.push(own).unwrap().shows).collect();
    assert_eq!(shows, [true, true, false, true]);
    assert_eq!((get(&mut run, &film, 2), run.info(2)), (Ok(None), None));
    assert_eq!(run.needs(3).unwrap().unwrap().frames, 3);
    assert!(get(&mut run, &film, 3).unwrap().unwrap().complete);
}

/// A picture whose last codes lie behind the end that its head names: they are not read.
#[test]
fn what_is_behind_is_not_read() {
    let plane = [&[0; 4][..], &[0xB0, 0, 0xFB, 16]].concat();
    let whole = made::sample(0, 5, ((16, 16), 0, [0; 16]), &[plane.clone(), plane.clone(), plane]);
    let complete = |own: Vec<u8>| all(&vec![own])[0].as_ref().unwrap().complete;
    assert!(complete(whole.clone()));
    let mut short = whole;
    let all = u32::from_le_bytes(*short[12..].first_chunk().unwrap());
    short[12..16].copy_from_slice(&(all - 1).to_le_bytes());
    short[8..12].copy_from_slice(&(0x4652_4D48 ^ (all - 1)).to_le_bytes());
    assert!(!complete(short));
}

/// A cell without a motion whose blocks are left as they are: nobody knows how that is.
#[test]
fn what_is_left_is_not_known() {
    let plane = |own: &[u8]| [&[0; 4], own, &[0; 8]].concat();
    let whole = plane(&[0xB0, 0, 0xFB, 16]);
    let sample = |own: &[u8]| {
        let planes = [plane(own), whole.clone(), whole.clone()];
        made::sample(0, 5, ((16, 16), 0, [0; 16]), &planes)
    };
    for (own, is_known) in [
        (&[0xB0, 0, 0xFB, 16][..], true),
        // One of them, all of them, the last one; or the cell is said to be so.
        (&[0xB0, 0, 0xFA, 0xFB, 15], false),
        (&[0xB0, 0, 0xFB, 0x30], false),
        (&[0xB0, 0, 0xFB, 15, 0xFF, 0xFB, 0x21], false),
        (&[0xA4], false),
        // (And some that are none.)
        (&[0xB0, 0x20], false),
        (&[0xA8], false),
        (&[0xB0, 0, 0xF8], false),
        (&[0xB0, 0, 0xFB, 0], false),
        (&[0xB0, 0, 0xFB, 0x50], false),
    ] {
        let own = all(&vec![sample(own)]).remove(0).unwrap();
        assert_eq!(own.complete, is_known);
        assert!(own.planes[0].samples.iter().all(|own| *own == 128));
    }
}

/// Nothing that means anything: it ends, and is not whole.
#[test]
fn pictures_of_any_bytes() {
    for bytes in [[0u8; 2], [0x5A, 0x93], [0xC6, 0x2D]] {
        let mut film = film(Asked { kinds: "IPPB", ..PLAINEST });
        for (own, head) in film.iter_mut().zip([8, 5, 5, 5]) {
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
    for asked in [PLAINEST, Asked { far: 32, cut: 90, ..PLAINEST }] {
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
