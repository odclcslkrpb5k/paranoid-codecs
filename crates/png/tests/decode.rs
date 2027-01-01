//! What the decoder reports and refuses: probing and metadata, APNG frames, damage, limits and
//! the work meter.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::trivially_copy_pass_by_ref,
    clippy::similar_names,
    reason = "a test: built inputs, where a failure is a test failure"
)]

mod common;

use common::{
    Spec, before_data, chunk, compressed_parts, ihdr, libpng, paeth, png, samples_per_pixel, value,
};
use paranoid_png::{
    Blend, ColourType, Deep, Density, Dispose, Error, Frames, Limits, decode, decode_deep,
    decode_metered, probe, probe_metered,
};
use proptest::prelude::*;

/// A PNG's chunks, (type, data), in order.
type Chunks = Vec<([u8; 4], Vec<u8>)>;

/// The PNG signature (PNG specification §5.2), which every file the tests assemble starts with.
const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

fn image(colour: u8, depth: u8, width: u32, height: u32, seed: u32) -> Spec {
    let count = (width * height) as usize * samples_per_pixel(colour);
    Spec {
        width,
        height,
        colour,
        depth,
        interlace: false,
        samples: (0..count).map(|i| value(i, seed, depth)).collect(),
        palette: if colour == 3 { (0..=255u8).map(|i| [i, !i, i / 2]).collect() } else { vec![] },
        trns: None,
        filters: vec![0, 1, 2, 3, 4],
        idat_size: 1 << 20,
        extra: Vec::new(),
    }
}

/// The chunks of `data` after the signature: (type, data), in order.
fn chunks(data: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    let mut out = Vec::new();
    let mut at = SIGNATURE.len();
    while at + 12 <= data.len() {
        let len = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let kind: [u8; 4] = data[at + 4..at + 8].try_into().unwrap();
        out.push((kind, data[at + 8..at + 8 + len].to_vec()));
        at += 12 + len;
    }
    out
}

/// A PNG of `chunks` (each written with a correct CRC).
fn assemble(chunks: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = SIGNATURE.to_vec();
    for (kind, data) in chunks {
        out.extend(chunk(kind, data));
    }
    out
}

#[test]
fn probe_reads_the_header_and_the_metadata() {
    let mut s = image(2, 8, 7, 5, 1);
    let icc = (0..3000u32).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    let mut iccp = b"Some profile\0\0".to_vec();
    iccp.extend(miniz_oxide::deflate::compress_to_vec_zlib(&icc, 6));
    let xmp = b"<x:xmpmeta xmlns:x='adobe:ns:meta/'>orientation</x:xmpmeta>".to_vec();
    let mut itxt = b"XML:com.adobe.xmp\0\x01\x00en\0\0".to_vec();
    itxt.extend(miniz_oxide::deflate::compress_to_vec_zlib(&xmp, 6));
    s.extra = vec![
        chunk(b"iCCP", &iccp),
        chunk(b"gAMA", &45_455u32.to_be_bytes()),
        chunk(b"sRGB", &[1]),
        chunk(b"pHYs", &[0, 0, 0x0B, 0x13, 0, 0, 0x17, 0x12, 1]),
        chunk(b"cHRM", &(1..=8u32).flat_map(u32::to_be_bytes).collect::<Vec<_>>()),
        chunk(b"cICP", &[1, 13, 0, 1]),
        chunk(b"eXIf", b"MM\0*\0\0\0\x08\0\0"),
        chunk(b"iTXt", &itxt),
    ];
    let info = probe(&png(&s), Limits::default()).unwrap();
    assert_eq!((info.width, info.height, info.bit_depth), (7, 5, 8));
    assert_eq!(info.colour, ColourType::Rgb);
    assert!(!info.interlaced && !info.transparency);
    assert_eq!(info.icc.as_deref(), Some(icc.as_slice()));
    assert_eq!(info.xmp.as_deref(), Some(xmp.as_slice()));
    assert_eq!(info.exif.as_deref(), Some(&b"MM\0*\0\0\0\x08\0\0"[..]));
    assert_eq!(info.gamma, Some(45_455));
    assert_eq!(info.density, Some(Density { x: 2835, y: 5906, unit: 1 }));
    assert_eq!(info.srgb, Some(1));
    assert_eq!(info.chromaticities, Some([1, 2, 3, 4, 5, 6, 7, 8]));
    assert_eq!(info.cicp, Some([1, 13, 0, 1]));
    assert_eq!(info.animation, None);

    // The first pHYs that makes sense, with or without a unit.
    let phys = |x: u8, y: u8, unit: u8| chunk(b"pHYs", &[0, 0, 0, x, 0, 0, 0, y, unit]);
    let cases = [
        (vec![phys(3, 4, 0), phys(5, 6, 1)], Some(Density { x: 3, y: 4, unit: 0 })),
        (vec![phys(0, 4, 1)], None),
        (vec![phys(3, 0, 1)], None),
        (vec![phys(3, 4, 2)], None),
        (vec![chunk(b"pHYs", &[0, 0, 0, 3, 0, 0, 0, 4])], None),
    ];
    for (extra, wanted) in cases {
        s.extra = extra;
        assert_eq!(probe(&png(&s), Limits::default()).unwrap().density, wanted);
    }

    // A gAMA or sRGB chunk of another length, or an intent past 3, says nothing.
    for (kind, data) in [
        (b"gAMA", &[0, 0, 1][..]),
        (b"gAMA", &[0, 0, 0, 1, 0]),
        (b"sRGB", &[]),
        (b"sRGB", &[1, 0]),
        (b"sRGB", &[4]),
    ] {
        s.extra = vec![chunk(kind, data)];
        let info = probe(&png(&s), Limits::default()).unwrap();
        assert_eq!((info.gamma, info.srgb), (None, None), "{kind:?} {data:?}");
    }
    for intent in 0..=3 {
        s.extra = vec![chunk(b"sRGB", &[intent])];
        assert_eq!(probe(&png(&s), Limits::default()).unwrap().srgb, Some(intent));
    }

    // Uncompressed XMP; an ICC profile that does not inflate is left out, not an error.
    let mut s = image(0, 8, 2, 2, 1);
    s.extra =
        vec![chunk(b"iTXt", b"XML:com.adobe.xmp\0\0\0\0\0<x/>"), chunk(b"iCCP", b"p\0\0not zlib")];
    let info = probe(&png(&s), Limits::default()).unwrap();
    assert_eq!(info.xmp.as_deref(), Some(&b"<x/>"[..]));
    assert_eq!(info.icc, None);
    // A profile whose zlib checksum fails is left out too: metadata is verified, though image
    // data is not (a wrong checksum on whole image data is no damage).
    let mut iccp = b"p\0\0".to_vec();
    iccp.extend(miniz_oxide::deflate::compress_to_vec_zlib(b"a profile", 6));
    let last = iccp.len() - 1;
    iccp[last] ^= 1;
    let mut s = image(0, 8, 2, 2, 1);
    s.extra = vec![chunk(b"iCCP", &iccp)];
    assert_eq!(probe(&png(&s), Limits::default()).unwrap().icc, None);
}

