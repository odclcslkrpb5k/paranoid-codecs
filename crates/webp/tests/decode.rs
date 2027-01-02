//! What a WebP file may be besides right: cut short, damaged, too large, or made to do harm; and the parts of
//! a file around its picture.
#![expect(
    clippy::unwrap_used,
    clippy::as_conversions,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::disallowed_methods,
    reason = "a test: small files made here, where a failure is a test failure"
)]

mod scattered;

use paranoid_webp::{Channels, Error, Frames, Limits, decode, decode_metered, probe};

fn chunk(name: [u8; 4], data: &[u8]) -> Vec<u8> {
    let odd = if data.len() % 2 == 1 { vec![0] } else { vec![] };
    [&name[..], &(data.len() as u32).to_le_bytes(), data, &odd].concat()
}

fn riff(chunks: &[Vec<u8>]) -> Vec<u8> {
    let inside = [b"WEBP".to_vec(), chunks.concat()].concat();
    chunk(*b"RIFF", &inside)
}

/// Bits, the lowest of each byte first.
#[derive(Default)]
struct Writer(Vec<bool>);

impl Writer {
    fn put(&mut self, value: u32, bits: u32) -> &mut Self {
        self.0.extend((0..bits).map(|i| value >> i & 1 == 1));
        self
    }

    fn bytes(&self) -> Vec<u8> {
        let byte = |bits: &[bool]| (0u8..).zip(bits).fold(0, |v, (i, &bit)| v | u8::from(bit) << i);
        self.0.chunks(8).map(byte).collect()
    }
}

/// A lossless image's head.
fn head(width: u32, height: u32, alpha: bool) -> Writer {
    let mut out = Writer::default();
    out.put(0x2F, 8).put(width - 1, 14).put(height - 1, 14).put(u32::from(alpha), 1).put(0, 3);
    out
}

/// A prefix code of one symbol, which takes no bits; and of two.
fn one(out: &mut Writer, symbol: u32) {
    out.put(1, 1).put(0, 1).put(1, 1).put(symbol, 8);
}

fn two(out: &mut Writer, first: u32, second: u32) {
    out.put(1, 1).put(1, 1).put(1, 1).put(first, 8).put(second, 8);
}

/// An image of one colour: green, red, blue, alpha.
fn plain(width: u32, height: u32, colour: [u32; 4]) -> Vec<u8> {
    let mut out = head(width, height, colour[3] < 255);
    // No transforms, no cache, one group.
    out.put(0, 3);
    for v in colour {
        one(&mut out, v);
    }
    one(&mut out, 0);
    riff(&[chunk(*b"VP8L", &out.bytes())])
}

fn known(name: &str) -> Vec<u8> {
    std::fs::read(format!("/opt/webp-tests/{name}")).unwrap()
}

#[test]
fn a_picture_of_one_colour_takes_a_few_bytes() {
    let image = decode(&plain(300, 200, [1, 2, 3, 255]), Limits::default()).unwrap();
    assert!(image.complete && image.raster.channels() == Channels::RGB);
    assert_eq!(image.raster.samples().len(), 180_000);
    assert!(image.raster.samples().chunks(3).all(|pixel| pixel == [2, 1, 3]));
    let image = decode(&plain(3, 2, [1, 2, 3, 70]), Limits::default()).unwrap();
    assert!(image.raster.samples().chunks(4).all(|pixel| pixel == [2, 1, 3, 70]));
}

#[test]
fn a_file_cut_short_is_shown_as_far_as_it_goes() {
    for name in ["lossless1.webp", "lossy_alpha1.webp", "vp80-00-comprehensive-003.webp"] {
        let data = known(name);
        let whole = decode(&data, Limits::default()).unwrap();
        assert!(whole.complete);
        let line = whole.raster.size().width() as usize * whole.raster.channels().count();
        let mut last = 0;
        for tenth in 1..10 {
            let Ok(image) = decode(&data[..data.len() * tenth / 10], Limits::default()) else {
                continue;
            };
            assert!(!image.complete, "{name}, {tenth} tenths");
            let (ours, all) = (image.raster.samples(), whole.raster.samples());
            // Rows that are there are right but for the last, whose edges the next would smooth; and
            // what is not there is nothing.
            let rows = ours.chunks(line).zip(all.chunks(line)).take_while(|(a, b)| a == b).count();
            assert!(rows >= last, "{name}, {tenth} tenths: {rows} rows after {last}");
            last = rows;
        }
        assert!(last > 20, "{name}: {last} rows");
        // Anywhere at all it is no harm.
        for len in (0..data.len().min(3000)).step_by(7) {
            let info = probe(&data[..len], Limits::default());
            assert!(info.is_ok() || decode(&data[..len], Limits::default()).is_err());
        }
    }
}

