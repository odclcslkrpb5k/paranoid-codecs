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
                to.copy_from_slice(&object.palette[usize::from(*own_pixel)]);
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
        assert_ne!(event.is_damaged, event.objects().next().is_some());
        let own = event.objects().next()?;
        let wanted = [[0; 4], [255, 255, 255, 255], [0, 0, 0, 9], [254, 0, 0, 1]];
        assert_eq!(own.palette[..4], wanted);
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
    assert_eq!(event.objects().next().unwrap().palette[..5], [&colours[..], &[[0; 4]]].concat());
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
        assert_eq!(event.objects().next().unwrap().palette[..4], wanted, "{line}");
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
        assert_eq!([0, 1, 2, 3].map(|own| event.objects().next().unwrap().palette[own][0]), wanted);
    }
}

/// A segment of a broadcast's subtitles, of page 5.
fn segment(kind: u8, own: &[u8]) -> Vec<u8> {
    [&[0x0F, kind, 0, 5], &(own.len() as u16).to_be_bytes()[..], own].concat()
}

/// A page: for how long it is shown at the most, what it is (0 to 2), and its regions.
fn page(seconds: u8, state: u8, regions: &[(u8, u16, u16)]) -> Vec<u8> {
    let mut own = vec![seconds, state << 2];
    for (id, x, y) in regions {
        own.extend([*id, 0]);
        own.extend([*x, *y].iter().flat_map(|own| own.to_be_bytes()));
    }
    segment(0x10, &own)
}

/// A region: its number, its size, its depth (1 to 3), and what it is filled with; and what is drawn into it.
fn region(id: u8, size: (u16, u16), depth: u8, fill: Option<u8>, things: &[[u16; 3]]) -> Vec<u8> {
    let mut own = vec![id, u8::from(fill.is_some()) << 3];
    own.extend([size.0, size.1].iter().flat_map(|own| own.to_be_bytes()));
    let fill = fill.unwrap_or(0);
    // (The number of its colours is that of its own and 10.)
    own.extend([depth << 5 | depth << 2, id + 10, fill, fill << 4 | (fill & 3) << 2]);
    own.extend(things.iter().flatten().flat_map(|own| own.to_be_bytes()));
    segment(0x11, &own)
}

/// Bits, the first of each number first.
#[derive(Default)]
struct Written(Vec<bool>);

impl Written {
    fn put(&mut self, own: usize, count: usize) {
        self.0.extend((0..count).rev().map(|by| own >> by & 1 == 1));
    }

    fn bytes(&self) -> impl Iterator<Item = u8> {
        self.0
            .chunks(8)
            .map(|own| (0..8).fold(0, |all, at| all << 1 | u8::from(own.get(at) == Some(&true))))
    }
}

/// A line's pixels, with as many bits for each, in the longest runs that are allowed.
fn line_of(own: &[u8], bits: usize) -> Vec<u8> {
    let mut to = Written::default();
    for (mut long, own) in Picture::runs(own) {
        let own = usize::from(own);
        while long > 0 {
            let few = match (bits, long, own) {
                (2, 29.., _) => {
                    let few = long.min(284);
                    to.put(3, 6);
                    to.put(few - 29, 8);
                    to.put(own, 2);
                    few
                }
                (2, 12.., _) => {
                    let few = long.min(27);
                    to.put(2, 6);
                    to.put(few - 12, 4);
                    to.put(own, 2);
                    few
                }
                (2, 3.., _) => {
                    let few = long.min(10);
                    to.put(1, 3);
                    to.put(few - 3, 3);
                    to.put(own, 2);
                    few
                }
                (2, 2, 0) => {
                    to.put(1, 6);
                    2
                }
                (2, _, 0) => {
                    to.put(1, 4);
                    1
                }
                (4, 25.., _) => {
                    let few = long.min(280);
                    to.put(0xF, 8);
                    to.put(few - 25, 8);
                    to.put(own, 4);
                    few
                }
                (4, 9.., _) => {
                    let few = long.min(24);
                    to.put(0xE, 8);
                    to.put(few - 9, 4);
                    to.put(own, 4);
                    few
                }
                (4, 3.., 0) => {
                    let few = long.min(9);
                    to.put(few - 2, 8);
                    few
                }
                (4, 4.., _) => {
                    let few = long.min(7);
                    to.put(2, 6);
                    to.put(few - 4, 2);
                    to.put(own, 4);
                    few
                }
                (4, _, 0) => {
                    to.put(0xC + long - 1, 8);
                    long
                }
                (8, _, 0) => {
                    let few = long.min(127);
                    to.put(few, 16);
                    few
                }
                (8, 3.., _) => {
                    let few = long.min(127);
                    to.put(0x80 | few, 16);
                    to.put(own, 8);
                    few
                }
                _ => {
                    to.put(own, bits);
                    1
                }
            };
            long -= few;
        }
    }
    to.put(0, if bits == 2 { 6 } else { 2 * bits });
    to.bytes().collect()
}