#[test]
fn what_is_not_a_png_is_refused_by_name() {
    let good = png(&image(0, 8, 3, 3, 1));
    assert_eq!(probe(&good[..5], Limits::default()), Err(Error::Truncated));
    assert_eq!(probe(&good[..20], Limits::default()), Err(Error::Truncated));
    assert!(matches!(probe(b"GIF89a", Limits::default()), Err(Error::Corrupt(_))));
    let mut c = chunks(&good);
    c.insert(0, (*b"CgBI", vec![0, 0, 0, 0]));
    assert!(matches!(probe(&assemble(&c), Limits::default()), Err(Error::Unsupported(_))));
    let mut c = chunks(&good);
    c.insert(1, (*b"ZZZZ", vec![]));
    assert!(matches!(probe(&assemble(&c), Limits::default()), Err(Error::Unsupported(_))));
    // An unknown ancillary chunk is passed over, and so is one whose CRC fails.
    let mut c = chunks(&good);
    c.insert(1, (*b"zzZz", vec![1, 2, 3]));
    let mut bad_crc = assemble(&c);
    assert_eq!(
        decode(&bad_crc, Limits::default()).unwrap(),
        decode(&good, Limits::default()).unwrap()
    );
    bad_crc[8 + 25 + 12 + 3 - 1] ^= 1;
    assert_eq!(
        decode(&bad_crc, Limits::default()).unwrap(),
        decode(&good, Limits::default()).unwrap()
    );
    // Headers the specification forbids.
    for (byte, value) in [(24, 3), (25, 1), (25, 7), (26, 1), (27, 1), (28, 2)] {
        let mut c = chunks(&good);
        c[0].1[byte - 16] = value;
        assert!(
            matches!(probe(&assemble(&c), Limits::default()), Err(Error::Corrupt(_))),
            "IHDR byte {byte} = {value}"
        );
    }
    let mut c = chunks(&good);
    c[0].1[..4].copy_from_slice(&0u32.to_be_bytes());
    assert!(matches!(probe(&assemble(&c), Limits::default()), Err(Error::Corrupt(_))));
    // An indexed image needs its palette before its data.
    let mut indexed = image(3, 8, 3, 3, 1);
    indexed.palette.clear();
    assert!(matches!(decode(&png(&indexed), Limits::default()), Err(Error::Corrupt(_))));
    // No image data at all.
    let mut c = chunks(&good);
    c.retain(|(k, _)| k != b"IDAT");
    assert_eq!(decode(&assemble(&c), Limits::default()), Err(Error::Truncated));
}

#[test]
fn sixteen_bits_are_given_as_they_are_stored() {
    let limits = Limits::default();
    for (colour, interlace) in [0, 2, 4, 6].into_iter().flat_map(|c| [(c, false), (c, true)]) {
        for (width, height) in [(1, 1), (13, 9), (40, 23)] {
            let mut s = image(colour, 16, width, height, 77);
            s.interlace = interlace;
            let image = decode_deep(&png(&s), limits, &mut 0).unwrap();
            assert!(image.complete);
            assert_eq!(image.deep.samples(), s.samples, "{colour} {interlace}");
            // One colour that is not to be seen: that of the last pixel, and of any others like it.
            let count = samples_per_pixel(colour);
            if count == 2 || count == 4 {
                continue;
            }
            let key = s.samples[s.samples.len() - count..].to_vec();
            s.trns = Some(key.iter().flat_map(|v| v.to_be_bytes()).collect());
            let alpha = |own: &[u16]| if own == key { 0 } else { 0xFFFF };
            let pixels = s.samples.chunks(count);
            let wanted: Vec<u16> = pixels.flat_map(|own| [own, &[alpha(own)]].concat()).collect();
            let image = decode_deep(&png(&s), limits, &mut 0).unwrap();
            assert!(image.deep.channels().alpha());
            assert_eq!(image.deep.samples(), wanted, "{colour} {interlace}");
        }
    }
    // Any others are those of 8 bits, made wider.
    for (colour, depth) in [(0, 1), (0, 4), (0, 8), (2, 8), (3, 4), (3, 8), (6, 8)] {
        let data = png(&image(colour, depth, 13, 9, 5));
        let (mut less, mut more) = (0, 0);
        let plain = decode_metered(&data, limits, &mut less).unwrap();
        let image = decode_deep(&data, limits, &mut more).unwrap();
        assert_eq!(image.deep, Deep::of(&plain.raster).unwrap());
        assert!(less < more, "{less} {more}");
    }
    // What is cut short has the rows there are, and says so.
    let data = png(&image(2, 16, 20, 30, 3));
    let cut = decode_deep(&data[..data.len() * 2 / 3], limits, &mut 0).unwrap();
    assert!(!cut.complete);
    let (whole, cut) = (decode_deep(&data, limits, &mut 0).unwrap().deep, cut.deep);
    assert_eq!(cut.samples()[..600], whole.samples()[..600]);
    assert_eq!(cut.samples()[1740..], [0; 60]);
}

