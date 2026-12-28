//! Fonts that fontTools packed (tests/data/make.py), and files made by hand for all that is refused.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "tests: a failure is a panic"
)]

use paranoid_woff::{Error, Limits, is_packed, unpack};
use proptest::prelude::*;

const PLAIN: &[u8] = include_bytes!("data/plain.ttf.bin");
const PACKED: &[u8] = include_bytes!("data/packed.woff.bin");
const PACKED2: &[u8] = include_bytes!("data/packed.woff2.bin");
const METRICS: &[u8] = include_bytes!("data/metrics.woff2.bin");
const UNCHANGED: &[u8] = include_bytes!("data/unchanged.woff2.bin");
/// More than any font here needs.
const LIMITS: Limits = Limits { max_bytes: 1 << 20, max_work: 100_000_000 };

fn open(data: &[u8]) -> Result<Vec<u8>, Error> {
    unpack(data, LIMITS, &mut 0)
}

fn u16_at(data: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([data[at], data[at + 1]]))
}

fn i16_at(data: &[u8], at: usize) -> i16 {
    i16::from_be_bytes([data[at], data[at + 1]])
}

fn u32_at(data: &[u8], at: usize) -> usize {
    (u16_at(data, at) << 16) | u16_at(data, at + 2)
}

/// The names of a font's tables with what is in them, in the directory's order, which must be the alphabet's.
fn tables(font: &[u8]) -> Vec<(String, &[u8])> {
    let entry = |i: usize| {
        let at = 12 + 16 * i;
        let from = u32_at(font, at + 8);
        assert_eq!(from % 4, 0, "a table begins at a multiple of four");
        let name = String::from_utf8(font[at..at + 4].to_vec()).unwrap();
        (name, &font[from..from + u32_at(font, at + 12)])
    };
    let all: Vec<_> = (0..u16_at(font, 4)).map(entry).collect();
    assert!(all.is_sorted_by(|a, b| a.0 < b.0), "the directory is in order");
    all
}

fn table<'f>(font: &'f [u8], name: &str) -> &'f [u8] {
    tables(font).into_iter().find(|table| table.0 == name).unwrap().1
}

/// An outline: its number of contours and its box; then where contours end, instructions, and points with whether they are on
/// the curve; or the rest as it stands, if it is made of others. And whether its contours lie on each other.
type Outline = (i16, Vec<i16>, Vec<usize>, Vec<u8>, Vec<(i32, i32, bool)>, bool);

fn outline(data: &[u8]) -> Option<Outline> {
    if data.is_empty() {
        return None;
    }
    let contours = i16_at(data, 0);
    let bounds = (0..4).map(|i| i16_at(data, 2 + 2 * i)).collect();
    let Ok(count) = usize::try_from(contours) else {
        return Some((contours, bounds, vec![], data[10..].to_vec(), vec![], false));
    };
    let ends: Vec<usize> = (0..count).map(|i| u16_at(data, 10 + 2 * i)).collect();
    let mut at = 10 + 2 * count;
    let instructions = data[at + 2..at + 2 + u16_at(data, at)].to_vec();
    at += 2 + instructions.len();
    let mut flags = vec![];
    while flags.len() <= ends[count - 1] {
        let flag = data[at];
        let times = if flag & 8 == 0 { 0 } else { data[at + 1] };
        at += if flag & 8 == 0 { 1 } else { 2 };
        flags.extend(std::iter::repeat_n(flag, usize::from(times) + 1));
    }
    let mut steps = |short: u8, same: u8| {
        let mut place = 0i32;
        let mut one = |flag: &u8| {
            if flag & short != 0 {
                let step = i32::from(data[at]);
                at += 1;
                place += if flag & same == 0 { -step } else { step };
            } else if flag & same == 0 {
                place += i32::from(i16_at(data, at));
                at += 2;
            }
            place
        };
        flags.iter().map(&mut one).collect::<Vec<_>>()
    };
    let (across, down) = (steps(2, 16), steps(4, 32));
    let points = across.iter().zip(&down).zip(&flags).map(|((x, y), flag)| (*x, *y, flag & 1 != 0));
    Some((contours, bounds, ends, instructions, points.collect(), flags[0] & 64 != 0))
}

