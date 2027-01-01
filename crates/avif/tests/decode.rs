//! Files `avifenc` does not make: parts, links and orders of all kinds, damage of every sort, colours for sRGB, and limits.

mod build;
mod enc;
mod film;

use build::{Item, boxed, file, frame};
use paranoid_avif::{
    Colours, Error, Frame, Frames, Limits, Look, Metadata, Missing, Way, count, decode,
    decode_light, decode_metered, metadata, probe, profile,
};

const ALPHA: &[u8] = b"\0\0\0\0urn:mpeg:mpegB:cicp:systems:auxiliary:alpha\0";

const DAMAGED: Missing = Missing { damaged: true, limited: false, left_out: false };
const LEFT_OUT: Missing = Missing { damaged: false, limited: false, left_out: true };

fn av1(data: &[u8]) -> Item {
    Item { kind: "av01", data: data.to_vec(), ..Item::default() }
}

#[expect(clippy::unwrap_used, reason = "a test: a failure is a test failure")]
fn stored(data: &[u8]) -> paranoid_avif::Image {
    decode_metered(data, Way::Stored, Limits::default(), &mut 0).unwrap()
}

fn nclx(primaries: u8, transfer: u8, matrix: u8) -> (&'static str, Vec<u8>) {
    ("colr", [&b"nclx\0"[..], &[primaries, 0, transfer, 0, matrix, 0x80]].concat())
}

#[test]
fn data_may_be_in_parts_and_boxes_in_any_order() {
    let own = enc::file("420jpeg", (40, 30), 8, "--cicp 1/13/6");
    let data = frame(&own);
    let whole = stored(&own);
    assert!(whole.missing.is_nothing());
    assert_eq!(stored(&file(&[av1(&data)], 1)), whole);
    assert_eq!(stored(&file(&[av1(&data)], 7)), whole);
    // Boxes that mean nothing here, before all others and between them.
    let made = file(&[av1(&data)], 1);
    let more = [boxed("free", &[7; 9]), made.clone()].concat();
    // (Places are counted from the beginning, so data is no longer where it is said to be.)
    assert!(decode(&more, Limits::default()).is_err());
    let more = [made, boxed("free", &[7; 9])].concat();
    assert_eq!(stored(&more), whole);
}