#[test]
fn damage_does_no_harm() {
    let limits = Limits { max_work: 1 << 30, ..Limits::default() };
    let mut random = 0x9E37_79B9u32;
    for name in [
        "lossless_vec_1_7.webp",
        "lossless4.webp",
        "lossy_alpha3.webp",
        "vp80-05-sharpness-1430.webp",
    ] {
        let Ok(good) = std::fs::read(format!("/opt/webp-tests/{name}")) else { continue };
        for _ in 0..60 {
            let mut data = good.clone();
            for _ in 0..3 {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                let at = 12 + random as usize % (data.len() - 12).min(400);
                data[at] = (random >> 24) as u8;
            }
            if let Ok(image) = decode(&data, limits) {
                let size = image.raster.size();
                let count = size.pixels() as usize * image.raster.channels().count();
                assert_eq!(image.raster.samples().len(), count);
            }
        }
    }
}

#[test]
fn limits_are_applied_before_anything_is_made() {
    let data = plain(2000, 1000, [1, 2, 3, 255]);
    let small = Limits { max_side: 1999, ..Limits::default() };
    assert_eq!(decode(&data, small), Err(Error::TooLarge { width: 2000, height: 1000 }));
    let few = Limits { max_pixels: 1_999_999, ..Limits::default() };
    assert_eq!(decode(&data, few), Err(Error::TooLarge { width: 2000, height: 1000 }));
    assert_eq!(probe(&data, few), Err(Error::TooLarge { width: 2000, height: 1000 }));
    // With as much work as it takes, and with less.
    for data in [data, known("lossy_alpha2.webp"), known("lossless2.webp")] {
        let mut work = 0;
        decode_metered(&data, Limits::default(), &mut work).unwrap();
        let with = |max_work| decode(&data, Limits { max_work, ..Limits::default() }).map(|_| ());
        assert_eq!(with(work), Ok(()));
        assert_eq!(with(work - 1), Err(Error::WorkLimit));
        assert_eq!(with(1000), Err(Error::WorkLimit));
    }
}

#[test]
fn prefix_codes_that_are_none_are_refused() {
    let with = |codes: &dyn Fn(&mut Writer)| {
        let mut out = head(8, 8, false);
        out.put(0, 3);
        codes(&mut out);
        out.put(0, 64 - 32).put(0, 32).put(0, 32);
        decode(&riff(&[chunk(*b"VP8L", &out.bytes())]), Limits::default())
    };
    let rest = |out: &mut Writer| {
        for _ in 0..4 {
            one(out, 0);
        }
    };
    // Two symbols of a bit each are a code; 64 zeros are the first.
    let image = with(&|out| {
        two(out, 5, 9);
        rest(out);
    });
    assert!(image.unwrap().raster.samples().chunks(3).all(|pixel| pixel == [0, 5, 0]));
    // Of lengths: none at all; and three of one bit, more than there is room for; and one of two alone.
    for lengths in [vec![], vec![(17, 1), (18, 1), (0, 1)], vec![(17, 2), (18, 2)]] {
        let order = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        let wrong = with(&|out| {
            out.put(0, 1).put(15, 4);
            for symbol in order {
                out.put(lengths.iter().find(|one| one.0 == symbol).map_or(0, |one| one.1), 3);
            }
            rest(out);
        });
        assert!(matches!(wrong, Err(Error::Corrupt(_))), "{lengths:?}: {wrong:?}");
    }
    // A colour from before the picture; the picture then ends where it begins.
    let before = with(&|out| {
        // Green: a copy of one pixel, from its nearest distance.
        out.put(0, 1).put(0, 4).put(0, 3).put(0, 3).put(1, 3).put(1, 3);
        rest(out);
    });
    assert!(before.map_or(true, |image| !image.complete));
}

