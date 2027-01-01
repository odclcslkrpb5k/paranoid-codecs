//! What is written is read again, by our own reader and by `FFmpeg`.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic,
    reason = "tests panic"
)]
use paranoid_png::{ColourType, Limits};
use paranoid_topng::{
    Effort, Error, Facts, Form, Mastering, Picture, Pixels, Samples, Writer, encode,
};
use std::process::Command;

/// Numbers by lot (xorshift64).
struct Lot(u64);

impl Lot {
    fn next(&mut self, below: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        u32::try_from((self.0 >> 9) % u64::from(below.max(1))).unwrap()
    }

    fn byte(&mut self) -> u8 {
        u8::try_from(self.next(256)).unwrap()
    }
}

/// Each pixel as red, green, blue and how opaque it is, whatever it is made of.
fn full<T: Copy>(own: &[T], count: usize, opaque: T) -> Vec<[T; 4]> {
    own.chunks(count)
        .map(|own| match *own {
            [grey] => [grey, grey, grey, opaque],
            [grey, clear] => [grey, grey, grey, clear],
            [r, g, b] => [r, g, b, opaque],
            [r, g, b, clear] => [r, g, b, clear],
            _ => panic!("{count}"),
        })
        .collect()
}

fn effort(lot: &mut Lot) -> Effort {
    [Effort::Fast, Effort::Normal, Effort::Small][usize::try_from(lot.next(3)).unwrap()]
}

/// What our own reader makes of a file, and its form.
fn read(file: &[u8]) -> (Vec<[u8; 4]>, ColourType, u8) {
    let info = paranoid_png::probe(file, Limits::default()).unwrap();
    let own = paranoid_png::decode(file, Limits::default()).unwrap();
    assert!(own.complete);
    let count = own.raster.channels().count();
    (full(own.raster.samples(), count, 255), info.colour, info.bit_depth)
}

