//! Subtitles that are pictures: made here, and read as `FFmpeg` reads them; and what it does not tell, by hand.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: small numbers and made pictures, where a failure is a test failure"
)]

use paranoid_film::{Kind, Reader};
use paranoid_subtitles::Error;
use paranoid_subtitles::pictures::{Decoder, Event, Limits, Matrix};
use std::fmt::Write;
use std::process::Command;
use std::time::Duration;

/// The same numbers each time, as if by lot (xorshift).
struct Lot(u32);

impl Lot {
    fn below(&mut self, most: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as usize % most
    }
}

/// Pixels in lines so long, with a number for each.
#[derive(Clone)]
struct Picture {
    width: usize,
    pixels: Vec<u8>,
}

impl Picture {
    fn height(&self) -> usize {
        self.pixels.len() / self.width
    }

    /// In runs, of up to so many numbers.
    fn drawn(lot: &mut Lot, (width, height): (usize, usize), numbers: usize) -> Self {
        let mut pixels = Vec::new();
        let mut most = 1;
        while pixels.len() < width * height {
            if pixels.is_empty() || lot.below(4000) == 0 {
                most = [1, 2, 9, 70, 600][lot.below(5)];
            }
            let (long, own) = (1 + lot.below(most), lot.below(numbers) as u8);
            pixels.extend(std::iter::repeat_n(own, long));
        }
        pixels.truncate(width * height);
        Self { width, pixels }
    }

    /// Runs of the same number in each line: how many, and which.
    fn runs(line: &[u8]) -> impl Iterator<Item = (usize, u8)> {
        line.chunk_by(|a, b| a == b).map(|own| (own.len(), own[0]))
    }

    /// As discs of high definition have them.
    fn coded(&self) -> Vec<u8> {
        let mut all = Vec::new();
        for line in self.pixels.chunks(self.width) {
            for (long, own) in Self::runs(line) {
                let (high, low) = ((long >> 8) as u8, long as u8);
                match (own, long) {
                    (1.., 1..3) => all.extend(std::iter::repeat_n(own, long)),
                    (0, ..64) => all.extend([0, low]),
                    (0, _) => all.extend([0, 0x40 | high, low]),
                    (_, ..64) => all.extend([0, 0x80 | low, own]),
                    _ => all.extend([0, 0xC0 | high, low, own]),
                }
            }
            all.extend([0, 0]);
        }
        all
    }

    /// As DVDs have them: with every other line, from this one on.
    fn halves(&self, from: usize) -> Vec<u8> {
        let mut all = Vec::new();
        for line in self.pixels.chunks(self.width).skip(from).step_by(2) {
            let mut four = Vec::new();
            let mut left = line.len();
            for (mut long, own) in Self::runs(line) {
                left -= long;
                if left == 0 {
                    // (To the end of the line.)
                    four.extend([0, 0, 0, own]);
                    break;
                }
                while long > 0 {
                    let few = long.min(255);
                    let code = few << 2 | usize::from(own);
                    let count = match few {
                        ..4 => 1,
                        4..16 => 2,
                        16..64 => 3,
                        _ => 4,
                    };
                    four.extend((0..count).rev().map(|by| (code >> (4 * by) & 15) as u8));
                    long -= few;
                }
            }
            all.extend(four.chunks(2).map(|own| own[0] << 4 | own.get(1).copied().unwrap_or(0)));
        }
        all
    }
}

/// A piece of a set, by its kind.
fn piece(kind: u8, own: &[u8]) -> Vec<u8> {
    [&[kind], &(own.len() as u16).to_be_bytes()[..], own].concat()
}

/// Something that a set shows: which, whether it is forced, where, and which part of it.
type Shown = (u16, bool, [u16; 2], Option<[u16; 4]>);

