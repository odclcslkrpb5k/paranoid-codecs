//! Pictures of a film in any order, with parts of it lost, damaged or refused.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::integer_division_remainder_used,
    reason = "a test: made films, where a failure is a test failure"
)]

use paranoid_oldvideo::{Codec, Error, Limits, Picture, Run, Setup};
use std::sync::atomic::{AtomicBool, Ordering};

/// Nobody says that a picture is wanted no more.
static GO: AtomicBool = AtomicBool::new(false);

/// Films of 16 by 8 pixels.
const FORM: Setup =
    Setup { codec: Codec::Graphics, width: 16, height: 8, bits: 8, palette: Some(COLOURS) };
const PICTURE: u64 = 16 * 8;
/// Colours that differ.
const COLOURS: [[u8; 3]; 256] = {
    let mut own = [[0; 3]; 256];
    (own[1], own[2], own[3]) = ([1; 3], [2; 3], [3; 3]);
    own
};

/// Each sixth picture is of one colour, and those after it change one square each.
fn film(count: usize) -> Vec<Vec<u8>> {
    let one = |at: usize| {
        let colour = u8::try_from(at % 3 + 1).unwrap();
        let skip = u8::try_from(at % 6).unwrap();
        if skip == 0 {
            vec![0, 0, 0, 0, 0x67, colour]
        } else {
            vec![0, 0, 0, 0, skip, 0x60, colour]
        }
    };
    (0..count).map(one).collect()
}

fn given(samples: &[Vec<u8>], limits: Limits) -> Run {
    let mut run = Run::new(limits, &FORM).unwrap();
    for own in samples {
        let _said = run.push(own);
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
fn pictures_come_in_any_order() {
    let samples = film(20);
    let wanted = all(&samples);
    assert!(wanted.iter().all(|own| own.complete));
    // Room for as few as it takes, and for all of them.
    for pixels in [2 * PICTURE, 5 * PICTURE, 1 << 20] {
        let limits = Limits { max_pixels: pixels, ..Limits::default() };
        let mut run = given(&samples, limits);
        for at in (0..20).rev().chain((0..20).map(|at| at * 7 % 20)) {
            assert_eq!(get(&mut run, &samples, at).unwrap().as_ref(), Some(&wanted[at]), "{at}");
            assert!(run.held() <= pixels);
        }
        run.let_go(0);
        assert_eq!(run.held(), 0);
    }
    assert_eq!(get(&mut given(&samples, Limits::default()), &samples[..1], 20), Ok(None));
}

#[test]
fn it_begins_where_nothing_is_left_of_the_one_before() {
    let samples = film(14);
    let mut run = given(&samples, Limits::default());
    for at in 0..14 {
        let said = run.said(at);
        assert_eq!((said.begins, said.shows, said.sound), (at % 6 == 0, true, true), "{at}");
        assert_eq!(run.needs(at).unwrap().unwrap().frames, at % 6 + 1);
    }
    assert_eq!(run.said(14), paranoid_oldvideo::Said::default());
    assert_eq!((run.size(0), run.size(14)), (Some((16, 8)), None));
    let read = std::cell::RefCell::new(Vec::new());
    let _own =
        run.picture_told(9, |at| &samples[at], &GO, |_| 0, |left| read.borrow_mut().push(left));
    assert_eq!(*read.borrow(), [4, 3, 2, 1]);
    assert_eq!(run.needs(9).unwrap().unwrap().frames, 0);
    assert_eq!(run.needs(10).unwrap().unwrap().frames, 1);
    // An empty one is the same picture again.
    let samples = [samples[7].clone(), Vec::new()];
    let own = all(&samples);
    assert_eq!(own[0], own[1]);
    assert!(!given(&samples, Limits::default()).said(1).begins);
}

#[test]
fn damage_is_told_until_it_is_over() {
    let mut samples = film(14);
    let wanted = all(&samples);
    samples[8].pop();
    let mut run = given(&samples, Limits::default());
    for (at, wanted) in wanted.iter().enumerate() {
        let is_whole = !(8..12).contains(&at);
        assert_eq!(run.said(at).sound, is_whole, "{at}");
        let own = get(&mut run, &samples, at).unwrap().unwrap();
        assert_eq!(own.complete, is_whole);
        assert!(!is_whole || own == *wanted);
    }
}

#[test]
fn colours_can_change() {
    let samples = film(4);
    let mut run = Run::new(Limits::default(), &FORM).unwrap();
    assert!(run.has_palette());
    for (at, own) in samples.iter().enumerate() {
        if at == 2 {
            run.set_palette(&[[9; 3]; 256]).unwrap();
        }
        run.push(own).unwrap();
    }
    // Each has those of its time, in whatever order.
    for at in [3, 0, 2, 1] {
        let own = get(&mut run, &samples, at).unwrap().unwrap();
        assert_eq!(own.pixels[0], if at < 2 { 1 } else { 9 }, "{at}");
    }
}

#[test]
fn it_stops_when_nobody_wants_it() {
    let samples = film(6);
    let mut run = given(&samples, Limits::default());
    let stop = AtomicBool::new(false);
    let own = run.picture_told(
        5,
        |at| &samples[at],
        &stop,
        |_| 0,
        |left| {
            stop.store(left == 3, Ordering::Relaxed);
        },
    );
    assert_eq!(own, Err(Error::Stopped));
    // What was made by then is still there.
    assert_eq!(run.needs(5).unwrap().unwrap().frames, 3);
    assert_eq!(get(&mut run, &samples, 5).unwrap().as_ref(), all(&samples).last());
}

#[test]
fn limits_are_kept() {
    let limits = Limits::default();
    let new = |limits, own: Setup| Run::new(limits, &own).err();
    let large = Some(Error::TooLarge { width: 16, height: 8 });
    assert_eq!(new(Limits { max_side: 15, ..limits }, FORM), large);
    assert_eq!(new(Limits { max_pixels: PICTURE - 1, ..limits }, FORM), large);
    assert_eq!(
        new(limits, Setup { width: 0, ..FORM }),
        Some(Error::Corrupt("pictures without pixels"))
    );
    let few = Some(Error::Unsupported("pixels of so many bits"));
    for (codec, bits) in
        [(Codec::Graphics, 16), (Codec::Rle, 24), (Codec::Video1, 24), (Codec::Animation, 5)]
    {
        assert_eq!(new(limits, Setup { codec, bits, ..FORM }), few);
    }
    let samples = film(3);
    // Room for one, where each is made of another.
    let mut run = given(&samples, Limits { max_pixels: PICTURE, ..limits });
    assert!(get(&mut run, &samples, 0).is_ok());
    assert_eq!(get(&mut run, &samples, 1).err(), large);
    run.set_max_pixels(2 * PICTURE);
    assert!(get(&mut run, &samples, 1).is_ok());
    run.let_go(0);
    // Work: what is spent is told, and one unit less is not enough.
    get(&mut run, &samples, 2).unwrap();
    let spent = run.spent();
    for (most, is_enough) in [(spent, true), (spent - 1, false)] {
        run.let_go(0);
        run.set_max_work(most);
        assert_eq!(get(&mut run, &samples, 2).is_ok(), is_enough);
        assert!(run.spent() <= most);
    }
    // One that is refused counts all the same.
    run.set_max_work(10);
    assert_eq!(run.push(&samples[0]), Err(Error::WorkLimit));
    assert_eq!((run.len(), run.said(3).sound), (4, false));
}
