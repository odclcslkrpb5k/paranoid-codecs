//! What the decoder reads that libtiff does not write, what it keeps of damaged files, what it
//! refuses, and what it charges.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic_in_result_fn,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: built inputs, where a failure is a test failure"
)]

mod common;

use common::{Entry, Form, Spec, Values, file, pack, plain, read, samples, with, write};
use paranoid_tiff::{
    Colour, Error, Limits, Resolution, decode, decode_deep, decode_metered, exif, probe,
    probe_metered,
};
use proptest::prelude::*;

const LITTLE: Form = Form { little: true, big: false };
const FORMS: [Form; 4] = [
    LITTLE,
    Form { little: false, big: false },
    Form { little: true, big: true },
    Form { little: false, big: true },
];

fn pixels(data: &[u8]) -> Result<Vec<u8>, Error> {
    decode(data, Limits::default()).map(|image| {
        assert!(image.complete);
        image.raster.into_samples()
    })
}

fn one(fields: Vec<Entry>, chunks: &[&[u8]]) -> Vec<u8> {
    file(LITTLE, &[(fields, chunks.iter().map(|c| c.to_vec()).collect())], true)
}

fn short(v: u16) -> Values {
    Values::Short(vec![v])
}

#[test]
fn colours_of_sixteen_bits_are_divided_by_their_alpha() {
    // Of a page that counts white as 0, and of one whose colours are multiplied: half, all, more than all, and none.
    let store = |values: &[u16]| values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let deep = |data: &[u8]| {
        let image = decode_deep(data, Limits::default(), &mut 0).unwrap();
        image.deep.into_samples()
    };
    let own = one(plain(3, 1, &[16], 0), &[&store(&[0, 1, 0xFFFE])]);
    assert_eq!(deep(&own), [0xFFFF, 0xFFFE, 1]);
    let fields = with(plain(5, 1, &[16, 16], 1), 338, short(1));
    let own = one(fields, &[&store(&[100, 0x8000, 7, 0xFFFF, 9, 8, 5, 0, 5, 0xC000])]);
    assert_eq!(deep(&own), [200, 0x8000, 7, 0xFFFF, 0xFFFF, 8, 0, 0, 7, 0xC000]);
}

/// A field of a directory: what it is, its type, how many values, and these.
type Told = (u16, u16, u64, Vec<u8>);

/// The fields of the directory at a place of a file, and where the next directory is.
fn told(data: &[u8], form: Form, at: u64) -> (Vec<Told>, u64) {
    let number = |at: usize, size: usize| {
        let own = &data[at..at + size];
        let add = |all: u64, byte: &u8| all << 8 | u64::from(*byte);
        if form.little { own.iter().rev().fold(0, add) } else { own.iter().fold(0, add) }
    };
    let (word, head) = if form.big { (8, 8) } else { (4, 2) };
    let at = at as usize;
    let count = number(at, head) as usize;
    let size = 4 + 2 * word;
    let all = (0..count).map(|i| {
        let at = at + head + i * size;
        let (kind, values) = (number(at + 2, 2) as u16, number(at + 4, word));
        let len = values as usize * [1, 1, 2, 4, 8, 1, 1][usize::from(kind) - 1];
        let inside = at + 4 + word;
        let from = if len <= word { inside } else { number(inside, word) as usize };
        (number(at, 2) as u16, kind, values, data[from..from + len].to_vec())
    });
    (all.collect(), number(at + head + count * size, word))
}

/// Where the first directory is.
fn begin(data: &[u8], form: Form) -> u64 {
    let own: [u8; 4] = data[4..8].try_into().unwrap();
    match (form.big, form.little) {
        (false, true) => u32::from_le_bytes(own).into(),
        (false, false) => u32::from_be_bytes(own).into(),
        (true, true) => u64::from_le_bytes(data[8..16].try_into().unwrap()),
        (true, false) => u64::from_be_bytes(data[8..16].try_into().unwrap()),
    }
}