fn set(canvas: (u16, u16), state: u8, list: u8, shown: &[Shown]) -> Vec<u8> {
    let mut own = [canvas.0.to_be_bytes(), canvas.1.to_be_bytes()].concat();
    own.extend([0x10, 0, 7, state, 0, list, shown.len() as u8]);
    for (id, is_forced, place, part) in shown {
        own.extend(id.to_be_bytes());
        own.extend([0, u8::from(*is_forced) << 6 | u8::from(part.is_some()) << 7]);
        own.extend(place.iter().chain(part.iter().flatten()).flat_map(|own| own.to_be_bytes()));
    }
    piece(0x16, &own)
}

fn colours(list: u8, all: &[(u8, [u8; 4])]) -> Vec<u8> {
    let all = all.iter().flat_map(|(which, own)| [*which, own[0], own[1], own[2], own[3]]);
    piece(0x14, &[list, 0].into_iter().chain(all).collect::<Vec<_>>())
}

/// Pixels, cut into pieces so long.
fn pixels(id: u16, own: &Picture, long: usize) -> Vec<u8> {
    let coded = own.coded();
    let mut head = (coded.len() as u32 + 4).to_be_bytes()[1..].to_vec();
    head.extend((own.width as u16).to_be_bytes());
    head.extend((own.height() as u16).to_be_bytes());
    let all = [head, coded].concat();
    let count = all.len().div_ceil(long);
    let part = |(which, own): (usize, &[u8])| {
        let ends = u8::from(which == 0) << 7 | u8::from(which + 1 == count) << 6;
        piece(0x15, &[&id.to_be_bytes()[..], &[0, ends], own].concat())
    };
    all.chunks(long).enumerate().flat_map(part).collect()
}

const END: [u8; 3] = [0x80, 0, 0];

/// All of the picture, with four bytes for each pixel.
fn whole(own: &Event<'_>) -> Vec<u8> {
    let (width, height) = (own.canvas.0 as usize, own.canvas.1 as usize);
    let mut all = vec![0; width * height * 4];
    for object in own.objects() {
        for y in 0..object.height {
            let row = object.row(y);
            assert_eq!(row.len(), object.width as usize);
            let at = ((object.y + y) as usize * width + object.x as usize) * 4;
            for (to, own_pixel) in all[at..].chunks_mut(4).zip(row) {
                to.copy_from_slice(&own.palette[usize::from(*own_pixel)]);
            }
        }
        assert_eq!(object.row(object.height), []);
    }
    all
}

/// The pictures that `FFmpeg` makes of a file, one for each time that something changes, and some again.
fn theirs(files: &[(&str, &[u8])], size: usize) -> Vec<Vec<u8>> {
    let path =
        |name: &str| format!("{}/pics-{}-{name}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    for (name, file) in files {
        std::fs::write(path(name), file).unwrap();
    }
    let how = ["-filter_complex", "[0:s:0]format=rgba[o]", "-map", "[o]", "-fps_mode"];
    let more = ["passthrough", "-f", "rawvideo", "-"];
    let own = Command::new("ffmpeg")
        .args(["-v", "error", "-i", &path(files[0].0)])
        .args(how.iter().chain(&more))
        .output()
        .unwrap();
    for (name, _) in files {
        std::fs::remove_file(path(name)).unwrap();
    }
    assert!(own.status.success(), "{}", String::from_utf8_lossy(&own.stderr));
    own.stdout.chunks(size).map(<[u8]>::to_vec).collect()
}

/// Each of ours is among theirs, in the same order. Colours can be so much off, by rounding.
fn compare(name: &str, ours: &[Vec<u8>], theirs: &[Vec<u8>], off: u8) {
    let is_same = |one: &[u8], two: &[u8]| {
        one.as_chunks::<4>().0.iter().zip(two.as_chunks::<4>().0).all(|(one, two)| {
            let is_near = one.iter().zip(two).all(|(one, two)| one.abs_diff(*two) <= off);
            one[3] == two[3] && (one[3] == 0 || is_near)
        })
    };
    let mut rest = theirs.iter();
    for (number, own) in ours.iter().enumerate() {
        assert!(rest.any(|other| is_same(own, other)), "{name}: {number} of {}", ours.len());
    }
}

