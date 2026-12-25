//! What a frame says of itself, damage of every sort, and limits.

mod aom;

use aom::{Asked, Drawn, film, frame};
use paranoid_av1::{Decoder, Error, Limits, decode, decode_metered, probe};

const NOT_THERE: Error = Error::Corrupt("a frame that needs one that is not there");

const PLAIN: Asked =
    Asked { drawn: Drawn::Waves, size: (150, 100), layout: 0, depth: 8, coarse: 30, more: "" };

/// Some of each kind.
fn frames() -> Vec<Vec<u8>> {
    [
        PLAIN,
        Asked { drawn: Drawn::Noise, size: (40, 30), coarse: 9, ..PLAIN },
        Asked { layout: 2, depth: 10, coarse: 5, more: "--film-grain-test=5", ..PLAIN },
        Asked { layout: 3, coarse: 0, ..PLAIN },
        Asked {
            drawn: Drawn::Screen,
            size: (300, 200),
            coarse: 20,
            more: "--tune-content=screen --cpu-used=3",
            ..PLAIN
        },
        Asked {
            more: "--superres-mode=1 --superres-denominator=13 --superres-kf-denominator=13",
            ..PLAIN
        },
        Asked { size: (200, 140), more: "--sb-size=64 --tile-columns=1 --tile-rows=1", ..PLAIN },
    ]
    .map(frame)
    .to_vec()
}

#[test]
fn a_frame_says_what_it_is() {
    for (layout, halved, planes) in [
        (0, (true, true), vec![(151, 99), (76, 50), (76, 50)]),
        (1, (true, false), vec![(151, 99), (76, 99), (76, 99)]),
        (2, (false, false), vec![(151, 99); 3]),
        (3, (true, true), vec![(151, 99)]),
    ] {
        let data = frame(Asked { size: (151, 99), layout, depth: 10, ..PLAIN });
        let info = probe(&data, Limits::default()).unwrap();
        assert_eq!((info.width, info.height, info.format.depth), (151, 99, 10));
        assert_eq!((info.format.halved, info.format.grey), (halved, layout == 3));
        let picture = decode(&data, Limits::default()).unwrap();
        assert_eq!((picture.format, picture.width, picture.height), (info.format, 151, 99));
        let sizes: Vec<_> = picture.planes.iter().map(|own| (own.width, own.height)).collect();
        assert_eq!(sizes, planes);
        assert!(picture.planes.iter().all(|own| own.samples.len() == own.width * own.height));
    }
}

#[test]
fn a_frame_cut_short_is_shown_as_far_as_it_goes() {
    for data in frames() {
        let whole = decode(&data, Limits::default()).unwrap();
        let mut shown = 0;
        for len in (0..data.len()).step_by(data.len() / 60 + 1).chain(data.len() - 3..data.len()) {
            let found = match decode(&data[..len], Limits::default()) {
                Ok(found) => found,
                Err(why) => {
                    assert!(
                        matches!(why, Error::Truncated) && shown == 0 && len < 200,
                        "{len}: {why}"
                    );
                    continue;
                }
            };
            // (The last byte may be only the end that all frames have.)
            assert!(!found.complete || len + 1 == data.len(), "{len} of {}", data.len());
            assert_eq!(
                (found.width, found.height, found.format),
                (whole.width, whole.height, whole.format)
            );
            let pairs = found.planes[0].samples.iter().zip(&whole.planes[0].samples);
            let same = pairs.filter(|(a, b)| a == b).count();
            shown = shown.max(same);
        }
        // Near the end nearly all of it is right.
        assert!(shown * 10 > whole.planes[0].samples.len() * 8, "{shown}");
    }
}

#[test]
#[expect(clippy::disallowed_methods, reason = "a test: some files at once")]
fn a_frame_changed_anywhere_is_still_one_or_none() {
    std::thread::scope(|scope| {
        for data in frames() {
            scope.spawn(move || changed_anywhere(&data));
        }
    });
}

