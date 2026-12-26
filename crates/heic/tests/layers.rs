//! Pictures made of others: one cut and turned again (`iden`), and some over each other (`iovl`). What they are to be is made
//! here of the pictures by themselves, pixel by pixel.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made files, where a failure is a test failure"
)]

#[path = "../../avif/tests/build/mod.rs"]
mod build;
mod enc;

use build::{Item, file, frame};
use paranoid_heic::{
    Error, Image, Limits, Raster, Way, decode, decode_light, decode_metered, probe, profile,
};

/// How far a sample may be from what is made here of bytes: they are rounded once more, and mixed ones twice.
const NEAR: u8 = 2;

fn stored(data: &[u8]) -> Image {
    let image = decode_metered(data, Way::Stored, Limits::default(), &mut 0).unwrap();
    let (info, raster) = (probe(data, Limits::default()).unwrap(), &image.raster);
    assert_eq!((info.width, info.height), (raster.size().width(), raster.size().height()));
    let channels = raster.channels();
    assert_eq!((info.alpha, info.grey), (channels.alpha(), channels.count() < 3));
    image
}

/// A frame by itself, with what is said of it.
fn plain(channels: u32, size: (u32, u32), more: &str) -> Item {
    let data = enc::file(channels, size, 8, &format!("-q 60 -p x265:ctu=16 {more}"));
    let at = data.windows(4).position(|own| own == b"hvcC").unwrap();
    let len = u32::from_be_bytes(*data[at - 4..].first_chunk().unwrap());
    let config = data[at + 4..at - 4 + usize::try_from(len).unwrap()].to_vec();
    let item =
        Item { kind: "hvc1", data: frame(&data), said: vec![("hvcC", config)], ..Item::default() };
    // (Frames smaller than 64 by 64, and of odd sides, are made larger, and cut by what is said of them.)
    let made = one(&item).size();
    assert_eq!((made.width(), made.height()), size);
    item
}

