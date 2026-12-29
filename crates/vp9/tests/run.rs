//! Pictures of a film in any order, with parts of it lost, damaged or refused.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    reason = "a test: made films, where a failure is a test failure"
)]

mod vpx;

use paranoid_vp9::{Error, Limits, Needs, Picture, Run, Said};
use std::sync::atomic::{AtomicBool, Ordering};
use vpx::{Asked, Drawn, film};

/// Nobody says that a picture is wanted no more.
static GO: AtomicBool = AtomicBool::new(false);
/// The size of these films, and the pixels of a picture.
const SIZE: (u32, u32) = (96, 64);
const PICTURE: u64 = 96 * 64;

/// A film that begins anew at each eighth picture; the first of each eight is followed by a hidden one that others are made of.
fn keyed(count: usize) -> Vec<Vec<u8>> {
    made(0, 8, "-lag-in-frames 8 -auto-alt-ref 1 -cpu-used 1 -g 8 -keyint_min 8", count)
}

/// One that can be entered at its first picture only, where each is made of the one before.
fn chain(more: &'static str, count: usize) -> Vec<Vec<u8>> {
    made(0, 8, more, count)
}

fn made(layout: usize, depth: u32, more: &'static str, count: usize) -> Vec<Vec<u8>> {
    film(Asked {
        drawn: Drawn::Waves,
        size: SIZE,
        layout,
        depth,
        coarse: 28,
        count,
        by: (3, 1),
        more,
    })
}

/// How an encoder is told not to look ahead, and not to have pictures read with what those before them left.
const PLAIN: &str = "-lag-in-frames 0 -cpu-used 5";
/// The same with two layers in time: no picture is made of any of the second. And where none is read with what others left either.
const LAYERS: &str = "-lag-in-frames 0 -cpu-used 5 -b:v 200k -ts-parameters ts_number_layers=2:ts_target_bitrate=120,200:ts_rate_decimator=2,1:ts_periodicity=2:ts_layer_id=0,1:ts_layering_mode=2";
const LAYERS_APART: &str = "-lag-in-frames 0 -cpu-used 5 -frame-parallel 1 -error-resilient 1 -b:v 200k -ts-parameters ts_number_layers=2:ts_target_bitrate=120,200:ts_rate_decimator=2,1:ts_periodicity=2:ts_layer_id=0,1:ts_layering_mode=2";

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
    let data = |at: usize| samples.get(at).map(Vec::as_slice).unwrap_or_default();
    run.picture(at, data, &GO)
}

fn all(samples: &[Vec<u8>]) -> Vec<Picture> {
    let mut run = given(samples, Limits::default());
    (0..samples.len()).map(|at| get(&mut run, samples, at).unwrap().unwrap()).collect()
}

/// Numbers by chance, always the same.
struct Lot(u32);

impl Lot {
    fn below(&mut self, most: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        usize::try_from(self.0).unwrap() % most
    }
}

#[test]
fn any_order_gives_the_same() {
    let samples = &keyed(17);
    let whole = all(samples);
    assert!(whole.iter().all(|own| own.complete));
    let mut lot = Lot(3);
    // Room for the four that one needs at the most (with what others leave: an eighth each), and for more.
    for pictures in [6, 7, 100] {
        let limits = Limits { max_pixels: PICTURE * pictures, ..Limits::default() };
        let mut run = given(samples, limits);
        let back = (0..samples.len()).rev();
        let drawn: Vec<_> = (0..60).map(|_| lot.below(samples.len())).collect();
        for at in back.chain(drawn) {
            let own = get(&mut run, samples, at).unwrap().unwrap();
            assert!(own == whole[at], "{at} with room for {pictures}");
            assert!(run.held() <= limits.max_pixels);
        }
    }
    // And no room for them.
    let mut run = given(samples, Limits { max_pixels: PICTURE, ..Limits::default() });
    let refused = Error::TooLarge { width: SIZE.0, height: SIZE.1 };
    assert_eq!(get(&mut run, samples, 1), Err(refused));
}

#[test]
fn only_what_is_needed_is_decoded() {
    let samples = keyed(9);
    let mut run = given(&samples, Limits::default());
    let needs = |run: &Run, at| run.needs(at).unwrap().unwrap();
    // (The last begins anew.)
    // (What frames leave besides samples counts as an eighth.)
    assert_eq!(needs(&run, 8), Needs { frames: 1, pixels: PICTURE + PICTURE / 8 });
    assert_eq!(needs(&run, 0).frames, 1);
    let most = needs(&run, 3).frames;
    assert!((2..=6).contains(&most), "{most}");
    get(&mut run, &samples, 3).unwrap();
    assert_eq!(needs(&run, 3).frames, 0);
    let held = run.held();
    assert!(held >= u64::try_from(most).unwrap() * PICTURE && held < 7 * 2 * PICTURE, "{held}");
    run.let_go(PICTURE);
    assert!(run.held() <= PICTURE);
    assert_eq!(run.needs(9), Ok(None));
    assert_eq!(get(&mut run, &samples, 9), Ok(None));
}

