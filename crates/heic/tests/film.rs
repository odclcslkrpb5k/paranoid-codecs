//! Films: the order in which pictures are shown, where one can begin, damage, and limits. (What films of either kind have in common is
//! `paranoid-heif`'s, and tested with `paranoid-avif` too.)
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "a test: made files, where a failure is a test failure"
)]

#[path = "../../avif/tests/build/mod.rs"]
mod build;
mod enc;
#[path = "../../avif/tests/film/mod.rs"]
mod film;
#[path = "../../hevc/tests/x265/mod.rs"]
mod x265;

use build::boxed;
use paranoid_heic::{Error, Frame, Frames, Image, Limits, Way, count, decode_metered, probe};
use x265::{Asked, Drawn, moving};

fn frames(data: &[u8]) -> Vec<Result<Frame, Error>> {
    let mut frames = Frames::new(data, Way::Stored, Limits::default()).unwrap();
    std::iter::from_fn(|| frames.next_frame().transpose()).collect()
}

fn images(data: &[u8]) -> Vec<Image> {
    frames(data).into_iter().map(|own| own.unwrap().image).collect()
}

/// A film that can be entered in the midst, as a container has it: what is said of it, its samples, and the turn of each. Of those that
/// come after a picture to enter with some are shown before it, and are made of what was before it too.
fn open() -> (Vec<u8>, Vec<Vec<u8>>, Vec<i64>) {
    let more =
        "--ctu 16 --bframes 3 --b-adapt 0 --no-scenecut --keyint 8 --min-keyint 8 --open-gop";
    let asked =
        Asked { drawn: Drawn::Waves, size: (96, 64), layout: 1, depth: 8, coarse: 28, more };
    let stream = moving(asked, 17, (3, 1));
    // (Version, profile and level, which are not looked at; lengths of 4 bytes; and three lists.)
    let mut head = vec![1; 21];
    head.extend([0xFF, 3]);
    let mut run = paranoid_hevc::Run::new(paranoid_hevc::Limits::default());
    let (mut samples, mut turns) = (Vec::new(), Vec::new());
    for own in paranoid_hevc::cut(&stream) {
        run.push(own).unwrap();
        turns.push(run.said(run.len() - 1).turn);
        let mut all = Vec::new();
        for unit in paranoid_hevc::units(own) {
            if (32..35).contains(&(unit[0] >> 1)) {
                head.extend([unit[0] >> 1, 0, 1]);
                head.extend(u16::try_from(unit.len()).unwrap().to_be_bytes());
                head.extend(unit);
            } else {
                all.extend(u32::try_from(unit.len()).unwrap().to_be_bytes());
                all.extend(unit);
            }
        }
        samples.push(all);
    }
    let first = turns[0];
    (head, samples, turns.into_iter().map(|own| own - first).collect())
}

/// A film of such samples, each shown for two ticks.
fn put(head: &[u8], samples: &[Vec<u8>], turns: &[i64]) -> Vec<u8> {
    let entry = boxed("hvc1", &[&[0; 78][..], &boxed("hvcC", head)].concat());
    let later: Vec<i32> =
        (0..).zip(turns).map(|(at, turn)| i32::try_from(2 * (turn - at)).unwrap()).collect();
    let parts = [u32::try_from(samples.len()).unwrap()];
    film::made(&entry, samples, (&parts, false), (&vec![2; samples.len()], &later))
}

#[test]
fn pictures_come_in_the_order_in_which_they_are_shown() {
    let (head, samples, turns) = open();
    let whole = frames(&put(&head, &samples, &turns));
    assert_eq!(whole.len(), samples.len());
    let whole: Vec<_> = whole.into_iter().map(Result::unwrap).collect();
    assert!(whole.iter().all(|own| own.duration == 20 && own.image.missing.is_nothing()));
    // The same as the decoder has them by their turns.
    let mut run = paranoid_hevc::Run::new(paranoid_hevc::Limits::default());
    run.setup(&head).unwrap();
    for own in &samples {
        run.push(own).unwrap();
    }
    let go = std::sync::atomic::AtomicBool::new(false);
    for (at, turn) in turns.iter().enumerate() {
        let own = run.picture(at, |own| &samples[own], &go).unwrap().unwrap();
        let light: u64 = match &own.planes[0].samples {
            paranoid_hevc::Samples::Narrow(own) => own.iter().map(|own| u64::from(*own)).sum(),
            paranoid_hevc::Samples::Wide(_) => 0,
        };
        // (How light it is all in all tells one from another: green is most of that.)
        let same = &whole[usize::try_from(*turn).unwrap()].image.raster;
        let green: u64 = same.samples().chunks(3).map(|own| u64::from(own[1])).sum();
        assert!(light.abs_diff(green) < light / 5, "{at}: {light} {green}");
    }
    // Entered in the midst: those that are shown before the first and are made of what is not there are left out.
    let from = (1..samples.len()).find(|own| run.said(*own).begins).unwrap();
    let early = turns[from..].iter().filter(|own| **own < turns[from]).count();
    assert!(early > 0);
    let rest: Vec<i64> = turns[from..].iter().map(|own| own - turns[from]).collect();
    let part = images(&put(&head, &samples[from..], &rest));
    let first = usize::try_from(turns[from]).unwrap();
    assert_eq!(part.len(), samples.len() - from - early);
    assert!(part.iter().zip(&whole[first..]).all(|(own, whole)| *own == whole.image));
}