fn iden(of: u16, said: Vec<(&'static str, Vec<u8>)>) -> Item {
    Item { kind: "iden", said, links: vec![("dimg", vec![of])], ..Item::default() }
}

/// Pictures over each other, each at a place.
fn iovl(fill: [u16; 4], (wide, high): (u16, u16), all: &[(u16, (i16, i16))]) -> Item {
    let mut data = vec![0, 0];
    data.extend(fill.iter().flat_map(|v| v.to_be_bytes()));
    data.extend([wide, high].iter().flat_map(|v| v.to_be_bytes()));
    data.extend(all.iter().flat_map(|(_, (x, y))| [x.to_be_bytes(), y.to_be_bytes()].concat()));
    let links = vec![("dimg", all.iter().map(|own| own.0).collect())];
    Item { kind: "iovl", data, links, ..Item::default() }
}

/// A pixel: red, green, blue, and how much is to be seen.
fn pixel(own: &Raster, x: i64, y: i64) -> Option<[u8; 4]> {
    let row = own.row(u32::try_from(y).ok()?)?;
    let each = own.channels().count();
    let at = usize::try_from(x).ok()? * each;
    let one = row.get(at..at + each)?;
    let colour = |i: usize| one[if each < 3 { 0 } else { i }];
    let much = if own.channels().alpha() { one[each - 1] } else { 255 };
    Some([colour(0), colour(1), colour(2), much])
}

fn near(own: &Raster, wanted: impl Fn(i64, i64) -> [u8; 4]) {
    for y in 0..i64::from(own.size().height()) {
        for x in 0..i64::from(own.size().width()) {
            let (own, wanted) = (pixel(own, x, y).unwrap(), wanted(x, y));
            // (Where nothing is to be seen it does not matter of what colour.)
            let from = if wanted[3] == 0 { 3 } else { 0 };
            for i in from..4 {
                assert!(own[i].abs_diff(wanted[i]) <= NEAR, "{x} {y}: {own:?} {wanted:?}");
            }
        }
    }
}

fn one(item: &Item) -> Raster {
    stored(&file(std::slice::from_ref(item), 1)).raster
}

#[test]
fn a_picture_over_others_covers_them() {
    // (At odd places, where there are fewer colours.)
    let (first, second) =
        (plain(3, (92, 74), "-p chroma=420"), plain(3, (70, 66), "-p chroma=444"));
    let (a, b) = (one(&first), one(&second));
    let fill = [0xFFFF, 0x8080, 0, 0xFFFF];
    for (size, first_at, second_at) in [
        ((131, 99), (3, 5), (31, 27)),
        ((95, 83), (-7, -9), (33, 21)),
        ((95, 83), (0, 0), (-300, 0)),
        ((92, 74), (0, 0), (0, 0)),
    ] {
        let all = [(2, first_at), (3, second_at)];
        let made = stored(&file(&[iovl(fill, size, &all), first.clone(), second.clone()], 1));
        assert!(made.missing.is_nothing());
        assert_eq!(made.raster.channels().count(), 3);
        near(&made.raster, |x, y| {
            let at =
                |own, (left, top): (i16, i16)| pixel(own, x - i64::from(left), y - i64::from(top));
            at(&b, second_at).or_else(|| at(&a, first_at)).unwrap_or([255, 128, 0, 255])
        });
    }
}

#[test]
fn what_is_under_a_picture_shows_through_it() {
    let (under, over) = (plain(3, (90, 70), "-p chroma=420"), plain(4, (90, 70), "-p chroma=444"));
    // What `heif-enc` makes of four channels is two items: this one, and how much of it is to be seen.
    let whole = enc::file(4, (90, 70), 8, "-q 60 -p chroma=444 -p x265:ctu=16");
    let seen = one(&plain(1, (90, 70), ""));
    let role = ("auxC", b"\0\0\0\0urn:mpeg:hevc:2015:auxid:1\0".to_vec());
    let mut alpha = plain(1, (90, 70), "");
    alpha.said.push(role);
    alpha.links = vec![("auxl", vec![3])];
    assert!(stored(&whole).raster.channels().alpha());
    let (a, b) = (one(&under), one(&Item { links: Vec::new(), ..over.clone() }));
    for fill in [0u16, 0xFFFF] {
        let top = iovl([0, 0, 0, fill], (101, 75), &[(2, (0, 0)), (3, (10, 5))]);
        let made = stored(&file(&[top, under.clone(), over.clone(), alpha.clone()], 1));
        assert!(made.missing.is_nothing());
        assert_eq!(made.raster.channels().alpha(), fill == 0);
        near(&made.raster, |x, y| {
            let lower = pixel(&a, x, y).unwrap_or([0, 0, 0, u8::from(fill > 0) * 255]);
            let Some(upper) = pixel(&b, x - 10, y - 5) else { return lower };
            let much = u32::from(pixel(&seen, x - 10, y - 5).unwrap()[0]);
            let left = u32::from(lower[3]) * (255 - much) / 255;
            let all = (much + left).max(1);
            let mix = |i: usize| {
                let sum = u32::from(upper[i]) * much + u32::from(lower[i]) * left;
                u8::try_from((sum + all / 2) / all).unwrap()
            };
            [mix(0), mix(1), mix(2), u8::try_from(much + left).unwrap()]
        });
    }
}

#[test]
fn a_picture_made_again_is_cut_and_turned_after_the_first() {
    let turn = |v: u8| ("irot", vec![v]);
    // The middle 20 by 10.
    let cut =
        ("clap", [20u32, 1, 10, 1, 0, 1, 0, 1].iter().flat_map(|v| v.to_be_bytes()).collect());
    for channels in [1, 3, 4] {
        let first = plain(channels, (80, 66), if channels == 1 { "" } else { "-p chroma=444" });
        let with = |said: &[(&'static str, Vec<u8>)]| {
            let mut own = first.clone();
            own.said.extend(said.iter().cloned());
            own
        };
        let wanted = one(&with(&[cut.clone(), turn(1)]));
        assert_eq!((wanted.size().width(), wanted.size().height()), (10, 20));
        for items in [
            vec![iden(2, vec![cut.clone(), turn(1)]), first.clone()],
            vec![iden(2, vec![turn(1)]), with(std::slice::from_ref(&cut))],
            vec![iden(2, vec![turn(3)]), iden(3, vec![turn(2)]), with(std::slice::from_ref(&cut))],
        ] {
            let made = stored(&file(&items, 1));
            assert!(made.missing.is_nothing());
            assert_eq!(made.raster.size(), wanted.size());
            assert_eq!(made.raster.channels(), wanted.channels());
            near(&made.raster, |x, y| pixel(&wanted, x, y).unwrap());
        }
    }
}

#[test]
fn a_picture_made_of_others_has_an_alpha_of_its_own() {
    let first = plain(3, (80, 66), "-p chroma=444");
    let mut alpha = plain(1, (80, 66), "");
    let seen = one(&alpha);
    alpha.said.push(("auxC", b"\0\0\0\0urn:mpeg:hevc:2015:auxid:1\0".to_vec()));
    alpha.links = vec![("auxl", vec![1])];
    let own = one(&first);
    for top in [iden(2, Vec::new()), iovl([0, 0, 0, 0xFFFF], (80, 66), &[(2, (0, 0))])] {
        let made = stored(&file(&[top.clone(), first.clone(), alpha.clone()], 1));
        assert!(made.missing.is_nothing());
        near(&made.raster, |x, y| {
            let [red, green, blue, _] = pixel(&own, x, y).unwrap();
            [red, green, blue, pixel(&seen, x, y).unwrap()[0]]
        });
    }
}

#[test]
fn pictures_that_are_not_there_are_left_out() {
    let first = plain(3, (80, 66), "-p chroma=444");
    let own = one(&first);
    // (Of no length would be all there is.)
    let nothing = Item { data: vec![0], ..first.clone() };
    let strange = Item { kind: "xyzw", ..Item::default() };
    let top = iovl([0, 0, 0, 0xFFFF], (80, 66), &[(2, (0, 0)), (3, (0, 0))]);
    let mut short = top.clone();
    short.data.truncate(short.data.len() - 1);
    for (top, second, damaged) in [
        (top.clone(), nothing.clone(), true),
        (top.clone(), strange.clone(), false),
        // (There is no place for the second.)
        (short, first.clone(), true),
    ] {
        for turned in [false, true] {
            let mut items = [top.clone(), first.clone(), second.clone()];
            if turned && top.data.len() == 22 {
                items.swap(1, 2);
            }
            let made = stored(&file(&items, 1));
            assert_eq!((made.missing.damaged, made.missing.left_out), (damaged, !damaged));
            near(&made.raster, |x, y| pixel(&own, x, y).unwrap());
        }
    }
    for (items, wanted) in [
        (vec![top.clone(), nothing.clone(), nothing], Error::Truncated),
        (vec![iovl([0; 4], (4, 4), &[])], Error::Corrupt("a picture made of no others")),
        (vec![iovl([0; 4], (0, 4), &[(2, (0, 0))]), first.clone()], {
            Error::Corrupt("pictures over each other, of no size")
        }),
        (vec![Item { links: Vec::new(), ..iden(2, Vec::new()) }, first.clone()], {
            Error::Corrupt("a picture made of no others")
        }),
    ] {
        let data = file(&items, 1);
        assert_eq!(decode(&data, Limits::default()), Err(wanted));
        assert_eq!(probe(&data, Limits::default()), Err(wanted));
    }
}

#[test]
fn pictures_are_made_of_each_other_so_often_and_no_more() {
    let deep = Error::Unsupported("a picture made of others, made of others in turn");
    let first = plain(3, (80, 66), "-p chroma=444");
    let mut items = vec![iden(2, Vec::new()), iden(3, Vec::new()), iden(4, Vec::new()), first];
    assert!(stored(&file(&items, 1)).missing.is_nothing());
    items.insert(3, iden(5, Vec::new()));
    // One of itself, and two of the same one again and again.
    let own = vec![iden(1, Vec::new())];
    let many = vec![iovl([0; 4], (4, 4), &[(1, (0, 0)); 9])];
    for items in [items, own, many] {
        let data = file(&items, 1);
        assert_eq!(decode(&data, Limits::default()), Err(deep));
        assert_eq!(probe(&data, Limits::default()), Err(deep));
        assert_eq!(profile(&data, Limits::default()), Ok(None));
    }
}

#[test]
fn limits_are_kept_of_all_together() {
    let first = plain(3, (80, 66), "-p chroma=444");
    let top = iovl([0; 4], (100, 90), &[(2, (0, 0)), (2, (20, 20)), (2, (5, 5))]);
    let data = file(&[top, first.clone()], 1);
    let small = Limits { max_pixels: 8999, ..Limits::default() };
    let wanted = Error::TooLarge { width: 100, height: 90 };
    assert_eq!(decode(&data, small), Err(wanted));
    assert_eq!(probe(&data, small), Err(wanted));
    let mut work = 0;
    let whole = decode_metered(&data, Way::default(), Limits::default(), &mut work).unwrap();
    // Each picture costs what it does by itself, 12 more for each pixel to be put there, and all of it 12 and 24.
    let mut single = 0;
    let own = file(std::slice::from_ref(&first), 1);
    decode_metered(&own, Way::Stored, Limits::default(), &mut single).unwrap();
    assert!(work > 3 * (single + 80 * 66 * 12) + 9000 * 36, "{work} {single}");
    let with = |max_work| decode(&data, Limits { max_work, ..Limits::default() });
    assert_eq!(with(work), Ok(whole));
    for less in [1, work / 2, work - 1000] {
        assert_eq!(with(work - less), Err(Error::WorkLimit), "{less}");
    }
}

#[test]
fn colours_are_those_of_the_first() {
    let nclx =
        |primaries: u8| ("colr", [&b"nclx\0"[..], &[primaries], b"\0\x0D\0\x06\x80"].concat());
    let icc = |name: &str| ("colr", [b"prof", name.as_bytes()].concat());
    let with = |said: &[(&'static str, Vec<u8>)]| {
        let mut own = plain(3, (64, 64), "-p chroma=444");
        own.said.extend(said.iter().cloned());
        own
    };
    let top = iovl([0, 0, 0, 0xFFFF], (64, 64), &[(2, (0, 0)), (3, (0, 0))]);
    for (first, second, wanted, left_out) in [
        (with(&[nclx(12)]), with(&[nclx(12)]), None, false),
        (with(&[nclx(12)]), with(&[nclx(1)]), None, true),
        (with(&[icc("one")]), with(&[icc("one")]), Some("one"), false),
        (with(&[icc("one")]), with(&[icc("two")]), Some("one"), true),
        (with(&[icc("one")]), with(&[]), Some("one"), true),
    ] {
        let primaries = if wanted.is_some() { None } else { Some(12) };
        let data = file(&[top.clone(), first, second], 1);
        assert_eq!(stored(&data).missing.left_out, left_out);
        assert!(!stored(&data).missing.damaged);
        assert_eq!(profile(&data, Limits::default()).unwrap(), wanted.map(str::as_bytes));
        if let Some(primaries) = primaries {
            assert_eq!(probe(&data, Limits::default()).unwrap().colours.primaries, primaries);
        }
        // With a profile, what is shown is what is stored.
        let shown = decode(&data, Limits::default()).unwrap();
        assert_eq!(shown == stored(&data), wanted.is_some());
    }
    // What is said of the picture itself counts for more.
    let own = Item { said: vec![nclx(9)], ..iden(2, Vec::new()) };
    let data = file(&[own, with(&[nclx(12)])], 1);
    assert_eq!(probe(&data, Limits::default()).unwrap().colours.primaries, 9);
    let own = Item { said: vec![icc("own")], ..iden(2, Vec::new()) };
    let data = file(&[own, with(&[icc("one")])], 1);
    assert_eq!(profile(&data, Limits::default()), Ok(Some(&b"own"[..])));
}

#[test]
fn layers_changed_anywhere_are_still_a_picture_or_none() {
    let limits = Limits { max_pixels: 1 << 14, ..Limits::default() };
    let first = plain(3, (72, 64), "-p chroma=420");
    let top = iovl([9, 9, 9, 0x8000], (80, 70), &[(2, (-3, 2)), (3, (9, 9))]);
    let data = file(&[top, iden(3, vec![("irot", vec![1])]), first], 1);
    assert!(stored(&data).missing.is_nothing());
    for at in 0..data.len().min(900) {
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