#[test]
fn limits_refuse_before_decoding() {
    // A header claiming 2^30 × 2^30 pixels, with no data behind it.
    let mut c = chunks(&png(&image(6, 16, 1, 1, 1)));
    c[0].1[..8].copy_from_slice(&[0x40, 0, 0, 0, 0x40, 0, 0, 0]);
    let huge = assemble(&c);
    let limits = Limits { max_side: u32::MAX, max_pixels: u64::MAX, ..Limits::default() };
    assert_eq!(
        decode(&huge, Limits::default()),
        Err(Error::TooLarge { width: 1 << 30, height: 1 << 30 })
    );
    // Within the size limits, the work it would take is refused before anything is allocated.
    assert_eq!(decode(&huge, limits), Err(Error::WorkLimit));
    let s = image(2, 8, 40, 30, 1);
    let tight = Limits { max_side: 39, ..Limits::default() };
    assert_eq!(decode(&png(&s), tight), Err(Error::TooLarge { width: 40, height: 30 }));
    let tight = Limits { max_pixels: 1199, ..Limits::default() };
    assert_eq!(decode(&png(&s), tight), Err(Error::TooLarge { width: 40, height: 30 }));
}

#[test]
fn work_is_charged_before_the_decode_and_reported_whatever_the_outcome() {
    let s = image(2, 8, 64, 64, 3);
    let data = png(&s);
    let mut plain = 0;
    let whole = decode_metered(&data, Limits::default(), &mut plain).unwrap();
    // At least a unit a sample written and two a byte unfiltered.
    assert!(plain >= 64 * 64 * 3 * 3, "{plain}");
    // Exactly the allowance decodes; one unit less does not, and what was refused is not reported as done.
    let limits = Limits { max_work: plain, ..Limits::default() };
    assert_eq!(decode(&data, limits).unwrap(), whole);
    let mut spent = 0;
    let limits = Limits { max_work: plain - 1, ..Limits::default() };
    assert_eq!(decode_metered(&data, limits, &mut spent), Err(Error::WorkLimit));
    assert!(spent > 0 && spent < plain, "{spent} of {plain}");
    // The probe pays for the walk alone.
    let walk = Limits { max_work: plain / 2, ..Limits::default() };
    assert!(probe(&data, walk).is_ok());

    // An ICC profile is charged for the most it could inflate to, before it is inflated.
    let mut bomb = image(0, 8, 1, 1, 1);
    let mut iccp = b"p\0\0".to_vec();
    iccp.extend(miniz_oxide::deflate::compress_to_vec_zlib(&vec![0u8; 32 << 20], 9));
    bomb.extra = vec![chunk(b"iCCP", &iccp)];
    let bomb = png(&bomb);
    let mut spent = 0;
    let info = decode_metered(&bomb, Limits::default(), &mut spent);
    assert!(info.is_ok());
    // 16 MiB at two units a byte, at least.
    assert!(spent >= (16 << 20) * 2, "{spent}");
    assert_eq!(probe(&bomb, Limits::default()).unwrap().icc, None, "past 16 MiB: left out");
    // The probe says so as well, whether it is allowed to do it or not.
    let mut work = 5;
    assert!(probe_metered(&bomb, Limits::default(), &mut work).is_ok());
    assert!(work >= (16 << 20) * 2 + 5 && work <= spent + 5, "{work} of {spent}");
    let mut refused = 0;
    let limits = Limits { max_work: 1 << 20, ..Limits::default() };
    assert_eq!(probe_metered(&bomb, limits, &mut refused), Err(Error::WorkLimit));
    assert!(refused > 0 && refused <= 1 << 20, "{refused}");
}

#[test]
fn damaged_image_data_decodes_to_where_it_breaks_and_says_so() {
    let s = image(2, 8, 16, 32, 5);
    let good = png(&s);
    let whole = decode(&good, Limits::default()).unwrap();
    let row = 16 * 3;
    let is_prefix = |image: &paranoid_png::Image| {
        let got = image.raster.samples();
        let rows = got.chunks(row).take_while(|r| r.iter().any(|&b| b != 0)).count();
        assert!(rows < 32, "some rows are missing");
        assert_eq!(got[..rows * row], whole.raster.samples()[..rows * row]);
        assert!(got[rows * row..].iter().all(|&b| b == 0), "the rest is zero");
        rows
    };

    // Data cut short in the middle of the stream: the rows before stand.
    let mut c = chunks(&good);
    let idat = c.iter().position(|(k, _)| k == b"IDAT").unwrap();
    let len = c[idat].1.len();
    c[idat].1.truncate(len / 2);
    let cut = decode(&assemble(&c), Limits::default()).unwrap();
    assert!(!cut.complete);
    assert!(is_prefix(&cut) > 0);

    // The file itself ends inside the data.
    let cut = decode(&good[..good.len() - 40], Limits::default()).unwrap();
    assert!(!cut.complete);
    is_prefix(&cut);

    // A bad filter type ends the image at that row (libpng: "bad adaptive filter value").
    let mut raw = common::filtered(&s, 16, 32, &s.samples);
    raw[(row + 1) * 10] = 5;
    let mut c = chunks(&good);
    c[idat].1 = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
    let bad = decode(&assemble(&c), Limits::default()).unwrap();
    assert!(!bad.complete);
    assert_eq!(is_prefix(&bad), 10);
    assert_eq!(libpng(&assemble(&c)), None);

    // A failing CRC on the second of two IDATs: the first's data stands, and the second's is used
    // as far as it goes, though from the damaged byte on it may be wrong.
    let mut split = s.clone();
    split.idat_size = 300;
    let mut data = png(&split);
    let c = chunks(&data);
    let first = c.iter().position(|(k, _)| k == b"IDAT").unwrap();
    let at = SIGNATURE.len() + c[..=first].iter().map(|(_, d)| d.len() + 12).sum::<usize>();
    data[at + 8] ^= 0xFF;
    let damaged = decode(&data, Limits::default()).unwrap();
    assert!(!damaged.complete);
    let right = |image: &paranoid_png::Image| {
        let rows = image.raster.samples().chunks(row).zip(whole.raster.samples().chunks(row));
        rows.take_while(|(a, b)| a == b).count()
    };
    assert!(right(&damaged) > 0);
    assert_eq!(libpng(&data), None);

    // One IDAT, damaged in its middle: the rows before the damage are right, where the whole
    // chunk was dropped until 2026-12-21. Its CRC alone damaged: every row is.
    let start = SIGNATURE.len() + 25 + 8;
    let mut data = good.clone();
    let middle = start + c_len(&good, b"IDAT") / 2;
    data[middle..middle + 8].fill(0xA5);
    let damaged = decode(&data, Limits::default()).unwrap();
    assert!(!damaged.complete);
    assert!(right(&damaged) >= 8, "{} rows are right", right(&damaged));
    let mut data = good.clone();
    data[start + c_len(&good, b"IDAT")] ^= 1;
    let doubted = decode(&data, Limits::default()).unwrap();
    assert!(!doubted.complete);
    assert_eq!(doubted.raster, whole.raster);
    // Damaged at its very start, nothing decodes: an error, not a black picture.
    let mut data = good.clone();
    data[start] = 0;
    assert!(
        matches!(decode(&data, Limits::default()), Err(Error::Corrupt(m)) if m.contains("no row"))
    );

    // A wrong zlib checksum on whole data is not damage.
    let mut c = chunks(&good);
    let n = c[idat].1.len();
    c[idat].1[n - 1] ^= 1;
    assert_eq!(decode(&assemble(&c), Limits::default()).unwrap(), whole);
}

