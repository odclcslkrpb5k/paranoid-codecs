//! Pictures of a film in any order, with parts of it lost, damaged or refused.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    reason = "a test: made films, where a failure is a test failure"
)]

mod x265;

use paranoid_hevc::{Error, Heads, Limits, Needs, Picture, Run, Said, Unit, cut, units};
use std::sync::atomic::{AtomicBool, Ordering};
use x265::{Asked, Drawn, moving};

/// Nobody says that a picture is wanted no more.
static GO: AtomicBool = AtomicBool::new(false);
/// The size of these films, and the pixels of a picture.
const SIZE: (u32, u32) = (96, 64);
const PICTURE: u64 = 96 * 64;

/// A film that can be entered at each eighth picture that is shown; some that come after such a one are shown before it, and are made of
/// what came before it too (`RASL`).
fn open() -> Vec<Vec<u8>> {
    film(1, 8, "--keyint 8 --min-keyint 8 --open-gop", 17)
}

/// One that can be entered at its first picture only, or where one is told of (`IDR`).
fn closed(keys: &str, count: usize) -> Vec<Vec<u8>> {
    film(1, 8, keys, count)
}

fn film(layout: usize, depth: u32, more: &str, count: usize) -> Vec<Vec<u8>> {
    let more = format!("--ctu 16 --bframes 3 --b-adapt 0 --no-scenecut --b-pyramid {more}");
    let asked =
        Asked { drawn: Drawn::Waves, size: SIZE, layout, depth, coarse: 28, more: more.leak() };
    let samples: Vec<_> = cut(&moving(asked, count, (3, 1))).map(<[u8]>::to_vec).collect();
    assert_eq!(samples.len(), count);
    samples
}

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
    let samples = &open();
    let whole = all(samples);
    assert!(whole.iter().all(|own| own.complete));
    let mut lot = Lot(3);
    // Room for the six that one needs at the most, and for more.
    for pictures in [6, 7, 100] {
        let limits = Limits { max_pixels: PICTURE * pictures, ..Limits::default() };
        let mut run = given(samples, limits);
        let back = (0..samples.len()).rev();
        let drawn: Vec<_> = (0..60).map(|_| lot.below(samples.len())).collect();
        for at in back.chain(drawn) {
            run.read_ahead(lot.below(4));
            let own = get(&mut run, samples, at).unwrap().unwrap();
            assert!(own == whole[at], "{at} with room for {pictures}");
            assert!(run.held() <= limits.max_pixels);
        }
    }
    // And no room for them.
    let mut run = given(samples, Limits { max_pixels: PICTURE, ..Limits::default() });
    assert!(get(&mut run, samples, 0).is_ok());
    let refused = Error::TooLarge { width: SIZE.0, height: SIZE.1 };
    assert_eq!(get(&mut run, samples, 1), Err(refused));
}

#[test]
fn only_what_is_needed_is_decoded() {
    let samples = closed("--keyint 8 --min-keyint 8 --no-open-gop", 9);
    let mut run = given(&samples, Limits::default());
    let needs = |run: &Run, at| run.needs(at).unwrap().unwrap();
    // (The last begins anew.)
    assert_eq!(needs(&run, 8), Needs { frames: 1, pixels: PICTURE });
    assert_eq!(needs(&run, 0).frames, 1);
    let most = needs(&run, 3).frames;
    assert!((2..=4).contains(&most), "{most}");
    get(&mut run, &samples, 3).unwrap();
    assert_eq!((needs(&run, 3).frames, run.held()), (0, u64::try_from(most).unwrap() * PICTURE));
    run.let_go(PICTURE);
    assert_eq!(run.held(), PICTURE);
    assert_eq!(run.needs(9), Ok(None));
    assert_eq!(get(&mut run, &samples, 9), Ok(None));
}