#[expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: a failure is a test failure"
)]
fn changed_anywhere(data: &[u8]) {
    let planes = decode(data, Limits::default()).unwrap().planes.len();
    let limits = Limits { max_pixels: 1 << 17, ..Limits::default() };
    for at in (0..data.len()).step_by(data.len() / 90 + 1).chain(0..40.min(data.len())) {
        for with in [0x01, 0x80, 0xFF] {
            let mut bad = data.to_vec();
            bad[at] ^= with;
            if let Ok(found) = decode(&bad, limits) {
                assert!(found.planes.len() == planes || at < 40);
                assert!(found.planes.iter().all(|own| own.samples.len() == own.width * own.height));
                let most = (1u16 << found.format.depth) - 1;
                assert!(found.planes.iter().flat_map(|own| &own.samples).all(|&v| v <= most));
            }
        }
    }
}

#[test]
fn a_tile_that_is_not_there_is_grey_and_the_others_are_shown() {
    let data = frame(Asked {
        size: (256, 128),
        more: "--sb-size=64 --tile-columns=1 --enable-cdef=0 --enable-restoration=0",
        ..PLAIN
    });
    let whole = decode(&data, Limits::default()).unwrap();
    // Most of the second tile is cut off.
    let found = decode(&data[..data.len() * 5 / 9], Limits::default()).unwrap();
    assert!(whole.complete && !found.complete);
    let left = |own: &paranoid_av1::Picture| {
        own.planes[0].samples.chunks(256).flat_map(|row| row[..112].to_vec()).collect::<Vec<_>>()
    };
    assert_eq!(left(&whole), left(&found));
    assert_eq!(found.planes[0].samples.last(), Some(&128));
}

#[test]
fn what_comes_after_a_frame_does_not_change_it() {
    let data = frame(PLAIN);
    let whole = decode(&data, Limits::default()).unwrap();
    let other = frame(Asked { coarse: 60, ..PLAIN });
    // What is said of all, with a profile there is none of; another picture, whole and cut short.
    for more in [&[0x0A, 1, 0xE0][..], &other, &other[..other.len() / 2]] {
        let found = decode(&[&data, more].concat(), Limits::default()).unwrap();
        assert!(found == whole, "{} bytes more", more.len());
    }
}

/// A frame that says it is made of others.
#[expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: a failure is a test failure"
)]
fn needs_another() -> Vec<u8> {
    let mut data = frame(Asked { more: "--full-still-picture-hdr", ..PLAIN });
    // Units of a head, how long they are, and what is in them; the last is the frame.
    let mut at = 0;
    while data[at] != 0x32 {
        at += 2 + usize::from(data[at + 1]);
    }
    let start = at + 1 + data[at + 1..].iter().position(|v| v & 0x80 == 0).unwrap() + 1;
    // (It begins with a bit for one shown before, and two for its kind, of which 0 needs no other.)
    assert_eq!(data[start] & 0xE0, 0);
    data[start] |= 0x20;
    data
}

#[test]
fn a_sharper_frame_that_is_not_read_is_told() {
    let data = frame(PLAIN);
    let whole = decode(&data, Limits::default()).unwrap();
    assert_eq!(whole.more, None);
    // Without what begins another time, a frame is one more of the same picture: here one that is cut short, for which a
    // whole one is not given up...
    let next = frame(Asked { size: (300, 200), ..PLAIN }).split_off(2);
    let found = decode(&[&data[..], &next[..next.len() / 2]].concat(), Limits::default()).unwrap();
    assert!(found.complete && matches!(found.more, Some(Error::Corrupt(_))));
    assert_eq!(found.planes, whole.planes);
    // ... one that is larger than is allowed, and one that can be read, which is taken.
    let both = [&data[..], &next].concat();
    let limits = Limits { max_pixels: 15_000, ..Limits::default() };
    let found = decode(&both, limits).unwrap();
    assert_eq!(found.more, Some(Error::TooLarge { width: 300, height: 200 }));
    assert_eq!(found.planes, whole.planes);
    let found = decode(&both, Limits::default()).unwrap();
    assert_eq!((found.width, found.height, found.more), (300, 200, None));
}