/// Something to draw, with as many bits for each pixel; and tables of numbers before each half.
fn thing(id: u16, own: &Picture, bits: usize, has_holes: bool, tables: &[u8]) -> Vec<u8> {
    let half = |from: usize| -> Vec<u8> {
        let mut all = tables.to_vec();
        for line in own.pixels.chunks(own.width).skip(from).step_by(2) {
            all.push(match bits {
                2 => 0x10,
                4 => 0x11,
                _ => 0x12,
            });
            all.extend(line_of(line, bits));
            all.push(0xF0);
        }
        all
    };
    // (One line alone is there twice, with nothing said of the second.)
    let (top, bottom) = (half(0), if own.height() > 1 { half(1) } else { Vec::new() });
    let mut all = id.to_be_bytes().to_vec();
    all.push(u8::from(has_holes) << 1);
    all.extend([top.len() as u16, bottom.len() as u16].iter().flat_map(|own| own.to_be_bytes()));
    all.extend([top, bottom].concat());
    segment(0x13, &all)
}

/// Colours of a region: brightness, the two differences, and how much is seen of what is below; with all their bits, or only the highest.
fn tints(region: u8, depth: u8, all: &[(u8, [u8; 4], bool)]) -> Vec<u8> {
    let mut own = vec![region + 10, 0];
    for (which, [y, red, blue, through], is_full) in all {
        own.extend([*which, 0x100u16.wrapping_shr(depth.into()) as u8 | u8::from(*is_full)]);
        if *is_full {
            own.extend([*y, *red, *blue, *through]);
        } else {
            let few = u16::from(*y >> 2) << 10
                | u16::from(*red >> 4) << 6
                | u16::from(*blue >> 4) << 2
                | u16::from(*through >> 6);
            own.extend(few.to_be_bytes());
        }
    }
    segment(0x12, &own)
}

