//! What a picture says of itself, damage of every sort, and limits.

mod x265;

use paranoid_hevc::{Error, Limits, Picture, decode, decode_metered, probe, units};
use x265::{Asked, Drawn, stream, wide};

const PLAIN: Asked =
    Asked { drawn: Drawn::Waves, size: (150, 100), layout: 1, depth: 8, coarse: 30, more: "" };

/// Kinds of units: a slice of a picture that others need not have, a sequence, and settings.
const SLICES: std::ops::Range<u8> = 0..32;
const SEQUENCE: u8 = 33;

fn split(data: &[u8]) -> Vec<&[u8]> {
    units(data).collect()
}

fn read(data: &[u8]) -> Result<Picture, Error> {
    decode(&split(data), Limits::default())
}

fn kind(unit: &[u8]) -> u8 {
    unit.first().map_or(0, |first| first >> 1 & 63)
}

/// Some of each kind.
fn streams() -> Vec<Vec<u8>> {
    [
        PLAIN,
        Asked { drawn: Drawn::Noise, size: (72, 66), coarse: 9, ..PLAIN },
        Asked { layout: 3, depth: 10, coarse: 5, more: "--no-wpp", ..PLAIN },
        Asked { layout: 2, coarse: 0, more: "--lossless", ..PLAIN },
        Asked { drawn: Drawn::Screen, size: (300, 200), coarse: 20, more: "--tskip", ..PLAIN },
        Asked { size: (200, 140), more: "--ctu 16 --slices 3", ..PLAIN },
    ]
    .map(stream)
    .to_vec()
}

#[test]
fn a_picture_says_what_it_is() {
    for (layout, halved, planes) in [
        (0, (false, false), vec![(150, 98)]),
        (1, (true, true), vec![(150, 98), (75, 49), (75, 49)]),
        (2, (true, false), vec![(150, 98), (75, 98), (75, 98)]),
        (3, (false, false), vec![(150, 98); 3]),
    ] {
        let more = "--colorprim smpte432 --transfer iec61966-2-1 --colormatrix smpte170m --range full --chromaloc 2";
        let data = stream(Asked { size: (150, 98), layout, depth: 10, more, ..PLAIN });
        let info = probe(&split(&data), Limits::default()).unwrap();
        let format = info.format;
        assert_eq!((info.width, info.height), (150, 98));
        assert_eq!(
            (format.depth, format.colour_depth, format.full, format.place),
            (10, 10, true, 2)
        );
        assert_eq!((format.primaries, format.transfer, format.matrix), (12, 13, 6));
        assert_eq!((format.halved, format.grey), (halved, layout == 0));
        let picture = read(&data).unwrap();
        assert_eq!((picture.format, picture.width, picture.height), (format, 150, 98));
        let sizes: Vec<_> = picture.planes.iter().map(|own| (own.width, own.height)).collect();
        assert_eq!(sizes, planes);
        assert!(picture.planes.iter().all(|own| own.samples.len() == own.width * own.height));
    }
}

#[test]
fn a_picture_cut_short_is_shown_as_far_as_it_goes() {
    for data in streams() {
        let whole = read(&data).unwrap();
        assert!(whole.complete);
        let mut shown = 0;
        for len in (0..data.len()).step_by(data.len() / 60 + 1).chain(data.len() - 3..data.len()) {
            let found = match read(&data[..len]) {
                Ok(found) => found,
                Err(why) => {
                    assert!(
                        matches!(why, Error::Truncated) && shown == 0 && len < 200,
                        "{len}: {why}"
                    );
                    continue;
                }
            };
            assert!(!found.complete, "{len} of {}", data.len());
            assert_eq!(
                (found.width, found.height, found.format),
                (whole.width, whole.height, whole.format)
            );
            let pairs = wide(&found.planes[0]).into_iter().zip(wide(&whole.planes[0]));
            shown = shown.max(pairs.filter(|(a, b)| a == b).count());
        }
        // Near the end nearly all of it is right.
        assert!(shown * 10 > whole.planes[0].samples.len() * 8, "{shown}");
    }
}

