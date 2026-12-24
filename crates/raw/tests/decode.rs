//! Raw files made here: every way a preview is kept in, in both orders of numbers; damage, loops and limits.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    reason = "a test: small files made here, where a failure is a test failure"
)]

use paranoid_raw::{Error, Limits, decode, decode_metered, probe};

/// A grey JPEG of this size, all of one shade, with `exif` in it. (Blocks of nothing but their first number.)
fn jpeg(width: u16, height: u16, exif: &[u8]) -> Vec<u8> {
    let part = |mark: u8, inside: &[u8]| {
        let len = u16::try_from(inside.len() + 2).unwrap().to_be_bytes();
        [&[0xFF, mark][..], &len, inside].concat()
    };
    let mut out = vec![0xFF, 0xD8];
    if !exif.is_empty() {
        out.extend(part(0xE1, &[b"Exif\0\0", exif].concat()));
    }
    out.extend(part(0xDB, &[vec![0], vec![1; 64]].concat()));
    let (w, h) = (width.to_be_bytes(), height.to_be_bytes());
    out.extend(part(0xC0, &[8, h[0], h[1], w[0], w[1], 1, 1, 0x11, 0]));
    // One code each: a difference of nothing; the end of a block.
    let one = |class: u8| [vec![class, 1], vec![0; 15], vec![0]].concat();
    out.extend([part(0xC4, &one(0)), part(0xC4, &one(0x10))].concat());
    out.extend(part(0xDA, &[1, 1, 0, 0, 63, 0]));
    let blocks = usize::from(width.div_ceil(8)) * usize::from(height.div_ceil(8));
    // (Two bits a block, and ones to the end of the byte.)
    let bits = 2 * blocks;
    let mut coded = vec![0u8; bits / 8];
    if !bits.is_multiple_of(8) {
        coded.push(0xFF >> (bits % 8));
    }
    out.extend(coded);
    out.extend([0xFF, 0xD9]);
    out
}

/// A TIFF-like file being made: its order, and its bytes.
struct Tiff {
    big: bool,
    out: Vec<u8>,
}

type Entry = (u16, u16, Vec<u32>);

impl Tiff {
    fn new(big: bool, mark: &[u8]) -> Self {
        Self { big, out: [mark, &[0; 4]].concat() }
    }

    fn word(&self, v: u16) -> [u8; 2] {
        if self.big { v.to_be_bytes() } else { v.to_le_bytes() }
    }

    fn long(&self, v: u32) -> [u8; 4] {
        if self.big { v.to_be_bytes() } else { v.to_le_bytes() }
    }

    /// Puts bytes in; where they are.
    fn put(&mut self, bytes: &[u8]) -> u32 {
        let at = self.out.len();
        self.out.extend(bytes);
        u32::try_from(at).unwrap()
    }

    /// A directory of these entries, and what comes after it. (Kinds 3 and 4: words and longs.)
    fn directory(&mut self, entries: &[Entry], next: u32) -> u32 {
        let mut rows = Vec::new();
        for (tag, kind, values) in entries {
            let mut inside: Vec<u8> = values
                .iter()
                .flat_map(|&v| match kind {
                    1 | 7 => vec![u8::try_from(v).unwrap()],
                    3 => self.word(u16::try_from(v).unwrap()).to_vec(),
                    _ => self.long(v).to_vec(),
                })
                .collect();
            if inside.len() > 4 {
                let at = self.put(&inside);
                inside = self.long(at).to_vec();
            }
            inside.resize(4, 0);
            rows.extend(
                [&self.word(*tag)[..], &self.word(*kind), &self.long(long(values.len())), &inside]
                    .concat(),
            );
        }
        let head = self.word(u16::try_from(entries.len()).unwrap());
        let end = self.long(next);
        self.put(&[&head[..], &rows, &end].concat())
    }