/// Where a film is entered in the middle all that comes from there on is as if it had been read from the front.
#[test]
fn it_begins_where_it_says() {
    let samples = keyed(17);
    let whole = all(&samples);
    let run = given(&samples, Limits::default());
    let keys: Vec<_> = (0..samples.len()).filter(|at| run.said(*at).begins).collect();
    assert_eq!(keys, [0, 8, 16]);
    let mut run = Run::new(Limits::default());
    assert!(run.is_empty());
    for (at, sample) in samples.iter().enumerate().skip(8) {
        let said = Said { shows: true, sound: true, begins: keys.contains(&at) };
        assert_eq!(run.push(sample), Ok(said));
        assert_eq!(run.header(at - 8).map(|own| own.key), Some(said.begins));
    }
    for (at, whole) in whole.iter().enumerate().skip(8) {
        let own = run.picture(at - 8, |own| &samples[own + 8], &GO).unwrap().unwrap();
        assert!(own == *whole, "{at}");
    }
}

/// Entered where nothing begins: that is an error, or what comes is not said to be sound, until a key.
#[test]
fn what_was_never_there_is_not_called_sound() {
    let samples = keyed(17);
    let whole = all(&samples);
    let mut run = Run::new(Limits::default());
    for (at, sample) in samples.iter().enumerate().skip(3) {
        let said = run.push(sample).unwrap_or_default();
        assert_eq!(said.sound, at >= 8, "{at}");
    }
    for (at, whole) in whole.iter().enumerate().skip(3) {
        match run.picture(at - 3, |own| &samples[own + 3], &GO).unwrap() {
            Some(own) => assert_eq!(own == *whole && own.complete, at >= 8, "{at}"),
            None => assert!(at < 8),
        }
    }
}

/// After a picture is lost, what is made of it is not said to be sound; and from the next key on all is.
#[test]
fn a_lost_sample_leaves_doubt_until_the_next_key() {
    let samples = keyed(9);
    let whole = all(&samples);
    let mut lost = samples.clone();
    lost[1].clear();
    let mut run = Run::new(Limits::default());
    let says: Vec<_> = lost.iter().map(|own| run.push(own).unwrap()).collect();
    assert_eq!(says[1], Said::default());
    let sound: Vec<_> = says.iter().map(|own| own.sound).collect();
    assert_eq!(sound, [true, false, false, false, false, false, false, false, true]);
    for at in (0..9).filter(|at| *at != 1) {
        let own = get(&mut run, &lost, at).unwrap().unwrap();
        assert_eq!(own.complete, sound[at], "{at}");
        assert!(!own.complete || own == whole[at], "{at}");
    }
}

/// A frame that breaks off: its picture is not whole, nor is any that is made of it or read with what it left; the others are.
#[test]
fn damage_is_handed_on() {
    let samples = keyed(9);
    let whole = all(&samples);
    let mut cut_off = samples.clone();
    let long = cut_off[0].len() / 2;
    cut_off[0].truncate(long);
    let mut run = Run::new(Limits::default());
    // (Headers are all there: nothing is known of it yet.)
    assert!(cut_off.iter().all(|own| run.push(own).unwrap().sound));
    for at in (0..9).rev() {
        let own = get(&mut run, &cut_off, at).unwrap().unwrap();
        assert_eq!(own.complete, at == 8, "{at}");
        if at == 0 || at == 8 {
            assert_eq!(own == whole[at], at == 8, "{at}");
        }
    }
}

/// Where frames leave nothing that others are read with, those that no picture needs are not even read; else they are, but not made.
#[test]
fn what_is_only_read_costs_less() {
    for (more, is_apart) in [(LAYERS, false), (LAYERS_APART, true)] {
        let samples = chain(more, 9);
        let run = given(&samples, Limits::default());
        let last = run.needs(8).unwrap().unwrap();
        // (Each second one is made of others, and none of it.)
        assert_eq!(last.frames, 5, "{last:?}");
        let read = (last.pixels - 5 * PICTURE) / (PICTURE / 8);
        assert_eq!(read, if is_apart { 5 } else { 9 }, "{last:?}");
    }
}