fn outlines(font: &[u8]) -> Vec<Option<Outline>> {
    let (glyf, loca) = (table(font, "glyf"), table(font, "loca"));
    let is_long = u16_at(table(font, "head"), 50) == 1;
    let count = u16_at(table(font, "maxp"), 4);
    assert_eq!(loca.len(), (count + 1) * if is_long { 4 } else { 2 });
    let place = |i: usize| if is_long { u32_at(loca, 4 * i) } else { 2 * u16_at(loca, 2 * i) };
    (0..count).map(|i| outline(&glyf[place(i)..place(i + 1)])).collect()
}

fn sum(bytes: &[u8]) -> u32 {
    let four = |four: &[u8]| u32::try_from(u32_at(&[four, &[0; 3]].concat(), 0)).unwrap();
    bytes.chunks(4).fold(0, |sum, bytes| sum.wrapping_add(four(bytes)))
}

#[test]
fn fonts_come_back_as_they_were() {
    let shapes = outlines(PLAIN);
    assert!(shapes.iter().any(|one| one.as_ref().is_some_and(|one| one.5)));
    for (name, packed) in
        [("woff", PACKED), ("woff2", PACKED2), ("metrics", METRICS), ("unchanged", UNCHANGED)]
    {
        assert!(is_packed(packed) && !is_packed(PLAIN));
        let font = open(packed).unwrap();
        assert_eq!(font[..4], PLAIN[..4]);
        for ((name, ours), (other, theirs)) in tables(&font).into_iter().zip(tables(PLAIN)) {
            assert_eq!(name, other);
            match name.as_str() {
                "glyf" | "loca" => {}
                // But for the sum of all, and a flag that says it was packed.
                "head" => assert_eq!((&ours[..8], &ours[18..50]), (&theirs[..8], &theirs[18..50])),
                _ => assert_eq!(ours, theirs, "{name}"),
            }
        }
        assert_eq!(outlines(&font), shapes, "{name}");
        // The sums are right: each table's, and that of the whole.
        assert_eq!(sum(&font), 0xB1B0_AFBA, "{name}");
        for i in 0..u16_at(&font, 4) {
            let at = 12 + 16 * i;
            if &font[at..at + 4] != b"head" {
                let from = u32_at(&font, at + 8);
                let table = &font[from..from + u32_at(&font, at + 12)];
                assert_eq!(usize::try_from(sum(table)).unwrap(), u32_at(&font, at + 4));
            }
        }
    }
}

#[test]
fn a_font_that_ends_early_is_none() {
    for packed in [PACKED, PACKED2, METRICS] {
        for length in 0..packed.len() {
            assert!(open(&packed[..length]).is_err(), "{length}");
        }
        // What stands behind it is none of it.
        assert_eq!(open(&[packed, b"more"].concat()), open(packed));
    }
    assert_eq!(open(PLAIN), Err(Error::NotWoff));
}

#[test]
fn limits_hold_to_the_byte() {
    for packed in [PACKED, PACKED2, METRICS] {
        let mut work = 0;
        let font = unpack(packed, LIMITS, &mut work).unwrap();
        let limits = |max_bytes: usize, max_work: u64| Limits { max_bytes, max_work };
        assert_eq!(unpack(packed, limits(font.len(), work), &mut 0).as_ref(), Ok(&font));
        assert_eq!(unpack(packed, limits(font.len() - 1, work), &mut 0), Err(Error::TooLarge));
        assert_eq!(unpack(packed, limits(font.len(), work - 1), &mut 0), Err(Error::WorkLimit));
        // Something for each byte that is read, and that is written.
        assert!(work > u64::try_from(font.len() + packed.len()).unwrap(), "{work}");
    }
}