#[test]
fn exif_is_given_as_a_small_file_of_its_own() {
    for form in FORMS {
        let none = Vec::new;
        // A page with a maker and a time; its Exif with a note and a directory of other files; and GPS.
        let make = |to: [u64; 3]| {
            let link = |at: u64| Values::Long(vec![u32::try_from(at).unwrap()]);
            let page = with(plain(1, 1, &[8], 1), 274, short(6));
            let page = with(page, 271, Values::Bytes(b"a maker".to_vec()));
            let page = with(page, 282, Values::Rational(vec![(72, 1)]));
            let page = with(with(page, 34665, link(to[0])), 34853, link(to[1]));
            let remark = (37500, Values::Bytes(b"a long note of it".to_vec()));
            let exif = vec![(33434, Values::Rational(vec![(1, 50)])), remark, (40965, link(to[2]))];
            let gps = vec![(0, Values::Bytes(vec![2, 3, 0, 0]))];
            let other = vec![(1, Values::Bytes(b"R98\0".to_vec()))];
            let pages = [(page, vec![vec![9]]), (exif, none()), (gps, none()), (other, none())];
            file(form, &pages, false)
        };
        let first = make([0; 3]);
        let mut at = [begin(&first, form); 4];
        for i in 1..4 {
            at[i] = told(&first, form, at[i - 1]).1;
        }
        let data = make([at[1], at[2], at[3]]);
        let small = exif(&data, Limits::default()).unwrap().unwrap();
        // (It is never one of the large kind.)
        let own = Form { big: false, ..form };
        let place = |fields: &[Told], tag: u16| {
            let held: [u8; 4] =
                fields.iter().find(|f| f.0 == tag).unwrap().3[..].try_into().unwrap();
            u64::from(if own.little { u32::from_le_bytes(held) } else { u32::from_be_bytes(held) })
        };
        let (page, after) = told(&small, own, begin(&small, own));
        let tags: Vec<u16> = page.iter().map(|f| f.0).collect();
        assert_eq!((tags, after), (vec![271, 274, 282, 34665, 34853], 0), "{form:?}");
        assert_eq!((page[0].1, page[0].2, &page[0].3[..]), (7, 7, &b"a maker"[..]));
        let (inside, _) = told(&small, own, place(&page, 34665));
        // (The writer here says of every directory where its pixels are.)
        let wanted = told(&data, form, at[1]).0;
        assert_eq!(inside.len(), wanted.len());
        for (inside, wanted) in inside.iter().zip(&wanted) {
            assert!(inside == wanted || inside.0 == 40965, "{form:?}: {inside:?}");
        }
        for (found, at) in [(place(&page, 34853), at[2]), (place(&inside, 40965), at[3])] {
            assert_eq!(told(&small, own, found).0, told(&data, form, at).0, "{form:?}");
        }
        let little = Limits { max_work: 300, ..Limits::default() };
        assert_eq!(exif(&data, little), Err(Error::WorkLimit));
        // A directory that leads to itself is copied a few times at the most; one that is not there, not at all.
        let looped = make([at[0], at[0], at[0]]);
        assert!(exif(&looped, Limits::default()).unwrap().unwrap().len() < 4 * data.len());
        assert_eq!(exif(&make([1 << 30; 3]), Limits::default()), Ok(None));
        let twice = make([at[0], at[2], at[3]]);
        let (page, _) = {
            let small = exif(&twice, Limits::default()).unwrap().unwrap();
            let first = told(&small, own, begin(&small, own)).0;
            (told(&small, own, place(&first, 34665)).0, first)
        };
        // (There is a field of Exif in it that is known only in a page: it is copied as any other.)
        assert!(page.iter().any(|f| f.0 == 256));
    }
    let bare = one(with(plain(1, 1, &[8], 1), 271, Values::Bytes(b"a maker".to_vec())), &[&[1]]);
    assert_eq!(exif(&bare, Limits::default()), Ok(None));
}

#[test]
fn every_form_of_file_reads_the_same_with_its_metadata() {
    let grey = [1u8, 2, 3, 4, 5, 6];
    for form in FORMS {
        let fields = with(plain(3, 2, &[8], 1), 274, short(6));
        let fields = with(fields, 34675, Values::Bytes(b"a colour profile".to_vec()));
        let fields = with(fields, 700, Values::Bytes(b"<x/>".to_vec()));
        for counts in [true, false] {
            let data = file(form, &[(fields.clone(), vec![grey.to_vec()])], counts);
            assert_eq!(pixels(&data).unwrap(), grey, "{form:?}");
            let info = probe(&data, Limits::default()).unwrap();
            assert_eq!((info.width, info.height, info.bits, info.orientation), (3, 2, 8, 6));
            assert_eq!((info.colour, info.alpha), (Colour::Grey, false));
            assert_eq!(info.icc.as_deref(), Some(&b"a colour profile"[..]));
            assert_eq!(info.xmp.as_deref(), Some(&b"<x/>"[..]));
        }
    }
    // An orientation there is not is none.
    for bad in [0, 9, 300] {
        let data = one(with(plain(1, 1, &[8], 1), 274, short(bad)), &[&[7]]);
        assert_eq!(probe(&data, Limits::default()).unwrap().orientation, 1);
    }
}

#[test]
fn the_first_page_that_is_no_reduced_copy_is_shown() {
    let page = |kind: Option<u16>, value: u8| {
        let fields = plain(1, 1, &[8], 1);
        let fields = match kind {
            Some(kind) => with(fields, 254, Values::Long(vec![kind.into()])),
            None => fields,
        };
        (fields, vec![vec![value]])
    };
    for (pages, shown) in [
        (vec![page(None, 1), page(None, 2)], 1),
        (vec![page(Some(1), 1), page(None, 2)], 2),
        (vec![page(Some(1), 1), page(Some(1), 2), page(Some(0), 3), page(None, 4)], 3),
        // Bit 1 (a page of many) is not bit 0.
        (vec![page(Some(2), 1), page(None, 2)], 1),
        // Nothing but reduced copies: the first.
        (vec![page(Some(1), 1), page(Some(1), 2)], 1),
    ] {
        for form in FORMS {
            assert_eq!(pixels(&file(form, &pages, true)).unwrap(), [shown]);
        }
    }
    // A chain that leads back to its start ends.
    let mut data = file(LITTLE, &[page(Some(1), 5)], true);
    let first = data[4..8].to_vec();
    let end = data.len();
    data[end - 4..].copy_from_slice(&first);
    assert_eq!(pixels(&data).unwrap(), [5]);
}