/// The length of `data`'s first chunk of `kind`.
fn c_len(data: &[u8], kind: &[u8; 4]) -> usize {
    chunks(data).iter().find(|(k, _)| k == kind).unwrap().1.len()
}

/// One APNG frame to write: its spec (its own size and samples) and placement.
struct FrameSpec {
    spec: Spec,
    x: u32,
    y: u32,
    dispose: u8,
    blend: u8,
    delay: (u16, u16),
}

fn fctl(seq: u32, f: &FrameSpec) -> Vec<u8> {
    let mut d = seq.to_be_bytes().to_vec();
    for v in [f.spec.width, f.spec.height, f.x, f.y] {
        d.extend(v.to_be_bytes());
    }
    d.extend(f.delay.0.to_be_bytes());
    d.extend(f.delay.1.to_be_bytes());
    d.extend([f.dispose, f.blend]);
    chunk(b"fcTL", &d)
}

/// An APNG on `canvas` whose default image is `default`, a frame itself when `first` is set.
fn apng(canvas: &Spec, first: Option<&FrameSpec>, frames: &[FrameSpec], plays: u32) -> Vec<u8> {
    let count = frames.len() as u32 + u32::from(first.is_some());
    let mut out = SIGNATURE.to_vec();
    out.extend(ihdr(canvas, canvas.width, canvas.height));
    let mut actl = count.to_be_bytes().to_vec();
    actl.extend(plays.to_be_bytes());
    out.extend(chunk(b"acTL", &actl));
    out.extend(before_data(canvas));
    let mut seq = 0;
    if let Some(f) = first {
        out.extend(fctl(seq, f));
        seq += 1;
    }
    for part in compressed_parts(canvas, canvas.width, canvas.height, &canvas.samples) {
        out.extend(chunk(b"IDAT", &part));
    }
    for f in frames {
        out.extend(fctl(seq, f));
        seq += 1;
        for part in compressed_parts(&f.spec, f.spec.width, f.spec.height, &f.spec.samples) {
            let mut d = seq.to_be_bytes().to_vec();
            d.extend(part);
            out.extend(chunk(b"fdAT", &d));
            seq += 1;
        }
    }
    out.extend(chunk(b"IEND", &[]));
    out
}

/// The frame as a PNG of its own, for libpng.
fn as_png(canvas: &Spec, f: &Spec) -> Vec<u8> {
    let mut alone = canvas.clone();
    alone.width = f.width;
    alone.height = f.height;
    alone.samples.clone_from(&f.samples);
    alone.filters.clone_from(&f.filters);
    alone.idat_size = f.idat_size;
    png(&alone)
}

#[test]
fn apng_frames_decode_as_libpng_decodes_each_as_a_png() {
    for (colour, depth, interlace) in [(3, 4, false), (6, 8, true), (0, 16, false), (2, 8, false)] {
        let mut canvas = image(colour, depth, 20, 12, 7);
        canvas.interlace = interlace;
        canvas.trns = (colour == 3).then(|| vec![0, 128, 255]);
        let sub = |w, h, seed, x, y, dispose, blend| {
            let mut spec = image(colour, depth, w, h, seed);
            spec.interlace = interlace;
            spec.idat_size = 9;
            FrameSpec { spec, x, y, dispose, blend, delay: (1, 25) }
        };
        let first =
            FrameSpec { spec: canvas.clone(), x: 0, y: 0, dispose: 2, blend: 0, delay: (100, 0) };
        let frames =
            [sub(5, 4, 8, 3, 2, 1, 1), sub(20, 12, 9, 0, 0, 0, 0), sub(1, 1, 10, 19, 11, 2, 1)];
        for default_is_first in [true, false] {
            let data = apng(&canvas, default_is_first.then_some(&first), &frames, 3);
            let info = probe(&data, Limits::default()).unwrap();
            let animation = info.animation.unwrap();
            assert_eq!(animation.frames, 3 + u32::from(default_is_first));
            assert_eq!((animation.plays, animation.default_is_first), (3, default_is_first));
            // The default image is what decode gives, as viewers without APNG show it.
            let default = decode(&data, Limits::default()).unwrap();
            let (_, _, _, reference) = libpng(&as_png(&canvas, &canvas)).unwrap();
            assert_eq!(default.raster.samples(), reference.as_slice());

            let mut played = Frames::new(&data, Limits::default()).unwrap();
            assert_eq!(played.count(), frames.len() + usize::from(default_is_first));
            let expected: Vec<&FrameSpec> =
                default_is_first.then_some(&first).into_iter().chain(&frames).collect();
            for f in expected {
                let frame = played.next_frame().unwrap().unwrap();
                let (w, h, _, reference) = libpng(&as_png(&canvas, &f.spec)).unwrap();
                let size = frame.image.raster.size();
                assert_eq!((size.width(), size.height()), (w, h));
                assert_eq!(frame.image.raster.samples(), reference.as_slice());
                assert!(frame.image.complete);
                assert_eq!((frame.x, frame.y), (f.x, f.y));
                assert_eq!((frame.delay_num, frame.delay_den), f.delay);
                let dispose = [Dispose::None, Dispose::Background, Dispose::Previous];
                assert_eq!(frame.dispose, dispose[usize::from(f.dispose)]);
                assert_eq!(frame.blend, [Blend::Source, Blend::Over][usize::from(f.blend)]);
            }
            assert_eq!(played.next_frame(), Ok(None));
            assert!(played.spent() > 0);
        }
    }
}