/// Bytes as a Brotli stream that packs nothing: pieces of up to 65,536 bytes as they are.
fn brotli(data: &[u8]) -> Vec<u8> {
    // A window of 16 bits is one bit, 0. Before each piece: not the last, a length of 16 bits, not packed.
    let mut out = vec![];
    let (mut bits, mut count) = (0u32, 1);
    for piece in data.chunks(65_536) {
        bits |= (u32::try_from(piece.len() - 1).unwrap() << 3 | 1 << 19) << count;
        out.extend(&bits.to_le_bytes()[..(count + 20usize).div_ceil(8)]);
        out.extend(piece);
        (bits, count) = (0, 0);
    }
    // The last, and empty.
    out.push(u8::try_from(bits | 3 << count).unwrap());
    out
}

fn base128(number: usize) -> Vec<u8> {
    let groups = (0..5).rev().map(|i| u8::try_from(number >> (7 * i) & 127).unwrap());
    let mut groups: Vec<u8> = groups.skip_while(|group| *group == 0).collect();
    let last = groups.pop().unwrap_or(0);
    groups.iter().map(|group| group | 128).chain([last]).collect()
}

/// A table of a WOFF2: its name, how it was changed, how long it was (if it was), and its bytes in the stream.
type Table<'t> = (&'t [u8; 4], u8, Option<usize>, &'t [u8]);