#[test]
fn alpha_is_found_however_it_is_linked() {
    let colours = frame(&enc::file("420jpeg", (40, 30), 8, "--cicp 1/13/6"));
    let grey = frame(&enc::file("mono", (40, 30), 8, "-r full"));
    let small = frame(&enc::file("mono", (20, 15), 8, "-r full"));
    let level = stored(&file(&[av1(&grey)], 1)).raster;
    let with = |alpha: &[u8], role: &[u8], more: &[(&'static str, Vec<u16>)]| {
        let mut all = [av1(&colours), av1(alpha)];
        all[1].said = vec![("auxC", role.to_vec())];
        all[1].links = vec![("auxl", vec![1])];
        all[0].links = more.to_vec();
        file(&all, 1)
    };
    let found = stored(&with(&grey, ALPHA, &[]));
    assert!(
        found.missing.is_nothing()
            && probe(&with(&grey, ALPHA, &[]), Limits::default()).unwrap().alpha
    );
    let own: Vec<u8> = found.raster.samples().chunks(4).map(|own| own[3]).collect();
    assert_eq!(own, level.samples());
    // One that is smaller is seen as large.
    let found = stored(&with(&small, ALPHA, &[]));
    assert!(found.missing.is_nothing() && found.raster.channels().alpha());
    let level = stored(&file(&[av1(&small)], 1)).raster;
    for (own, i) in found.raster.samples().chunks(4).zip(0..) {
        assert_eq!(own[3], level.samples()[i / 80 * 20 + i % 40 / 2], "{i}");
    }
    // What is no alpha is left out; and one that cannot be read, which is said.
    let found = stored(&with(&grey, b"\0\0\0\0urn:mpeg:mpegB:cicp:systems:auxiliary:depth\0", &[]));
    assert!(found.missing.is_nothing() && !found.raster.channels().alpha());
    let found = stored(&with(b"nothing", ALPHA, &[]));
    assert!(found.missing == DAMAGED && !found.raster.channels().alpha());
    // Colours that are mixed with it already are made brighter again.
    let (plain, mixed) =
        (stored(&with(&grey, ALPHA, &[])), stored(&with(&grey, ALPHA, &[("prem", vec![2])])));
    for (a, b) in plain.raster.samples().chunks(4).zip(mixed.raster.samples().chunks(4)) {
        let own = (f32::from(a[0]) * 255.0 / f32::from(a[3].max(1))).min(255.0);
        assert!((f32::from(b[0]) - own).abs() < 6.0, "{a:?} {b:?}");
    }
}

#[test]
fn a_grid_shows_the_frames_it_has() {
    let one = frame(&enc::file("420jpeg", (64, 64), 8, "--cicp 1/13/6"));
    let other = frame(&enc::file("422", (64, 64), 8, "--cicp 1/13/6"));
    let whole = stored(&file(&[av1(&one)], 1)).raster;
    let with = |cells: Vec<u16>, size: (u8, u8), more: &[Item]| {
        let mut all = vec![Item {
            kind: "grid",
            // Two rows of two.
            data: vec![0, 0, 1, 1, 0, size.0, 0, size.1],
            links: vec![("dimg", cells)],
            ..Item::default()
        }];
        all.push(av1(&one));
        all.extend_from_slice(more);
        file(&all, 1)
    };
    // (Not up to its edges, where colours are between those of two frames.)
    let corner = |found: &paranoid_avif::Image, x: usize, y: usize| {
        let wide = usize::try_from(found.raster.size().width()).unwrap() * 3;
        let rows = found.raster.samples().chunks(wide).skip(y + 2).take(48);
        rows.flat_map(|row| row[(x + 2) * 3..(x + 50) * 3].to_vec()).collect::<Vec<_>>()
    };
    let own: Vec<u8> = whole
        .samples()
        .chunks(64 * 3)
        .skip(2)
        .take(48)
        .flat_map(|row| row[2 * 3..50 * 3].to_vec())
        .collect();
    // The same frame in all places.
    let found = stored(&with(vec![2, 2, 2, 2], (120, 125), &[]));
    assert!(found.missing.is_nothing());
    assert_eq!((found.raster.size().width(), found.raster.size().height()), (120, 125));
    assert_eq!((corner(&found, 0, 0), corner(&found, 0, 64)), (own.clone(), own.clone()));
    // One that is not there, one that cannot be read, and one unlike the first: grey, and it is said.
    let more = [av1(b"nothing"), av1(&other)];
    for (cells, why) in [
        (vec![9, 2, 2, 2], DAMAGED),
        (vec![3, 2, 2, 2], DAMAGED),
        (vec![2, 2, 4, 2], LEFT_OUT),
        (vec![2, 2, 2], DAMAGED),
    ] {
        let found = stored(&with(cells.clone(), (128, 128), &more));
        assert_eq!(found.missing, why, "{cells:?}");
        assert_eq!(corner(&found, if cells[0] == 2 { 0 } else { 64 }, 0), own);
        assert!(
            found
                .raster
                .samples()
                .chunks(3)
                .any(|own| own == [128; 3] || own == [130; 3] || own == [126; 3])
        );
    }
    // More than its frames have: it is as large as they are, and the first is as it was.
    let data = with(vec![2, 2, 2, 2], (200, 128), &[]);
    let (found, info) = (stored(&data), probe(&data, Limits::default()).unwrap());
    assert_eq!((found.missing, found.raster.size().width(), info.width), (DAMAGED, 128, 128));
    assert_eq!(corner(&found, 0, 0), own);
    assert!(decode(&with(vec![3, 9], (128, 128), &more[..1]), Limits::default()).is_err());
    // A limit that is met is told, and not what is wrong with those after it.
    let data = with(vec![2, 3], (8, 8), &more);
    let limits = Limits { max_side: 32, ..Limits::default() };
    let too_large = Error::TooLarge { width: 64, height: 64 };
    assert_eq!(probe(&data, limits), Err(too_large));
    assert_eq!(decode(&data, limits), Err(too_large));
}

#[test]
fn what_is_not_known_is_said() {
    let data = frame(&enc::file("420jpeg", (40, 30), 8, "--cicp 1/13/6"));
    let with = |kind: &'static str, own: &[u8]| {
        let mut item = av1(&data);
        item.said = vec![(kind, own.to_vec())];
        stored(&file(&[item], 1)).missing
    };
    for (kind, own) in [("pasp", &[0; 8][..]), ("lsel", &[0, 0]), ("a1op", &[0]), ("a1op", &[2])] {
        assert!(with(kind, own).is_nothing(), "{kind}");
    }
    for (kind, own) in [("clop", &[1][..]), ("lsel", &[0, 9]), ("lsel", &[1, 0])] {
        assert_eq!(with(kind, own), LEFT_OUT, "{kind}");
    }
    // A part that is not inside the picture, or is none: all of it is shown.
    let part = |all: [u32; 8]| all.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
    assert!(with("clap", &part([40, 1, 30, 1, 0, 1, 0, 1])).is_nothing());
    for bad in [
        [41, 1, 30, 1, 0, 1, 0, 1],
        [40, 1, 30, 1, 9, 1, 0, 1],
        [40, 0, 30, 1, 0, 1, 0, 1],
        [0, 1, 30, 1, 0, 1, 0, 1],
    ] {
        assert_eq!(with("clap", &part(bad)), DAMAGED, "{bad:?}");
    }
}