/// What `FFmpeg` makes of it, in pixels of this kind. It is not to say anything of it.
fn read_by_another(file: &[u8], kind: &str, name: &str) -> Vec<u8> {
    let path = format!("{}/{name}-{}.png", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::write(&path, file).unwrap();
    let own = Command::new("ffmpeg")
        .args(["-v", "warning", "-i", &path])
        .args(["-f", "rawvideo", "-pix_fmt", kind, "-"])
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(
        own.status.success() && own.stderr.is_empty(),
        "{name}: {}",
        String::from_utf8_lossy(&own.stderr)
    );
    own.stdout
}

/// Pictures of few colours and of many, grey or not, opaque or not.
#[test]
fn whole_pictures() {
    let mut lot = Lot(5);
    for turn in 0..600u32 {
        let (width, height) = (1 + lot.next(60), 1 + lot.next(30));
        let few = [1, 2, 3, 4, 5, 16, 17, 256, 257, 2000][usize::try_from(lot.next(10)).unwrap()];
        let (is_grey, is_opaque) = (lot.next(3) == 0, lot.next(2) == 0);
        let colours: Vec<[u8; 4]> = (0..few)
            .map(|_| {
                let [r, g, b, clear] = [0; 4].map(|_| lot.byte());
                let clear = if is_opaque { 255 } else { clear };
                if is_grey { [r, r, r, clear] } else { [r, g, b, clear] }
            })
            .collect();
        let channels = u8::try_from(1 + turn % 4).unwrap();
        let mut samples = Vec::new();
        for _ in 0..width * height {
            let [r, g, b, clear] = colours[usize::try_from(lot.next(few)).unwrap()];
            let kept = [&[r][..], &[r, clear], &[r, g, b], &[r, g, b, clear]];
            samples.extend_from_slice(kept[usize::from(channels) - 1]);
        }
        let wide: Vec<u16> = samples.iter().map(|own| u16::from(*own) * 257).collect();
        let is_wide = turn % 5 == 0;
        let given = if is_wide { Samples::Sixteen(&wide) } else { Samples::Eight(&samples) };
        let picture = Picture { width, height, channels, samples: given };
        let file = encode(&picture, &Facts::default(), effort(&mut lot)).unwrap();
        let wanted = full(&samples, channels.into(), 255);
        let (own, _, _) = read(&file);
        assert!(own == wanted, "{turn}");
        if turn % 30 == 0 {
            let other = read_by_another(&file, "rgba", "whole");
            let wanted = wanted.concat();
            assert!(other == wanted, "{turn}");
        }
    }
}

/// The smallest form that has all of a picture.
#[test]
fn what_says_nothing_is_left_out() {
    let form = |channels: u8, samples: &[u8], facts: &Facts<'_>| {
        let width = u32::try_from(samples.len()).unwrap() / u32::from(channels);
        let picture = Picture { width, height: 1, channels, samples: Samples::Eight(samples) };
        let (own, colour, depth) = read(&encode(&picture, facts, Effort::Fast).unwrap());
        assert_eq!(own, full(samples, channels.into(), 255));
        (colour, depth)
    };
    let none = Facts::default();
    let many = |count: u8, last: [u8; 3]| -> Vec<u8> {
        (0..=255u8)
            .flat_map(|own| [own, own, own, 255][..count.into()].to_vec())
            .chain(last)
            .collect()
    };
    assert_eq!(form(3, &[1, 2, 3, 1, 2, 3], &none), (ColourType::Indexed, 1));
    assert_eq!(form(3, &[1, 2, 3, 1, 2, 4, 9, 9, 9], &none), (ColourType::Indexed, 2));
    assert_eq!(form(1, &[1, 2, 3, 4, 5], &none), (ColourType::Indexed, 4));
    assert_eq!(form(1, &many(1, [0; 3]), &none), (ColourType::Grey, 8));
    assert_eq!(form(3, &many(3, [7; 3]), &none), (ColourType::Grey, 8));
    assert_eq!(form(3, &many(3, [7, 7, 8]), &none), (ColourType::Rgb, 8));
    // (Many colours that are all as red as can be, and not all opaque.)
    let clear: Vec<u8> = (0..300u16)
        .flat_map(|own| [255, own.to_le_bytes()[0], 7, if own < 256 { 200 } else { 255 }])
        .collect();
    assert_eq!(form(4, &clear, &none), (ColourType::Rgba, 8));
    // With a profile of colours grey stays what it is; and with one of grey there is no palette.
    let icc = Facts { icc: Some(b"a profile"), ..none };
    assert_eq!(form(3, &many(3, [7; 3]), &icc), (ColourType::Indexed, 8));
    assert_eq!(form(1, &[1, 2, 3, 4, 5], &icc), (ColourType::Grey, 8));
}

/// Pictures of 16 bits, of which each says more than 8 do.
#[test]
fn sixteen_bits() {
    let mut lot = Lot(9);
    for channels in 1..=4u8 {
        let count = 50 * 20 * u32::from(channels);
        let samples: Vec<u16> =
            (0..count).map(|_| u16::try_from(lot.next(65_536)).unwrap()).collect();
        let samples_given = Samples::Sixteen(&samples);
        let picture = Picture { width: 50, height: 20, channels, samples: samples_given };
        let file = encode(&picture, &Facts::default(), Effort::Normal).unwrap();
        assert_eq!(read(&file).2, 16);
        let other = read_by_another(&file, "rgba64le", &format!("sixteen{channels}"));
        let other: Vec<u16> =
            other.as_chunks::<2>().0.iter().map(|own| u16::from_le_bytes(*own)).collect();
        assert!(other == full(&samples, channels.into(), u16::MAX).concat(), "{channels}");
    }
}