#[test]
fn an_invalid_animation_leaves_the_default_image() {
    let canvas = image(2, 8, 8, 8, 1);
    let f =
        FrameSpec { spec: image(2, 8, 4, 4, 2), x: 2, y: 2, dispose: 0, blend: 0, delay: (1, 10) };
    let good = apng(&canvas, None, &[f], 0);
    assert!(Frames::new(&good, Limits::default()).is_ok());
    let still = decode(&good, Limits::default()).unwrap();
    let broken = |edit: &dyn Fn(&mut Chunks)| {
        let mut c = chunks(&good);
        edit(&mut c);
        let data = assemble(&c);
        assert_eq!(probe(&data, Limits::default()).unwrap().animation, None);
        assert!(matches!(Frames::new(&data, Limits::default()), Err(Error::Corrupt(_))));
        assert_eq!(decode(&data, Limits::default()).unwrap(), still);
    };
    let fctl_at = |c: &[([u8; 4], Vec<u8>)]| c.iter().position(|(k, _)| k == b"fcTL").unwrap();
    // A sequence number out of order.
    broken(&|c| {
        let i = fctl_at(c);
        c[i].1[3] = 5;
    });
    // A frame reaching past the canvas.
    broken(&|c| {
        let i = fctl_at(c);
        c[i].1[15] = 6;
    });
    // An unknown dispose_op and blend_op.
    broken(&|c| {
        let i = fctl_at(c);
        c[i].1[24] = 3;
    });
    broken(&|c| {
        let i = fctl_at(c);
        c[i].1[25] = 2;
    });
    // A first frame (before IDAT) that is not the whole canvas.
    let small =
        FrameSpec { spec: image(2, 8, 4, 4, 2), x: 0, y: 0, dispose: 0, blend: 0, delay: (1, 10) };
    let data = apng(&canvas, Some(&small), &[], 0);
    assert_eq!(probe(&data, Limits::default()).unwrap().animation, None);
    // A still PNG has no frames.
    assert!(matches!(Frames::new(&png(&canvas), Limits::default()), Err(Error::Unsupported(_))));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn a_damaged_png_never_panics_and_keeps_its_size(
        which in 0usize..4,
        flips in proptest::collection::vec((any::<usize>(), any::<u8>()), 1..12),
    ) {
        let specs = [image(3, 2, 9, 7, 1), image(6, 16, 5, 6, 2), image(0, 1, 17, 3, 3), image(2, 8, 8, 8, 4)];
        let mut spec = specs[which].clone();
        spec.interlace = which % 2 == 0;
        let mut data = png(&spec);
        let len = data.len();
        for (at, byte) in flips {
            data[at % len] = byte;
        }
        let limits = Limits { max_side: 4096, max_pixels: 1 << 20, max_work: 1 << 26 };
        if let Ok(image) = decode(&data, limits) {
            let info = probe(&data, limits).unwrap();
            prop_assert_eq!((image.raster.size().width(), image.raster.size().height()), (info.width, info.height));
            prop_assert_eq!(image.raster.channels(), info.channels());
        }
        if let Ok(mut frames) = Frames::new(&data, limits) {
            while let Ok(Some(_)) = frames.next_frame() {}
        }
    }
}

/// `data`'s chunks with `edit` applied, as a PNG.
fn edited(data: &[u8], edit: impl Fn(&mut Chunks)) -> Vec<u8> {
    let mut c = chunks(data);
    edit(&mut c);
    assemble(&c)
}

fn position(c: &Chunks, kind: &[u8; 4]) -> usize {
    c.iter().position(|(k, _)| k == kind).unwrap()
}

/// The bytes of chunk `index` in `data`, from its length field to its CRC.
fn chunk_span(data: &[u8], index: usize) -> std::ops::Range<usize> {
    let c = chunks(data);
    let start = SIGNATURE.len() + c[..index].iter().map(|(_, d)| d.len() + 12).sum::<usize>();
    start..start + c[index].1.len() + 12
}