#[test]
fn a_file_says_what_it_is_and_has() {
    let picture = plain(6, 4, [1, 2, 3, 255]);
    let own = picture[12..].to_vec();
    let extended = |flags: u8, width: u8, more: &[Vec<u8>]| {
        let head = chunk(*b"VP8X", &[flags, 0, 0, 0, width - 1, 0, 0, 3, 0, 0]);
        riff(&[vec![head], more.to_vec()].concat())
    };
    let data = extended(
        0x2C,
        6,
        &[
            chunk(*b"ICCP", b"profile"),
            own.clone(),
            chunk(*b"EXIF", b"exif"),
            chunk(*b"XMP ", b"<x/>"),
        ],
    );
    let info = probe(&data, Limits::default()).unwrap();
    assert_eq!((info.width, info.height, info.alpha), (6, 4, false));
    assert_eq!(info.icc.as_deref(), Some(&b"profile"[..]));
    assert_eq!(info.exif.as_deref(), Some(&b"exif"[..]));
    assert_eq!(info.xmp.as_deref(), Some(&b"<x/>"[..]));
    assert_eq!((info.animation, decode(&data, Limits::default()).unwrap().complete), (None, true));
    // One of another size than its picture; and what is no WebP.
    assert!(matches!(probe(&extended(0, 7, &[own]), Limits::default()), Err(Error::Corrupt(_))));
    assert!(matches!(probe(&[b'x'; 40], Limits::default()), Err(Error::Corrupt(_))));
    assert_eq!(probe(b"RIFF", Limits::default()), Err(Error::Truncated));
    assert_eq!(probe(&riff(&[]), Limits::default()), Err(Error::Truncated));
}

#[test]
fn frames_outside_the_whole_are_passed_over() {
    let own = plain(6, 4, [1, 2, 3, 128])[12..].to_vec();
    let frame = |x: u8, width: u8, picture: &[u8]| {
        let head = [x / 2, 0, 0, 0, 0, 0, width - 1, 0, 0, 3, 0, 0, 40, 0, 0, 3];
        chunk(*b"ANMF", &[&head[..], picture].concat())
    };
    let data = riff(&[
        chunk(*b"VP8X", &[0x12, 0, 0, 0, 9, 0, 0, 3, 0, 0]),
        chunk(*b"ANIM", &[1, 2, 3, 4, 5, 0]),
        frame(6, 6, &own),
        frame(4, 5, &own),
        chunk(*b"ANMF", &[0; 9]),
        frame(4, 6, &[]),
        frame(4, 6, &own),
    ]);
    let info = probe(&data, Limits::default()).unwrap().animation.unwrap();
    assert_eq!((info.frames, info.plays, info.background), (5, 5, [3, 2, 1, 4]));
    let mut frames = Frames::new(&data, Limits::default()).unwrap();
    let frame = frames.next_frame().unwrap().unwrap();
    assert_eq!((frame.x, frame.y, frame.duration, frame.image.complete), (4, 0, 40, true));
    assert_eq!(frames.next_frame(), Ok(None));
    // By itself, where it stands, and clear beside it.
    let image = decode(&data, Limits::default()).unwrap();
    for (i, pixel) in image.raster.samples().chunks(4).enumerate() {
        assert_eq!(pixel, if i % 10 < 4 { [0; 4] } else { [2, 1, 3, 128] });
    }
}