/// Sets as discs have them, of all kinds that `FFmpeg` reads as they are meant.
fn sets(lot: &mut Lot, canvas: (u16, u16)) -> Vec<Vec<u8>> {
    let mut all = Vec::new();
    let some = |lot: &mut Lot, which: std::ops::Range<u8>| -> Vec<(u8, [u8; 4])> {
        which.map(|own| (own, [0; 4].map(|_: u8| lot.below(256) as u8))).collect()
    };
    for _ in 0..4 {
        let sizes = [0, 1].map(|_| (1 + lot.below(200), 1 + lot.below(40)));
        let [one, two] = sizes.map(|size| Picture::drawn(lot, size, 40));
        // (Where either of them has room.)
        let size = [one.width.max(two.width), one.height().max(two.height())];
        let most = [canvas.0, canvas.1].map(usize::from);
        let places = [0, 1].map(|_| [0, 1].map(|own| lot.below(most[own] - size[own] + 1) as u16));
        // Something new, in one piece or many; then a second with it, whose colours come later; then other colours; one alone; and nothing.
        let (first, second) = ((7, false, places[0], None), (9, true, places[1], None));
        let long = [40, 60_000][lot.below(2)];
        all.push(
            [set(canvas, 0x80, 1, &[first]), colours(1, &some(lot, 0..40)), pixels(7, &one, long)]
                .concat(),
        );
        all.push(
            [
                set(canvas, 0, 1, &[first, second]),
                colours(1, &some(lot, 20..40)),
                pixels(9, &two, long),
            ]
            .concat(),
        );
        all.push([set(canvas, 0, 2, &[first, second]), colours(2, &some(lot, 0..40))].concat());
        all.push(set(canvas, 0, 1, &[second]));
        all.push(set(canvas, 0, 1, &[]));
        all.push(
            [set(canvas, 0x40, 3, &[second]), colours(3, &some(lot, 0..40)), pixels(9, &one, long)]
                .concat(),
        );
    }
    for own in &mut all {
        own.extend(END);
    }
    all
}

#[test]
fn sets_of_discs_of_high_definition() {
    for (canvas, matrix) in [((320, 200), Matrix::Bt601), ((400, 720), Matrix::Bt709)] {
        let all = sets(&mut Lot(u32::from(canvas.1)), canvas);
        // A file of them: each piece with its times.
        let mut file = Vec::new();
        for (number, own) in (1u32..).zip(&all) {
            let mut rest = &own[..];
            while let [_, high, low, ..] = rest {
                let long = 3 + usize::from(u16::from_be_bytes([*high, *low]));
                file.extend(b"PG");
                file.extend((number * 90_000).to_be_bytes());
                file.extend([0; 4]);
                file.extend(&rest[..long]);
                rest = &rest[long..];
            }
        }
        let size = usize::from(canvas.0) * usize::from(canvas.1) * 4;
        let theirs = theirs(&[(&format!("{}.sup", canvas.1), &file)], size);
        let mut decoder = Decoder::new(*b"pgs ", &[], Limits::default()).unwrap();
        let mut ours = Vec::new();
        for (number, own) in all.iter().enumerate() {
            assert_eq!(decoder.begins(own), matches!(number % 6, 0 | 5));
            let event = decoder.packet(own).unwrap();
            assert!(!event.is_damaged, "{number}");
            assert_eq!((event.canvas, event.matrix), ((canvas.0.into(), canvas.1.into()), matrix));
            assert_eq!((event.from, event.until), (Duration::ZERO, None));
            // (Only the third has the same pixels in the same places.)
            assert_eq!(event.is_same, number % 6 == 2, "{number}");
            assert_eq!(event.objects().count(), [1, 2, 2, 1, 0, 1][number % 6]);
            assert_eq!(
                event.objects().filter(|own| own.is_forced).count(),
                [0, 1, 1, 1, 0, 1][number % 6]
            );
            ours.push(whole(&event));
        }
        compare(&format!("{canvas:?}"), &ours, &theirs, 1);
        // From any that begins, all is as it was.
        let from = [6, 11, 18];
        for from in from {
            decoder.reset();
            for (own, wanted) in all.iter().zip(&ours).skip(from).take(6) {
                assert!(whole(&decoder.packet(own).unwrap()).eq(wanted));
            }
        }
        // And in the midst, what is not known is left out, and said to be.
        decoder.reset();
        let event = decoder.packet(&all[3]).unwrap();
        assert!(event.is_damaged && event.objects().next().is_none());
    }
}