/// Each depth with each arrangement of samples: together and in planes, more than the image
/// shows, alpha, white as zero, and palettes; against the same worked out a sample at a time.
#[test]
fn every_depth_and_arrangement_of_samples_shows_the_same_values() {
    let (width, height) = (13usize, 3usize);
    // Photometric, its colours, extra samples, and what the first of those is said to be.
    let arrangements = [
        (0u16, 1usize, 0usize, 0u16),
        (0, 1, 1, 2),
        (1, 1, 1, 0),
        (1, 1, 2, 2),
        (2, 3, 0, 0),
        (2, 3, 1, 2),
        (2, 3, 2, 0),
        (3, 1, 0, 0),
        (3, 1, 1, 0),
    ];
    for bits in [1usize, 2, 4, 8, 16] {
        for (photometric, colours, extra, kind) in arrangements {
            let a_pixel = colours + extra;
            // Under 8 bits, only a sample a pixel is accepted, as in libtiff.
            if bits < 8 && a_pixel > 1 {
                continue;
            }
            let values = samples(width * height * a_pixel, bits, 5);
            let entries = 1usize << bits;
            let map = samples(entries * 3, 16, 9);
            let full = u32::from(u16::MAX >> (16 - bits));
            let alpha = usize::from(kind == 2);
            let mut expected = Vec::new();
            for pixel in values.chunks(a_pixel) {
                let eight = |v: u16| ((u32::from(v) * 255 + full / 2) / full) as u8;
                if photometric == 3 {
                    let entry = |plane| map.get(plane * entries + usize::from(pixel[0]));
                    expected.extend((0..3).map(|plane| (entry(plane).unwrap() >> 8) as u8));
                    continue;
                }
                expected.extend(
                    pixel.iter().take(colours + alpha).enumerate().map(|(i, &v)| {
                        if photometric == 0 && i == 0 { !eight(v) } else { eight(v) }
                    }),
                );
            }
            let mut fields =
                plain(width as u32, height as u32, &vec![bits as u16; a_pixel], photometric);
            if extra > 0 {
                fields =
                    with(fields, 338, Values::Short([vec![kind], vec![0; extra - 1]].concat()));
            }
            if photometric == 3 {
                fields = with(fields, 320, Values::Short(map));
            }
            let order = Form { little: cfg!(target_endian = "little"), big: false };
            let together = pack(&values, bits, width * a_pixel);
            let data = file(order, &[(fields.clone(), vec![together])], true);
            let what = format!("{bits} bits, photometric {photometric}, {extra} more of {kind}");
            assert_eq!(pixels(&data).unwrap(), expected, "{what}");
            let planes: Vec<Vec<u8>> = (0..a_pixel)
                .map(|i| values.iter().skip(i).step_by(a_pixel).copied().collect::<Vec<u16>>())
                .map(|plane| pack(&plane, bits, width))
                .collect();
            let data = file(order, &[(with(fields, 284, short(2)), planes)], true);
            assert_eq!(pixels(&data).unwrap(), expected, "{what}, in planes");
        }
    }
}

/// Uncompressed `YCbCr`, chroma for each 2 by 2 pixels, against libtiff, which shows it but does not
/// write it from RGB.
#[test]
fn ycbcr_shows_what_libtiff_shows() {
    for (h, v) in [(1u32, 1u32), (2, 1), (1, 2), (2, 2), (4, 1), (4, 2), (4, 4)] {
        for (width, height) in [(16u32, 8u32), (13, 7), (1, 1)] {
            // libtiff 4.7.0 reads a strip of these by a row's share of its bytes, rounded down: too
            // few, where they do not share out evenly, to reach a small image's chroma.
            if width == 1 && (h * v + 2) % v != 0 {
                continue;
            }
            let blocks = width.div_ceil(h) * height.div_ceil(v);
            let bytes: Vec<u8> = samples((blocks * (h * v + 2)) as usize, 8, h * 10 + v)
                .iter()
                .map(|&s| s as u8)
                .collect();
            let fields = plain(width, height, &[8, 8, 8], 6);
            let fields = with(fields, 530, Values::Short(vec![h as u16, v as u16]));
            let wide = Values::Rational([0, 255, 128, 255, 128, 255].map(|n| (n, 1)).to_vec());
            let video = Values::Rational([16, 235, 128, 240, 128, 240].map(|n| (n, 1)).to_vec());
            // The default coefficients, and CCIR 709's.
            let other = Values::Rational(vec![(2126, 10_000), (7152, 10_000), (722, 10_000)]);
            for (reference, coefficients, near) in
                [(wide.clone(), None, 0), (video, None, 1), (wide, Some(other), 1)]
            {
                let mut fields = with(fields.clone(), 532, reference);
                if let Some(coefficients) = coefficients {
                    fields = with(fields, 529, coefficients);
                }
                let data = one(fields, &[&bytes]);
                let ours = pixels(&data).unwrap();
                let Some(theirs) = read(&data) else { continue };
                let theirs: Vec<u8> = theirs.chunks(4).flat_map(|p| p[..3].to_vec()).collect();
                let worst = ours.iter().zip(&theirs).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(worst <= near, "{h}x{v} of {width}x{height}: off by {worst}");
            }
        }
    }
}

#[test]
fn samples_that_are_not_said_to_be_alpha_are_not_unless_nothing_is_said() {
    let rgb = [10u8, 20, 30, 40];
    let page = |extra: Option<u16>| {
        let fields = plain(1, 1, &[8, 8, 8, 8], 2);
        one(extra.map_or(fields.clone(), |e| with(fields, 338, short(e))), &[&rgb])
    };
    assert_eq!(pixels(&page(None)).unwrap(), rgb);
    assert_eq!(pixels(&page(Some(2))).unwrap(), rgb);
    assert_eq!(pixels(&page(Some(0))).unwrap(), rgb[..3]);
    // Multiplied by alpha: 10 / 40 of 255, and so on.
    assert_eq!(pixels(&page(Some(1))).unwrap(), [64, 128, 191, 40]);
    // More samples than an image has room for: the first extra one counts, the rest do not.
    let fields = with(plain(1, 1, &[8; 6], 2), 338, Values::Short(vec![2, 0, 0]));
    assert_eq!(pixels(&one(fields, &[&[1, 2, 3, 4, 5, 6]])).unwrap(), [1, 2, 3, 4]);
    // In planes of their own, those not kept are not even read.
    let fields = with(plain(1, 1, &[8; 5], 2), 338, Values::Short(vec![2, 0]));
    let fields = with(fields, 284, short(2));
    assert_eq!(pixels(&one(fields, &[&[1], &[2], &[3], &[4], &[]])).unwrap(), [1, 2, 3, 4]);
}

