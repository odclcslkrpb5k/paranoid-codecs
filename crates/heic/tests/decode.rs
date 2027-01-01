//! What a file says, where its frames' units are, damage of every sort, and limits. (What is done with a picture once it is
//! read is `paranoid-heif`'s, and tested with `paranoid-avif`.)
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made files, where a failure is a test failure"
)]

#[path = "../../avif/tests/build/mod.rs"]
mod build;
mod enc;

use build::{Item, file, frame};
use paranoid_heic::{
    Error, Image, Limits, Metadata, Way, decode, decode_light, decode_metered, metadata, probe,
    profile,
};

fn stored(data: &[u8]) -> Image {
    decode_metered(data, Way::Stored, Limits::default(), &mut 0).unwrap()
}

/// The frame of a file made by `heif-enc`, with what is said of it (`hvcC`).
fn item(data: &[u8]) -> Item {
    let at = data.windows(4).position(|own| own == b"hvcC").unwrap();
    let len = u32::from_be_bytes(*data[at - 4..].first_chunk().unwrap());
    let config = data[at + 4..at - 4 + usize::try_from(len).unwrap()].to_vec();
    Item { kind: "hvc1", data: frame(data), said: vec![("hvcC", config)], ..Item::default() }
}

fn plain(size: (u32, u32)) -> Item {
    item(&enc::file(3, size, 8, "-q 60 -p chroma=420 -p x265:ctu=16"))
}

/// The units of an item: those said of it, and those in it.
fn units(item: &Item) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let long = |data: &[u8]| usize::from(u16::from_be_bytes(*data.first_chunk().unwrap()));
    let config = &item.said[0].1;
    let (mut said, mut at) = (Vec::new(), 23);
    for _ in 0..config[22] {
        let count = long(&config[at + 1..]);
        at += 3;
        for _ in 0..count {
            let len = long(&config[at..]);
            said.push(config[at + 2..at + 2 + len].to_vec());
            at += 2 + len;
        }
    }
    let (mut own, mut at) = (Vec::new(), 0);
    while at < item.data.len() {
        let len = u32::from_be_bytes(*item.data[at..].first_chunk().unwrap());
        let end = at + 4 + usize::try_from(len).unwrap();
        own.push(item.data[at + 4..end].to_vec());
        at = end;
    }
    (said, own)
}

/// Units, each after its length in so many bytes.
fn with_lengths(units: &[Vec<u8>], long: usize) -> Vec<u8> {
    let one = |own: &Vec<u8>| [&own.len().to_be_bytes()[8 - long..], own].concat();
    units.iter().flat_map(one).collect()
}

#[test]
fn units_may_be_said_once_or_be_with_the_frame() {
    let one = plain((90, 70));
    let whole = stored(&file(std::slice::from_ref(&one), 1));
    assert!(whole.missing.is_nothing());
    let (said, own) = units(&one);
    assert!(said.len() >= 3 && !own.is_empty());
    let all = [said, own.clone()].concat();
    for (kind, long) in [("hev1", 4), ("hev1", 3), ("hvc1", 2)] {
        // Nothing is said but how long lengths are; all is with the frame.
        let mut config = one.said[0].1[..23].to_vec();
        config[21] = config[21] & 0xFC | u8::try_from(long - 1).unwrap();
        config[22] = 0;
        let said = vec![("hvcC", config)];
        let other = Item { kind, data: with_lengths(&all, long), said, ..Item::default() };
        assert_eq!(stored(&file(&[other], 1)), whole, "{kind} {long}");
    }
    let bare = Item { data: with_lengths(&all, 4), said: Vec::new(), ..one.clone() };
    assert_eq!(stored(&file(&[bare], 1)), whole);
    // Both, and one more that is nothing.
    let twice = [all, vec![Vec::new()]].concat();
    let both = Item { data: with_lengths(&twice, 4), ..one.clone() };
    assert_eq!(stored(&file(&[both], 1)), whole);
    // One more that is cut short: all of the picture is there, but not all of the frame.
    let cut = Item { data: [&one.data[..], &[0, 0, 0, 9, 1]].concat(), ..one.clone() };
    let found = stored(&file(&[cut], 1));
    assert!(found.missing.damaged && found.raster == whole.raster);
    // Said nowhere.
    let nowhere = Item { said: Vec::new(), ..one };
    assert!(matches!(decode(&file(&[nowhere], 1), Limits::default()), Err(Error::Corrupt(_))));
}