#[test]
fn chunks_out_of_place_or_repeated_are_passed_over_as_libpng_does() {
    // Half a palette: indices 8 to 15 fall past it, so a second PLTE that was read would show.
    let mut s = image(3, 4, 4, 4, 1);
    s.palette.truncate(8);
    let good = png(&s);
    let whole = decode(&good, Limits::default()).unwrap();
    let same = |data: &[u8], what: &str| {
        assert_eq!(decode(data, Limits::default()).unwrap(), whole, "{what}");
    };
    // A second PLTE, and one after the image data, change nothing.
    same(
        &edited(&good, |c| {
            let at = position(c, b"PLTE") + 1;
            c.insert(at, (*b"PLTE", vec![9; 48]));
        }),
        "a second PLTE",
    );
    same(
        &edited(&good, |c| {
            let at = position(c, b"IEND");
            c.insert(at, (*b"PLTE", vec![9; 48]));
        }),
        "a PLTE after IDAT",
    );
    // tRNS after the data, or longer than the palette, or empty: passed over.
    for (place, alphas) in [("after", vec![0u8; 4]), ("before", vec![0u8; 17]), ("before", vec![])]
    {
        let data = edited(&good, |c| {
            let at = if place == "after" { position(c, b"IEND") } else { position(c, b"IDAT") };
            c.insert(at, (*b"tRNS", alphas.clone()));
        });
        assert!(!probe(&data, Limits::default()).unwrap().transparency, "{place} {alphas:?}");
        same(&data, "a tRNS passed over");
    }
    // A second tRNS: the first counts.
    let first = edited(&good, |c| {
        let at = position(c, b"IDAT");
        c.insert(at, (*b"tRNS", vec![0, 0]));
    });
    let twice = edited(&first, |c| {
        let at = position(c, b"IDAT");
        c.insert(at, (*b"tRNS", vec![255, 255]));
    });
    assert_eq!(decode(&twice, Limits::default()), decode(&first, Limits::default()));
    // Malformed palettes: an error for an indexed image, passed over for RGB.
    for bad in [vec![1u8; 47], vec![], vec![1u8; 257 * 3]] {
        let data = edited(&good, |c| {
            let at = position(c, b"PLTE");
            c[at].1.clone_from(&bad);
        });
        assert!(
            matches!(decode(&data, Limits::default()), Err(Error::Corrupt(_))),
            "{}",
            bad.len()
        );
        let rgb = png(&image(2, 8, 2, 2, 1));
        let with = edited(&rgb, |c| c.insert(1, (*b"PLTE", bad.clone())));
        assert_eq!(decode(&with, Limits::default()), decode(&rgb, Limits::default()));
    }
    // A palette in a grey image is passed over.
    let grey = png(&image(0, 8, 2, 2, 1));
    let with = edited(&grey, |c| c.insert(1, (*b"PLTE", vec![1; 6])));
    assert_eq!(decode(&with, Limits::default()), decode(&grey, Limits::default()));
    // Metadata after the image data, or repeated: the first, before IDAT, counts.
    let icc = |bytes: &[u8]| {
        let mut d = b"p\0\0".to_vec();
        d.extend(miniz_oxide::deflate::compress_to_vec_zlib(bytes, 6));
        d
    };
    let data = edited(&good, |c| {
        let at = position(c, b"IDAT");
        c.insert(at, (*b"iCCP", icc(b"first")));
        c.insert(at + 1, (*b"iCCP", icc(b"second")));
        c.insert(at + 1, (*b"cHRM", (1..=8u32).flat_map(u32::to_be_bytes).collect()));
        c.insert(at + 1, (*b"cHRM", vec![0; 31]));
        let end = position(c, b"IEND");
        c.insert(end, (*b"cHRM", (11..=18u32).flat_map(u32::to_be_bytes).collect()));
    });
    let info = probe(&data, Limits::default()).unwrap();
    assert_eq!(info.icc.as_deref(), Some(&b"first"[..]));
    assert_eq!(info.chromaticities, Some([1, 2, 3, 4, 5, 6, 7, 8]));
    let late = edited(&good, |c| {
        let end = position(c, b"IEND");
        c.insert(end, (*b"iCCP", icc(b"late")));
    });
    assert_eq!(probe(&late, Limits::default()).unwrap().icc, None);
}

#[test]
fn a_chunk_failing_its_crc_is_used_where_the_image_needs_it_and_passed_over_elsewhere() {
    let s = image(2, 8, 8, 8, 2);
    let good = png(&s);
    let whole = decode(&good, Limits::default()).unwrap();
    let flip = |data: &[u8], index: usize| {
        let mut out = data.to_vec();
        let span = chunk_span(data, index);
        out[span.end - 1] ^= 1;
        out
    };
    // A header or a PLTE that fails its CRC is used, and the image is not whole; a PLTE after the
    // data is passed over.
    let doubted = decode(&flip(&good, 0), Limits::default()).unwrap();
    assert_eq!((doubted.complete, &doubted.raster), (false, &whole.raster));
    assert_eq!(probe(&flip(&good, 0), Limits::default()), probe(&good, Limits::default()));
    let mut indexed = image(3, 8, 4, 4, 1);
    indexed.palette.truncate(256);
    let ip = png(&indexed);
    let plte = position(&chunks(&ip), b"PLTE");
    let doubted = decode(&flip(&ip, plte), Limits::default()).unwrap();
    assert!(!doubted.complete);
    assert_eq!(doubted.raster, decode(&ip, Limits::default()).unwrap().raster);
    let late = edited(&good, |c| {
        let end = position(c, b"IEND");
        c.insert(end, (*b"PLTE", vec![1; 6]));
    });
    let plte = position(&chunks(&late), b"PLTE");
    assert_eq!(decode(&flip(&late, plte), Limits::default()).unwrap(), whole);
    // An IDAT after the run has ended is passed over, whatever its CRC.
    let stray = edited(&good, |c| {
        let end = position(c, b"IEND");
        c.insert(end, (*b"tEXt", b"k\0v".to_vec()));
        c.insert(end + 1, (*b"IDAT", vec![1, 2, 3]));
    });
    let idat = chunks(&stray).iter().rposition(|(k, _)| k == b"IDAT").unwrap();
    assert_eq!(decode(&stray, Limits::default()).unwrap(), whole);
    assert_eq!(decode(&flip(&stray, idat), Limits::default()).unwrap(), whole);
    // IEND failing its CRC ends the walk, harmlessly.
    let iend = position(&chunks(&good), b"IEND");
    assert_eq!(decode(&flip(&good, iend), Limits::default()).unwrap(), whole);
}