/// Pages of all kinds, and how many regions each shows; the fifth of each five begins with what is known no more.
fn pages(lot: &mut Lot) -> Vec<(Vec<u8>, usize)> {
    let mut all = Vec::new();
    for turn in 0..6 {
        let depths = [1 + turn % 3, 1 + lot.below(3)].map(|own| own as u8);
        let sizes = [0, 1].map(|_| (8 + lot.below(600), 2 + lot.below(100)));
        let regions = [0, 1].map(|which| {
            (which as u8 + 1, lot.below(100) as u16, (which * 200 + lot.below(150)) as u16)
        });
        let mut first = page(30, 2, &regions[..1]);
        let mut words = Vec::new();
        for which in [0, 1] {
            let (depth, (width, height)) = (depths[which], sizes[which]);
            let numbers = [0, 4, 16, 256][usize::from(depth)];
            // Something as large as it, one that is smaller, over it, with fewer bits, and one more.
            let small = (1 + lot.below(width), 1 + lot.below(height));
            let bits = [0, 2, 4, 8][usize::from(depth)];
            let less = [2, 4, 8][lot.below(usize::from(depth))];
            let place = |lot: &mut Lot| {
                [lot.below(width - small.0 + 1) as u16, lot.below(height - small.1 + 1) as u16]
            };
            let id = which as u16 * 10;
            let [one, two] = [place(lot), place(lot)];
            let size = (width as u16, height as u16);
            let fill = (lot.below(2) == 0).then(|| lot.below(numbers) as u8);
            let things = [[id, 0, 0], [id + 1, one[0], one[1]], [id + 2, two[0], two[1]]];
            first.extend(region(which as u8 + 1, size, depth, fill, &things));
            let some: Vec<_> = (0..numbers)
                .map(|own| (own as u8, [0; 5].map(|_: u8| lot.below(256) as u8)))
                .filter(|(_, own)| own[4] > 80)
                .map(|(one, [y, red, blue, through, _])| (one, [y, red, blue, through]))
                .collect();
            let is_full = lot.below(2) == 0;
            // (The last one twice, as `FFmpeg` forgets the last.)
            let last = some.last().copied();
            let some: Vec<_> =
                some.into_iter().chain(last).map(|(one, own)| (one, own, is_full)).collect();
            first.extend(tints(which as u8 + 1, depth, &some));
            words.push(thing(id, &Picture::drawn(lot, (width, height), numbers), bits, false, &[]));
            // (Another table for the numbers, or the one that is there without.)
            let table: Vec<u8> = match (less, depth, lot.below(2)) {
                (2, 2, 0) => vec![0x20, 0x3A, 0x5C],
                (2, 3, 0) => vec![0x21, 3, 200, 77, 254],
                (4, 3, 0) => [&[0x22][..], &[9; 7], &[0xEE; 9]].concat(),
                _ => Vec::new(),
            };
            let own = Picture::drawn(lot, small, 1 << less);
            words.push(thing(id + 1, &own, less, false, &table));
            words.push(thing(id + 2, &Picture::drawn(lot, small, numbers), bits, false, &[]));
        }
        first.extend(words.concat());
        all.push((first, 1));
        // The second with it; something new in the first, without a page; other places; and nothing.
        all.push((page(30, 0, &regions), 2));
        let (width, height) = sizes[0];
        let own = Picture::drawn(lot, (width, height), 4);
        let size = (width as u16, height as u16);
        all.push((
            [
                page(9, 0, &regions),
                region(1, size, depths[0], None, &[[77, 0, 0]]),
                thing(77, &own, 2, false, &[]),
            ]
            .concat(),
            2,
        ));
        all.push((page(9, 0, &[(2, 3, 5)]), 1));
        all.push((page(9, 0, &[]), 0));
    }
    for (number, (own, _)) in all.iter_mut().enumerate() {
        // (Another number for each page: `FFmpeg` does not look at one that has the last one's.)
        own[7] |= (number as u8 & 15) << 4;
        own.extend(segment(0x80, &[]));
    }
    all
}

/// A film of them as it is broadcast, one each second.
fn broadcast(all: &[Vec<u8>]) -> Vec<u8> {
    let mut sent = Vec::new();
    let mut count = 0u8;
    let mut packets = |id: u16, own: &[u8]| {
        for (number, own) in own.chunks(184).enumerate() {
            let begins = u8::from(number == 0) << 6;
            count = (count + 1) & 15;
            sent.extend([0x47, begins | (id >> 8) as u8, id as u8]);
            let less = 184 - own.len();
            sent.push(if less > 0 { 0x30 } else { 0x10 } | count);
            if less > 0 {
                sent.push(less as u8 - 1);
                sent.extend([&[0][..], &vec![0xFF; less]].concat().iter().take(less - 1));
            }
            sent.extend(own);
        }
    };
    let table = |own: &[u8]| {
        let mut all = vec![own[0]];
        all.extend((0xB000 | (own.len() as u16 + 3)).to_be_bytes());
        all.extend(&own[1..]);
        // (Its sum: CRC-32 with the highest bit first, ISO/IEC 13818-1, annex A.)
        let sum = all.iter().fold(u32::MAX, |sum, own| {
            (0..8).fold(sum ^ u32::from(*own) << 24, |sum, _| {
                sum << 1 ^ if sum >> 31 == 1 { 0x04C1_1DB7 } else { 0 }
            })
        });
        all.extend(sum.to_be_bytes());
        [vec![0], all].concat()
    };
    for (number, own) in (1u64..).zip(all) {
        packets(0, &table(&[0, 0, 1, 0xC1, 0, 0, 0, 1, 0xE0, 0x20]));
        let mut list = vec![2, 0, 1, 0xC1, 0, 0, 0xFF, 0xFF, 0xF0, 0, 6, 0xE1, 0, 0xF0, 10];
        list.extend([0x59, 8, b'd', b'e', b'u', 0x10, 0, 5, 0, 5]);
        packets(0x20, &table(&list));
        let own = [&[0x20, 0], &own[..], &[0xFF]].concat();
        let time = number * 90_000;
        let mut piece = vec![0, 0, 1, 0xBD];
        piece.extend((own.len() as u16 + 8).to_be_bytes());
        piece.extend([0x84, 0x80, 5, 0x21 | (time >> 29) as u8 & 0xE, (time >> 22) as u8]);
        piece.extend([(time >> 14) as u8 | 1, (time >> 7) as u8, (time << 1) as u8 | 1]);
        packets(0x100, &[piece, own].concat());
    }
    sent
}