#[test]
#[expect(clippy::disallowed_methods, reason = "a test: some files at once")]
fn a_picture_changed_anywhere_is_still_one_or_none() {
    std::thread::scope(|scope| {
        for data in streams() {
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
    let limits = Limits { max_pixels: 1 << 17, ..Limits::default() };
    let whole = read(data).unwrap();
    for at in (0..data.len()).step_by(data.len() / 90 + 1).chain(0..120.min(data.len())) {
        for with in [0x01, 0x80, 0xFF] {
            let mut bad = data.to_vec();
            bad[at] ^= with;
            if let Ok(found) = decode(&split(&bad), limits) {
                assert!(found.planes.len() == whole.planes.len() || at < 120);
                assert!(found.planes.iter().all(|own| own.samples.len() == own.width * own.height));
                let depths = [found.format.depth, found.format.colour_depth];
                for (own, depth) in found.planes.iter().zip([depths[0], depths[1], depths[1]]) {
                    assert!(wide(own).iter().all(|&v| v < 1 << depth));
                }
            }
        }
    }
}

#[test]
fn a_slice_that_is_not_there_is_grey_and_the_others_are_shown() {
    let data = stream(Asked {
        size: (200, 140),
        more: "--ctu 16 --slices 3 --no-deblock --no-sao",
        ..PLAIN
    });
    let all = split(&data);
    let whole = decode(&all, Limits::default()).unwrap();
    let slices: Vec<usize> = (0..all.len()).filter(|&i| SLICES.contains(&kind(all[i]))).collect();
    assert_eq!(slices.len(), 3);
    for (nth, &without) in slices.iter().enumerate() {
        let mut others = all.clone();
        others.remove(without);
        let found = decode(&others, Limits::default()).unwrap();
        assert!(!found.complete);
        let rows =
            |own: &Picture, row: usize| wide(&own.planes[0])[row * 200..row * 200 + 200].to_vec();
        let same = |row: usize| rows(&found, row) == rows(&whole, row);
        let place = [8, 72, 130];
        for (i, &row) in place.iter().enumerate() {
            assert_eq!(same(row), i != nth, "{nth} {row}");
        }
        assert!(rows(&found, place[nth]).iter().all(|&v| v == 128));
        // Twice the same is damage too: whose samples are these?
        let mut twice = all.clone();
        twice.insert(without, all[without]);
        assert!(!decode(&twice, Limits::default()).unwrap().complete || nth == 0);
    }
}

#[test]
fn only_the_first_picture_is_read() {
    let (one, other) = (stream(PLAIN), stream(Asked { size: (72, 66), ..PLAIN }));
    let both = [one.as_slice(), &other].concat();
    assert_eq!(read(&both).unwrap(), read(&one).unwrap());
    let both = [other.as_slice(), &one].concat();
    assert_eq!(read(&both).unwrap(), read(&other).unwrap());
}

#[test]
fn what_is_said_and_not_read_makes_what_was_said_before_uncertain() {
    // (One of ITU's streams has a second sequence, of the same number, with tools that are not read here: with the first
    // one its picture was wrong, and said to be complete.)
    let data = stream(PLAIN);
    let mut all = split(&data);
    let at = all.iter().position(|own| kind(own) == SEQUENCE).unwrap();
    let cut = all[at][..12].to_vec();
    all.insert(at + 1, &cut);
    assert_eq!(decode(&all, Limits::default()), Err(Error::Truncated));
    // Said again as a whole, it is certain.
    all.insert(at + 2, all[at]);
    assert!(decode(&all, Limits::default()).unwrap().complete);
}

#[test]
fn what_is_no_picture_is_refused() {
    assert_eq!(decode(&[], Limits::default()), Err(Error::Truncated));
    assert_eq!(decode(&[&[], &[0]], Limits::default()), Err(Error::Truncated));
    // A slice with nothing said before it.
    assert!(matches!(decode(&[&[0x26, 1, 0xA0]], Limits::default()), Err(Error::Corrupt(_))));
    let data = stream(PLAIN);
    let all = split(&data);
    let said: Vec<&[u8]> = all.iter().copied().filter(|own| !SLICES.contains(&kind(own))).collect();
    assert_eq!(decode(&said, Limits::default()), Err(Error::Truncated));
}

#[test]
fn a_picture_made_of_others_is_refused() {
    // The second of two pictures, with what is said before the first.
    let data = x265::film(PLAIN, 2);
    let mut all = split(&data);
    assert!(decode(&all, Limits::default()).unwrap().complete);
    let first = all.iter().position(|own| SLICES.contains(&kind(own))).unwrap();
    all.remove(first);
    let refused = Error::Unsupported("pictures made of others");
    assert_eq!(decode(&all, Limits::default()), Err(refused));
}

#[test]
fn limits_are_kept() {
    let data = stream(PLAIN);
    let data = split(&data);
    let limits = |max_side, max_pixels| Limits { max_side, max_pixels, ..Limits::default() };
    assert!(decode(&data, limits(150, 15_000)).is_ok());
    for limits in [limits(149, 15_000), limits(150, 14_999)] {
        assert_eq!(decode(&data, limits), Err(Error::TooLarge { width: 150, height: 100 }));
        assert_eq!(probe(&data, limits), Err(Error::TooLarge { width: 150, height: 100 }));
    }
    let mut work = 0;
    decode_metered(&data, Limits::default(), &mut work).unwrap();
    assert!(work > 15_000 * 50);
    let with = |max_work| decode(&data, Limits { max_work, ..Limits::default() });
    assert!(with(work).is_ok());
    assert_eq!(with(work - 1), Err(Error::WorkLimit));
}
