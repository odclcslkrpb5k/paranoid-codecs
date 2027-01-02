//! Fonts made to cost more than they pay: small files that once took seconds, or a hundred megabytes, or gave numbers that are none. They were
//! found by a review for Mainsheet on 2027-01-01, whose cases these follow. All is measured in fuel and results, and none by a clock.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::disallowed_methods,
    reason = "a test: fonts built here, where a failure is a test failure"
)]

mod made;

use made::{table, with, words};
use paranoid_font::{Char, Error, Face, Fuel, Glyph, Shaping, cff};

/// Axes of the fonts here: as many as one may have.
const AXES: u16 = 64;
/// The farthest a glyph goes, as the crate has it.
const FARTHEST: i32 = 1 << 21;

fn longs(all: &[u32]) -> Vec<u8> {
    all.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// An INDEX of CFF.
fn index(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = words(&[objects.len() as u16]);
    if objects.is_empty() {
        return out;
    }
    out.push(4);
    let mut at = 1u32;
    out.extend(longs(&[at]));
    for object in objects {
        at += object.len() as u32;
        out.extend(longs(&[at]));
    }
    out.extend(objects.concat());
    out
}

/// A number of a DICT, in five bytes.
fn number(v: usize) -> Vec<u8> {
    [&[29][..], &(v as u32).to_be_bytes()].concat()
}

/// A font of one glyph and so many font DICTs, all with the same Private DICT, which `after` follows.
fn shared(count: usize, private: &[u8], after: &[u8]) -> Vec<u8> {
    let build = |[glyphs, all, which, own]: [usize; 4]| {
        let top = [&[139, 139, 139, 12, 30][..], &number(glyphs), &[17], &number(all), &[12, 36]];
        let top = [&top.concat()[..], &number(which), &[12, 37]].concat();
        let mut out = vec![1, 0, 4, 4];
        for part in [index(&[b"T".to_vec()]), index(&[top]), index(&[]), index(&[])] {
            out.extend(part);
        }
        let glyphs = out.len();
        out.extend(index(&[vec![14]]));
        let which = out.len();
        out.extend([0, 0]);
        let all = out.len();
        let one = [number(private.len()), number(own), vec![18]].concat();
        out.extend(index(&vec![one; count]));
        let own = out.len();
        out.extend([private, after].concat());
        (out, [glyphs, all, which, own])
    };
    build(build([0; 4]).1).0
}

/// A font of one glyph drawn so.
fn drawn(glyph: &[u8]) -> Vec<u8> {
    let build = |at: usize| {
        let top = [number(at), vec![17]].concat();
        let mut out = vec![1, 0, 4, 4];
        for part in [index(&[b"T".to_vec()]), index(&[top]), index(&[]), index(&[])] {
            out.extend(part);
        }
        (out.len(), [out, index(&[glyph.to_vec()])].concat())
    };
    build(build(0).0).1
}

fn axes() -> Vec<u8> {
    let mut out = words(&[1, 0, 16, 2, AXES, 20, 0, 0]);
    for _ in 0..AXES {
        out.extend([&b"wght"[..], &longs(&[0, 0, 0x1_0000, 0])].concat());
    }
    out
}

/// A store of one row of `count` numbers, each of the same region of all axes.
fn store(count: u16, value: i32) -> Vec<u8> {
    let regions = [words(&[AXES, 1]), words(&[0, 0x4000, 0x4000]).repeat(AXES.into())].concat();
    let mut row = words(&[1, 0x8000 | count, count]);
    row.extend(vec![0; 2 * usize::from(count)]);
    row.extend(value.to_be_bytes().repeat(count.into()));
    let to_row = 12 + regions.len() as u32;
    [words(&[1]), longs(&[12]), words(&[1]), longs(&[to_row]), regions, row].concat()
}

/// Widths by such a store, for every glyph the same row.
fn widths(count: u16, value: i32) -> Vec<u8> {
    [longs(&[0x1_0000, 28, 20, 0, 0]), vec![0, 0, 0, 1, 0, 0, 0, 0], store(count, value)].concat()
}

/// A table with one feature, which asks for `uses` lookups: all the same one, or each its own.
fn layout(tag: [u8; 4], uses: u16, kind: u16, parts: &[Vec<u8>]) -> Vec<u8> {
    let scripts = [words(&[1]), b"DFLT".to_vec(), words(&[8, 4, 0, 0, 0xFFFF, 1, 0])].concat();
    let features = [words(&[1]), tag.to_vec(), words(&[8, 0, uses])].concat();
    let features = [features, words(&(0..uses).collect::<Vec<_>>())].concat();
    let mut lookup = words(&[kind, 0, parts.len() as u16]);
    let mut at = 6 + 2 * parts.len() as u16;
    for part in parts {
        lookup.extend(words(&[at]));
        at += part.len() as u16;
    }
    let lookups = [words(&[uses]), words(&vec![2 + 2 * uses; uses.into()]), lookup].concat();
    let at = 10 + scripts.len() as u16;
    let head = words(&[1, 0, 10, at, at + features.len() as u16]);
    [head, scripts, features, lookups, parts.concat()].concat()
}

/// Every glyph is covered.
fn all() -> Vec<u8> {
    words(&[2, 1, 0, 0xFFFF, 0])
}

/// A lookup that moves each glyph in four ways, all by one row of `GDEF`'s store.
fn moved() -> Vec<u8> {
    [words(&[1, 20, 0xF0, 14, 14, 14, 14, 0, 0, 0x8000]), all()].concat()
}

fn classes(store: Vec<u8>) -> Vec<u8> {
    [words(&[1, 3, 0, 0, 0, 0, 0]), longs(&[18]), store].concat()
}

/// Sets so many letters in a font that stands nearly at the end of its axes: what comes of it, and the fuel used.
fn set(font: &[u8], count: usize, fuel: u64) -> (Result<Vec<Glyph>, Error>, u64) {
    let mut face = Face::parse(font, 0).unwrap();
    face.set(&[(*b"wght", 0.999)]).unwrap();
    let text: Vec<Char> =
        (0..count).map(|cluster| Char { c: '\u{E002}', cluster, apart: false }).collect();
    let how = Shaping {
        script: *b"latn",
        backward: false,
        ligatures: true,
        kerning: true,
        small_capitals: false,
        vertical: false,
    };
    let mut left = Fuel::new(fuel);
    let own = face.shape(&text, how, &mut left);
    (own, fuel - left.remaining())
}

#[test]
fn font_dicts_that_share_one_private_dict() {
    // A number without end, which nothing stands for: refused at once, and the DICT is then none.
    let endless = [&[30][..], &[0xDD; 3000], &[0xFF, 20]].concat();
    assert!(cff::Font::parse(shared(256, &endless, &[])).is_ok());
    // The same number where the font needs it.
    let (good, bad) = ([30, 0x1F, 0, 14], [30, 0x1D, 0xFF, 0]);
    let top = |own: &[u8]| {
        let data = shared(1, &[], &[]);
        // (Its name is put out of the way: the first number of the top DICT is now the one tried.)
        let at = data.windows(5).position(|own| own == [139, 139, 139, 12, 30]).unwrap();
        let mut data = data;
        data[at..at + 3].copy_from_slice(&own[..3]);
        cff::Font::parse(data).map(|_| ())
    };
    assert_eq!((top(&good), top(&bad)), (Ok(()), Err(Error::Malformed)));
    // And one that is only long, read for each: a mebibyte in all is the most.
    let long = [139, 20].repeat(100);
    let long = [long, vec![139; 40], vec![20]].concat();
    assert!(cff::Font::parse(shared(256, &long, &[])).is_ok());
    let long = vec![20; 1 + (1 << 20) / 256];
    assert!(cff::Font::parse(shared(255, &long, &[])).is_ok());
    assert!(matches!(cff::Font::parse(shared(256, &long, &[])), Err(Error::Malformed)));
}

/// 256 copies of this list were 134 MB, of a file of 68 KB.
#[test]
fn font_dicts_that_share_one_list_of_subroutines() {
    let private = [number(6), vec![19]].concat();
    let list = [vec![0xFF, 0xFF, 1], vec![1; 65_536]].concat();
    assert!(cff::Font::parse(shared(4, &private, &list)).is_ok());
    assert!(matches!(cff::Font::parse(shared(5, &private, &list)), Err(Error::Malformed)));
}

#[test]
fn points_that_are_nowhere() {
    let large = [255, 0x7F, 0xFF, 0, 0];
    // Multiplied with itself, again and again; and then one of them taken from itself.
    let grown = |times: usize| [&large[..], &[12, 27, 12, 24].repeat(times)].concat();
    let outline = |glyph: &[u8]| {
        let font = drawn(glyph);
        cff::Font::parse(&font[..]).unwrap().outline(0, &mut Fuel::new(1000)).map(|_| ())
    };
    assert_eq!(outline(&[&grown(0)[..], &[12, 27, 21, 14]].concat()), Ok(()));
    assert_eq!(outline(&[&grown(1)[..], &[12, 27, 21, 14]].concat()), Ok(()), "2^30");
    for times in [2, 12] {
        let glyph = [&grown(times)[..], &[12, 27, 21, 14]].concat();
        assert_eq!(outline(&glyph), Err(Error::Malformed), "{times}");
    }
    // Far to one side only, across or up.
    let sides =
        [[&grown(12)[..], &[139, 21, 14]].concat(), [&[139][..], &grown(12), &[21, 14]].concat()];
    assert_eq!(sides.map(|glyph| outline(&glyph)), [Err(Error::Malformed); 2]);
    let none = [grown(12), vec![12, 27, 12, 11, 139, 21, 14]].concat();
    assert_eq!(outline(&none), Err(Error::Malformed), "no number");
}

/// A row of 65,535 numbers by 64 axes took 31 ms, for each glyph, and no fuel.
#[test]
fn widths_by_a_long_row() {
    let font = |count| with(&[(b"fvar", axes()), (b"HVAR", widths(count, 7))]);
    let (short, long) = (font(2), font(0x7FFF));
    // One unit for the row, and 17 for each of its two regions.
    let (own, used) = set(&short, 100, 1 << 20);
    let plain = set(&with(&[(b"fvar", axes())]), 100, 1 << 20);
    assert_eq!(used - plain.1, 100 * (1 + 2 * 17));
    let (own, plain) = (own.unwrap(), plain.0.unwrap());
    assert!(own.iter().zip(&plain).all(|(own, plain)| own.advance > plain.advance));
    // What asks for more than a font needs has the width without axes, and has paid for the trying.
    let (own, used) = set(&long, 100, 1 << 20);
    assert!(own.unwrap() == plain && used > 100 * 4000, "{used}");
    assert_eq!(set(&long, 100, 1 << 16), (Err(Error::Exhausted), 1 << 16));
}

/// 50 lookups of four such rows each took 5.6 seconds for one letter.
#[test]
fn places_by_a_long_row() {
    let font = |count| {
        let places = layout(*b"kern", 50, 1, &[moved()]);
        with(&[(b"fvar", axes()), (b"GPOS", places), (b"GDEF", classes(store(count, 1)))])
    };
    let (own, used) = set(&font(2), 1, 1 << 16);
    assert!(own.unwrap()[0].offset.0 > 0 && used > 50 * 4 * 35, "{used}");
    assert_eq!(set(&font(0x7FFF), 1, 1 << 20), (Err(Error::Exhausted), 1 << 20));
}

/// Widths by a glyph's own points: as many as it says it has were made room for, unpaid.
#[test]
fn widths_by_many_points() {
    let font = |points: u16| {
        let glyph = [words(&[1, 0, 0, 0, 0, points - 1, 0]), vec![0; 2]].concat();
        let long = glyph.len() as u32;
        // One form, which is at the other end of the axes: none of its numbers are wanted, and nothing else is paid.
        let form = [words(&[1, 136, 0, 0x8000]), words(&[0xC000; AXES as usize])].concat();
        let head =
            [words(&[1, 0, AXES, 0]), longs(&[36]), words(&[3, 1]), longs(&[36, 0, 0, 0, 136])];
        with(&[
            (b"fvar", axes()),
            (b"glyf", glyph),
            (b"loca", longs(&[0, 0, 0, long])),
            (b"maxp", [&[0, 0, 0x50, 0][..], &[0, 3]].concat()),
            (b"head", table(54, &[(18, 1000), (50, 1)])),
            (b"gvar", [head.concat(), form].concat()),
        ])
    };
    let used = |points| set(&font(points), 100, 1 << 20).1;
    let (few, many) = (used(10), used(4000));
    assert!(many - few >= 100 * 3990, "{few} {many}");
}

/// Numbers that were cut off at 2,147,483,647, so that any two of them together were too much.
#[test]
fn places_far_away() {
    let places = layout(*b"kern", 3, 1, &[moved()]);
    let font = |value| {
        with(&[
            (b"fvar", axes()),
            (b"GPOS", places.clone()),
            (b"GDEF", classes(store(1, value))),
            (b"HVAR", widths(1, value)),
        ])
    };
    for (value, far) in [(i32::MAX, FARTHEST), (i32::MIN, -FARTHEST)] {
        for own in set(&font(value), 2, 1 << 20).0.unwrap() {
            assert_eq!((own.advance, own.offset), (far, (far, far)));
        }
    }
}

/// A lookup that begins with what goes forward, and then has a part that only goes backward: it stood still at the first glyph until all
/// fuel was gone.
#[test]
fn a_part_that_goes_the_other_way() {
    let part = |kind: u16, own: Vec<u8>| [words(&[1, kind]), longs(&[8]), own].concat();
    let other = part(1, words(&[9, 0, 0]));
    let same = part(8, [words(&[1, 12, 0, 0, 1, 2]), words(&[2, 1, 2, 2, 0])].concat());
    let changed = part(8, [words(&[1, 12, 0, 0, 1, 5]), words(&[2, 1, 2, 2, 0])].concat());
    let run = |parts: &[Vec<u8>]| {
        let font = with(&[(b"fvar", axes()), (b"GSUB", layout(*b"ccmp", 1, 7, parts))]);
        let (own, used) = set(&font, 500, 1 << 20);
        assert!(used < 1 << 15, "{used}");
        own.unwrap()[0].id
    };
    assert_eq!(run(&[other, same.clone()]), 2);
    assert_eq!((run(&[same]), run(&[changed])), (2, 5));
}