#[test]
fn a_picture_is_of_one_format() {
    let data = frame(PLAIN);
    let whole = decode(&data, Limits::default()).unwrap();
    // One without colours, larger, after one that is shown: the probe and the decoder both stay with the first.
    let grey = frame(Asked { size: (300, 200), layout: 3, ..PLAIN });
    let both = [&data[..], &grey[2..]].concat();
    let (info, found) =
        (probe(&both, Limits::default()).unwrap(), decode(&both, Limits::default()).unwrap());
    assert_eq!((info.width, info.height, info.format.grey), (150, 100, false));
    assert_eq!(found.planes, whole.planes);
    assert_eq!(found.more, Some(Error::Corrupt("a picture of two formats")));
    // As the next picture of a film it is right.
    let mut decoder = Decoder::new(Limits::default());
    assert_eq!(decoder.picture(&data).unwrap().unwrap(), whole);
    let next = decoder.picture(&grey).unwrap().unwrap();
    assert_eq!(next, decode(&grey, Limits::default()).unwrap());
}

#[test]
fn what_is_no_frame_is_refused() {
    let refused = |data: &[u8]| decode(data, Limits::default()).unwrap_err();
    assert_eq!(refused(&[]), Error::Truncated);
    assert_eq!(refused(&[0x12, 0]), Error::Truncated);
    // A frame with nothing said before it; a profile there is none of; a frame that needs another.
    assert!(matches!(refused(&[0x32, 1, 0]), Error::Corrupt(_)));
    assert!(matches!(refused(&[0x0A, 1, 0xE0]), Error::Unsupported(_)));
    let data = needs_another();
    assert_eq!(refused(&data), NOT_THERE);
}

#[test]
fn limits_are_kept() {
    let data = frame(PLAIN);
    let limits = |max_side, max_pixels| Limits { max_side, max_pixels, ..Limits::default() };
    assert!(decode(&data, limits(150, 15_000)).is_ok());
    for limits in [limits(149, 15_000), limits(150, 14_999)] {
        assert_eq!(decode(&data, limits), Err(Error::TooLarge { width: 150, height: 100 }));
        assert_eq!(probe(&data, limits), Err(Error::TooLarge { width: 150, height: 100 }));
    }
    let mut work = 0;
    decode_metered(&data, Limits::default(), &mut work).unwrap();
    assert!(work > 15_000 * 75);
    let with = |max_work| decode(&data, Limits { max_work, ..Limits::default() });
    assert!(with(work).is_ok());
    assert_eq!(with(work - 1), Err(Error::WorkLimit));
}

#[test]
fn a_film_goes_on_after_what_is_damaged() {
    let film =
        film(Asked { more: "--lag-in-frames=0 --kf-max-dist=4 --error-resilient=1", ..PLAIN }, 8);
    let all = |film: &[Vec<u8>]| {
        let mut decoder = Decoder::new(Limits::default());
        film.iter().map(|data| decoder.picture(data)).collect::<Vec<_>>()
    };
    let whole = all(&film);
    assert!(whole.iter().all(|own| matches!(own, Ok(Some(own)) if own.complete)));
    // Without its first frame none has what it needs, up to the next that needs none.
    let next = (1..film.len()).find(|&i| film[i].starts_with(&film[0][..4])).unwrap();
    let found = all(&film[1..]);
    assert!(found[..next - 1].iter().all(|own| matches!(own, Err(Error::Corrupt(_)))));
    assert!(found[next - 1..].iter().eq(&whole[next..]));
    // With part of the second those made of it are shown, and say that they are not whole. (Each is read right, for they do
    // not begin with its codes.)
    let mut bad = film.clone();
    let half = bad[1].len() / 2;
    bad[1].truncate(half);
    let found = all(&bad);
    assert!(found[0] == whole[0] && found[next..] == whole[next..]);
    for own in &found[1..next] {
        assert!(matches!(own, Ok(Some(own)) if !own.complete));
    }
    // Where one is lost, those that say by name what they need are refused.
    bad[1] = vec![0x12, 0, 0x32, 0];
    let found = all(&bad);
    assert_eq!(found[1], Err(Error::Truncated));
    assert!(found[2..next].iter().all(|own| *own == Err(NOT_THERE)));
    assert!(found[next..].iter().eq(&whole[next..]));
    // One frame alone is as `decode` has it.
    assert_eq!(decode(&film[0], Limits::default()), whole[0].clone().map(Option::unwrap));
}