#[test]
fn a_part_of_a_picture() {
    let own = Picture { width: 8, pixels: (1..=48).collect() };
    let mut decoder = Decoder::new(*b"pgs ", &[], Limits::default()).unwrap();
    let mut shown = |place: [u16; 2], part| {
        let list =
            colours(0, &[(1, [235, 128, 128, 255]), (2, [16, 128, 128, 9]), (3, [81, 240, 90, 1])]);
        let all = [set((20, 10), 0x80, 0, &[(1, false, place, part)]), list, pixels(1, &own, 999)];
        let event = decoder.packet(&all.concat()).unwrap();
        assert_eq!(
            event.palette[..4],
            [[0; 4], [255, 255, 255, 255], [0, 0, 0, 9], [254, 0, 0, 1]]
        );
        assert_ne!(event.is_damaged, event.objects().next().is_some());
        let own = event.objects().next()?;
        let rows: Vec<_> = (0..own.height).map(|y| own.row(y).to_vec()).collect();
        Some(((own.x, own.y), rows))
    };
    let row = |from: u8, count: u8| (from..from + count).collect::<Vec<u8>>();
    // (The third line of six, and eight in each.)
    assert_eq!(shown([3, 4], Some([2, 1, 3, 2])), Some(((3, 4), vec![row(11, 3), row(19, 3)])));
    // More than there is, and past the edge of the whole.
    assert_eq!(shown([3, 4], Some([6, 5, 30, 30])), Some(((3, 4), vec![row(47, 2)])));
    assert_eq!(shown([18, 8], None), Some(((18, 8), vec![row(1, 2), row(9, 2)])));
    for (place, part) in [([20, 0], None), ([0, 10], None), ([0, 0], Some([8, 0, 1, 1]))] {
        assert_eq!(shown(place, part), None);
    }
}

#[test]
fn sets_that_make_no_sense() {
    let own = Picture { width: 4, pixels: vec![5; 12] };
    let list = colours(0, &[(5, [100, 1, 2, 3])]);
    let first = set((20, 10), 0x80, 0, &[(1, false, [0, 0], None)]);
    let mut decoder = Decoder::new(*b"pgs ", &[], Limits::default()).unwrap();
    let mut count = |all: &[&[u8]]| {
        let event = decoder.packet(&all.concat()).unwrap();
        (event.objects().count(), event.is_damaged)
    };
    let coded = |own: &[u8]| {
        let head = [&[0, 1, 0, 0xC0, 0, 0, own.len() as u8 + 4, 0, 4, 0, 3], own].concat();
        piece(0x15, &head)
    };
    let good = pixels(1, &own, 999);
    assert_eq!(count(&[&first, &list, &good, &END]), (1, false));
    // Without an end; without colours; without pixels; with half of them; and nothing.
    assert_eq!(count(&[&first, &list, &good]), (1, false));
    assert_eq!(count(&[&first, &good, &END]), (0, true));
    assert_eq!(count(&[&first, &list, &END]), (0, true));
    assert_eq!(count(&[&first, &list, &good[..good.len() - 1]]), (0, true));
    assert_eq!(count(&[]), (0, true));
    // Lines that end by being full, that are too short, too long, and too few; a run that is cut off.
    assert_eq!(count(&[&first, &list, &coded(&[0, 0x84, 5, 0, 4, 5, 5, 5, 5])]), (1, false));
    assert_eq!(count(&[&first, &list, &coded(&[0, 0x83, 5, 0, 0, 0, 4, 0, 4])]), (0, true));
    assert_eq!(count(&[&first, &list, &coded(&[0, 0x85, 5, 0, 3, 0, 4])]), (0, true));
    assert_eq!(count(&[&first, &list, &coded(&[0, 0x84, 5, 0, 4])]), (0, true));
    assert_eq!(count(&[&first, &list, &coded(&[0, 4, 0, 4, 0, 0x84])]), (0, true));
    // Three at once: two are shown.
    let one = (1, false, [0, 0], None);
    let three = set((20, 10), 0x80, 0, &[one; 3]);
    assert_eq!(count(&[&three, &list, &good]), (2, true));
}