#[test]
fn prefix_codes_take_no_more_memory_than_an_image_needs() {
    // 65536 parts, each with codes of 15 bits, whose tables are far larger than what describes them.
    let (width, height) = (4096, 4096);
    let mut out = head(width, height, false);
    out.put(0, 1).put(0, 1).put(1, 1).put(0, 3);
    // Which part each square of four pixels has: by its green and red, all of them different.
    out.put(0, 1);
    let flat = |out: &mut Writer| {
        // Every symbol of 256 eight bits long: the lengths' own code has only 8.
        out.put(0, 1).put(8, 4);
        for symbol in [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8] {
            out.put(u32::from(symbol == 8), 3);
        }
        out.put(0, 1);
    };
    // (Green needs 280 symbols: 256 of eight bits, by a code of two lengths, and 24 of none.)
    out.put(0, 1).put(8, 4);
    for symbol in [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8] {
        out.put(u32::from(symbol == 8 || symbol == 0), 3);
    }
    out.put(0, 1);
    for k in 0..280 {
        out.put(u32::from(k < 256), 1);
    }
    flat(&mut out);
    one(&mut out, 0);
    one(&mut out, 0);
    one(&mut out, 0);
    for part in 0..1u32 << 20 {
        let number = part & 0xFFFF;
        out.put((number & 0xFF).reverse_bits() >> 24, 8).put((number >> 8).reverse_bits() >> 24, 8);
    }
    // The codes: for each of the five the same, with one symbol of each length up to 14 and two of 15.
    let mut each = Writer::default();
    each.put(0, 1).put(15, 4);
    for symbol in [17u32, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15] {
        each.put(
            if symbol == 0 || symbol > 15 {
                0
            } else if symbol == 15 {
                3
            } else {
                4
            },
            3,
        );
    }
    each.put(1, 1).put(1, 3).put(14, 4);
    // (Fourteen of four bits in order, then the one of three.)
    for length in 1..=16u32 {
        let (code, bits) = if length >= 15 { (0, 3) } else { (length + 1, 4) };
        each.put(u32::reverse_bits(code) >> (32 - bits), bits);
    }
    let codes: Vec<bool> = (0..5).flat_map(|_| each.0.clone()).collect();
    for _ in 0..1u32 << 16 {
        out.0.extend(&codes);
    }
    let data = riff(&[chunk(*b"VP8L", &out.bytes())]);
    let image = decode(&data, Limits::default());
    assert_eq!(image, Err(Error::Corrupt("more prefix codes than any image needs")));
}

/// A prefix code of these two green symbols, one bit each, the smaller first; and of its other four codes
/// one symbol each.
fn green_of(out: &mut Writer, first: u32, second: u32, distance: u32) {
    // (Symbols past 255 need their lengths written: each 0 or 1, by a code of one bit.)
    out.put(0, 1).put(0, 4).put(0, 3).put(0, 3).put(1, 3).put(1, 3).put(0, 1);
    for symbol in 0..280 {
        out.put(u32::from(symbol == first || symbol == second), 1);
    }
    for symbol in [7, 8, 255, distance] {
        one(out, symbol);
    }
}

#[test]
fn a_copy_from_nowhere_ends_the_picture_where_it_is() {
    // Green 5, or a copy: how long and from how far the numbers after it say.
    let with = |symbol: u32, distance: u32, steps: &[u32]| {
        let mut out = head(6, 2, false);
        out.put(0, 3);
        green_of(&mut out, 5, symbol, distance);
        for &step in steps {
            out.put(step, 1);
        }
        out.put(0, 32);
        let image = decode(&riff(&[chunk(*b"VP8L", &out.bytes())]), Limits::default()).unwrap();
        let known =
            image.raster.samples().chunks(3).take_while(|&pixel| pixel == [7, 5, 8]).count();
        (known, image.complete)
    };
    // A copy of one pixel (256) or four (259), from the one to the left (1 is the second nearest).
    assert_eq!(with(256, 1, &[0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]), (12, true));
    assert_eq!(with(259, 1, &[0, 1, 1, 0, 0, 0]), (12, true));
    // The first pixel has none before it.
    assert_eq!(with(256, 1, &[1, 0, 0]), (0, false));
    // Four more than there is room for: the rows before stand.
    assert_eq!(with(259, 1, &[0, 1, 1, 0, 1]), (6, false));
    // The one above (0 is the nearest): there is none in the first row.
    assert_eq!(with(256, 0, &[0, 0, 0, 0, 0, 1]), (0, false));
    assert_eq!(with(256, 0, &[0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1]), (12, true));
}

#[test]
fn limits_are_as_exact_as_they_say() {
    let data = plain(20, 10, [1, 2, 3, 255]);
    let with = |max_side, max_pixels| {
        probe(&data, Limits { max_side, max_pixels, ..Limits::default() }).is_ok()
    };
    assert!(with(20, 200) && !with(19, 200) && !with(20, 199));
    let tall = plain(10, 20, [1, 2, 3, 255]);
    let with = |max_side| probe(&tall, Limits { max_side, ..Limits::default() }).is_ok();
    assert!(with(20) && !with(19));
    assert!(format!("{}", Error::TooLarge { width: 7, height: 9 }).contains("7×9"));
    // Work is no less than there are pixels, whatever the file; and frames count it as well.
    for data in
        [plain(300, 200, [1, 2, 3, 255]), known("lossy_alpha1.webp"), known("lossless1.webp")]
    {
        let info = probe(&data, Limits::default()).unwrap();
        let mut work = 0;
        decode_metered(&data, Limits::default(), &mut work).unwrap();
        let pixels = u64::from(info.width) * u64::from(info.height);
        assert!(work > pixels * 4, "{work} for {pixels}");
        let mut frames = Frames::new(&data, Limits::default()).unwrap();
        // (A unit a byte to find what is in the file; its first twelve are its head.)
        assert_eq!(frames.size(), (info.width, info.height));
        assert_eq!(frames.spent(), data.len() as u64 - 12);
        frames.next_frame().unwrap().unwrap();
        assert!(frames.spent() > pixels * 4);
        assert_eq!(frames.next_frame(), Ok(None));
    }
}