/// Where a film is entered in the middle all is there that is shown from the picture on which it is entered with; those that come after
/// it and are shown before it may lack what they are made of, and that is said.
#[test]
fn it_begins_where_it_says() {
    let samples = open();
    let whole = all(&samples);
    let run = given(&samples, Limits::default());
    let keys: Vec<_> = (0..samples.len()).filter(|at| run.said(*at).begins).collect();
    assert!(keys.len() >= 2, "{keys:?}");
    let from = keys[1];
    let mut run = Run::new(Limits::default());
    assert!(run.is_empty());
    // (Nothing is known of the film yet.)
    assert!(run.push(&samples[from]).is_err());
    let is_slice = |own: &[u8]| own[..3] == [0, 0, 1] && own[3] >> 1 < 32;
    let first = samples[0].windows(4).position(is_slice).unwrap();
    run.setup(&samples[0][..first]).unwrap();
    assert_eq!((run.len(), run.info(0)), (1, None));
    let mut early = 0;
    let key = given(&samples, Limits::default()).said(from).turn;
    let turns = given(&samples, Limits::default());
    for (at, sample) in samples.iter().enumerate().skip(from) {
        let said = run.push(sample).unwrap();
        let is_early = turns.said(at).turn < key;
        assert_eq!((said.shows, said.sound, said.begins), (true, !is_early, keys.contains(&at)));
        early += usize::from(is_early);
    }
    assert!(early > 0);
    for (at, whole) in whole.iter().enumerate().skip(from) {
        let data = |own: usize| samples.get(own + from - 1).map(Vec::as_slice).unwrap_or_default();
        let own = run.picture(at - from + 1, data, &GO).unwrap().unwrap();
        assert_eq!(own.complete, run.said(at - from + 1).sound, "{at}");
        assert!(!own.complete || own == *whole, "{at}");
    }
}