    fn done(mut self, first: u32) -> Vec<u8> {
        let first = self.long(first);
        self.out.splice(4..8, first);
        self.out
    }
}

fn long(v: usize) -> u32 {
    u32::try_from(v).unwrap()
}

/// Sizes and orientation of what is found.
fn seen(data: &[u8]) -> (Vec<(u32, u32)>, u8) {
    let info = probe(data, Limits::default()).unwrap();
    (info.previews.iter().map(|one| (one.width, one.height)).collect(), info.orientation)
}

#[test]
fn directories_lead_to_previews() {
    for big in [false, true] {
        let mark: &[u8] = if big { b"MM\0*" } else { b"II*\0" };
        let mut file = Tiff::new(big, mark);
        let all = [jpeg(1200, 80, &[]), jpeg(160, 120, &[]), jpeg(40, 30, &[]), jpeg(24, 8, &[])];
        let places = all.each_ref().map(|one| (file.put(one), long(one.len())));
        // In a strip; by the two tags for that; in one of EXIF's; in the directory after the first.
        let strip =
            [(0x103, 3, vec![6]), (0x111, 4, vec![places[0].0]), (0x117, 4, vec![places[0].1])];
        let within = file.directory(&strip, 0);
        let sensor = file.directory(&[(0x103, 3, vec![7]), (0x106, 3, vec![32_803])], 0);
        let tags = |i: usize| vec![(0x201, 4, vec![places[i].0]), (0x202, 4, vec![places[i].1])];
        let exif = file.directory(&tags(2), 0);
        let next = file.directory(&tags(3), 0);
        let first = [
            vec![(0x112, 3, vec![6]), (0x14A, 4, vec![within, sensor]), (0x8769, 4, vec![exif])],
            tags(1),
        ];
        let first = file.directory(&first.concat(), next);
        let data = file.done(first);
        assert_eq!(seen(&data), (vec![(1200, 80), (160, 120), (40, 30), (24, 8)], 6), "{big}");
        let image = decode(&data, Some((30, 30)), Limits::default()).unwrap();
        assert!(image.complete && image.orientation == 6);
        assert_eq!((image.raster.size().width(), image.raster.samples().len()), (40, 1200));
    }
}

#[test]
fn a_tiff_is_raw_when_it_says_so() {
    let one = jpeg(1200, 8, &[]);
    let with = |mark: &[u8], more: &[Entry]| {
        let mut file = Tiff::new(false, mark);
        let at = file.put(&one);
        let tags = vec![(0x201, 4, vec![at]), (0x202, 4, vec![long(one.len())])];
        let first = file.directory(&[more, &tags].concat(), 0);
        probe(&file.done(first), Limits::default()).map(|info| info.previews.len())
    };
    assert_eq!(with(b"II*\0", &[]), Err(Error::NotRaw));
    assert_eq!(with(b"II*\0", &[(0x106, 3, vec![2]), (0x103, 3, vec![1])]), Err(Error::NotRaw));
    for (tag, kind, value) in [
        (0x106, 3, 32_803),
        (0x106, 3, 34_892),
        (0x103, 3, 32_767),
        (0x103, 3, 34_713),
        (0x103, 3, 65_535),
        (0xC612, 1, 1),
        (0x828E, 1, 0),
    ] {
        assert_eq!(with(b"II*\0", &[(tag, kind, vec![value])]), Ok(1), "{tag:#x}: {value}");
    }
    for mark in [&b"IIRO"[..], b"IIRS", b"IIU\0"] {
        assert_eq!(with(mark, &[]), Ok(1), "{mark:?}");
    }
    // By what comes after the beginning.
    for (own, more) in [(&b"CR\x02\0"[..], 0), (b"IIII", 0)] {
        let mut data = [&b"II*\0\0\0\0\0"[..], own, &[more; 4]].concat();
        data.extend(&one);
        assert_eq!(seen(&data).0, [(1200, 8)]);
    }
    for none in [&b""[..], b"II", b"II*\0", b"\xFF\xD8\xFF\xE0", b"GIF89a, and so on", b"FUJIFILM"]
    {
        assert_eq!(probe(none, Limits::default()), Err(Error::NotRaw), "{none:?}");
    }
}