/// All forms that there are, row by row.
#[test]
fn rows_of_every_form() {
    let mut lot = Lot(2);
    let palette: Vec<[u8; 4]> = (0..256).map(|_| [0; 4].map(|_| lot.byte())).collect();
    for (pixels, depths) in [
        (Pixels::Grey, &[1u8, 2, 4, 8, 16][..]),
        (Pixels::GreyAlpha, &[8, 16]),
        (Pixels::Rgb, &[8, 16]),
        (Pixels::Rgba, &[8, 16]),
        (Pixels::Palette(&palette), &[1, 2, 4, 8]),
    ] {
        for depth in depths {
            for width in [1u32, 7, 8, 9, 300] {
                let most = 1u32 << depth;
                let used = &palette[..usize::try_from(most.min(256)).unwrap()];
                let (pixels, count) = match pixels {
                    Pixels::Palette(_) => (Pixels::Palette(used), 1usize),
                    Pixels::Grey => (pixels, 1),
                    Pixels::GreyAlpha => (pixels, 2),
                    Pixels::Rgb => (pixels, 3),
                    Pixels::Rgba => (pixels, 4),
                };
                let form = Form { width, height: 40, pixels, depth: *depth };
                let mut file = Vec::new();
                let facts = Facts::default();
                let mut writer = Writer::new(&form, &facts, effort(&mut lot), &mut file).unwrap();
                let (mut all, mut wanted) = (Vec::new(), Vec::new());
                for _ in 0..40 {
                    let row: Vec<u16> = (0..usize::try_from(width).unwrap() * count)
                        .map(|_| u16::try_from(lot.next(most)).unwrap())
                        .collect();
                    let small: Vec<u8> = row.iter().map(|own| own.to_le_bytes()[0]).collect();
                    let own =
                        if *depth == 16 { Samples::Sixteen(&row) } else { Samples::Eight(&small) };
                    writer.row(own, &mut file).unwrap();
                    all.extend_from_slice(&small);
                    wanted
                        .extend(row.iter().map(|own| own.to_be_bytes()[usize::from(*depth < 16)]));
                }
                writer.finish(&mut file).unwrap();
                let wanted = match pixels {
                    Pixels::Palette(own) => all.iter().map(|at| own[usize::from(*at)]).collect(),
                    _ if *depth < 8 => {
                        let wide: Vec<u8> = all
                            .iter()
                            .map(|own| own * u8::try_from(255 / (most - 1)).unwrap())
                            .collect();
                        full(&wide, count, 255)
                    }
                    // (Our reader gives the upper half of 16 bits, or what is nearest: compared with `FFmpeg` above.)
                    _ if *depth == 16 => continue,
                    Pixels::Grey | Pixels::GreyAlpha | Pixels::Rgb | Pixels::Rgba => {
                        full(&wanted, count, 255)
                    }
                };
                assert!(read(&file).0 == wanted, "{pixels:?} {depth} {width}");
            }
        }
    }
}

/// All that can be told of a picture is found again, each once and where the standard wants it.
#[test]
fn what_is_told() {
    let icc = b"not a profile, but nobody looks".repeat(9);
    let facts = Facts {
        cicp: Some([9, 16, 0, 1]),
        icc: Some(&icc),
        srgb: Some(1),
        gamma: Some(45_455),
        chromaticities: Some([31_270, 32_900, 64_000, 33_000, 30_000, 60_000, 15_000, 6_000]),
        mastering: Some(Mastering {
            colours: [35_400, 14_600, 8_500, 39_850, 6_550, 2_300, 15_635, 16_450],
            brightest: 10_000_000,
            darkest: 1,
        }),
        light: Some([10_000_000, 4_000_000]),
        density: Some((3780, 3781, true)),
        exif: Some(b"II*\0\x08\0\0\0\0\0\0\0\0\0"),
        xmp: Some("<x:xmpmeta/>"),
    };
    let samples = [1, 2, 3, 0, 4, 5, 6, 255];
    let picture = Picture { width: 2, height: 1, channels: 4, samples: Samples::Eight(&samples) };
    let file = encode(&picture, &facts, Effort::Normal).unwrap();
    let info = paranoid_png::probe(&file, Limits::default()).unwrap();
    assert_eq!((info.cicp, info.gamma, info.srgb), (facts.cicp, facts.gamma, None));
    assert_eq!(info.icc.as_deref(), facts.icc);
    assert_eq!(info.chromaticities, facts.chromaticities);
    assert_eq!(info.density.map(|own| (own.x, own.y, own.unit)), Some((3780, 3781, 1)));
    assert_eq!(
        (info.exif.as_deref(), info.xmp.as_deref()),
        (facts.exif, Some(&b"<x:xmpmeta/>"[..]))
    );
    let mut names = Vec::new();
    let mut rest = &file[8..];
    while let Some((size, after)) = rest.split_first_chunk::<4>() {
        names.push(String::from_utf8(after[..4].to_vec()).unwrap());
        rest = &after[usize::try_from(u32::from_be_bytes(*size)).unwrap() + 8..];
    }
    let wanted = "IHDR cICP iCCP mDCV cLLI gAMA cHRM PLTE tRNS pHYs eXIf iTXt IDAT IEND";
    assert_eq!(names.join(" "), wanted);
    let at = file.windows(4).position(|own| own == b"mDCV").unwrap();
    assert_eq!(file[at + 4..at + 8], [0x8A, 0x48, 0x39, 0x08]);
    assert_eq!(file[at + 20..at + 28], [0, 0x98, 0x96, 0x80, 0, 0, 0, 1]);
    // (`FFmpeg` has nothing to say against any of it.)
    assert_eq!(read_by_another(&file, "rgba", "told").len(), 8);
    // Without a profile it can be said to be sRGB.
    let facts = Facts { srgb: Some(1), density: Some((1, 2, false)), ..Facts::default() };
    let info = encode(&picture, &facts, Effort::Normal).unwrap();
    let info = paranoid_png::probe(&info, Limits::default()).unwrap();
    assert_eq!((info.srgb, info.density.map(|own| own.unit)), (Some(1), Some(0)));
}