/// Of pictures that are held those stay that the caller wants to keep; or else those that were of use last.
#[test]
fn what_is_kept_is_what_the_caller_wants() {
    // (It begins anew at each fourth, so that the first is not needed for long.)
    let samples = chain("-lag-in-frames 0 -cpu-used 5 -g 4 -keyint_min 4", 13);
    let first_most = |own: usize| 100 - u64::try_from(own).unwrap();
    let is_first_held = |run: &Run| run.needs(0).unwrap().unwrap().frames == 0;
    let mut run = given(&samples, Limits::default());
    for at in 0..samples.len() {
        get(&mut run, &samples, at).unwrap();
    }
    run.let_go_by(PICTURE, first_most);
    assert!(is_first_held(&run) && run.held() == PICTURE);
    for is_told in [true, false] {
        let limits = Limits { max_pixels: 6 * PICTURE, ..Limits::default() };
        let mut run = given(&samples, limits);
        for at in 0..samples.len() {
            let data = |at: usize| samples.get(at).map(Vec::as_slice).unwrap_or_default();
            let own = if is_told {
                run.picture_by(at, data, &GO, first_most)
            } else {
                run.picture(at, data, &GO)
            };
            assert!(own.unwrap().is_some());
        }
        assert_eq!(is_first_held(&run), is_told);
    }
}

/// Each picture is told of before it is made, with how many there are to make; and where that sets `stop`, those before it stay.
#[test]
fn each_picture_is_told_of_before_it_is_made() {
    let samples = chain(PLAIN, 13);
    let last = samples.len() - 1;
    let mut run = given(&samples, Limits::default());
    let all = run.needs(last).unwrap().unwrap().frames;
    assert!(all > 3);
    let told = std::cell::RefCell::new(Vec::new());
    let stop = AtomicBool::new(false);
    let data = |at: usize| samples.get(at).map(Vec::as_slice).unwrap_or_default();
    let own = run.picture_told(
        last,
        data,
        &stop,
        |_| 0,
        |left| {
            told.borrow_mut().push(left);
            stop.store(told.borrow().len() == 3, Ordering::Relaxed);
        },
    );
    assert_eq!(own.unwrap_err(), Error::Stopped);
    assert_eq!(told.take(), [all, all - 1, all - 2]);
    assert_eq!(run.needs(last).unwrap().unwrap().frames, all - 2);
    let own = run.picture_told(last, data, &GO, |_| 0, |left| told.borrow_mut().push(left));
    let mut whole = given(&samples, Limits::default());
    assert_eq!(own.unwrap(), get(&mut whole, &samples, last).unwrap());
    assert!(told.take().into_iter().eq((1..=all - 2).rev()));
}

/// Whatever is changed: no panic, no work above the limit, and the same result however it is asked for.
#[test]
fn changed_films_are_read_as_far_as_they_go() {
    let mut lot = Lot(7);
    let (mut damaged, whole) = (0, keyed(12));
    let limits = Limits { max_side: 512, max_pixels: 1 << 18, max_work: 1 << 28 };
    for turn in 0..40 {
        let mut samples = whole.clone();
        for _ in 0..3 {
            let at = lot.below(samples.len());
            let place = lot.below(samples[at].len());
            samples[at][place] ^= 1 << lot.below(8);
        }
        let mut run = given(&samples, limits);
        let count = samples.len();
        let first: Vec<_> = (0..count).map(|at| get(&mut run, &samples, at)).collect();
        assert!(run.spent() <= limits.max_work);
        let mut other = given(&samples, limits);
        for at in (0..count).rev() {
            assert!(get(&mut other, &samples, at) == first[at], "{turn} {at}");
        }
        damaged += first.iter().flatten().flatten().filter(|own| !own.complete).count();
    }
    assert!(damaged > 60, "{damaged}");
}

#[test]
fn limits_hold() {
    let samples = chain(PLAIN, 5);
    let plain = Limits::default();
    let refused = |limits| Run::new(limits).push(&samples[0]);
    let large = Err(Error::TooLarge { width: SIZE.0, height: SIZE.1 });
    assert_eq!(refused(Limits { max_side: 95, ..plain }), large);
    assert!(refused(Limits { max_side: 96, ..plain }).is_ok());
    assert_eq!(refused(Limits { max_pixels: PICTURE - 1, ..plain }), large);
    let mut run = given(&samples, plain);
    get(&mut run, &samples, 3).unwrap();
    let work = run.spent();
    let mut run = given(&samples, Limits { max_work: work, ..plain });
    assert!(get(&mut run, &samples, 3).is_ok());
    let mut run = given(&samples, Limits { max_work: work - 1, ..plain });
    assert_eq!(get(&mut run, &samples, 3), Err(Error::WorkLimit));
    // (What was decoded is kept, and the rest is within the limit.)
    assert!(get(&mut run, &samples, 3).is_ok());
    assert_eq!(Run::new(Limits { max_work: 10, ..plain }).push(&samples[0]), Err(Error::WorkLimit));
}