#[test]
fn larger_than_allowed() {
    let limits = Limits { side: 64, pixels: 1000, memory: 3000 };
    let first = |canvas| set(canvas, 0x80, 0, &[(1, false, [0, 0], None)]);
    let list = colours(0, &[(5, [100, 1, 2, 3])]);
    let mut decoder = Decoder::new(*b"pgs ", &[], limits).unwrap();
    let mut read = |canvas, width, height| {
        let own = Picture { width, pixels: vec![5; width * height] };
        let all = [first(canvas), list.clone(), pixels(1, &own, 999)].concat();
        decoder.packet(&all).map(|own| own.objects().count())
    };
    assert_eq!(read((64, 64), 40, 25), Ok(1));
    for (canvas, width, height) in
        [((65, 1), 1, 1), ((1, 65), 1, 1), ((64, 64), 65, 1), ((64, 64), 40, 26)]
    {
        assert_eq!(read(canvas, width, height), Err(Error::TooLarge));
        assert_eq!(read((64, 64), 40, 25), Ok(1));
    }
    // What is never shown takes memory too.
    let noise = Picture::drawn(&mut Lot(5), (60, 16), 2);
    let many: Vec<u8> = (0..64).flat_map(|id| pixels(id, &noise, 999)).collect();
    assert_eq!(decoder.packet(&many).unwrap_err(), Error::TooLarge);
    let setup = b"size: 65x64\n";
    assert_eq!(Decoder::new(*b"mp4s", setup, limits).unwrap_err(), Error::TooLarge);
    assert_eq!(Decoder::new(*b"utf8", &[], limits).unwrap_err(), Error::Unknown);
}

/// What the text of an `.idx` file begins with.
const SETUP: &str = "# VobSub index file, v7 (do not modify this line!)\nsize: 320x200\n\
    palette: 0d00ee, ee450d, 101010, ebebeb, 0ce60b, ec14ed, ebff0b, 0d637e, a1a1a1, c5c5c5, \
    0e640c, 89db89, 0e0089, a2bdd4, ebcf0b, 7e127e\nid: en, index: 0\n";

