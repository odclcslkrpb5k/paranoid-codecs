//! Files `avifenc` does not make: parts, links and orders of all kinds, damage of every sort, colours for sRGB, and limits.

mod build;
mod enc;

use build::{Item, boxed, file, frame};
use paranoid_avif::{
    Colours, Error, Limits, Look, Missing, Way, decode, decode_light, decode_metered, probe,
    profile,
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
}

#[test]
fn what_is_not_known_is_said() {
    let data = frame(&enc::file("420jpeg", (40, 30), 8, "--cicp 1/13/6"));
    let with = |kind: &'static str, own: &[u8]| {
        let mut item = av1(&data);
        item.said = vec![(kind, own.to_vec())];
        stored(&file(&[item], 1)).missing
    };
    for (kind, own) in [("pasp", &[0; 8][..]), ("lsel", &[0, 0]), ("a1op", &[0])] {
        assert!(with(kind, own).is_nothing(), "{kind}");
    }
    for (kind, own) in [("clop", &[1][..]), ("lsel", &[0, 1]), ("a1op", &[2])] {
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

#[test]
fn a_picture_of_which_only_the_first_layer_is_shown_says_so() {
    let own = enc::file("420jpeg", (128, 64), 8, "--progressive");
    assert_eq!(stored(&own).missing, LEFT_OUT);
    assert_eq!(decode_light(&own, Limits::default()).unwrap().1, LEFT_OUT);
    // So does a grid of such.
    let grid = Item {
        kind: "grid",
        data: vec![0, 0, 0, 1, 1, 0, 0, 64],
        links: vec![("dimg", vec![2, 2])],
        ..Item::default()
    };
    assert_eq!(stored(&file(&[grid.clone(), av1(&frame(&own))], 1)).missing, LEFT_OUT);
    // And one whose first layers are smaller than what is to fill it: that is no damage.
    let grid = Item { data: vec![0, 0, 0, 1, 2, 0, 0, 128], ..grid };
    let found = stored(&file(&[grid, av1(&frame(&own))], 1));
    assert_eq!((found.missing, found.raster.size().width()), (LEFT_OUT, 256));
    // Unless that is the one that is meant.
    let mut item = av1(&frame(&own));
    assert_eq!(stored(&file(std::slice::from_ref(&item), 1)).missing, LEFT_OUT);
    item.said = vec![("lsel", vec![0, 0])];
    assert!(stored(&file(&[item.clone()], 1)).missing.is_nothing());
    item.said = vec![("lsel", vec![255, 255])];
    assert_eq!(stored(&file(&[item], 1)).missing, LEFT_OUT);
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
    assert_eq!(with(work - 1).unwrap_err(), Error::WorkLimit);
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