#[test]
fn other_pictures_beside_it_are_passed_over() {
    let one = plain((90, 70));
    let small = plain((40, 32));
    let role = |name: &str| {
        vec![small.said[0].clone(), ("auxC", [&[0; 4], name.as_bytes(), b"\0"].concat())]
    };
    let beside =
        |name: &str| Item { said: role(name), links: vec![("auxl", vec![1])], ..small.clone() };
    let whole = stored(&file(std::slice::from_ref(&one), 1));
    let thumbnail = Item { links: vec![("thmb", vec![1])], ..small.clone() };
    let more = [
        one.clone(),
        thumbnail,
        beside("urn:com:apple:photo:2020:aux:hdrgainmap"),
        beside("urn:mpeg:hevc:2015:auxid:2"),
    ];
    assert_eq!(stored(&file(&more, 1)), whole);
    // And this is how much of it is to be seen.
    let found = stored(&file(&[one, beside("urn:mpeg:hevc:2015:auxid:1")], 1));
    assert!(found.raster.channels().alpha() && found.missing.is_nothing());
}

#[test]
fn a_picture_of_a_kind_that_is_not_known_is_told_of() {
    let one = plain((90, 70));
    let whole = stored(&file(std::slice::from_ref(&one), 1));
    let other = Item { kind: "xyzw", links: vec![("dimg", vec![2])], ..Item::default() };
    let found = stored(&file(&[other.clone(), one], 1));
    assert_eq!(found.raster, whole.raster);
    assert!(found.missing.left_out && !found.missing.damaged);
    let nothing = decode(&file(&[other], 1), Limits::default());
    assert_eq!(nothing, Err(Error::Unsupported("no picture of HEVC frames")));
    // Nor is there one, or a film, in a file that says only what it is.
    let empty = decode(&build::boxed("ftyp", b"hevc\0\0\0\0hevc"), Limits::default());
    assert_eq!(empty, Err(Error::Truncated));
}

#[test]
fn a_grid_shows_the_frames_it_has() {
    let one = plain((64, 64));
    let grid = Item {
        kind: "grid",
        data: vec![0, 0, 0, 1, 0, 128, 0, 64],
        links: vec![("dimg", vec![2, 3])],
        ..Item::default()
    };
    let whole = stored(&file(&[grid.clone(), one.clone(), one.clone()], 1));
    assert!(whole.missing.is_nothing());
    let half = Item { data: one.data[..one.data.len() / 2].to_vec(), ..one.clone() };
    let nothing = Item { data: Vec::new(), ..one.clone() };
    for (bad, rows) in [(half, 8), (nothing, 0)] {
        let found = stored(&file(&[grid.clone(), one.clone(), bad], 1));
        assert!(found.missing.damaged && found.raster.size() == whole.raster.size());
        for y in 0..64 {
            let (own, all) = (found.raster.row(y).unwrap(), whole.raster.row(y).unwrap());
            // (The last column has colours of the next frame.)
            assert_eq!(own[..63 * 3], all[..63 * 3]);
            assert!(y >= rows || own == all, "{y}");
        }
        assert_ne!(found.raster, whole.raster);
    }
}

/// Two Sony A7 IV files (of `metadata-extractor` and `pillow_heif`, seen 2026-12-25) say of the frames of their grids that samples are
/// of some levels only, and in the frames that they are of all. The camera's own small JPEG in each is as the frames say.
#[test]
fn colours_said_of_a_frame_of_a_grid_are_not_those_of_the_grid() {
    let one = plain((64, 64));
    let colours = |full: u8| ("colr", [&b"nclx\0\x01\0\x0D\0\x06"[..], &[full]].concat());
    let made = |of_grid: Option<u8>, of_frames: Option<u8>| {
        let grid = Item {
            kind: "grid",
            data: vec![0, 0, 0, 1, 0, 128, 0, 64],
            said: of_grid.map(colours).into_iter().collect(),
            links: vec![("dimg", vec![2, 3])],
        };
        let mut frame = one.clone();
        frame.said.extend(of_frames.map(colours));
        stored(&file(&[grid, frame.clone(), frame], 1))
    };
    let own = made(None, None);
    assert!(own.missing.is_nothing());
    // What is said of the grid counts, and either is something else than the other.
    let (some, all) = (made(Some(0), None), made(Some(0x80), None));
    assert_ne!(some.raster, all.raster);
    for of_frames in [0, 0x80] {
        assert_eq!(made(None, Some(of_frames)), own);
        assert_eq!(made(Some(0), Some(of_frames)), some);
        assert_eq!(made(Some(0x80), Some(of_frames)), all);
    }
}