/// What is done with a subtitle, and when.
type Steps<'a> = &'a [(u16, &'a [u8])];

/// A subtitle of a DVD. Of the steps, 5 and 6 are put to the first: where it is, and where its lines are.
fn dvd(own: &Picture, (x, y): (usize, usize), steps: Steps<'_>) -> Vec<u8> {
    let (even, odd) = (own.halves(0), own.halves(1));
    let mut all = [&[0; 4], &even[..], &odd].concat();
    let control = all.len();
    let last = steps.len() - 1;
    for (number, (when, own_steps)) in steps.iter().enumerate() {
        let mut step = own_steps.to_vec();
        if number == 0 {
            let two =
                |from: usize, to: usize| [(from >> 4) as u8, (from << 4 | to >> 8) as u8, to as u8];
            step.push(5);
            step.extend([two(x, x + own.width - 1), two(y, y + own.height() - 1)].concat());
            step.push(6);
            step.extend([4u16, 4 + even.len() as u16].map(u16::to_be_bytes).concat());
        }
        step.push(0xFF);
        let at = all.len();
        let next = if number == last { at } else { at + 4 + step.len() };
        all.extend([*when, next as u16].map(u16::to_be_bytes).concat());
        all.extend(step);
    }
    let size = all.len() as u16;
    all[..2].copy_from_slice(&size.to_be_bytes());
    all[2..4].copy_from_slice(&(control as u16).to_be_bytes());
    all
}

/// In packets of 2048 bytes, as `.sub` files have them, each with this number of a time.
fn stream(all: &[Vec<u8>]) -> (Vec<u8>, String) {
    let (mut file, mut index) = (Vec::new(), String::new());
    for (number, own) in (1u64..).zip(all) {
        writeln!(index, "timestamp: 00:00:{number:02}:000, filepos: {:09x}", file.len()).unwrap();
        for (which, own) in own.chunks(2000).enumerate() {
            let time = number * 90_000;
            let mut pack = vec![0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8];
            let more = if which == 0 { 5 } else { 0 };
            pack.extend([0, 0, 1, 0xBD]);
            pack.extend((own.len() as u16 + 4 + more).to_be_bytes());
            pack.extend([
                0x81,
                (more as u8) << 4 & 0x80 | if more > 0 { 0x80 } else { 0 },
                more as u8,
            ]);
            if more > 0 {
                let part = |by: u32| ((time >> by & 0x7F) << 1) as u8 | 1;
                pack.extend([0x21, (time >> 22) as u8, part(15), (time >> 7) as u8, part(0)]);
            }
            pack.push(0x20);
            pack.extend(own);
            let left = 2048 - pack.len();
            if left >= 6 {
                pack.extend([0, 0, 1, 0xBE]);
                pack.extend((left as u16 - 6).to_be_bytes());
            }
            pack.resize(2048, 0xFF);
            file.extend(pack);
        }
    }
    (file, index)
}

#[test]
fn subtitles_of_dvds() {
    let mut lot = Lot(77);
    let mut all = Vec::new();
    let mut drawn = Vec::new();
    for _ in 0..12 {
        let size = (1 + lot.below(320), 2 + lot.below(190));
        let own = Picture::drawn(&mut lot, size, 4);
        let place = (lot.below(321 - size.0), lot.below(201 - size.1));
        let mut byte = |least: usize| (least + lot.below(256 - least)) as u8;
        let steps = [3, byte(0), byte(0), 4, byte(0), byte(1), 1];
        all.push(dvd(&own, place, &[(0, &steps), (40, &[2])]));
        drawn.push(own);
    }
    let (file, index) = stream(&all);
    assert!(all.iter().any(|own| own.len() > 2000));
    let text = format!("{SETUP}{index}");
    let theirs = theirs(&[("dvd.idx", text.as_bytes()), ("dvd.sub", &file)], 320 * 200 * 4);
    let mut decoder = Decoder::new(*b"mp4s", text.as_bytes(), Limits::default()).unwrap();
    let mut ours = Vec::new();
    for (own, drawn) in all.iter().zip(&drawn) {
        let event = decoder.packet(own).unwrap();
        assert!(!event.is_damaged && event.objects().next().unwrap().pixels.eq(&drawn.pixels));
        assert_eq!((event.canvas, event.matrix), ((320, 200), Matrix::None));
        // (40 times 1024 of 90,000 parts of a second.)
        assert_eq!(event.until, Some(Duration::from_micros(455_111)));
        ours.push(whole(&event));
    }
    compare("dvd", &ours, &theirs, 0);
    // By the index, which tells the same places and times.
    let reader = Reader::beside(
        text.as_bytes(),
        file.len().try_into().unwrap(),
        paranoid_film::Limits::default(),
    );
    let reader = reader.unwrap();
    let (pair, track) = (reader.film(), &reader.film().tracks()[0]);
    assert_eq!((track.language, pair.count(0)), (Some(*b"eng"), all.len()));
    let setup = track.setup(*b"priv").unwrap();
    let mut decoder = Decoder::new(track.codec, setup, Limits::default()).unwrap();
    for (number, theirs) in ours.iter().enumerate() {
        let own = pair.sample(0, number).unwrap();
        assert_eq!(own.shown, 1000 * i64::try_from(number + 1).unwrap());
        let from = usize::try_from(own.at).unwrap();
        let mut bytes = Vec::new();
        let size = usize::try_from(own.size).unwrap();
        pair.unpack(0, number, &file[from..from + size], &mut bytes).unwrap();
        assert!(bytes.eq(&all[number]) && whole(&decoder.packet(&bytes).unwrap()).eq(theirs));
    }
    // Through a film too.
    let mut reader = Reader::new(file.len().try_into().unwrap(), paranoid_film::Limits::default());
    while let Some(own) = reader.wants() {
        let own = usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap();
        reader.give(&file[own]).unwrap();
    }
    let own_film = reader.film();
    assert_eq!((own_film.tracks()[0].kind, &own_film.tracks()[0].codec), (Kind::Text, b"mp4s"));
    assert_eq!(own_film.count(0), all.len());
    for (number, wanted) in all.iter().enumerate() {
        let own = own_film.sample(0, number).unwrap();
        assert_eq!(own.shown, 90_000 * i64::try_from(number + 1).unwrap());
        let from = usize::try_from(own.at).unwrap();
        let mut bytes = Vec::new();
        let size = usize::try_from(own.size).unwrap();
        own_film.unpack(0, number, &file[from..from + size], &mut bytes).unwrap();
        assert!(bytes.eq(wanted));
    }
}

#[test]
fn what_is_done_with_subtitles_of_dvds() {
    let own = Picture { width: 4, pixels: vec![0, 1, 2, 3, 3, 3, 2, 2, 1, 1, 1, 1] };
    let mut decoder = Decoder::new(*b"mp4s", SETUP.as_bytes(), Limits::default()).unwrap();
    // It comes little by little, and goes so: the numbers are of the last kind of pixel first.
    let steps: Steps<'_> = &[
        (0, &[3, 0x32, 0x10, 4, 0x11, 0x10]),
        (3, &[0, 4, 0xFE, 0xD0]),
        (9, &[4, 0x11, 0x10]),
        (45, &[2]),
    ];
    let event = decoder.packet(&dvd(&own, (7, 5), steps)).unwrap();
    let colours =
        [[0x0D, 0, 0xEE, 0], [0xEE, 0x45, 0x0D, 221], [16, 16, 16, 238], [235, 235, 235, 255]];
    assert_eq!(event.palette[..5], [&colours[..], &[[0; 4]]].concat());
    let times = (event.from, event.until.unwrap());
    assert_eq!(times, (Duration::from_micros(34_133), Duration::from_millis(512)));
    let object = event.objects().next().unwrap();
    assert_eq!((object.x, object.y, object.width, object.height), (7, 5, 4, 3));
    assert!(object.is_forced && !event.is_damaged && object.pixels.eq(&own.pixels));

    // Cut in two; and the second alone.
    let steps: Steps<'_> = &[(0, &[3, 0x32, 0x10, 4, 0xFF, 0xF0, 1])];
    let all = dvd(&own, (7, 5), steps);
    let (one, two) = all.split_at(9);
    let mut count = |own: &[u8]| {
        let event = decoder.packet(own).unwrap();
        assert_eq!(event.until, None);
        (event.objects().filter(|own| !own.is_forced).count(), event.is_damaged)
    };
    assert_eq!(
        [one, two, &all, two, &all].map(&mut count),
        [(0, true), (1, false), (1, false), (0, true), (1, false)]
    );
    // (One that is whole is not put to what was there.)
    assert_eq!([one, &all].map(&mut count), [(0, true), (1, false)]);
    decoder.packet(one).unwrap();
    decoder.reset();
    assert!(decoder.packet(two).unwrap().is_damaged);
    // A line that is longer than it may be. (Its first run is of two pixels, and is made three.)
    let wide = Picture { width: 2, pixels: vec![1; 4] };
    let mut wrong = dvd(&wide, (0, 0), &[(0, &[4, 0xFF, 0xFF, 1])]);
    assert!(!decoder.packet(&wrong).unwrap().is_damaged);
    wrong[4] = 0xD0;
    let event = decoder.packet(&wrong).unwrap();
    assert!(event.is_damaged && event.objects().next().is_none());
    // With filling after it, and a stray piece before it; and with nothing that can be seen.
    assert!(decoder.packet(two).unwrap().is_damaged);
    let event = decoder.packet(&[&all[..], &[0xFF; 9]].concat()).unwrap();
    assert!(!event.is_damaged && event.objects().count() == 1);
    let event = decoder.packet(&dvd(&own, (7, 5), &[(0, &[4, 0, 0, 1])])).unwrap();
    assert!(!event.is_damaged && event.objects().count() == 0);
    // Past the edge of the whole.
    let event = decoder.packet(&dvd(&own, (318, 199), steps)).unwrap();
    let object = event.objects().next().unwrap();
    assert_eq!((object.width, object.height, object.row(0)), (2, 1, &[0, 1][..]));

    // Colours that someone chose, or did not; with too few, or without what is not to be seen, they are none.
    let steps: Steps<'_> = &[(0, &[3, 0x32, 0x10, 4, 0xFF, 0xF0, 1])];
    let usual =
        [[0x0D, 0, 0xEE, 0], [0xEE, 0x45, 0x0D, 255], [16, 16, 16, 255], [235, 235, 235, 255]];
    let chosen = [[1, 2, 3, 0], [0x44, 0x55, 0x66, 255], [0, 0, 0, 0], [0xCC, 0xDD, 0xEE, 255]];
    for (line, wanted) in [
        ("ON, tridx: 1010, colors: 010203, 445566, 000000, ccddee", chosen),
        ("OFF, tridx: 1010, colors: 010203, 445566, 000000, ccddee", usual),
        ("ON, tridx: 1010, colors: 010203, 445566, 000000", usual),
        ("ON, colors: 010203, 445566, 000000, ccddee", usual),
        ("ON", usual),
    ] {
        let setup = format!("{SETUP}custom colors: {line}\n");
        let mut decoder = Decoder::new(*b"mp4s", setup.as_bytes(), Limits::default()).unwrap();
        let event = decoder.packet(&dvd(&own, (7, 5), steps)).unwrap();
        assert_eq!(event.palette[..4], wanted, "{line}");
    }

    // Without colours: letters that are white, with a border that is black.
    let mut decoder = Decoder::new(*b"mp4s", &[], Limits::default()).unwrap();
    for (alphas, wanted) in [
        ([0xF0, 0xF0], [0, 0, 0, 255]),
        ([0xFF, 0xF0], [0, 0, 128, 255]),
        ([0, 0xF0], [0, 255, 0, 0]),
    ] {
        let steps: Steps<'_> = &[(0, &[4, alphas[0], alphas[1], 1])];
        let own = dvd(&own, (7, 5), steps);
        let event = decoder.packet(&own).unwrap();
        assert_eq!(event.canvas, (720, 576));
        assert_eq!([0, 1, 2, 3].map(|own| event.palette[own][0]), wanted);
    }
}