#[test]
fn a_frame_cut_short_says_so() {
    let own = plain(6, 4, [1, 2, 3, 128])[12..].to_vec();
    let head = [0, 0, 0, 0, 0, 0, 5, 0, 0, 3, 0, 0, 40, 0, 0, 0];
    let data = riff(&[
        chunk(*b"VP8X", &[0x12, 0, 0, 0, 5, 0, 0, 3, 0, 0]),
        chunk(*b"ANIM", &[0; 6]),
        chunk(*b"ANMF", &[&head[..], &own].concat()),
    ]);
    let complete = |data: &[u8]| {
        let mut frames = Frames::new(data, Limits::default()).unwrap();
        frames.next_frame().unwrap().map(|frame| frame.image.complete)
    };
    assert_eq!(complete(&data), Some(true));
    // (One byte less: the byte that makes the length even, which the frame's length counts.)
    assert_eq!(complete(&data[..data.len() - 1]), Some(false));
    // Not begun as a WebP is, in either half.
    for at in [0, 8] {
        let mut wrong = data.clone();
        wrong[at] = b'x';
        assert!(matches!(probe(&wrong, Limits::default()), Err(Error::Corrupt(_))));
    }
}

#[test]
fn a_picture_whose_data_stops_is_not_whole_though_its_lengths_are_right() {
    for (name, kind) in [("lossless1.webp", *b"VP8L"), ("vp80-00-comprehensive-003.webp", *b"VP8 ")]
    {
        let data = known(name);
        let at = data.windows(4).position(|name| name == kind).unwrap() + 8;
        let own = &data[at..];
        let whole = decode(&data, Limits::default()).unwrap();
        for part in [3, 5, 7] {
            let short = riff(&[chunk(kind, &own[..own.len() * part / 10])]);
            let image = decode(&short, Limits::default()).unwrap();
            assert!(!image.complete, "{name}, {part} tenths");
            // Its last rows are nothing, not what might be made of nothing.
            let line = image.raster.size().width() as usize * image.raster.channels().count();
            let rows = image.raster.samples().rchunks(line);
            let empty = rows.take_while(|row| row.iter().all(|&v| v == 0)).count();
            assert!(empty > 0, "{name}, {part} tenths");
            // And those there are are right, but for the last sixteen that a next row would smooth.
            let known = image.raster.samples().len() - (empty + 16) * line;
            assert_eq!(image.raster.samples()[..known], whole.raster.samples()[..known]);
        }
    }
}

#[test]
fn a_still_picture_has_one_frame_whatever_lies_beside_it() {
    let own = plain(6, 4, [1, 2, 3, 128])[12..].to_vec();
    let head = [0, 0, 0, 0, 0, 0, 5, 0, 0, 3, 0, 0, 40, 0, 0, 0];
    let frame = chunk(*b"ANMF", &[&head[..], &own].concat());
    // (Without the flag of an animation.)
    let size = chunk(*b"VP8X", &[0x10, 0, 0, 0, 5, 0, 0, 3, 0, 0]);
    let data = riff(&[size, own, frame.clone(), frame]);
    assert_eq!(probe(&data, Limits::default()).unwrap().animation, None);
    let mut frames = Frames::new(&data, Limits::default()).unwrap();
    assert!(frames.next_frame().unwrap().is_some());
    assert_eq!(frames.next_frame(), Ok(None));
}

/// What a viewer keeps while an animation plays: nothing in it borrows.
struct Player {
    frames: Frames<std::sync::Arc<[u8]>>,
}