/// The frames of a picture in two layers, and how many bytes the first has.
#[expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: a failure is a test failure"
)]
fn layered() -> (Vec<u8>, usize) {
    let data = enc::file("420jpeg", (128, 64), 8, "--progressive --cicp 1/13/6");
    let at = data.windows(4).position(|own| own == b"a1lx").unwrap();
    // (Lengths of two bytes, unless it says otherwise.)
    assert_eq!(data[at + 4], 0);
    let first = usize::from(u16::from_be_bytes([data[at + 5], data[at + 6]]));
    (frame(&data), first)
}

#[test]
fn a_picture_in_layers_is_as_sharp_as_what_there_is_of_it() {
    let (data, first) = layered();
    let with = |data: &[u8], said: Vec<(&'static str, Vec<u8>)>| {
        stored(&file(&[Item { said, ..av1(data) }], 1))
    };
    let whole = with(&data, Vec::new());
    assert!(whole.missing.is_nothing());
    // Any of them may be the one that is meant.
    let blurred = with(&data, vec![("lsel", vec![0, 0])]);
    assert!(blurred.missing.is_nothing() && blurred.raster != whole.raster);
    assert_eq!(with(&data, vec![("lsel", vec![0, 1])]), whole);
    assert_eq!(with(&data, vec![("lsel", vec![255, 255])]), whole);
    // Of the second only a part: the first is shown, all of it.
    let cut = with(&data[..first + (data.len() - first) / 2], Vec::new());
    assert_eq!((cut.missing, &cut.raster), (DAMAGED, &blurred.raster));
}

#[test]
fn a_grid_of_layers_shows_what_there_is_of_each() {
    let (data, first) = layered();
    let grid = Item {
        kind: "grid",
        data: vec![0, 0, 0, 1, 1, 0, 0, 64],
        links: vec![("dimg", vec![2, 3])],
        ..Item::default()
    };
    let with = |a: &[u8], b: &[u8]| stored(&file(&[grid.clone(), av1(a), av1(b)], 1));
    let (whole, cut) = (with(&data, &data), with(&data, &data[..first + 20]));
    assert!(whole.missing.is_nothing());
    assert_eq!((cut.missing, cut.raster.size()), (DAMAGED, whole.raster.size()));
    let blurred = with(&data[..first], &data[..first]);
    // The left half is that of the sharp one, and the right half that of the other.
    for ((own, sharp), other) in cut
        .raster
        .samples()
        .chunks(256 * 3)
        .zip(whole.raster.samples().chunks(256 * 3))
        .zip(blurred.raster.samples().chunks(256 * 3))
    {
        assert_eq!(own[..126 * 3], sharp[..126 * 3]);
        assert_eq!(own[130 * 3..], other[130 * 3..]);
    }
}

#[expect(clippy::unwrap_used, reason = "a test: a failure is a test failure")]
fn frames(data: &[u8]) -> Vec<Result<Frame, Error>> {
    let mut frames = Frames::new(data, Way::Stored, Limits::default()).unwrap();
    std::iter::from_fn(|| frames.next_frame().transpose()).collect()
}