#[test]
fn a_film_is_shown_as_far_as_it_goes() {
    let data = enc::film(3, (90, 64), 8, 9, "--gop-structure low-delay -p chroma=420");
    let whole = images(&data);
    assert_eq!(whole.len(), 9);
    // (Its samples come last in the file, those that are shown last at its end.)
    let mut fewer = 0;
    for part in 5..10 {
        let cut = &data[..data.len() * part / 10];
        let Ok(found) = count(cut, Limits::default()) else { continue };
        let own = frames(cut);
        assert_eq!(own.len(), usize::try_from(found).unwrap());
        fewer += usize::from(own.len() < 9 && !own.is_empty());
        for (own, whole) in own.iter().zip(&whole) {
            assert!(own.as_ref().is_ok_and(|own| own.image == *whole || own.image.missing.damaged));
        }
    }
    assert!(fewer > 1);
    // The picture by itself is as large as the film's; and of a file that has only the film the first is shown.
    let shown = |data: &[u8]| decode_metered(data, Way::Stored, Limits::default(), &mut 0).unwrap();
    assert_eq!(shown(&data).raster.size(), whole[0].raster.size());
    let mut only = data.clone();
    let at = only.windows(4).position(|own| own == b"meta").unwrap();
    only[at..at + 4].copy_from_slice(b"free");
    assert_eq!(shown(&only), whole[0]);
    assert_eq!(images(&only), whole);
    let info = probe(&only, Limits::default()).unwrap();
    assert_eq!((info.width, info.height, info.plays), (90, 64, Some(0)));
    assert_eq!(probe(&data, Limits::default()).unwrap(), info);
    // A picture that is no film is one, once.
    let still = enc::file(3, (20, 30), 8, "");
    assert_eq!(count(&still, Limits::default()), Ok(1));
    assert_eq!(probe(&still, Limits::default()).unwrap().plays, None);
    assert_eq!(frames(&still), [Ok(Frame { image: shown(&still), duration: 0 })]);
}

#[test]
fn a_picture_that_cannot_be_read_does_not_end_the_film() {
    let (head, mut samples, turns) = open();
    let whole = images(&put(&head, &samples, &turns));
    // The last that is stored, of which no other is made.
    let last = samples.len() - 1;
    let at = usize::try_from(turns[last]).unwrap();
    samples[last][6..].fill(0xFF);
    let found = frames(&put(&head, &samples, &turns));
    assert_eq!(found.len(), whole.len());
    for (i, (own, whole)) in found.iter().zip(&whole).enumerate() {
        let is_same = own.as_ref().is_ok_and(|own| own.image == *whole);
        assert_eq!(is_same, i != at, "{i}");
    }
}

#[test]
fn a_film_is_within_its_limits() {
    let data = enc::film(3, (90, 60), 8, 6, "--gop-structure unrestricted -p chroma=420");
    let all = |limits, most| {
        let mut frames = Frames::new(&data, Way::Stored, limits).unwrap().each_within(most);
        let found: Vec<_> = std::iter::from_fn(|| frames.next_frame().transpose()).collect();
        assert!(frames.spent() <= limits.max_work);
        (found, frames.spent())
    };
    let (found, work) = all(Limits::default(), u64::MAX);
    assert!(found.len() == 6 && found.iter().all(Result::is_ok));
    let with = |max_work| Limits { max_work, ..Limits::default() };
    assert_eq!(all(with(work), work), (found, work));
    for part in 1..12 {
        let (found, _) = all(with(work * part / 12), work);
        assert!(found.len() <= 6 && found.last() == Some(&Err(Error::WorkLimit)), "{part}");
    }
    let (found, _) = all(with(work), work / 20);
    assert_eq!(found.last(), Some(&Err(Error::WorkLimit)));
    // (As they are stored pictures are of whole blocks.)
    let small = Limits { max_pixels: 96 * 64, ..Limits::default() };
    let (found, _) = all(small, work);
    let wrong = |own: &Result<Frame, Error>| matches!(own, Err(Error::TooLarge { .. }));
    assert!(found.last().is_some_and(wrong));
}

#[test]
#[expect(clippy::disallowed_methods, reason = "a test: some files at once")]
fn a_film_changed_anywhere_is_still_one_or_none() {
    std::thread::scope(|scope| {
        for (channels, more) in [(3, "--gop-structure unrestricted -p chroma=420"), (4, "")] {
            scope.spawn(move || {
                let data = enc::film(channels, (34, 20), 8, 5, more);
                let limits = Limits { max_pixels: 1 << 14, max_work: 1 << 28, ..Limits::default() };
                for at in (0..data.len()).step_by(3) {
                    for with in [0x01, 0x80, 0xFF] {
                        let mut bad = data.clone();
                        bad[at] ^= with;
                        let _probed = probe(&bad, limits);
                        let _counted = count(&bad, limits);
                        let Ok(mut frames) = Frames::new(&bad, Way::Stored, limits) else {
                            continue;
                        };
                        let mut all = 0;
                        while frames.next_frame() != Ok(None) {
                            all += 1;
                            assert!(all < 100, "{at} {with}: it does not end");
                        }
                        assert!(frames.spent() <= limits.max_work);
                    }
                }
            });
        }
    });
}