#[test]
fn the_alpha_of_cmyk_is_kept_beside_it() {
    let inks = [10u8, 20, 30, 40, 80, 50, 60, 70, 80, 255];
    let page = |extra: Option<u16>, planes: &[&[u8]]| {
        let fields = plain(2, 1, &[8; 5], 5);
        let fields = extra.map_or(fields.clone(), |e| with(fields, 338, short(e)));
        let fields = with(fields, 284, short(if planes.len() > 1 { 2 } else { 1 }));
        let data = one(fields, planes);
        let image = decode(&data, Limits::default()).unwrap();
        let info = probe(&data, Limits::default()).unwrap();
        assert_eq!((image.colour, info.colour), (Colour::Cmyk, Colour::Cmyk));
        assert_eq!((info.alpha, image.raster.channels().alpha()), (image.alpha.is_some(), false));
        assert_eq!(image.raster.channels().count(), 4);
        (image.raster.into_samples(), image.alpha)
    };
    let plain = vec![10, 20, 30, 40, 50, 60, 70, 80];
    assert_eq!(page(Some(2), &[&inks]), (plain.clone(), Some(vec![80, 255])));
    let planes: [&[u8]; 5] = [&[10, 50], &[20, 60], &[30, 70], &[40, 80], &[80, 255]];
    assert_eq!(page(Some(2), &planes), (plain.clone(), Some(vec![80, 255])));
    // Multiplied by alpha: 10 / 80 of 255, and so on; what is opaque is as it was.
    let divided = vec![32, 64, 96, 128, 50, 60, 70, 80];
    assert_eq!(page(Some(1), &[&inks]), (divided, Some(vec![80, 255])));
    // A spot colour, or what nothing is said of, is no alpha.
    assert_eq!(page(Some(0), &[&inks]), (plain.clone(), None));
    assert_eq!(page(None, &[&inks]), (plain, None));
}

#[test]
fn a_probe_tells_what_it_cost() {
    let profile = Values::Bytes(vec![7; 5000]);
    let data = one(with(plain(1, 1, &[8], 1), 34675, profile), &[&[1]]);
    let mut work = 3;
    let info = probe_metered(&data, Limits::default(), &mut work).unwrap();
    assert_eq!(info.icc.map(|own| own.len()), Some(5000));
    assert!(work > 5003, "{work}");
    // Exactly the allowance is enough, and one unit less is not, which is told as well.
    let limits = |max_work| Limits { max_work, ..Limits::default() };
    assert!(probe(&data, limits(work - 3)).is_ok());
    let mut spent = 0;
    assert_eq!(probe_metered(&data, limits(work - 4), &mut spent), Err(Error::WorkLimit));
    assert!(spent > 0);
}

#[test]
fn an_old_palette_of_bytes_is_read_as_bytes() {
    let page = |map: Vec<u16>| {
        let fields = with(plain(4, 1, &[2], 3), 320, Values::Short(map));
        pixels(&one(fields, &[&[0b00_01_10_11]]))
    };
    let old = [0, 1, 2, 255, 10, 11, 12, 13, 20, 21, 22, 23];
    assert_eq!(page(old.to_vec()).unwrap(), [0, 10, 20, 1, 11, 21, 2, 12, 22, 255, 13, 23]);
    // One value past 255, and they are all of 16 bits.
    let new = old.map(|v| if v == 255 { 256 } else { v });
    assert_eq!(page(new.to_vec()).unwrap(), [0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0]);
    assert_eq!(page(old[..11].to_vec()), Err(Error::Corrupt("a palette of too few colours")));
    let none = one(plain(4, 1, &[2], 3), &[&[0]]);
    assert_eq!(pixels(&none), Err(Error::Corrupt("a palette image without its palette")));
}

/// The LZW before TIFF 6.0 had its codes the other way round; libtiff still reads it.
#[test]
fn old_lzw_is_told_apart_and_read() {
    // 9-bit codes, least significant bit first: clear, 1, 2, 3, end.
    let mut bits = 0u64;
    for (i, code) in [256u64, 1, 2, 3, 257].iter().enumerate() {
        bits |= code << (9 * i);
    }
    let packed = &bits.to_le_bytes()[..6];
    let data = one(with(plain(3, 1, &[8], 1), 259, short(5)), &[packed]);
    assert_eq!(pixels(&data).unwrap(), [1, 2, 3]);
    let theirs = read(&data).unwrap();
    assert_eq!([theirs[0], theirs[4], theirs[8]], [1, 2, 3]);
}