#[test]
fn it_stops_when_told() {
    let samples = chain(PLAIN, 5);
    let mut run = given(&samples, Limits::default());
    let stop = AtomicBool::new(true);
    assert_eq!(run.picture(3, |at| &samples[at], &stop), Err(Error::Stopped));
    assert_eq!(run.held(), 0);
    // Told while the last is read.
    let stop = AtomicBool::new(false);
    let data = |at: usize| {
        stop.store(at == 3, Ordering::Relaxed);
        samples[at].as_slice()
    };
    assert_eq!(run.picture(3, data, &stop), Err(Error::Stopped));
    assert!(run.held() >= PICTURE);
    assert_eq!(get(&mut run, &samples, 3).unwrap().unwrap(), all(&samples)[3]);
}

/// A film whose colours and depth change: nothing is made of what was before.
#[test]
fn a_film_after_another() {
    let mut samples = chain(PLAIN, 4);
    let count = samples.len();
    let next = made(3, 12, PLAIN, 4);
    let whole = all(&next);
    samples.extend(next);
    let mut run = given(&samples, Limits::default());
    for at in (0..whole.len()).rev() {
        assert!(get(&mut run, &samples, count + at).unwrap().unwrap() == whole[at], "{at}");
    }
    let formats = [0, count].map(|at| run.header(at).unwrap().format);
    assert_eq!(formats.map(|own| (own.halved.0, own.depth)), [(true, 8), (false, 12)]);
}

/// Each picture is wanted after the one before it: what was read of a frame for its samples is not read again for what comes next.
#[test]
fn no_frame_is_read_twice() {
    let samples = chain(PLAIN, 6);
    let mut run = given(&samples, Limits::default());
    for at in 0..samples.len() {
        let own = run.needs(at).unwrap().unwrap();
        assert_eq!(own, Needs { frames: 1, pixels: PICTURE + PICTURE / 8 }, "{at}");
        get(&mut run, &samples, at).unwrap();
    }
}

/// Where a frame was only read for others, and its samples are wanted later, it is read again; and they are the same. That is as much work as one that is read and
/// made at once: which is so paid for once, and not twice.
#[test]
fn what_was_only_read_can_be_made_later() {
    let samples = chain(LAYERS, 9);
    let mut forwards = given(&samples, Limits::default());
    let mut spent = Vec::new();
    for at in 0..samples.len() {
        get(&mut forwards, &samples, at).unwrap();
        spent.push(forwards.spent());
    }
    let whole = all(&samples);
    let mut count = 0;
    for last in [4, 8] {
        let mut run = given(&samples, Limits::default());
        get(&mut run, &samples, last).unwrap();
        for (at, whole) in whole.iter().enumerate().take(last) {
            // (What it left is there, and only its samples are to be made.)
            let is_read = run.needs(at).unwrap().unwrap() == Needs { frames: 1, pixels: PICTURE };
            count += usize::from(is_read);
            assert!(get(&mut run, &samples, at).unwrap().unwrap() == *whole, "{at}");
            assert!(!is_read || run.spent() == spent[at], "{at}: {} {}", run.spent(), spent[at]);
        }
    }
    assert_eq!(count, 2 + 4);
}

/// Played forwards, with little room after each picture and headers read only as they are needed, no frame is made twice: what may still be asked for of
/// those before stays, however long ago it was shown.
#[test]
fn a_film_that_is_played_is_made_once() {
    /// As many as others can be made of after any one.
    const KEPT: u64 = 8;
    let samples = chain("-lag-in-frames 16 -auto-alt-ref 1 -cpu-used 1", 40);
    let mut run = Run::new(Limits::default());
    let mut made = 0;
    for (at, sample) in samples.iter().enumerate() {
        run.push(sample).unwrap();
        made += run.needs(at).unwrap().unwrap().frames;
        // (What comes, before all that was shown; and of that the nearest.)
        let worth = |own: usize| if own > at { u64::MAX } else { u64::try_from(own).unwrap() };
        let own = run.picture_by(at, |at| samples[at].as_slice(), &GO, worth);
        assert!(own.unwrap().is_some(), "{at}");
        run.let_go_by(KEPT * PICTURE, worth);
    }
    assert_eq!(made, 40);
}