/// What no PNG can have is refused, and a row that is wrong can be given again.
#[test]
fn what_there_is_not() {
    let none = Facts::default();
    let new = |width: u32, height: u32, pixels: Pixels<'_>, depth: u8, facts: &Facts<'_>| {
        let form = Form { width, height, pixels, depth };
        Writer::new(&form, facts, Effort::Fast, &mut Vec::new()).err()
    };
    assert_eq!(new(1, 1, Pixels::Rgb, 8, &none), None);
    for (width, height) in [(0, 1), (1, 0), (1 << 31, 1), (1, 1 << 31)] {
        assert_eq!(new(width, height, Pixels::Grey, 1, &none), Some(Error::BadSize));
    }
    for (pixels, depth) in
        [(Pixels::Rgb, 4), (Pixels::Palette(&[[0; 4]]), 16), (Pixels::Grey, 3), (Pixels::Grey, 0)]
    {
        assert_eq!(new(1, 1, pixels, depth, &none), Some(Error::BadDepth));
    }
    assert_eq!(new(1, 1, Pixels::Palette(&[]), 8, &none), Some(Error::BadPalette));
    assert_eq!(new(1, 1, Pixels::Palette(&[[0; 4]; 5]), 2, &none), Some(Error::BadPalette));
    for facts in [
        Facts { srgb: Some(4), ..none },
        Facts { cicp: Some([1, 1, 1, 1]), ..none },
        Facts { cicp: Some([1, 1, 0, 2]), ..none },
        Facts { density: Some((0, 1, true)), ..none },
    ] {
        assert_eq!(new(1, 1, Pixels::Grey, 8, &facts), Some(Error::BadFacts));
    }
    let form = Form { width: 3, height: 1, pixels: Pixels::Palette(&[[9; 4]; 3]), depth: 8 };
    let mut file = Vec::new();
    let mut writer = Writer::new(&form, &none, Effort::Fast, &mut file).unwrap();
    for wrong in [
        Samples::Eight(&[0, 1]),
        Samples::Eight(&[0, 1, 3]),
        Samples::Sixteen(&[0, 1, 2]),
        Samples::Eight(&[0; 4]),
    ] {
        assert_eq!(writer.row(wrong, &mut file), Err(Error::BadSamples));
    }
    writer.row(Samples::Eight(&[0, 1, 2]), &mut file).unwrap();
    assert_eq!(writer.row(Samples::Eight(&[0, 1, 2]), &mut file), Err(Error::BadRows));
    writer.finish(&mut file).unwrap();
    assert_eq!(read(&file).0, [[9; 4]; 3]);
    let writer = Writer::new(&form, &none, Effort::Fast, &mut file).unwrap();
    assert_eq!(writer.finish(&mut file), Err(Error::BadRows));
    for (channels, samples) in [(3, &[0u8; 5][..]), (0, &[]), (5, &[0; 10]), (3, &[0; 7])] {
        let picture = Picture { width: 2, height: 1, channels, samples: Samples::Eight(samples) };
        assert_eq!(encode(&picture, &none, Effort::Fast), Err(Error::BadSamples));
    }
}