#[test]
fn frames_may_own_their_data() {
    let frame = |x: u8, colour: [u32; 4], time: u8| {
        let own = plain(6, 4, colour)[12..].to_vec();
        let head = [x / 2, 0, 0, 0, 0, 0, 5, 0, 0, 3, 0, 0, time, 0, 0, 0];
        chunk(*b"ANMF", &[&head[..], &own].concat())
    };
    let mut data = riff(&[
        chunk(*b"VP8X", &[0x12, 0, 0, 0, 9, 0, 0, 3, 0, 0]),
        chunk(*b"ANIM", &[1, 2, 3, 4, 5, 0]),
        frame(0, [1, 2, 3, 128], 40),
        // (Of an odd length, so a byte comes after it.)
        chunk(*b"none", &[7; 5]),
        frame(4, [4, 5, 6, 255], 50),
        frame(2, [7, 8, 9, 0], 60),
    ]);
    // What is past the end the file says it has is none of it, though it looks like a frame.
    data.extend(frame(0, [9, 9, 9, 255], 70));
    let still = plain(6, 4, [1, 2, 3, 128]);
    for (data, count) in [(data, 3), (still, 1)] {
        let mut player =
            Player { frames: Frames::new(data.clone().into(), Limits::default()).unwrap() };
        assert_eq!(player.frames.info(), &probe(&data, Limits::default()).unwrap());
        let mut lent = Frames::new(&data, Limits::default()).unwrap();
        let mut seen = Vec::new();
        while let Some(frame) = player.frames.next_frame().unwrap() {
            assert_eq!(lent.next_frame().unwrap().as_ref(), Some(&frame));
            seen.push((frame.x, frame.duration));
        }
        assert_eq!(player.frames.next_frame(), Ok(None));
        assert_eq!(seen.len(), count);
        assert!(count == 1 || seen == [(0, 40), (4, 50), (2, 60)], "{seen:?}");
    }
}

#[test]
fn a_file_of_many_chunks_is_paid_for() {
    // Nothing but chunks of nothing, and behind them a picture.
    let picture = plain(3, 2, [1, 2, 3, 255])[12..].to_vec();
    let data = riff(&[chunk(*b"none", &[]).repeat(10_000), picture]);
    let with = |max_work| Limits { max_work, ..Limits::default() };
    assert!(probe(&data, with(80_100)).is_ok());
    assert_eq!(probe(&data, with(70_000)), Err(Error::WorkLimit));
    assert_eq!(Frames::new(&data, with(70_000)).err(), Some(Error::WorkLimit));
    // What was refused is counted, so that one budget for many files is used up.
    let mut work = 0;
    assert_eq!(decode_metered(&data, with(70_000), &mut work), Err(Error::WorkLimit));
    assert!(work > 70_000, "{work}");
}

#[test]
fn pixels_cost_more_where_the_codes_lie_far_apart() {
    let work = |side| {
        let mut work = 0;
        decode_metered(&scattered::scattered(side, 200), Limits::default(), &mut work).unwrap();
        work
    };
    // The codes are the same, so the difference is the pixels'. Tables of 3 MB make each 25 units dearer than the 16
    // or so that one costs.
    let each = (work(256) - work(64)) / (256 * 256 - 64 * 64);
    assert!((38..60).contains(&each), "{each}");
}

#[test]
fn alpha_that_stops_early_is_opaque_from_there_on() {
    let data = known("vp80-00-comprehensive-003.webp");
    let info = probe(&data, Limits::default()).unwrap();
    let (width, height) = (info.width as usize, info.height as usize);
    let side = |v: u32| (v - 1).to_le_bytes()[..3].to_vec();
    let sizes = [vec![0x10, 0, 0, 0], side(info.width), side(info.height)].concat();
    // Not compressed; each is what it is more than the one before it, or than the one above: all are 100.
    for filter in [1, 2, 3] {
        let mut alpha = vec![0; 1 + width * 10 + 3];
        (alpha[0], alpha[1]) = (filter << 2, 100);
        let chunks = [chunk(*b"VP8X", &sizes), chunk(*b"ALPH", &alpha), data[12..].to_vec()];
        let image = decode(&riff(&chunks), Limits::default()).unwrap();
        assert!(!image.complete);
        let own: Vec<u8> = image.raster.samples().chunks(4).map(|pixel| pixel[3]).collect();
        assert_eq!(own.len(), width * height);
        assert!(own[..width * 10].iter().all(|&v| v == 100), "filter {filter}");
        assert!(own[width * 10..].iter().all(|&v| v == 255), "filter {filter}");
    }
}