#[test]
fn where_the_data_ends_decides_what_is_whole() {
    let s = image(2, 8, 8, 8, 3);
    let good = png(&s);
    let whole = decode(&good, Limits::default()).unwrap();
    let idat = position(&chunks(&good), b"IDAT");
    let span = chunk_span(&good, idat);
    // Inside the IDAT's CRC: every byte of data is there, but unchecked: not whole.
    let cut = decode(&good[..span.end - 2], Limits::default()).unwrap();
    assert!(!cut.complete);
    assert_eq!(cut.raster, whole.raster);
    // Inside the next chunk's header, straight after the run: not whole either.
    let cut = decode(&good[..span.end + 3], Limits::default()).unwrap();
    assert!(!cut.complete);
    // After another chunk has ended the run, a cut is harmless.
    let more = edited(&good, |c| {
        let end = position(c, b"IEND");
        c.insert(end, (*b"tEXt", b"k\0v".to_vec()));
    });
    let text = chunk_span(&more, position(&chunks(&more), b"tEXt"));
    assert_eq!(decode(&more[..text.end + 3], Limits::default()).unwrap(), whole);
    // A later IDAT, cut, after the run has ended: passed over.
    let mut later = more[..text.end].to_vec();
    later.extend(&chunk(b"IDAT", &[7; 40])[..20]);
    assert_eq!(decode(&later, Limits::default()).unwrap(), whole);
    // A length past the file's end, or past 2^31 - 1 (which no chunk's may be): the data that is
    // there is used. Of another chunk with such a length, nothing.
    for length in [0x7FFF_FFFFu32, 0x8000_0000, u32::MAX] {
        let mut data = good.clone();
        data[span.start..span.start + 4].copy_from_slice(&length.to_be_bytes());
        let image = decode(&data, Limits::default()).unwrap();
        assert!(!image.complete, "{length:x}");
        assert_eq!(image.raster, whole.raster, "all its data was there");
        let mut data = edited(&good, |c| c.insert(1, (*b"tEXt", b"k\0v".to_vec())));
        data[span.start..span.start + 4].copy_from_slice(&length.to_be_bytes());
        assert_eq!(decode(&data, Limits::default()).unwrap_err(), Error::Truncated);
    }
}

#[test]
fn header_fields_and_limits_hold_at_their_boundaries() {
    let good = png(&image(2, 8, 40, 30, 1));
    let unlimited = Limits { max_side: u32::MAX, max_pixels: u64::MAX, max_work: u64::MAX };
    let header = |w: u32, h: u32| {
        edited(&good, |c| {
            c[0].1[..4].copy_from_slice(&w.to_be_bytes());
            c[0].1[4..8].copy_from_slice(&h.to_be_bytes());
        })
    };
    for (w, h) in [(0, 5), (5, 0), (0x8000_0000, 5), (5, 0x8000_0000)] {
        assert!(matches!(probe(&header(w, h), unlimited), Err(Error::Corrupt(_))), "{w}x{h}");
    }
    let max = 0x7FFF_FFFF;
    let roomy = unlimited;
    assert!(probe(&header(max, 1), roomy).is_ok());
    assert!(probe(&header(1, max), roomy).is_ok());
    // Exactly at the limits: allowed.
    let exact = Limits { max_side: 40, max_pixels: 1200, ..Limits::default() };
    assert!(decode(&good, exact).is_ok());
    let exact = Limits { max_side: 1000, max_pixels: 1200, ..Limits::default() };
    assert!(decode(&good, exact).is_ok());
    assert_eq!(
        decode(&good, Limits { max_side: 1000, max_pixels: 1199, ..Limits::default() }),
        Err(Error::TooLarge { width: 40, height: 30 })
    );
    let tall = png(&image(2, 8, 30, 40, 1));
    assert!(decode(&tall, Limits { max_side: 40, ..Limits::default() }).is_ok());
    assert_eq!(
        decode(&tall, Limits { max_side: 39, ..Limits::default() }),
        Err(Error::TooLarge { width: 30, height: 40 })
    );
    // Walking the chunks is paid for: an allowance too small for the walk refuses the probe.
    assert_eq!(probe(&good, Limits { max_work: 10, ..Limits::default() }), Err(Error::WorkLimit));
}

#[test]
fn every_error_has_a_message() {
    let errors = [
        Error::Truncated,
        Error::Unsupported("u"),
        Error::Corrupt("c"),
        Error::TooLarge { width: 3, height: 4 },
        Error::WorkLimit,
        Error::OutOfMemory,
    ];
    let messages: std::collections::BTreeSet<String> =
        errors.iter().map(ToString::to_string).collect();
    assert_eq!(messages.len(), errors.len());
    assert!(messages.iter().all(|m| m.contains("PNG")));
    assert!(Error::TooLarge { width: 3, height: 4 }.to_string().contains("3×4"));
}