#[test]
fn a_damaged_strip_or_tile_costs_itself_and_no_other() {
    let spec = |keys: &[&str]| Spec {
        width: 64,
        height: 64,
        bits: 8,
        samples: 3,
        keys: keys.iter().map(|&k| k.to_owned()).chain(["photometric=2".to_owned()]).collect(),
    };
    let values = samples(64 * 64 * 3, 8, 77);
    for compression in ["compression=5", "compression=8", "compression=32773", "compression=7"] {
        for (cut, width, height) in [("rows=16", 64usize, 16usize), ("tile=32", 32, 32)] {
            let good = write(&spec(&[compression, cut]), &values).unwrap();
            let whole = decode(&good, Limits::default()).unwrap().raster;
            // libtiff writes strips and tiles one after another from byte 8: the second's bytes.
            let tag = if width == 64 { 273u16 } else { 324 };
            let place = |tag: u16, i: usize| {
                let ifd = u32::from_le_bytes(good[4..8].try_into().unwrap()) as usize;
                let count = u16::from_le_bytes(good[ifd..ifd + 2].try_into().unwrap());
                let entry = (0..count as usize)
                    .map(|n| &good[ifd + 2 + n * 12..][..12])
                    .find(|e| e[..2] == tag.to_le_bytes())
                    .unwrap();
                let size = if entry[2] == 3 { 2 } else { 4 };
                let at = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize + i * size;
                let mut value = [0; 4];
                value[..size].copy_from_slice(&good[at..at + size]);
                u32::from_le_bytes(value) as usize
            };
            let (at, len) = (place(tag, 1), place(if tag == 273 { 279 } else { 325 }, 1));
            let mut bad = good.clone();
            for b in &mut bad[at + len / 2..at + len] {
                *b = 0xFF;
            }
            let image = decode(&bad, Limits::default()).unwrap();
            if compression != "compression=32773" {
                assert!(!image.complete, "{compression} {cut}");
            }
            let (ours, right) = (image.raster.samples(), whole.samples());
            for y in 0..64 {
                for x in 0..64 {
                    let hurt = if width == 64 { y / height == 1 } else { y < 32 && x >= 32 };
                    let i = (y * 64 + x) * 3;
                    assert!(
                        hurt || ours[i..i + 3] == right[i..i + 3],
                        "{compression} {cut}: {x},{y}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_file_cut_short_shows_what_is_there() {
    // The directory first, so that the end of the file is the image's.
    let rows: Vec<u8> = (0..100).collect();
    let mut data = one(plain(10, 10, &[8], 1), &[&[]]);
    let at = data.len() as u32;
    let entry = data.windows(4).position(|w| w == [0x11, 1, 4, 0]).unwrap();
    data[entry + 8..entry + 12].copy_from_slice(&at.to_le_bytes());
    let entry = data.windows(4).position(|w| w == [0x17, 1, 4, 0]).unwrap();
    data[entry + 8..entry + 12].copy_from_slice(&100u32.to_le_bytes());
    let head = data.len();
    data.extend(&rows);
    for cut in 0..=100 {
        match decode(&data[..head + cut], Limits::default()) {
            Ok(image) => {
                assert_eq!(image.complete, cut == 100);
                assert_eq!(image.raster.samples()[..cut], rows[..cut]);
                assert!(image.raster.samples()[cut..].iter().all(|&v| v == 0));
            }
            Err(e) => {
                assert_eq!((cut, e), (0, Error::Corrupt("no strip or tile gives any pixels")));
            }
        }
    }
    // Cut inside the directory: whatever is said is a named error, and never a panic.
    for cut in 0..head {
        assert!(decode(&data[..cut], Limits::default()).is_err(), "{cut}");
    }
}

#[test]
fn what_is_not_read_is_refused_by_name() {
    let refused =
        |fields: Vec<Entry>| decode(&one(fields, &[&[0; 64]]), Limits::default()).unwrap_err();
    let page = || plain(2, 2, &[8, 8, 8], 2);
    for (tag, value, what) in [
        (259, 6, "old-style JPEG compression"),
        (259, 9999, "a compression method"),
        (262, 8, "CIE Lab colour"),
        (262, 32803, "a colour interpretation"),
        (339, 3, "signed or floating-point samples"),
        (339, 2, "signed or floating-point samples"),
    ] {
        assert_eq!(refused(with(page(), tag, short(value))), Error::Unsupported(what));
    }
    let depth = |bits: Vec<u16>| refused(with(page(), 258, Values::Short(bits)));
    assert_eq!(depth(vec![8, 8, 16]), Error::Unsupported("samples of different depths"));
    assert_eq!(depth(vec![12; 3]), Error::Unsupported("a sample depth"));
    assert_eq!(depth(vec![4; 3]), Error::Unsupported("a sample depth"));
    // Depths below 8 are for one grey or palette sample alone.
    for bits in [1u16, 2, 4] {
        for (count, photometric) in [(2, 1), (3, 2)] {
            let fields = plain(2, 2, &vec![bits; count], photometric);
            assert_eq!(refused(fields), Error::Unsupported("a sample depth"), "{bits}, {count}");
        }
    }
    let wide = |photometric, compression| {
        refused(with(plain(2, 2, &[16; 3], photometric), 259, short(compression)))
    };
    assert_eq!(wide(2, 7), Error::Unsupported("JPEG samples of other than 8 bits"));
    assert_eq!(wide(6, 1), Error::Unsupported("YCbCr samples of other than 8 bits"));
    let inks = with(with(plain(1, 1, &[8; 4], 5), 332, short(2)), 259, short(1));
    assert_eq!(refused(inks), Error::Unsupported("inks other than CMYK"));
    let packed = |predictor: u16, bits: u16| {
        refused(with(with(plain(2, 2, &[bits], 1), 259, short(5)), 317, short(predictor)))
    };
    assert_eq!(packed(3, 8), Error::Unsupported("floating-point differencing"));
    assert_eq!(packed(2, 4), Error::Unsupported("differencing below 8 bits a sample"));
    assert_eq!(
        refused(with(page(), 277, short(2))),
        Error::Corrupt("fewer samples than its colours")
    );
    assert_eq!(refused(with(page(), 277, short(0))), Error::Corrupt("no samples a pixel"));
    assert_eq!(refused(with(page(), 256, short(0))), Error::Corrupt("no image width"));
    assert_eq!(refused(with(page(), 257, short(0))), Error::Corrupt("no image height"));
    assert_eq!(
        refused(with(page(), 259, short(4))),
        Error::Corrupt("fax data of more than a bit a pixel")
    );
    assert_eq!(refused(with(page(), 322, short(16))), Error::Corrupt("no tile height"));
    let chroma = |h, v| refused(with(plain(2, 2, &[8; 3], 6), 530, Values::Short(vec![h, v])));
    assert_eq!(chroma(3, 1), Error::Corrupt("chroma subsampling other than 1, 2 or 4"));
    for (bytes, error) in [
        (&b""[..], Error::Truncated),
        (b"II", Error::Truncated),
        (b"PK\x03\x04", Error::Corrupt("not a TIFF signature")),
        (b"II\x2b\0\x04\0\0\0", Error::Corrupt("a BigTIFF whose offsets are not 8 bytes")),
        (b"II\x2c\0\0\0\0\0", Error::Corrupt("not a TIFF version number")),
        (b"II*\0\xff\xff\0\0", Error::Truncated),
    ] {
        assert_eq!(probe(bytes, Limits::default()).unwrap_err(), error, "{bytes:?}");
    }
}

#[test]
fn limits_hold_at_their_values_for_the_page_and_its_tiles() {
    let page = one(plain(20, 10, &[8], 1), &[&[1; 200]]);
    let with_limits = |data: &[u8], max_side, max_pixels| {
        decode(data, Limits { max_side, max_pixels, ..Limits::default() }).map(|_| ())
    };
    let large = |width, height| Err(Error::TooLarge { width, height });
    assert_eq!(with_limits(&page, 20, 200), Ok(()));
    assert_eq!(with_limits(&page, 19, 200), large(20, 10));
    assert_eq!(with_limits(&page, 20, 199), large(20, 10));
    let tiled = with(with(plain(1, 1, &[8], 1), 322, short(64)), 323, short(32));
    let tiled = one(tiled, &[&[9; 64 * 32]]);
    assert_eq!(with_limits(&tiled, 64, 64 * 32), Ok(()));
    assert_eq!(with_limits(&tiled, 63, 64 * 32), large(64, 32));
    assert_eq!(with_limits(&tiled, 64, 64 * 32 - 1), large(64, 32));
}

#[test]
fn work_is_charged_for_every_strip_however_often_its_bytes_are_named() {
    // 100 strips of a row, all the same 50 bytes.
    let mut fields = with(plain(50, 100, &[8], 1), 278, short(1));
    fields.push((279, Values::Long(vec![50; 100])));
    fields.push((273, Values::Long(vec![8; 100])));
    let mut data = file(LITTLE, &[(vec![], vec![vec![3; 50]])], false);
    // A page of our own fields, placed after those 50 bytes.
    let ifd = data.len() as u32;
    let mut arrays = Vec::new();
    let mut table = (fields.len() as u16).to_le_bytes().to_vec();
    fields.sort_by_key(|(tag, _)| *tag);
    let after = ifd + 2 + fields.len() as u32 * 12 + 4;
    for (tag, values) in &fields {
        let (kind, all): (u16, Vec<u8>) = match values {
            Values::Short(v) => (3, v.iter().flat_map(|v| v.to_le_bytes()).collect()),
            Values::Long(v) => (4, v.iter().flat_map(|v| v.to_le_bytes()).collect()),
            Values::Rational(_) | Values::Bytes(_) => (0, Vec::new()),
        };
        let count = (all.len() / if kind == 3 { 2 } else { 4 }) as u32;
        table.extend([&tag.to_le_bytes()[..], &kind.to_le_bytes(), &count.to_le_bytes()].concat());
        if all.len() <= 4 {
            table.extend([all.clone(), vec![0; 4 - all.len()]].concat());
        } else {
            table.extend((after + arrays.len() as u32).to_le_bytes());
            arrays.extend(all);
        }
    }
    table.extend([0; 4]);
    data.extend(table);
    data.extend(arrays);
    data[4..8].copy_from_slice(&ifd.to_le_bytes());
    let mut work = 0;
    let image = decode_metered(&data, Limits::default(), &mut work).unwrap();
    assert!(image.complete && image.raster.samples().iter().all(|&v| v == 3));
    // A directory of 10 entries; 5000 samples placed; and for each strip a look, its set-up, its
    // bytes in and its bytes out.
    let entries = fields.len() as u64;
    let expected = 64 + entries * 4 + 5000 * 3 + 100 * (32 + 4096 + 50 * 4 + 50 * 2);
    assert_eq!(work, expected);
    let run = |max_work| {
        let mut work = 0;
        (
            decode_metered(&data, Limits { max_work, ..Limits::default() }, &mut work).map(|_| ()),
            work,
        )
    };
    assert_eq!(run(expected), (Ok(()), expected));
    assert_eq!(run(expected - 1), (Err(Error::WorkLimit), expected));
}

/// What is odd and still valid, or was usual once: each read as libtiff reads it, or as TIFF 6.0
/// says.
#[test]
fn fields_left_out_repeated_or_of_another_type_are_read() {
    // No PhotometricInterpretation: three samples are RGB, fewer grey.
    let without = |bits: &[u16]| {
        let mut fields = plain(1, 1, bits, 1);
        fields.retain(|(tag, _)| *tag != 262);
        decode(&one(fields, &[&[1, 2, 3]]), Limits::default()).unwrap()
    };
    assert_eq!(without(&[8, 8, 8]).colour, Colour::Rgb);
    assert_eq!(without(&[8]).colour, Colour::Grey);
    // Of a repeated field, the first.
    let mut fields = with(plain(1, 1, &[8], 1), 274, short(3));
    fields.push((274, short(5)));
    assert_eq!(probe(&one(fields, &[&[1]]), Limits::default()).unwrap().orientation, 3);
    // A value of a byte.
    let fields = with(plain(1, 1, &[8], 1), 274, Values::Bytes(vec![7]));
    assert_eq!(probe(&one(fields, &[&[1]]), Limits::default()).unwrap().orientation, 7);
    // Tiles under the strips' tags.
    let tiles = with(with(plain(2, 1, &[8], 1), 322, short(1)), 323, short(1));
    let data = one(tiles.clone(), &[&[4], &[5]]);
    let mut moved = data.clone();
    for (from, to) in [(324u16, 273u16), (325, 279)] {
        let at = moved
            .windows(4)
            .position(|w| w == [&from.to_le_bytes()[..], &[4, 0]].concat())
            .unwrap();
        moved[at..at + 2].copy_from_slice(&to.to_le_bytes());
    }
    assert_eq!((pixels(&data).unwrap(), pixels(&moved).unwrap()), (vec![4, 5], vec![4, 5]));
    // Chroma in planes of its own, when it is not subsampled.
    let planes = |h, v| {
        let fields = with(plain(1, 1, &[8; 3], 6), 530, Values::Short(vec![h, v]));
        decode(&one(with(fields, 284, short(2)), &[&[90], &[128], &[128]]), Limits::default())
    };
    assert_eq!(planes(1, 1).unwrap().raster.samples(), [90, 90, 90]);
    assert_eq!(
        planes(2, 1).unwrap_err(),
        Error::Unsupported("subsampled chroma in planes of its own")
    );
}

#[test]
fn where_a_strip_ends_is_its_count_or_the_next_ones_start() {
    // Strips of 4 bytes, without their counts: each is charged to the next, the last to the end.
    let fields = with(plain(4, 3, &[8], 1), 278, short(1));
    let strips = [vec![1; 4], vec![2; 4], vec![3; 4]];
    let work = |data: &[u8]| {
        let mut work = 0;
        let image = decode_metered(data, Limits::default(), &mut work).unwrap();
        (image.raster.into_samples(), image.complete, work)
    };
    let counted = file(LITTLE, &[(fields.clone(), strips.to_vec())], true);
    let guessed = file(LITTLE, &[(fields.clone(), strips.to_vec())], false);
    let (right, _, with_counts) = work(&counted);
    let (pixels, complete, without) = work(&guessed);
    assert_eq!((&pixels, complete), (&right, true));
    // One field fewer; and the last strip's bytes are all to the end of the file.
    let to_the_end = (guessed.len() - 16 - 4) as u64;
    assert_eq!(without, with_counts - 4 + to_the_end * 4);
    // In the other order, none can be told from the next: each goes to the end.
    let offsets = |data: &mut Vec<u8>, to: [u32; 3]| {
        let from: Vec<u8> = [8u32, 12, 16].iter().flat_map(|v| v.to_le_bytes()).collect();
        let at = data.windows(12).position(|w| w == from).unwrap();
        for (i, v) in to.iter().enumerate() {
            data[at + i * 4..at + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
    };
    let mut turned = guessed.clone();
    offsets(&mut turned, [16, 12, 8]);
    let (pixels, complete, _) = work(&turned);
    assert_eq!((&pixels[..], complete), (&[3, 3, 3, 3, 2, 2, 2, 2, 1, 1, 1, 1][..], true));
    // The same place twice is no length of 0.
    let mut turned = guessed.clone();
    offsets(&mut turned, [8, 8, 12]);
    assert_eq!(work(&turned).0, [1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2]);
    // An offset of 0 is a strip that is not there.
    let mut gone = counted.clone();
    offsets(&mut gone, [8, 0, 16]);
    assert_eq!(work(&gone).0, [1, 1, 1, 1, 0, 0, 0, 0, 3, 3, 3, 3]);
    assert!(!work(&gone).1);
    // A tile's count holds too: one too small leaves it short.
    let tiles = with(with(plain(2, 2, &[8], 1), 322, short(2)), 323, short(2));
    let mut data = one(tiles, &[&[1, 2, 3, 4]]);
    let at = data.windows(4).position(|w| w == [0x45, 1, 4, 0]).unwrap();
    data[at + 8] = 2;
    assert_eq!((work(&data).0, work(&data).1), (vec![1, 2, 0, 0], false));
}

#[test]
fn a_strip_that_decodes_to_too_little_is_not_whole() {
    // Group 4: a white row (a one), then its end of block, for a page of 2 rows.
    let fax = with(plain(8, 2, &[1], 0), 259, short(4));
    let image = decode(&one(fax, &[&[0x80, 0x08, 0x00, 0x80]]), Limits::default()).unwrap();
    assert_eq!((image.raster.samples(), image.complete), (&[255; 16][..], false));
    // A JPEG of another width than its strip's is not the strip.
    let spec =
        Spec { width: 32, height: 8, bits: 8, samples: 1, keys: vec!["compression=7".to_owned()] };
    let mut data = write(&spec, &samples(256, 8, 1)).unwrap();
    assert!(decode(&data, Limits::default()).unwrap().complete);
    let width = data.windows(4).position(|w| w == [0, 1, 3, 0]).unwrap();
    data[width + 8] = 40;
    assert_eq!(
        decode(&data, Limits::default()).unwrap_err(),
        Error::Corrupt("no strip or tile gives any pixels")
    );
}

#[test]
fn errors_say_what_happened() {
    for (error, text) in [
        (Error::Truncated, "the TIFF data is truncated"),
        (Error::Unsupported("x"), "unsupported TIFF: x"),
        (Error::Corrupt("y"), "corrupt TIFF: y"),
        (Error::TooLarge { width: 2, height: 3 }, "a 2×3 TIFF is larger than the limits allow"),
        (Error::WorkLimit, "the TIFF needs more work than the limits allow"),
        (Error::OutOfMemory, "no memory for the TIFF"),
    ] {
        assert_eq!(error.to_string(), text);
    }
}

/// One small file of each compression, written once.
fn files() -> &'static [Vec<u8>] {
    static FILES: std::sync::OnceLock<Vec<Vec<u8>>> = std::sync::OnceLock::new();
    FILES.get_or_init(|| {
        let keys = |all: &[&str]| all.iter().map(|&k| k.to_owned()).collect();
        let page = |bits, count, all: &[&str]| {
            let spec = Spec { width: 40, height: 30, bits, samples: count, keys: keys(all) };
            write(&spec, &samples(1200 * count, bits, 3)).unwrap()
        };
        vec![
            page(8, 3, &["photometric=2", "compression=5", "predictor=2", "rows=7"]),
            page(8, 3, &["photometric=6", "compression=7", "h=2", "v=2", "tile=16"]),
            page(16, 1, &["compression=8", "predictor=2", "mode=wb", "tile=16"]),
            page(1, 1, &["photometric=0", "compression=4", "rows=9"]),
            page(4, 1, &["photometric=3", "compression=32773", "mode=w8"]),
            page(8, 4, &["photometric=5", "planar=2", "rows=11"]),
        ]
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(800))]

    #[test]
    fn a_damaged_tiff_never_panics_and_keeps_its_shape(
        which in 0usize..6,
        flips in proptest::collection::vec((any::<usize>(), any::<u8>()), 1..10),
        near_the_end in any::<bool>(),
    ) {
        let mut data = files()[which].clone();
        let len = data.len();
        for (at, byte) in flips {
            // libtiff writes its directory last, and most of what can go wrong is there.
            let at = if near_the_end { len - 1 - at % 300.min(len) } else { at % len };
            data[at] = byte;
        }
        let limits = Limits { max_side: 4096, max_pixels: 1 << 20, max_work: 1 << 27 };
        if let Ok(image) = decode(&data, limits) {
            let info = probe(&data, limits).unwrap();
            let size = image.raster.size();
            prop_assert_eq!((size.width(), size.height()), (info.width, info.height));
            prop_assert_eq!((image.colour, image.raster.channels().alpha()), (info.colour, info.alpha));
        }
    }
}

#[test]
fn a_last_strip_with_rows_to_spare_is_whole() {
    // Two strips of 4 rows, for a page of 6: the last has two rows too many, as some writers do.
    let rows: Vec<u8> = (0..32).collect();
    let stored = |bytes: &[u8]| {
        // A zlib stream of one stored block.
        let n = bytes.len() as u16;
        let sum = paranoid_inflate::adler32(bytes).to_be_bytes();
        [&[0x78, 1, 1][..], &n.to_le_bytes(), &(!n).to_le_bytes(), bytes, &sum].concat()
    };
    let page = |height| with(with(plain(4, height, &[8], 1), 278, short(4)), 259, short(8));
    let (first, last) = (stored(&rows[..16]), stored(&rows[16..]));
    assert_eq!(pixels(&one(page(6), &[&first, &last])).unwrap(), rows[..24]);
    // A strip before the last has none to spare: more than it holds is damage.
    let long = stored(&rows);
    let image = decode(&one(page(8), &[&long, &last]), Limits::default()).unwrap();
    assert_eq!((image.complete, image.raster.samples()), (false, &rows[..]));
    // And so is a wrong checksum, the only one there is; the pixels are kept.
    let mut wrong = first.clone();
    *wrong.last_mut().unwrap() ^= 1;
    let image = decode(&one(page(8), &[&wrong, &last]), Limits::default()).unwrap();
    assert_eq!((image.complete, image.raster.samples()), (false, &rows[..]));
}

/// The resolution is what the page that is decoded states, in every form of file.
#[test]
fn a_resolution_is_told_as_it_is_stated() {
    let page = |x: Option<(u32, u32)>, y: Option<(u32, u32)>, unit: Option<u16>| {
        let mut fields = plain(1, 1, &[8], 1);
        for (tag, own) in [(282, x), (283, y)] {
            if let Some(own) = own {
                fields = with(fields, tag, Values::Rational(vec![own]));
            }
        }
        match unit {
            Some(own) => with(fields, 296, short(own)),
            None => fields,
        }
    };
    let told = |data: &[u8]| probe(data, Limits::default()).unwrap().resolution;
    let (x, y) = ((3_000_000, 10_000), (72, 1));
    for (unit, wanted) in [(None, None), (Some(1), Some(1)), (Some(2), Some(2)), (Some(3), Some(3))]
    {
        for form in FORMS {
            let data = file(form, &[(page(Some(x), Some(y), unit), vec![vec![7]])], true);
            assert_eq!(told(&data), Some(Resolution { x, y, unit: wanted }), "{form:?}");
        }
    }
    for (x, y, unit) in [
        (Some((0, 1)), Some(y), Some(2)),
        (Some((72, 0)), Some(y), Some(2)),
        (Some(x), Some((0, 1)), Some(2)),
        (Some(x), Some((72, 0)), Some(2)),
        (None, Some(y), Some(2)),
        (Some(x), None, Some(2)),
        (Some(x), Some(y), Some(0)),
        (Some(x), Some(y), Some(4)),
    ] {
        assert_eq!(told(&one(page(x, y, unit), &[&[7]])), None, "{x:?} {y:?} {unit:?}");
    }
    // A reduced page that comes first is not the one that is decoded.
    let small = with(page(Some((1, 1)), Some((1, 1)), Some(1)), 254, Values::Long(vec![1]));
    let pages = [(small, vec![vec![7]]), (page(Some(x), Some(y), Some(2)), vec![vec![7]])];
    assert_eq!(told(&file(LITTLE, &pages, true)), Some(Resolution { x, y, unit: Some(2) }));
}