#[test]
fn panasonics_and_fujis_and_canons_ways() {
    // Among a tag's values.
    let one = jpeg(1400, 16, &[]);
    let mut file = Tiff::new(false, b"IIU\0");
    let values = one.iter().map(|&v| v.into()).collect();
    let first = file.directory(&[(0x2E, 7, values), (0x112, 3, vec![8])], 0);
    assert_eq!(seen(&file.done(first)), (vec![(1400, 16)], 8));

    // At a place the beginning gives; its own EXIF says how it is turned.
    let mut exif = Tiff::new(true, b"MM\0*");
    let first = exif.directory(&[(0x10F, 3, vec![1]), (0x112, 3, vec![3])], 0);
    let one = jpeg(1100, 8, &exif.done(first));
    let mut data = b"FUJIFILMCCD-RAW 0201".to_vec();
    data.resize(84, 0);
    data.extend([100u32.to_be_bytes(), long(one.len()).to_be_bytes()].concat());
    data.resize(100, 0);
    data.extend(&one);
    assert_eq!(seen(&data), (vec![(1100, 8)], 3));

    // Boxes: a thumbnail and EXIF in one of Canon's own, a track, and the preview after all.
    let own = |name: &[u8], inside: &[u8]| {
        [&(long(inside.len()) + 8).to_be_bytes()[..], name, inside].concat()
    };
    let mut exif = Tiff::new(false, b"II*\0");
    let first = exif.directory(&[(0x112, 3, vec![6])], 0);
    let small = own(b"THMB", &[&[0; 16][..], &jpeg(160, 120, &[])].concat());
    let canon = own(b"uuid", &[&[7; 16][..], &own(b"CMT1", &exif.done(first)), &small].concat());
    let (large, middle) = (jpeg(2000, 16, &[]), jpeg(1620, 16, &[]));
    let build = |at: usize, wide: bool| {
        let sizes = [&[0; 4][..], &long(large.len()).to_be_bytes(), &1u32.to_be_bytes()].concat();
        let place = if wide {
            own(
                b"co64",
                &[&[0, 0, 0, 0, 0, 0, 0, 1][..], &u64::from(long(at)).to_be_bytes()].concat(),
            )
        } else {
            own(b"stco", &[&[0, 0, 0, 0, 0, 0, 0, 1][..], &long(at).to_be_bytes()].concat())
        };
        let track = own(b"stbl", &[own(b"stsz", &sizes), place].concat());
        let track = own(b"trak", &own(b"mdia", &own(b"minf", &track)));
        let preview = own(b"PRVW", &[&[0; 16][..], &middle].concat());
        [
            own(b"ftyp", b"crx \0\0\0\x01"),
            own(b"moov", &[canon.clone(), track].concat()),
            own(b"uuid", &[&[9; 24][..], &preview].concat()),
            // (To the end of the file.)
            [&[0; 4][..], b"mdat", &large].concat(),
        ]
        .concat()
    };
    for wide in [false, true] {
        let at = build(0, wide).len() - large.len();
        assert_eq!(seen(&build(at, wide)), (vec![(2000, 16), (1620, 16), (160, 120)], 6), "{wide}");
    }
}