#[test]
fn animation_chunks_count_only_where_apng_puts_them() {
    let canvas = image(2, 8, 8, 8, 1);
    let f =
        FrameSpec { spec: image(2, 8, 4, 4, 2), x: 2, y: 2, dispose: 0, blend: 0, delay: (1, 10) };
    let good = apng(&canvas, None, &[f], 0);
    let animated = |data: &[u8]| probe(data, Limits::default()).unwrap().animation.is_some();
    assert!(animated(&good));
    // acTL after the image data, of the wrong length, or of no frames: no animation.
    let actl = position(&chunks(&good), b"acTL");
    let moved = edited(&good, |c| {
        let a = c.remove(actl);
        let end = position(c, b"IEND");
        c.insert(end, a);
    });
    assert!(!animated(&moved));
    assert!(!animated(&edited(&good, |c| c[actl].1.push(0))));
    assert!(!animated(&edited(&good, |c| c[actl].1[..4].copy_from_slice(&[0; 4]))));
    // A second acTL is passed over.
    let twice = edited(&good, |c| c.insert(actl + 1, (*b"acTL", vec![0, 0, 0, 9, 0, 0, 0, 1])));
    assert_eq!(probe(&twice, Limits::default()).unwrap().animation.unwrap().frames, 1);
    // Frame chunks without acTL are passed over: a still image.
    let still = edited(&good, |c| {
        c.remove(actl);
    });
    assert!(!animated(&still));
    assert!(matches!(Frames::new(&still, Limits::default()), Err(Error::Unsupported(_))));
    assert_eq!(decode(&still, Limits::default()), decode(&good, Limits::default()));
    // An fdAT before any image data belongs to no frame.
    let early = edited(&good, |c| {
        let fdat = position(c, b"fdAT");
        let d = c.remove(fdat);
        let fctl = position(c, b"fcTL");
        let fc = c.remove(fctl);
        let idat = position(c, b"IDAT");
        c.insert(idat, d);
        c.insert(idat, fc);
    });
    assert!(!animated(&early));
    // A frame of no height is invalid.
    let flat = edited(&good, |c| {
        let i = position(c, b"fcTL");
        c[i].1[8..12].copy_from_slice(&0u32.to_be_bytes());
    });
    assert!(!animated(&flat));
    // An fdAT failing its CRC, or cut short, damages its frame and only it.
    let mut frames = Frames::new(&good, Limits::default()).unwrap();
    let whole = frames.next_frame().unwrap().unwrap();
    let walked = frames.spent();
    assert!(walked > 4096, "a frame's fixed cost and its pixels are charged: {walked}");
    let fdat = position(&chunks(&good), b"fdAT");
    let span = chunk_span(&good, fdat);
    let mut bad = good.clone();
    bad[span.end - 1] ^= 1;
    let mut played = Frames::new(&bad, Limits::default()).unwrap();
    let doubted = played.next_frame().unwrap().unwrap();
    assert!(!doubted.image.complete);
    assert_eq!(doubted.image.raster, whole.image.raster, "its data was good: used, and doubted");
    // The same with its sequence number damaged: taken for the one due.
    bad[span.start + 8..span.start + 12].fill(0xEE);
    let mut played = Frames::new(&bad, Limits::default()).unwrap();
    assert_eq!(played.next_frame().unwrap().unwrap(), doubted);
    // Another chunk failing its CRC after the frame's data leaves the frame whole.
    let text = edited(&good, |c| {
        let end = position(c, b"IEND");
        c.insert(end, (*b"tEXt", b"k\0v".to_vec()));
    });
    let t = chunk_span(&text, position(&chunks(&text), b"tEXt"));
    let mut text = text;
    text[t.end - 1] ^= 1;
    let mut played = Frames::new(&text, Limits::default()).unwrap();
    assert!(played.next_frame().unwrap().unwrap().image.complete);
    let cut = &good[..span.start + 8 + 4 + (span.len() - 16) / 2];
    let mut played = Frames::new(cut, Limits::default()).unwrap();
    let frame = played.next_frame().unwrap().unwrap();
    assert!(!frame.image.complete);
    assert_ne!(frame.image.raster, whole.image.raster);
    assert_eq!(decode(cut, Limits::default()), decode(&good, Limits::default()));
}

#[test]
fn frames_can_own_their_data_and_live_as_long_as_they_like() {
    // As Cartouche plays an APNG: the frames boxed, owning an Arc of the file.
    let canvas = image(2, 8, 8, 8, 1);
    let f =
        FrameSpec { spec: image(2, 8, 4, 4, 2), x: 2, y: 2, dispose: 0, blend: 1, delay: (1, 10) };
    let bytes = apng(&canvas, None, &[f], 0);
    let mut borrowed = Frames::new(bytes.as_slice(), Limits::default()).unwrap();
    let owned: std::sync::Arc<[u8]> = bytes.clone().into();
    let mut frames = Frames::new(owned, Limits::default()).unwrap();
    let mut next: Box<dyn FnMut() -> Option<paranoid_png::Frame> + Send + 'static> =
        Box::new(move || frames.next_frame().unwrap());
    let first = next();
    assert!(first.is_some());
    assert_eq!(first, borrowed.next_frame().unwrap());
    assert_eq!(next(), None);
}

/// Every (left, up, corner) the Paeth predictor can see, decoded and compared with the
/// specification's form. The rows above run through every ordered pair of bytes (a de Bruijn
/// sequence: the Lyndon words of lengths 1 and 2 in order, closed by its first byte), so (corner,
/// up) takes all 65 536 values along a row. Under each, a Paeth row whose output is all `k`
/// makes `k` the left byte: 256 such pairs of rows see all 2^24 inputs.
#[test]
fn paeth_predicts_as_the_specification_for_every_input() {
    let mut up = Vec::new();
    for i in 0u16..256 {
        up.push(i as u8);
        for j in i + 1..256 {
            up.extend([i as u8, j as u8]);
        }
    }
    up.push(0);
    let mut seen = vec![false; 1 << 16];
    for pair in up.windows(2) {
        seen[usize::from(pair[0]) << 8 | usize::from(pair[1])] = true;
    }
    assert!(seen.iter().all(|&s| s), "the rows above miss a pair");
    let width = up.len();
    let (mut raw, mut expected) = (Vec::new(), Vec::new());
    for k in 0..=255u8 {
        raw.push(0);
        raw.extend_from_slice(&up);
        expected.extend_from_slice(&up);
        raw.push(4);
        raw.push(k.wrapping_sub(paeth(0, up[0], 0)));
        for x in 1..width {
            raw.push(k.wrapping_sub(paeth(k, up[x], up[x - 1])));
        }
        expected.extend(std::iter::repeat_n(k, width));
    }
    let mut header = (width as u32).to_be_bytes().to_vec();
    header.extend_from_slice(&512u32.to_be_bytes());
    // 8-bit grey, deflate, adaptive filtering, not interlaced.
    header.extend_from_slice(&[8, 0, 0, 0, 0]);
    let mut data = SIGNATURE.to_vec();
    data.extend(chunk(b"IHDR", &header));
    // Stored blocks: compressing 33 MB costs more than the test in a debug build.
    data.extend(chunk(b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 0)));
    data.extend(chunk(b"IEND", &[]));
    let image = decode(&data, Limits::default()).unwrap();
    assert!(image.complete);
    let got = image.raster.samples();
    if let Some(at) = got.iter().zip(&expected).position(|(g, e)| g != e) {
        let (y, x) = (at / width, at % width);
        panic!(
            "Paeth differs at row {y}, column {x}: left {}, up {}, corner {}",
            y / 2,
            up[x],
            up[x.saturating_sub(1)]
        );
    }
}