fn woff2(tables: &[Table<'_>]) -> Vec<u8> {
    let (mut directory, mut stream) = (vec![], vec![]);
    for (tag, how, plain, data) in tables {
        directory.push(63 | how << 6);
        directory.extend(*tag);
        directory.extend(base128(plain.unwrap_or(data.len())));
        if plain.is_some() {
            directory.extend(base128(data.len()));
        }
        stream.extend(*data);
    }
    let packed = brotli(&stream);
    let mut out = b"wOF2\0\x01\0\0\0\0\0\0".to_vec();
    out.extend(u16::try_from(tables.len()).unwrap().to_be_bytes());
    out.extend([0; 6]);
    out.extend(u32::try_from(packed.len()).unwrap().to_be_bytes());
    out.extend([0; 24]);
    [out, directory, packed].concat()
}

/// Outlines taken apart: their number, and the parts in their order.
fn apart(count: u16, is_long: u16, options: u16, parts: [&[u8]; 7], rest: &[u8]) -> Vec<u8> {
    let mut out = [0, options, count, is_long].map(u16::to_be_bytes).concat();
    for part in parts {
        out.extend(u32::try_from(part.len()).unwrap().to_be_bytes());
    }
    out.extend(parts.concat());
    out.extend(rest);
    out
}

const HEAD: [u8; 54] = [0; 54];

/// A font of these outlines alone.
fn font_of(count: u16, is_long: u16, glyf: &[u8]) -> Result<Vec<u8>, Error> {
    let places = (usize::from(count) + 1) * if is_long == 1 { 4 } else { 2 };
    let maxp = [&[0, 1, 0, 0][..], &count.to_be_bytes()].concat();
    open(&woff2(&[
        (b"glyf", 0, Some(1), glyf),
        (b"loca", 0, Some(places), b""),
        (b"head", 0, None, &HEAD),
        (b"maxp", 0, None, &maxp),
    ]))
}

#[test]
fn a_step_of_every_kind_is_right() {
    // The table of §5.2, by its columns: for each kind of flag how many bits, what is added, and which way.
    let sign = |bit: bool| if bit { 1 } else { -1 };
    let mut kinds: Vec<(u32, u32, i32, i32, i32, i32)> = vec![];
    for flag in 0..128i32 {
        let (x_sign, y_sign) = (sign(flag & 1 != 0), sign(flag & 2 != 0));
        kinds.push(match flag {
            0..10 => (0, 8, 0, flag / 2 * 256, 0, x_sign),
            10..20 => (8, 0, (flag - 10) / 2 * 256, 0, x_sign, 0),
            20..84 => {
                (4, 4, 1 + (flag - 20) / 16 * 16, 1 + (flag - 20) / 4 % 4 * 16, x_sign, y_sign)
            }
            84..120 => {
                (8, 8, 1 + (flag - 84) / 12 * 256, 1 + (flag - 84) / 4 % 3 * 256, x_sign, y_sign)
            }
            120..124 => (12, 12, 0, 0, x_sign, y_sign),
            _ => (16, 16, 0, 0, x_sign, y_sign),
        });
    }
    for (flag, (x_bits, y_bits, x_more, y_more, x_sign, y_sign)) in (0u8..).zip(kinds) {
        for (x, y) in [(0i32, 1i32), (5, 9), (0xABCD, 0x7654)] {
            let (x, y) = (x & ((1 << x_bits) - 1) & 0x7FFF, y & ((1 << y_bits) - 1));
            let bits = x_bits + y_bits;
            let packed =
                (u32::try_from(x).unwrap() << y_bits | u32::try_from(y).unwrap()).to_be_bytes();
            // One point on the curve and one that is not, back where the first step began.
            let mut points = packed[4 - usize::try_from(bits / 8).unwrap()..].to_vec();
            points.extend([0, 0]);
            let glyf =
                apart(1, 0, 0, [&[0, 1], &[2], &[flag, 0x81], &points, &[], &[0; 4], &[]], &[]);
            let font = font_of(1, 0, &glyf).unwrap();
            let (x, y) = ((x + x_more) * x_sign, (y + y_more) * y_sign);
            let shape = outlines(&font).remove(0).unwrap();
            assert_eq!(shape.4, [(x, y, true), (x, y, false)], "{flag}");
            assert_eq!(shape.1.iter().copied().map(i32::from).collect::<Vec<_>>(), [x, y, x, y]);
        }
    }
}

#[test]
fn places_get_four_bytes_if_two_are_not_enough() {
    // 40,000 points in all, far enough from each other for four bytes each: 200,000 bytes with two bytes a place.
    let count = 10u16;
    let points: Vec<u8> = (0..4_000u16)
        .flat_map(|i| if i % 2 == 0 { [1, 0, 1, 0] } else { [1, 1, 1, 1] })
        .chain([0])
        .collect();
    // Two ways there and back, so that no flag is as the one before.
    let flags: Vec<u8> = (0..4_000).map(|i| if i % 2 == 0 { 127 } else { 124 + 128 }).collect();
    let counts = [253, 0x0F, 0xA0];
    let n = usize::from(count);
    let glyf = apart(
        count,
        0,
        0,
        [
            &[0, 1].repeat(n),
            &counts.repeat(n),
            &flags.repeat(n),
            &points.repeat(n),
            &[],
            &[0; 4],
            &[],
        ],
        &[],
    );
    let font = font_of(count, 0, &glyf).unwrap();
    assert_eq!(u16_at(table(&font, "head"), 50), 1, "`head` says so");
    let shapes = outlines(&font);
    assert!(shapes.len() == n && shapes.iter().all(|one| *one == shapes[0]));
    assert_eq!(shapes[0].as_ref().unwrap().4.len(), 4_000);
}

#[test]
fn outlines_that_cannot_be_are_refused() {
    let one = |parts: [&[u8]; 7]| font_of(1, 0, &apart(1, 0, 0, parts, &[]));
    let good: [&[u8]; 7] = [&[0, 1], &[1], &[1], &[5, 0], &[], &[0; 4], &[]];
    assert!(one(good).is_ok());
    let with = |at: usize, part: &'static [u8]| {
        let mut parts = good;
        parts[at] = part;
        one(parts)
    };
    let wrong = |found: Result<Vec<u8>, Error>| matches!(found, Err(Error::Wrong(_)));
    // Each part too short; and boxes, contours and points that cannot be.
    for (at, part) in
        [(0, &[0][..]), (1, &[]), (2, &[]), (3, &[5]), (5, &[0; 3]), (5, &[0x80, 0, 0, 0])]
    {
        assert_eq!(with(at, part), Err(Error::Cut), "{at}");
    }
    assert!(wrong(with(0, &[0xFF, 0xFF])), "made of others, and no box");
    assert!(wrong(with(0, &[0x80, 0])), "less than no contours");
    assert!(wrong(with(1, &[0])), "a contour of nothing");
    let boxed = [&[0x80, 0, 0, 0][..], &[0; 8]].concat();
    assert!(wrong(one([&[0, 0], &[], &[], &[], &[], &boxed, &[]])), "a box around nothing");
    // Made of others: scaled in two ways; and one that goes on without end.
    let composite = |part: &[u8]| one([&[0xFF, 0xFF], &[], &[], &[], part, &boxed, &[]]);
    assert!(composite(&[0, 0, 0, 0, 0, 0]).is_ok());
    assert!(wrong(composite(&[0, 0x48, 0, 0, 0, 0, 0, 0, 0, 0])));
    assert_eq!(composite(&[0, 0x20, 0, 0, 0, 0]), Err(Error::Cut));
    // A second step of 32,767 leaves what two bytes can say.
    let far = [
        &[0, 1][..],
        &[2],
        &[125, 125],
        &[0x7F, 0xFF, 0, 0, 0x7F, 0xFF, 0, 0, 0],
        &[],
        &[0; 4],
        &[],
    ];
    assert!(wrong(one(far)));
    // More points than an outline can have.
    let many = [&[0, 2][..], &[253, 0xFF, 0xFF, 1], &[], &[], &[], &[0; 4], &[]];
    assert!(wrong(one(many)));
    assert!(wrong(font_of(1, 2, &apart(1, 2, 0, good, &[]))), "places of three bytes");
    assert_eq!(font_of(1, 0, &apart(1, 0, 1, good, &[])), Err(Error::Cut), "overlaps are promised");
}