#[test]
fn pages_of_broadcasts() {
    let all = pages(&mut Lot(0x5EED));
    let data = broadcast(&all.iter().map(|own| own.0.clone()).collect::<Vec<_>>());
    let theirs = theirs(&[("pages.ts", &data)], 720 * 576 * 4);
    // As the film has them.
    let mut reader = Reader::new(data.len() as u64, paranoid_film::Limits::default());
    while let Some(own) = reader.wants() {
        reader.give(&data[own.start as usize..own.end as usize]).unwrap();
    }
    let film = reader.film();
    let track = &film.tracks()[0];
    assert_eq!((track.kind, track.codec, track.language), (Kind::Text, *b"dvbs", Some(*b"deu")));
    assert_eq!(film.count(0), all.len());
    let setup = track.setup(*b"priv").unwrap();
    assert_eq!(setup, [0, 5, 0, 5]);
    let mut decoder = Decoder::new(track.codec, setup, Limits::default()).unwrap();
    let mut ours = Vec::new();
    let mut packets = Vec::new();
    for (number, (own, count)) in all.iter().enumerate() {
        let sample = film.sample(0, number).unwrap();
        let mut packet = Vec::new();
        let bytes = &data[sample.at as usize..][..sample.size as usize];
        film.unpack(0, number, bytes, &mut packet).unwrap();
        assert_eq!(packet, [&[0x20, 0], &own[..], &[0xFF]].concat());
        // (Without pictures or sound nothing says when the film begins.)
        assert_eq!(sample.shown, i64::try_from(number + 1).unwrap() * 90_000);
        assert_eq!(sample.begins, Some(number % 5 == 0));
        assert_eq!(decoder.begins(&packet), number % 5 == 0);
        let event = decoder.packet(&packet).unwrap();
        assert!(!event.is_damaged, "{number}");
        assert_eq!((event.canvas, event.matrix), ((720, 576), Matrix::Bt601));
        let seconds = if number % 5 < 2 { 30 } else { 9 };
        assert_eq!(event.until, Some(Duration::from_secs(seconds)));
        assert_eq!(event.objects().count(), *count, "{number}");
        assert!(!event.is_same, "{number}");
        ours.push(whole(&event));
        packets.push(packet);
    }
    compare("pages", &ours, &theirs, 1);
    // From any that begins, all is as it was; also without what a broadcast has around it, as Matroska has them.
    for from in [5, 20] {
        decoder.reset();
        for (own, wanted) in all.iter().zip(&ours).skip(from).take(5) {
            assert!(whole(&decoder.packet(&own.0).unwrap()).eq(wanted));
        }
    }
    decoder.reset();
    let event = decoder.packet(&packets[1]).unwrap();
    assert!(event.is_damaged && event.objects().next().is_none());
}

/// The rows of what is shown, one after the other.
fn rows(own: &Event<'_>) -> Vec<Vec<u8>> {
    own.objects().flat_map(|own| (0..own.height).map(move |y| own.row(y).to_vec())).collect()
}