#[test]
fn a_file_cut_short_is_shown_as_far_as_it_goes() {
    let one = plain((150, 100));
    let data = file(&[one], 1);
    let whole = stored(&data);
    let mut shown = 0;
    for len in (0..data.len()).step_by(data.len() / 60 + 1).chain([data.len() - 1]) {
        let Ok(found) = decode_metered(&data[..len], Way::Stored, Limits::default(), &mut 0) else {
            assert_eq!(shown, 0, "{len}");
            continue;
        };
        assert!(found.missing.damaged, "{len}");
        assert_eq!(found.raster.size(), whole.raster.size());
        let pairs = found.raster.samples().iter().zip(whole.raster.samples());
        shown = shown.max(pairs.filter(|(a, b)| a == b).count());
    }
    assert!(shown * 10 > whole.raster.samples().len() * 8, "{shown}");
}

#[test]
fn a_file_changed_anywhere_is_still_one_or_none() {
    let limits = Limits { max_pixels: 1 << 17, ..Limits::default() };
    for data in [
        enc::file(4, (60, 40), 8, "-q 50 -p chroma=444"),
        enc::file(3, (150, 70), 10, "-q 50 --cut-tiles 64"),
    ] {
        for at in (0..data.len()).step_by(data.len() / 90 + 1).chain(0..data.len().min(900)) {
            for with in [0x01, 0x80, 0xFF] {
                let mut bad = data.clone();
                bad[at] ^= with;
                if let Ok(found) = decode(&bad, limits) {
                    let info = probe(&bad, limits).unwrap();
                    let size = found.raster.size();
                    assert_eq!((size.width(), size.height()), (info.width, info.height), "{at}");
                    let (light, missing) = decode_light(&bad, limits).unwrap();
                    assert_eq!((light.size(), missing), (size, found.missing));
                }
            }
        }
    }
}

#[test]
fn limits_are_kept() {
    let data = enc::file(3, (150, 100), 8, "-q 60");
    let limits = |max_side, max_pixels| Limits { max_side, max_pixels, ..Limits::default() };
    assert!(decode(&data, limits(150, 15_000)).is_ok());
    for limits in [limits(149, 15_000), limits(150, 14_999)] {
        assert_eq!(decode(&data, limits), Err(Error::TooLarge { width: 150, height: 100 }));
        assert_eq!(probe(&data, limits), Err(Error::TooLarge { width: 150, height: 100 }));
    }
    let mut work = 0;
    let way = Way::default();
    let whole = decode_metered(&data, way, Limits::default(), &mut work).unwrap();
    assert!(work > 15_000 * 75);
    let with = |max_work| decode(&data, Limits { max_work, ..Limits::default() });
    assert_eq!(with(work), Ok(whole));
    assert_eq!(with(work - 1), Err(Error::WorkLimit));
}

#[test]
fn what_is_said_for_many_frames_is_paid_for_with_each() {
    // A grid of frames that cannot be read, whose settings are long.
    let mut one = plain((64, 64));
    one.data.clear();
    one.said[0].1.extend(vec![0; 100_000]);
    let grid = Item {
        kind: "grid",
        data: vec![0, 0, 15, 15, 4, 0, 4, 0],
        links: vec![("dimg", vec![2; 256])],
        ..Item::default()
    };
    let mut work = 0;
    let found = decode_metered(&file(&[grid, one], 1), Way::Stored, Limits::default(), &mut work);
    assert!(found.is_err());
    assert!(work > 256 * 100_000 * paranoid_hevc::PROBE_WORK, "{work}");
}

#[test]
fn a_profile_is_given_as_it_is() {
    let mut one = plain((64, 64));
    assert_eq!(profile(&file(std::slice::from_ref(&one), 1), Limits::default()), Ok(None));
    one.said.push(("colr", b"profsome bytes".to_vec()));
    let data = file(&[one], 1);
    assert_eq!(profile(&data, Limits::default()), Ok(Some(&b"some bytes"[..])));
}

#[test]
fn notes_are_given_as_they_are() {
    let limits = Limits::default();
    let one = plain((64, 64));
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
