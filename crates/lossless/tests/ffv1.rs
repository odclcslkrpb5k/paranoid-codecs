//! FFV1 as `FFmpeg` encodes it, compared with what it reads itself.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "a test: made films and a program known to be good, where a failure is a test failure"
)]

mod made;

use made::{Made, film, stored};
use paranoid_lossless::ffv1::{Run, Said};
use paranoid_lossless::{Error, Limits, Picture};
use std::sync::atomic::AtomicBool;

fn run(made: &Made) -> Run {
    let setup = Some(&made.setup[..]).filter(|own| !own.is_empty());
    let mut run = Run::new(Limits::default(), made.size, setup).unwrap();
    for own in &made.samples {
        assert!(run.push(own).unwrap().sound);
    }
    run
}

fn all(made: &Made, run: &mut Run) -> Vec<Picture> {
    let go = AtomicBool::new(false);
    (0..made.samples.len())
        .map(|at| run.picture(at, |at| &made.samples[at][..], &go).unwrap().unwrap())
        .collect()
}

fn compare(kind: &str, how: &str) -> (Made, Vec<Picture>) {
    // (`FFmpeg` makes no four slices of which one would begin in the middle of a sample of colour.)
    let size = if how.contains("-slices 4") { "50x36" } else { "51x37" };
    let made = film(kind, size, &format!("-c:v ffv1 {how}"));
    let pictures = all(&made, &mut run(&made));
    assert_eq!(pictures.len(), 4);
    assert!(pictures.iter().all(|own| own.complete), "{kind} {how}");
    let own: Vec<u8> = pictures.iter().flat_map(stored).collect();
    assert!(own == made.theirs, "{kind} {how}");
    (made, pictures)
}

/// Kinds of 8 bits.
const EIGHT: [&str; 8] =
    ["yuv420p", "yuv422p", "yuv444p", "yuv411p", "gray", "yuva420p", "bgr0", "bgra"];

#[test]
fn the_first_versions() {
    for kind in EIGHT {
        compare(kind, "-level 1 -coder 0 -context 0 -g 3");
        compare(kind, "-level 1 -coder 1 -context 1 -g 3");
    }
    compare("yuv420p", "-level 0 -coder 0");
    compare("yuv420p", "-level 0 -coder 1");
    compare("yuv420p16", "-level 1 -coder 1");
}

#[test]
fn the_third_version() {
    for kind in EIGHT {
        compare(kind, "-level 3 -coder 0 -context 1 -g 3 -slices 4");
        compare(kind, "-level 3 -coder 1 -context 0 -g 1 -slices 9 -slicecrc 1");
        compare(kind, "-level 3 -coder 2 -context 1 -g 4 -slices 6 -slicecrc 0");
    }
}

#[test]
fn more_than_8_bits() {
    for kind in [
        "yuv420p9",
        "yuv422p10",
        "yuv444p12",
        "yuv420p14",
        "yuv444p16",
        "gray10",
        "gray16",
        "yuva422p10",
        "yuva444p16",
        "gbrp9",
        "gbrp10",
        "gbrp14",
        "gbrp16",
        "gbrap10",
        "gbrap16",
    ] {
        compare(kind, "-level 3 -coder 1 -context 0 -g 3 -slices 4");
        compare(kind, "-level 3 -coder 2 -context 1 -g 3 -slices 4");
    }
}

/// In any order, with little held, on threads: pictures are the same.
#[test]
fn how_it_is_asked_for_changes_nothing() {
    for how in [
        "-level 3 -coder 0 -g 4 -slices 6",
        "-level 3 -coder 1 -g 4 -slices 6",
        "-level 1 -coder 1 -g 4",
    ] {
        let (made, pictures) = compare("yuv420p", how);
        let go = AtomicBool::new(false);
        let mut own = run(&made);
        assert!(own.said(0).begins && !own.said(1).begins);
        assert_eq!(own.needs(3).unwrap().map(|own| own.frames), Some(4));
        for at in [3, 1, 2, 0, 3] {
            let picture = own.picture(at, |at| &made.samples[at][..], &go).unwrap().unwrap();
            assert!(stored(&picture) == stored(&pictures[at]), "{how}: {at}");
            assert!(own.held() > 0);
            own.let_go(0);
            assert_eq!(own.held(), 0);
        }
        #[cfg(feature = "threads")]
        for threads in [2, 3, 16] {
            let mut own = run(&made).on_threads(std::num::NonZeroUsize::new(threads).unwrap());
            assert!(all(&made, &mut own) == pictures, "{threads} threads");
        }
        let mut own = run(&made);
        let stopped = own.picture(3, |at| &made.samples[at][..], &AtomicBool::new(true));
        assert_eq!(stopped.unwrap_err(), Error::Stopped);
    }
}