#[test]
fn a_film_is_shown_as_far_as_it_goes() {
    let data = enc::film("444alpha", (90, 60), 8, "--cicp 1/13/6 -k 3", 6);
    let whole = frames(&data);
    assert_eq!(whole.len(), 6);
    assert!(whole.iter().all(|own| own.as_ref().is_ok_and(|own| own.image.missing.is_nothing())));
    // Cut short: those there are, of which the last may be damaged or have no alpha.
    for part in 5..10 {
        let cut = &data[..data.len() * part / 10];
        let found = frames(cut);
        assert!(found.len() <= 6 && found.len() >= whole.len() * (part - 4) / 10);
        assert_eq!(count(cut, Limits::default()).unwrap(), u32::try_from(found.len()).unwrap());
        for (own, whole) in found.iter().zip(&whole) {
            let (own, whole) = (own.as_ref().unwrap(), whole.as_ref().unwrap());
            assert_eq!(own.duration, whole.duration);
            assert!(own.image == whole.image || own.image.missing == DAMAGED);
        }
    }
    // The picture by itself is the first; and so it is of a file that has only the film.
    let first = &whole[0].as_ref().unwrap().image;
    assert_eq!(&stored(&data), first);
    let mut only = data.clone();
    let at = only.windows(4).position(|own| own == b"meta").unwrap();
    only[at..at + 4].copy_from_slice(b"free");
    assert_eq!(&stored(&only), first);
    assert_eq!(frames(&only), whole);
    // How large it is to be shown is said of the film, and need not be how large its first picture is.
    let size = |data: &[u8], max_side: u32| {
        probe(data, Limits { max_side, ..Limits::default() }).unwrap().film_size
    };
    let at = data.windows(4).position(|own| own == b"tkhd").unwrap();
    let long = u32::from_be_bytes([data[at - 4], data[at - 3], data[at - 2], data[at - 1]]);
    let end = at - 4 + usize::try_from(long).unwrap();
    for mut own in [only.clone(), data.clone()] {
        assert_eq!(size(&own, 100), Some((90, 60)));
        own[end - 8..end].copy_from_slice(&[0, 120, 255, 255, 0, 80, 0, 0]);
        assert_eq!((size(&own, 120), size(&own, 119)), (Some((120, 80)), None));
        own[end - 3] = 0;
        assert_eq!(size(&own, 120), None);
    }
    let info = |data: &[u8]| probe(data, Limits::default()).unwrap();
    assert_eq!(info(&only), info(&data));
    // A picture that is no film is one, once.
    let still = enc::file("mono", (20, 30), 8, "");
    assert_eq!(count(&still, Limits::default()), Ok(1));
    assert_eq!(info(&still).plays, None);
    let found = frames(&still);
    assert_eq!(found, [Ok(Frame { image: stored(&still), duration: 0 })]);
}

#[test]
fn a_film_may_be_in_any_parts() {
    let data = enc::film("mono", (60, 40), 8, "--cicp 1/13/6", 7);
    let whole: Vec<_> = frames(&data).into_iter().map(|own| own.unwrap().image).collect();
    let samples = film::samples(&data);
    assert_eq!((whole.len(), samples.len()), (7, 7));
    let times = [10, 20, 30, 5, 5, 1, 400];
    for (parts, wide) in [
        (&[7][..], false),
        (&[1; 7], true),
        (&[2, 2, 3], false),
        (&[3, 1, 1, 0, 2], true),
        (&[1, 5, 1], false),
    ] {
        let made = film::film(&samples, parts, &times, wide);
        let found = frames(&made);
        assert_eq!(found.len(), 7, "{parts:?}");
        for ((own, whole), time) in found.iter().zip(&whole).zip(times) {
            let own = own.as_ref().unwrap();
            assert!(own.image == *whole && own.duration == time * 10, "{parts:?}");
        }
        assert_eq!(count(&made, Limits::default()), Ok(7));
    }
}

#[test]
fn a_film_is_within_its_limits() {
    let data = enc::film("420jpeg", (90, 60), 8, "", 6);
    let all = |limits, most| {
        let mut frames = Frames::new(&data, Way::Stored, limits).unwrap().each_within(most);
        let found: Vec<_> = std::iter::from_fn(|| frames.next_frame().transpose()).collect();
        assert!(frames.spent() <= limits.max_work);
        found
    };
    let mut frames = Frames::new(&data, Way::Stored, Limits::default()).unwrap();
    for _ in 0..6 {
        assert!(frames.next_frame().unwrap().is_some());
    }
    let needed = frames.spent();
    // (That there are no more is some work too.)
    assert_eq!(frames.next_frame(), Ok(None));
    let work = frames.spent();
    let with = |max_work| Limits { max_work, ..Limits::default() };
    assert!(all(with(work), work).iter().all(Result::is_ok));
    // The last is too much, and there are none after it; and so it is where one may not be that much.
    let found = all(with(needed - 1), work);
    assert!(found.len() == 6 && found[5] == Err(Error::WorkLimit));
    let found = all(with(work), work / 20);
    assert!(found.len() < 6 && found.last() == Some(&Err(Error::WorkLimit)));
    let small = Limits { max_pixels: 90 * 60 * 2 - 1, ..Limits::default() };
    let found = all(small, work);
    assert_eq!(found.last(), Some(&Err(Error::TooLarge { width: 90, height: 60 })));
}