#[test]
fn a_file_is_searched_when_its_structure_gives_nothing_large() {
    // In a maker's own place, which nothing leads to; and small ones are found there too, once.
    let (large, small) = (jpeg(3000, 8, &[]), jpeg(160, 8, &[]));
    let mut file = Tiff::new(true, b"MMOR");
    let at = file.put(&small);
    file.put(&large);
    // Lossless ones are what a sensor saw, and others are no JPEGs.
    let mut lossless = jpeg(4000, 8, &[]);
    let frame = lossless.windows(2).position(|two| two == [0xFF, 0xC0]).unwrap();
    lossless[frame + 1] = 0xC3;
    file.put(&lossless);
    file.put(&[0xFF, 0xD8, 0xFF, 0xD8, 0xFF, 0xDB, 0, 1]);
    let first = file.directory(&[(0x201, 4, vec![at]), (0x202, 4, vec![long(small.len())])], 0);
    let data = file.done(first);
    assert_eq!(seen(&data).0, [(3000, 8), (160, 8)]);
    // One cut short is shown as far as it goes.
    let end = data.windows(large.len()).position(|part| part == large).unwrap() + large.len();
    let image = decode(&data[..end - 40], None, Limits::default()).unwrap();
    assert!(!image.complete && image.raster.size().width() == 3000);
    // Nothing in it at all.
    let empty = Tiff::new(false, b"IIRO").done(0);
    assert_eq!(probe(&empty, Limits::default()), Err(Error::NoPreview));
}

#[test]
fn loops_and_damage_end() {
    // Directories that lead to each other and to themselves.
    let mut file = Tiff::new(false, b"IIRO");
    let at = 8;
    file.directory(&[(0x14A, 4, vec![at, at, 8, 1_000_000]), (0x8769, 4, vec![at])], at);
    let data = file.done(at);
    assert_eq!(probe(&data, Limits::default()), Err(Error::NoPreview));
    // A whole file, cut and changed anywhere: an answer each time.
    let one = jpeg(1200, 8, &[]);
    let mut file = Tiff::new(true, b"MMOR");
    let at = file.put(&one);
    let first = file.directory(&[(0x201, 4, vec![at]), (0x202, 4, vec![long(one.len())])], 0);
    let good = file.done(first);
    for i in 0..good.len() {
        let _cut = decode(&good[..i], None, Limits::default());
        for v in [0, 1, 0x7F, 0xFF] {
            let mut data = good.clone();
            data[i] = v;
            if let Ok(info) = probe(&data, Limits::default()) {
                assert!(info.previews.iter().all(|one| one.width > 0 && one.height > 0));
                let _whole =
                    decode(&data, None, Limits { max_pixels: 1 << 20, ..Limits::default() });
            }
        }
    }
}

#[test]
fn limits_are_applied_before_anything_is_made() {
    let one = jpeg(1200, 80, &[]);
    let mut file = Tiff::new(false, b"IIRO");
    let at = file.put(&one);
    let first = file.directory(&[(0x201, 4, vec![at]), (0x202, 4, vec![long(one.len())])], 0);
    let data = file.done(first);
    let mut work = 0;
    decode_metered(&data, None, Limits::default(), &mut work).unwrap();
    let with = |max_side, max_pixels, max_work| {
        decode(&data, None, Limits { max_side, max_pixels, max_work }).map(|_| ())
    };
    let large = Err(Error::TooLarge { width: 1200, height: 80 });
    assert_eq!(with(1200, 96_000, work), Ok(()));
    assert_eq!((with(1199, 96_000, work), with(1200, 95_999, work)), (large, large));
    assert_eq!(with(1200, 96_000, work - 1), Err(Error::WorkLimit));
    for max_work in 0..200 {
        let mut work = 0;
        let limits = Limits { max_work, ..Limits::default() };
        assert_eq!(decode_metered(&data, None, limits, &mut work), Err(Error::WorkLimit));
        assert!(work <= max_work);
    }
}

#[test]
fn errors_say_what_they_are() {
    let large = Error::TooLarge { width: 71, height: 72 }.to_string();
    assert!(large.contains("71") && large.contains("72"), "{large}");
    assert!(Error::Preview("this").to_string().ends_with("this"));
    assert_ne!(Error::NotRaw.to_string(), Error::NoPreview.to_string());
}