/// A slice whose sum is wrong is said, and so are pictures that go on from it; until one begins anew.
#[test]
fn damage_is_said() {
    let mut made =
        film("yuv420p", "50x36", "-c:v ffv1 -level 3 -coder 1 -g 2 -slices 4 -slicecrc 1");
    let half = made.samples[0].len() / 2;
    made.samples[0][half] ^= 0x10;
    let own = all(&made, &mut run(&made));
    assert_eq!(own.iter().map(|own| own.complete).collect::<Vec<_>>(), [false, false, true, true]);
    // One that ends too early is cut off, which its first look tells.
    let long = made.samples[2].len();
    made.samples[2].truncate(long - 1);
    let mut own = Run::new(Limits::default(), made.size, Some(&made.setup)).unwrap();
    let said: Vec<Said> = made.samples.iter().map(|sample| own.push(sample).unwrap()).collect();
    assert_eq!(said.iter().map(|own| own.sound).collect::<Vec<_>>(), [true, true, false, false]);
    // A slice that is there twice covers another.
    let film = film("yuv420p", "50x36", "-c:v ffv1 -level 3 -coder 1 -g 1 -slices 4 -slicecrc 1");
    let first = &film.samples[0];
    // (The last three bytes before the sum and its byte say how long a slice is.)
    let cut = |own: &'_ [u8]| {
        let long = u16::from_be_bytes([own[own.len() - 7], own[own.len() - 6]]);
        own.len() - usize::from(long) - 8
    };
    let last = cut(first);
    let third = cut(&first[..last]);
    let twice = [&first[..third], &first[last..], &first[last..]].concat();
    for (sample, is_whole) in [(twice, false), (first.clone(), true)] {
        let mut run = Run::new(Limits::default(), film.size, Some(&film.setup)).unwrap();
        run.push(&sample).unwrap();
        let picture = run.picture(0, |_| &sample, &AtomicBool::new(false)).unwrap().unwrap();
        assert_eq!(picture.complete, is_whole);
    }
    // One that is not there shows nothing.
    assert_eq!(own.push(&[]), Ok(Said::default()));
    assert_eq!(own.picture(4, |_| &[], &AtomicBool::new(false)), Ok(None));
}

/// Samples with nothing in them are passed over; and one that goes on from none shows nothing.
#[test]
fn an_empty_sample_changes_nothing() {
    let (mut made, pictures) = compare("yuv420p", "-level 3 -coder 1 -g 9 -slices 4");
    made.samples.insert(2, Vec::new());
    let mut own = Run::new(Limits::default(), made.size, Some(&made.setup)).unwrap();
    assert!(!own.push(&made.samples[1]).unwrap().shows);
    let mut own = Run::new(Limits::default(), made.size, Some(&made.setup)).unwrap();
    let shows: Vec<bool> =
        made.samples.iter().map(|sample| own.push(sample).unwrap().shows).collect();
    assert_eq!(shows, [true, true, false, true, true]);
    let go = AtomicBool::new(false);
    let last = own.picture(4, |at| &made.samples[at][..], &go).unwrap().unwrap();
    assert!(stored(&last) == stored(&pictures[3]), "after an empty one");
}

#[test]
fn limits_hold() {
    let made = film("yuv420p", "50x36", "-c:v ffv1 -level 3 -coder 1 -slices 4");
    let with = |limits| Run::new(limits, made.size, Some(&made.setup));
    let few = Limits { max_pixels: 50 * 36 - 1, ..Limits::default() };
    assert_eq!(with(few).unwrap_err(), Error::TooLarge { width: 50, height: 36 });
    let mut own = run(&made);
    let go = AtomicBool::new(false);
    let work = own.picture(0, |at| &made.samples[at][..], &go).unwrap().unwrap().work;
    assert_eq!(work, own.spent());
    own.let_go(0);
    own.set_max_work(own.spent() - 1);
    assert_eq!(own.picture(0, |at| &made.samples[at][..], &go).unwrap_err(), Error::WorkLimit);
}