/// What `FFmpeg` does otherwise than the standard says, or not at all.
#[test]
fn what_is_done_with_pages() {
    let mut decoder = Decoder::new(*b"dvbs", &[0, 5, 0, 9], Limits::default()).unwrap();
    // The whole picture is 100 by 80, and the page begins at 10, 20 on it. (Its right and lower ends say nothing new.)
    let sizes = [99u16, 79, 10, 89, 20, 69].map(u16::to_be_bytes).concat();
    let display = segment(0x14, &[&[8], &sizes[..]].concat());
    // Pixels of number 1 leave what is there, in runs or alone; `FFmpeg` moves what follows them to the left.
    let own = Picture { width: 8, pixels: [[2, 1, 3, 1, 1, 1, 1, 2]; 2].concat() };
    let first = [
        display.clone(),
        page(0, 1, &[(1, 3, 4)]),
        region(1, (8, 3), 1, Some(3), &[[7, 0, 0]]),
        thing(7, &own, 2, true, &[]),
    ];
    let event = decoder.packet(&first.concat()).unwrap();
    assert_eq!((event.canvas, event.until, event.is_damaged), ((100, 80), None, false));
    let shown = event.objects().next().unwrap();
    assert_eq!((shown.x, shown.y), (13, 24));
    // (The colours that nobody told.)
    assert_eq!(
        shown.palette[..5],
        [[0; 4], [255; 4], [0, 0, 0, 255], [127, 127, 127, 255], [0; 4]]
    );
    let row = vec![2, 3, 3, 3, 3, 3, 3, 2];
    assert_eq!(rows(&event), [row.clone(), row.clone(), vec![3; 8]]);
    // Other pages are not looked at, but what several share is; the same again is the same; and something of no known kind is damage.
    let mut other = page(3, 2, &[]);
    other[3] = 6;
    assert!(!decoder.begins(&other));
    let event = decoder.packet(&other).unwrap();
    assert!(event.is_same && !event.is_damaged && event.objects().count() == 1);
    let mut shared = tints(1, 1, &[(3, [235, 128, 128, 0], true)]);
    shared[3] = 9;
    let event = decoder.packet(&shared).unwrap();
    assert!(event.is_same && event.objects().next().unwrap().palette[3] == [255; 4]);
    assert!(decoder.packet(&segment(0x33, &[1, 2])).unwrap().is_damaged);
    // Past the edge of the region, and of the whole picture; a thing of one line is there twice.
    let one = Picture { width: 5, pixels: vec![2, 2, 2, 3, 3] };
    let draw = region(1, (8, 3), 1, Some(1), &[[8, 6, 2], [8, 0, 1]]);
    let more = [page(1, 0, &[(1, 86, 57)]), draw, thing(8, &one, 2, false, &[])].concat();
    let event = decoder.packet(&more).unwrap();
    let shown = event.objects().next().unwrap();
    assert_eq!((shown.x, shown.y, shown.width, shown.height), (96, 77, 4, 3));
    assert!(event.is_damaged);
    assert_eq!(rows(&event), [[1; 4], [2, 2, 2, 3], [2, 2, 2, 3]]);
    // Without its beginning, and with another that nobody knows, only what is known is shown.
    let event = decoder.packet(&page(1, 0, &[(1, 0, 0), (2, 0, 9)])).unwrap();
    assert!(event.is_damaged && event.objects().count() == 1);
    // A page that begins anew without saying how large the picture is.
    let event = decoder.packet(&page(1, 2, &[])).unwrap();
    assert_eq!((event.canvas, event.objects().count()), ((720, 576), 0));
}

/// What would take more memory or time than allowed is refused.
#[test]
fn pages_larger_than_allowed() {
    let limits = Limits { side: 200, pixels: 10_000, memory: 15_000 };
    let mut decoder = Decoder::new(*b"dvbs", &[], limits).unwrap();
    let mut read = |own: Vec<Vec<u8>>| decoder.packet(&own.concat()).map(|own| own.is_damaged);
    assert_eq!(read(vec![region(1, (100, 100), 3, None, &[])]), Ok(false));
    assert_eq!(read(vec![region(2, (201, 2), 3, None, &[])]), Err(Error::TooLarge));
    assert_eq!(read(vec![region(2, (101, 100), 3, None, &[])]), Err(Error::TooLarge));
    assert_eq!(read(vec![region(2, (100, 51), 3, None, &[])]), Err(Error::TooLarge));
    assert_eq!(read(vec![region(2, (100, 50), 3, None, &[])]), Ok(false));
    assert_eq!(read(vec![segment(0x14, &[0, 0, 200, 0, 9])]), Err(Error::TooLarge));
    // The same pixels again and again.
    let fill = region(1, (100, 100), 3, Some(2), &[]);
    assert_eq!(read(vec![fill.clone(); 4]), Ok(false));
    assert_eq!(read(vec![fill; 5]), Err(Error::TooLarge));
    let own = Picture { width: 100, pixels: vec![7; 10_000] };
    let often = |count| region(1, (100, 100), 3, None, &vec![[1, 0, 0]; count]);
    let own = thing(1, &own, 8, false, &[]);
    assert_eq!(read(vec![often(3), own.clone()]), Ok(false));
    assert_eq!(read(vec![often(4), own]), Err(Error::TooLarge));
}