/// A film whose frames take nothing from each other but samples: no codes and no vectors. In others a frame that is lost shows in
/// those after it as damage of another sort, so that nearly only this one tells whether they are said to be wrong (the plant
/// `av1_lost_frame_unsaid`). Do not put an ordinary one in its place.
const ONLY_SAMPLES: &str =
    "--lag-in-frames=0 --cdf-update-mode=0 --enable-ref-frame-mvs=0 --cpu-used=8";

#[test]
fn without_any_one_frame_the_others_are_right_or_say_they_are_not() {
    for more in
        [ONLY_SAMPLES, "--lag-in-frames=0", "--cpu-used=3", "--lag-in-frames=0 --error-resilient=1"]
    {
        let film = film(Asked { more, size: (90, 70), ..PLAIN }, 9);
        let all = |film: &[Vec<u8>]| {
            let mut decoder = Decoder::new(Limits::default());
            film.iter().map(|data| decoder.picture(data)).collect::<Vec<_>>()
        };
        let whole = all(&film);
        // (Broken, or said to be missing. Of one that is left out unsaid the decoder cannot know.)
        for instead in [&[0x12, 0, 0x32, 0][..], &[]] {
            let mut shown = 0;
            for lost in 0..film.len() {
                let mut bad = film.clone();
                bad[lost] = instead.to_vec();
                for (own, whole) in all(&bad).iter().zip(&whole).skip(lost + 1) {
                    let Ok(Some(own)) = own else { continue };
                    shown += usize::from(!own.complete);
                    assert!(
                        !own.complete || whole.as_ref().unwrap().as_ref() == Some(own),
                        "{more} {lost}"
                    );
                }
            }
            // (Of this one they are shown, and not refused.)
            assert!(more != ONLY_SAMPLES || shown > 20, "{shown}");
        }
    }
}

#[test]
#[expect(clippy::disallowed_methods, reason = "a test: some films at once")]
fn a_film_changed_anywhere_is_still_one() {
    std::thread::scope(|scope| {
        for (more, seed) in
            [("", 1u32), ("--resize-mode=2 --lag-in-frames=0", 2), ("--cpu-used=3", 3)]
        {
            scope.spawn(move || {
                let film = film(Asked { size: (90, 70), coarse: 20, more, ..PLAIN }, 7);
                let mut chance = seed;
                for _ in 0..150 {
                    let mut decoder = Decoder::new(Limits::default());
                    for data in &film {
                        let mut bad = data.clone();
                        chance = chance.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        let at = usize::try_from(chance >> 8).unwrap() % (bad.len() * 3);
                        if let Some(byte) = bad.get_mut(at) {
                            *byte ^= 1 << (chance >> 5 & 7);
                        }
                        if let Ok(Some(found)) = decoder.picture(&bad) {
                            let most = (1u16 << found.format.depth) - 1;
                            for own in &found.planes {
                                assert_eq!(own.samples.len(), own.width * own.height);
                                assert!(own.samples.iter().all(|&v| v <= most));
                            }
                        }
                    }
                }
            });
        }
    });
}

#[test]
fn all_frames_that_are_held_are_within_the_limit_together() {
    let film = film(PLAIN, 6);
    let most = |max_pixels| {
        let limits = Limits { max_pixels, ..Limits::default() };
        let mut decoder = Decoder::new(limits);
        film.iter().map(|data| decoder.picture(data)).collect::<Result<Vec<_>, _>>()
    };
    assert!(most(15_000 * 9).is_ok());
    assert_eq!(most(15_000), Err(Error::TooLarge { width: 150, height: 100 }));
    let limits = Limits { max_work: 4_000_000, ..Limits::default() };
    let mut decoder = Decoder::new(limits);
    let last = film.iter().map(|data| decoder.picture(data)).find(Result::is_err);
    assert_eq!(last, Some(Err(Error::WorkLimit)));
    assert!(decoder.spent() <= limits.max_work);
}