#[test]
fn tables_that_do_not_fit_together_are_refused() {
    let glyf = apart(1, 0, 0, [&[0, 1], &[1], &[1], &[5, 0], &[], &[0; 4], &[]], &[]);
    let (outlines, places): (Table<'_>, Table<'_>) =
        ((b"glyf", 0, Some(1), &glyf), (b"loca", 0, Some(4), b""));
    let (head, hhea): (Table<'_>, Table<'_>) =
        ((b"head", 0, None, &HEAD), (b"hhea", 0, None, &[1; 36]));
    let refused = |tables: &[Table<'_>]| matches!(open(&woff2(tables)), Err(Error::Wrong(_)));
    assert!(open(&woff2(&[outlines, places, head])).is_ok());
    assert!(refused(&[outlines, head]), "no places");
    assert!(refused(&[places, outlines, head]), "places before outlines");
    assert!(refused(&[outlines, places]), "no head to say how places are written");
    assert!(refused(&[outlines, (b"loca", 0, Some(6), b""), head]), "places for two");
    assert!(refused(&[outlines, (b"loca", 0, Some(4), b"x"), head]), "places and bytes");
    assert!(refused(&[outlines, (b"loca", 3, None, b"abcd"), head]), "places as they were");
    assert!(refused(&[outlines, outlines, places, head]), "outlines twice");
    assert!(refused(&[head, head]), "a table twice");
    assert!(
        refused(&[(b"glyf", 1, None, b"")]) && refused(&[(b"head", 1, Some(1), b"")]),
        "nobody knows how"
    );
    assert!(refused(&[]), "no tables");
    // Metrics that go by outlines: with none, with more widths than letters, with flags nobody knows.
    let widths = [&[3][..], &[0; 600]].concat();
    assert!(refused(&[(b"hmtx", 1, Some(4), &widths), hhea, head]));
    assert!(refused(&[outlines, places, head, hhea, (b"hmtx", 1, Some(4), &widths)]));
    for flags in [0, 4, 7] {
        assert!(
            refused(&[outlines, places, head, hhea, (b"hmtx", 1, Some(4), &[flags, 0, 0])]),
            "{flags}"
        );
    }
    let mut one_width = [0; 36];
    one_width[35] = 1;
    let hhea: Table<'_> = (b"hhea", 0, None, &one_width);
    let font =
        open(&woff2(&[(b"hmtx", 1, Some(4), &[3, 1, 2]), outlines, places, head, hhea])).unwrap();
    assert_eq!(table(&font, "hmtx"), [1, 2, 0, 0], "they may stand before all that they go by");
}

#[test]
fn lengths_that_lie_are_refused() {
    // Of the stream: a byte more, and a byte less than the tables have.
    let good = woff2(&[(b"abcd", 0, None, b"12345678")]);
    assert_eq!(table(&open(&good).unwrap(), "abcd"), b"12345678");
    let at = 48 + 5;
    for length in [7, 9, 0x80, 0x7F] {
        let mut font = good.clone();
        font[at] = length;
        assert!(open(&font).is_err(), "{length}");
    }
    // One that begins with nothing, and one of more than 32 bits.
    let mut font = good.clone();
    font.splice(at..=at, [0x80, 8]);
    assert!(matches!(open(&font), Err(Error::Wrong(_))));
    let mut font = good;
    font.splice(at..=at, [0xFF, 0xFF, 0xFF, 0xFF, 0x7F]);
    assert!(matches!(open(&font), Err(Error::Wrong(_))));
    // Collections.
    for start in [&b"wOF2ttcf"[..], b"wOFFttcf"] {
        assert_eq!(open(start), Err(Error::Collection));
    }
    // In a WOFF: a table outside the file, one that is larger than it says, and one that is smaller packed than it is not.
    let entry = 44;
    for (field, value) in [(4, 0xFFFF_FFF0u32), (8, 0xFFFF_FFF0), (12, 3), (12, 0xFFFF_FFF0)] {
        let mut font = PACKED.to_vec();
        font[entry + field..entry + field + 4].copy_from_slice(&value.to_be_bytes());
        assert!(open(&font).is_err(), "{field} {value}");
    }
}

#[test]
fn points_have_their_price() {
    let cost = |points: u8| {
        let n = usize::from(points);
        let flags = [1].repeat(n);
        let steps = [&[0].repeat(n)[..], &[0]].concat();
        let glyf = apart(1, 0, 0, [&[0, 1], &[points], &flags, &steps, &[], &[0; 4], &[]], &[]);
        let tables = [
            (b"glyf", 0, Some(1), &glyf[..]),
            (b"loca", 0, Some(4), b""),
            (b"head", 0, None, &HEAD),
        ];
        let mut work = 0;
        unpack(&woff2(&tables), LIMITS, &mut work).unwrap();
        work
    };
    assert!(cost(201) - cost(1) > 200 * 10, "{} {}", cost(1), cost(201));
}

#[test]
fn small_files_cannot_ask_for_much() {
    // A directory of 65,535 empty tables, and one that promises 4 GB.
    let mut font = b"wOFF\0\x01\0\0\0\0\0\0\xFF\xFF".to_vec();
    font.resize(44 + 20 * 65_535, 0);
    let length = u32::try_from(font.len()).unwrap();
    font[8..12].copy_from_slice(&length.to_be_bytes());
    let mut work = 0;
    let limits = Limits { max_bytes: 1 << 19, ..LIMITS };
    assert_eq!(unpack(&font, limits, &mut work), Err(Error::TooLarge));
    assert!(work < 1_000_000);
    let font = woff2(&[(b"abcd", 0, None, b"")]);
    let mut font = font[..53].to_vec();
    font.extend([0x8F, 0xFF, 0xFF, 0xFF, 0x7F, 3]);
    assert_eq!(open(&font), Err(Error::TooLarge));
}

proptest! {
    #[test]
    fn nothing_makes_it_panic_or_pass_its_limits(
        which in 0..4usize, changes in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..6),
        max_bytes in 0..8_000usize, max_work in 0..200_000u64,
    ) {
        let mut data = [PACKED, PACKED2, METRICS, UNCHANGED][which].to_vec();
        for (at, byte) in changes {
            let at = at.index(data.len());
            data[at] = byte;
        }
        if let Ok(font) = unpack(&data, Limits { max_bytes, max_work }, &mut 0) {
            prop_assert!(font.len() <= max_bytes);
        }
    }

    #[test]
    fn nothing_in_outlines_makes_it_panic(bytes in prop::collection::vec(any::<u8>(), 0..300), count in 0..40u16, cut in 0..8usize) {
        // The parts are as long as they are, so that most is read.
        let mut parts = [&bytes[..]; 7];
        let (few, rest) = bytes.split_at(bytes.len().min(8 * cut));
        parts[0] = few;
        parts[5] = rest;
        let _none = font_of(count, count % 2, &apart(count, count % 2, count % 3, parts, &bytes));
    }
}