/// After a picture is lost, what is made of it is not said to be sound; and from the next key on all is.
#[test]
fn a_lost_sample_leaves_doubt_until_the_next_key() {
    let samples = closed("--keyint 8 --min-keyint 8 --no-open-gop", 9);
    let whole = all(&samples);
    let mut lost = samples.clone();
    // (The first after the key: all others up to the next are made of it.)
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

/// A slice that breaks off: its picture is not whole, nor is any that is made of it; the others are.
#[test]
fn damage_is_handed_on() {
    let samples = closed("--keyint 8 --min-keyint 8 --no-open-gop", 9);
    let whole = all(&samples);
    let mut cut_off = samples.clone();
    let long = cut_off[0].len() * 3 / 4;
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

/// Of pictures that are held those stay that the caller wants to keep; or else those that were of use last.
#[test]
fn what_is_kept_is_what_the_caller_wants() {
    let samples = closed("", 13);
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
    let samples = closed("", 13);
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
    let (mut damaged, whole) = (0, open());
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
    let samples = closed("", 5);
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
    let samples = closed("", 5);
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
    let mut samples = closed("", 4);
    let count = samples.len();
    let next = film(3, 12, "", 4);
    let whole = all(&next);
    samples.extend(next);
    let mut run = given(&samples, Limits::default());
    for at in (0..whole.len()).rev() {
        assert!(get(&mut run, &samples, count + at).unwrap().unwrap() == whole[at], "{at}");
    }
    let formats = [0, count].map(|at| run.info(at).unwrap().format);
    assert_eq!(formats.map(|own| (own.halved.0, own.depth)), [(true, 8), (false, 12)]);
}

/// The units of a film without start codes, as MP4 has them: with their length before each, and its parameters apart (`hvcC`).
#[test]
fn units_with_their_length() {
    let samples = open();
    let is_header = |own: &[u8]| (32..35).contains(&(own[0] >> 1));
    for long in [2usize, 4] {
        // Version, profile and level, and what else is not looked at here; by how many bytes lengths are told; and three lists.
        let mut head = vec![1; 21];
        head.extend([0xFC | u8::try_from(long - 1).unwrap(), 3]);
        for own in units(&samples[0]).filter(|own| is_header(own)) {
            head.extend([own[0] >> 1, 0, 1]);
            head.extend(u16::try_from(own.len()).unwrap().to_be_bytes());
            head.extend(own);
        }
        let boxed: Vec<Vec<u8>> = samples
            .iter()
            .map(|sample| {
                let mut all = Vec::new();
                for own in units(sample).filter(|own| !is_header(own)) {
                    all.extend(&u32::try_from(own.len()).unwrap().to_be_bytes()[4 - long..]);
                    all.extend(own);
                }
                all
            })
            .collect();
        let mut run = Run::new(Limits::default());
        run.setup(&head).unwrap();
        for own in &boxed {
            assert!(run.push(own).unwrap().sound);
        }
        for (at, whole) in all(&samples).iter().enumerate() {
            assert!(get(&mut run, &boxed, at).unwrap().unwrap() == *whole, "{at}, {long} bytes");
        }
    }
}

/// What a container is told of the pictures of a stream, unit by unit: the same as a decoder says of them.
#[test]
fn heads_say_what_a_run_says() {
    for samples in [open(), closed("--slices 2 --keyint 8 --min-keyint 8", 17)] {
        let run = given(&samples, Limits::default());
        let whole = samples.concat();
        let mut heads = Heads::new();
        let mut all = Vec::new();
        for unit in units(&whole) {
            // (No more than a slice's header, as a container has it.)
            if heads.unit(&unit[..unit.len().min(400)]).unwrap() == Unit::Begins {
                all.extend(heads.ended());
            }
        }
        heads.end();
        all.extend(heads.ended());
        assert_eq!(all.len(), run.len());
        for (at, own) in all.iter().enumerate() {
            let said = run.said(at);
            assert_eq!(
                (own.turn, Some(own.info), own.begins),
                (said.turn, run.info(at), said.begins),
                "{at}"
            );
            assert!(!own.is_field);
            // As many as come before it and are shown after it, or more.
            let late = (0..at).filter(|before| all[*before].turn > own.turn).count();
            assert!(late <= own.late.into() && own.late < 5, "{at}: {late}");
        }
        assert!(all[0].begins && all.iter().filter(|own| own.begins).count() > 1);
        // Another one, that knows the parameters alone: they are told before the first picture only.
        let mut again = heads.again().unwrap();
        let first_slice = |own: &&[u8]| own[0] >> 1 < 32 && own[2] & 0x80 != 0;
        let slice = units(&whole).filter(first_slice).last().unwrap();
        assert_eq!(again.unit(slice).unwrap(), Unit::Begins);
        assert_eq!(Heads::new().unit(slice), Ok(Unit::Within));
    }
}

/// In AVI nothing else tells when a picture is shown.
#[test]
fn places_are_those_in_which_pictures_are_shown() {
    let mut early = 0;
    for samples in [open(), closed("--keyint 8 --min-keyint 8", 30), film(1, 8, "--bframes 6", 40)]
    {
        let mut run = Run::new(Limits::default());
        let mut told = Vec::new();
        for (sample, at) in samples.iter().zip(0..) {
            run.push(sample).unwrap();
            told.push((0..=at).map(|own| run.place(own)).collect::<Vec<_>>());
        }
        let mut shown: Vec<_> = (0..samples.len()).map(|at| (run.said(at).turn, at)).collect();
        shown.sort_unstable();
        run.end();
        for ((_, at), place) in shown.into_iter().zip(0..) {
            assert_eq!(run.place(at), Some(place), "{at}");
            // What was told before was right.
            let mut before = told.iter().filter_map(|own| *own.get(at)?);
            assert!(before.all(|own| own == place), "{at}");
        }
        early += told.last().unwrap().iter().flatten().count();
    }
    assert!(early > 60, "{early}");
}

/// Played forwards, with little room after each picture and headers read only as they are needed, no frame is made twice: what may still be asked for of
/// those before stays, however long ago it was shown.
#[test]
fn a_film_that_is_played_is_made_once() {
    /// As many as others can be made of after any one.
    const KEPT: u64 = 5;
    let samples = closed("--ref 4 --keyint -1", 40);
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