#[test]
fn a_film_whose_alpha_is_wrong_is_shown_without() {
    let data = enc::film("444alpha", (90, 60), 8, "--cicp 1/13/6", 3);
    let whole: Vec<_> = frames(&data).into_iter().map(|own| own.unwrap().image).collect();
    // Where the samples of the second track, which has the alpha, are.
    let table = data.windows(4).rposition(|own| own == b"stco").unwrap();
    let at = u32::from_be_bytes(*data[table + 12..].first_chunk().unwrap());
    let mut bad = data.clone();
    bad[usize::try_from(at).unwrap()..][..8].fill(0xFF);
    let found = frames(&bad);
    assert_eq!(found.len(), 3);
    let first = &found[0].as_ref().unwrap().image;
    assert!(first.missing == DAMAGED && !first.raster.channels().alpha());
    let colours = |own: &paranoid_avif::Image, each: usize| -> Vec<u8> {
        own.raster.samples().chunks(each).flat_map(|own| own[..3].to_vec()).collect()
    };
    assert_eq!(colours(first, 3), colours(&whole[0], 4));
    // With too little work for the alpha there is no picture, and none that is said to be sound but smaller.
    let mut own = Frames::new(&data, Way::Stored, Limits::default()).unwrap();
    let before = own.spent();
    assert!(own.next_frame().unwrap().is_some());
    let work = own.spent() - before;
    for part in 0..40 {
        let frames = Frames::new(&data, Way::Stored, Limits::default()).unwrap();
        let found = frames.each_within(work * part / 40).next_frame();
        assert_eq!(found, Err(Error::WorkLimit), "{part}");
    }
}

#[test]
fn a_sample_cut_short_is_damaged_though_all_of_its_picture_is_there() {
    let samples = [frame(&enc::file("mono", (60, 40), 8, ""))];
    // (Padding, a unit of its own: AV1, 5.8.)
    let longer = [&samples[0][..], &[0x7A, 5, 1, 2, 3, 4, 0x80]].concat();
    let made = film::film(&[longer], &[1], &[1], false);
    let whole = stored(&film::film(&samples, &[1], &[1], false));
    assert!(whole.missing.is_nothing());
    assert_eq!(stored(&made), whole);
    let cut = stored(&made[..made.len() - 7]);
    assert!(cut.missing == DAMAGED && cut.raster == whole.raster);
}

#[test]
#[expect(clippy::disallowed_methods, reason = "a test: some files at once")]
fn a_film_changed_anywhere_is_still_one_or_none() {
    std::thread::scope(|scope| {
        for (kind, more) in [("420jpeg", "--repetition-count 2"), ("444alpha", "")] {
            scope.spawn(move || {
                let data = enc::film(kind, (34, 20), 8, more, 4);
                let limits = Limits { max_pixels: 1 << 14, max_work: 1 << 28, ..Limits::default() };
                let head = data.windows(4).position(|own| own == b"moov").unwrap();
                for at in (head..data.len()).step_by(2) {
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

#[test]
fn colours_are_made_srgb() {
    let data = frame(&enc::file("444p10", (60, 40), 10, "-r full -q 100"));
    let with = |said: Vec<(&'static str, Vec<u8>)>| {
        let mut item = av1(&data);
        item.said = said;
        file(&[item], 1)
    };
    let plain = with(vec![nclx(1, 13, 6)]);
    let as_stored = stored(&plain);
    let shown = |data: &[u8]| decode(data, Limits::default()).unwrap();
    assert_eq!(shown(&plain), as_stored);
    let info = probe(&with(vec![nclx(12, 16, 6)]), Limits::default()).unwrap();
    assert_eq!(info.colours, Colours { primaries: 12, transfer: 16, matrix: 6, full: true });
    assert!(info.bright && info.depth == 10);
    // Display P3 is not sRGB; but with a profile it is as it is stored, for who reads that.
    assert_ne!(shown(&with(vec![nclx(12, 13, 6)])), as_stored);
    let own = with(vec![nclx(12, 13, 6), ("colr", b"profTHE PROFILE".to_vec())]);
    assert_eq!(shown(&own), as_stored);
    assert_eq!(profile(&own, Limits::default()).unwrap(), Some(&b"THE PROFILE"[..]));
    assert_eq!(profile(&plain, Limits::default()), Ok(None));
    // A look is for what may be brighter than white, and for nothing else.
    let look = Way::Shown(Look { exposure: 1.0, soft: false });
    let looked = |data: &[u8]| decode_metered(data, look, Limits::default(), &mut 0).unwrap();
    for (transfer, bright) in [(8, false), (13, false), (16, true), (18, true)] {
        let own = with(vec![nclx(9, transfer, 6)]);
        assert_eq!(looked(&own) != shown(&own), bright, "{transfer}");
    }
    // Light, and what is shown of it: the same bytes for what is sRGB.
    let (light, missing) = decode_light(&plain, Limits::default()).unwrap();
    let again = light.raster(Look::default()).unwrap();
    assert!(missing.is_nothing());
    assert!(
        again.samples().iter().zip(as_stored.raster.samples()).all(|(a, b)| a.abs_diff(*b) <= 1)
    );
}

#[test]
fn light_is_as_bright_as_is_said() {
    // Grey of one level, by what each way of storing light has for it (ITU-R BT.2408: a page is 203 candelas).
    let data = frame(&enc::file("mono", (16, 16), 8, "-r full -q 100"));
    let level = f32::from(stored(&file(&[av1(&data)], 1)).raster.samples()[0]) / 255.0;
    let light = |transfer: u8| {
        let mut item = av1(&data);
        item.said = vec![nclx(9, transfer, 9)];
        decode_light(&file(&[item], 1), Limits::default()).unwrap().0.samples()[0]
    };
    let near = |v: f32, own: f32| assert!((v / own - 1.0).abs() < 0.06, "{v} {own}");
    near(light(8), level);
    near(light(4), level.powf(2.2));
    let root = level.powf(32.0 / 2523.0);
    near(
        light(16),
        ((root - 0.835_937_5).max(0.0) / (18.851_563 - 18.6875 * root)).powf(8192.0 / 1305.0)
            * 10_000.0
            / 203.0,
    );
    let scene = if level <= 0.5 {
        level * level / 3.0
    } else {
        (((level - 0.559_910_7) / 0.178_832_77).exp() + 0.284_668_92) / 12.0
    };
    near(light(18), scene.powf(1.2) * 1000.0 / 203.0);
}

#[test]
fn a_file_cut_short_is_shown_as_far_as_it_goes() {
    let data = enc::file("420jpeg", (150, 100), 8, "--cicp 1/13/6");
    let whole = stored(&data);
    let mut shown = 0;
    for len in (0..data.len()).step_by(data.len() / 60 + 1) {
        match decode_metered(&data[..len], Way::Stored, Limits::default(), &mut 0) {
            Ok(found) => {
                assert_eq!(found.missing, DAMAGED, "{len}");
                assert_eq!(found.raster.size(), whole.raster.size());
                let pairs = found.raster.samples().iter().zip(whole.raster.samples());
                shown = shown.max(pairs.filter(|(a, b)| a == b).count());
            }
            Err(why) => assert!(
                shown == 0
                    && matches!(why, Error::Truncated | Error::Corrupt(_) | Error::Unsupported(_)),
                "{len}: {why}"
            ),
        }
    }
    assert!(shown * 10 > whole.raster.samples().len() * 8, "{shown}");
}

#[test]
#[expect(clippy::disallowed_methods, reason = "a test: some files at once")]
fn a_file_changed_anywhere_is_still_one_or_none() {
    std::thread::scope(|scope| {
        for (kind, more) in [
            ("420jpeg", "--irot 1 --clap 40,1,20,1,0,1,0,1"),
            ("444alpha", "--cicp 9/16/9"),
            ("444alpha", "--grid 1x1 --premultiply --imir 0"),
        ] {
            scope.spawn(move || {
                let data = enc::file(kind, (66, 64), 8, more);
                let limits = Limits { max_pixels: 1 << 14, ..Limits::default() };
                let head = data.windows(4).position(|own| own == b"mdat").unwrap();
                for at in (0..head).chain((head..data.len()).step_by(37)) {
                    for with in [0x01, 0x10, 0xFF] {
                        let mut bad = data.clone();
                        bad[at] ^= with;
                        let info = probe(&bad, limits);
                        if let Ok(found) = decode(&bad, limits) {
                            let (info, size) = (info.unwrap(), found.raster.size());
                            assert_eq!((info.width, info.height), (size.width(), size.height()));
                        }
                    }
                }
            });
        }
    });
}

#[test]
fn limits_are_kept() {
    let data = enc::file("444alpha", (150, 100), 8, "--irot 1");
    let limits = |max_side, max_pixels| Limits { max_side, max_pixels, ..Limits::default() };
    assert!(decode(&data, limits(150, 15_000)).is_ok());
    for limits in [limits(149, 15_000), limits(150, 14_999)] {
        assert_eq!(decode(&data, limits).unwrap_err(), Error::TooLarge { width: 150, height: 100 });
        assert_eq!(probe(&data, limits), Err(Error::TooLarge { width: 150, height: 100 }));
    }
    let mut work = 0;
    decode_metered(&data, Way::default(), Limits::default(), &mut work).unwrap();
    let with = |max_work| decode(&data, Limits { max_work, ..Limits::default() });
    assert!(with(work).is_ok());
    // (Wherever it ends: alpha that is not paid for is not alpha that cannot be read.)
    for max_work in [work - 1].into_iter().chain((1..40).map(|part| work * part / 40)) {
        assert_eq!(with(max_work).unwrap_err(), Error::WorkLimit, "{max_work} of {work}");
    }
    // A grid that says it is as large as there may be is refused before there is room made for it.
    let grid = Item {
        kind: "grid",
        data: [&[0, 1, 255, 255][..], &[255; 8]].concat(),
        links: vec![("dimg", vec![2])],
        ..Item::default()
    };
    let whole = u32::MAX;
    let made = file(&[grid, av1(&frame(&data))], 1);
    assert_eq!(
        decode(&made, Limits::default()).unwrap_err(),
        Error::TooLarge { width: whole, height: whole }
    );
}

#[test]
fn notes_are_given_as_they_are() {
    let limits = Limits::default();
    let one = av1(&frame(&enc::file("420jpeg", (40, 30), 8, "--cicp 1/13/6")));
    assert_eq!(metadata(&file(std::slice::from_ref(&one), 1), limits), Ok(Metadata::default()));
    let note = |kind: &'static str, data: &[u8], of: &[u16]| Item {
        kind,
        data: data.to_vec(),
        links: of.iter().map(|own| ("cdsc", vec![*own])).collect(),
        ..Item::default()
    };
    let exif = |data: &[u8], of: &[u16]| note("Exif", data, of);
    // Of several it is the one that is of the picture; and else one that does not say of what it is.
    let xmp = note("mime\0application/rdf+xml", b"<x:xmpmeta/>", &[1]);
    let other = note("mime\0text/plain", b"a text", &[1]);
    let all = [
        one.clone(),
        exif(b"\0\0\0\0of another", &[2]),
        exif(b"\0\0\0\0of none", &[]),
        exif(b"\0\0\0\x06Exif\0\0MM\0*", &[1]),
        other,
        xmp,
    ];
    // (In one part, and put together from three.)
    for parts in [1, 3] {
        let data = file(&all[..], parts);
        let found = metadata(&data, limits).unwrap();
        assert_eq!(found.exif.as_deref(), Some(&b"MM\0*"[..]));
        assert_eq!(found.xmp.as_deref(), Some(&b"<x:xmpmeta/>"[..]));
    }
    let data = file(&all[..3], 1);
    assert_eq!(metadata(&data, limits).unwrap().exif.as_deref(), Some(&b"of none"[..]));
    // What begins after its end is none, and so is what is cut off.
    let data = file(&[one.clone(), exif(b"\0\0\0\x09MM\0*", &[1])], 1);
    assert_eq!(metadata(&data, limits), Ok(Metadata::default()));
    let data = file(&all[..4], 1);
    assert_eq!(metadata(&data[..data.len() - 1], limits), Ok(Metadata::default()));
}
