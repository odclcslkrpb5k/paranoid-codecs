//! Samples made of JPEGs by `cjpeg`, as cameras, television cards, `QuickTime` and Avid's programs store them; and films by `FFmpeg`, compared with what it
//! reads itself.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "a test: made films and programs known to be good, where a failure is a test failure"
)]

use paranoid_mjpeg::{Colours, Decoder, Error, First, Limits, Picture};
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;

/// Nobody stops anything here.
static GO: AtomicBool = AtomicBool::new(false);

/// What a program makes of its input.
fn run(tool: &str, how: &str, input: &[u8]) -> Vec<u8> {
    let mut child = Command::new(tool)
        .args(how.split_whitespace())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut to = child.stdin.take().unwrap();
    let input = input.to_vec();
    let writer = std::thread::spawn(move || to.write_all(&input));
    let made = child.wait_with_output().unwrap();
    let _closed_early = writer.join().unwrap();
    assert!(made.status.success(), "{tool} {how}");
    made.stdout
}

/// A JPEG whose lines are `from`, `from + step`, … of a picture that has something else in each.
fn jpeg(width: usize, height: usize, (from, step): (usize, usize), how: &str) -> Vec<u8> {
    let mut own = format!("P6 {width} {height} 255\n").into_bytes();
    for y in (0..height).map(|y| from + y * step) {
        for x in 0..width {
            let value = |own: usize| u8::try_from(own % 256).unwrap();
            own.extend([value(x * 3 + y * 5), value(y * 7), value(200 + x - y)]);
        }
    }
    run("cjpeg", how, &own)
}

/// `own` with a segment right after its first marker.
fn with(own: &[u8], marker: u8, more: &[u8]) -> Vec<u8> {
    let long = u16::try_from(more.len() + 2).unwrap().to_be_bytes();
    [&own[..2], &[0xFF, marker], &long, more, &own[2..]].concat()
}

fn of_field(own: &[u8], which: u8) -> Vec<u8> {
    with(own, 0xE0, &[&b"AVI1"[..], &[which, 0, 0, 0, 0, 0, 0, 0, 0, 0]].concat())
}

fn of_avid(own: &[u8], which: u8) -> Vec<u8> {
    with(own, 0xFE, &[&b"AVID\x11\0\0\0\0\0\0g"[..], &[which], &[0; 46]].concat())
}

fn decoder() -> Decoder {
    Decoder::new(Limits::default())
}

fn alone(own: &[u8]) -> Picture {
    decoder().picture(own, &GO).unwrap()
}

/// Whether the lines of a plane are those of others by turns.
fn is_woven(own: &Picture, top: &Picture, bottom: &Picture, above: usize) {
    for (number, plane) in own.planes.iter().enumerate() {
        assert!(plane.height() > 0);
        for y in 0..plane.height() {
            let from = if (y + above).is_multiple_of(2) { top } else { bottom };
            assert!(
                plane.line(y) == from.planes[number].line(usize::midpoint(y, above)),
                "{number}, {y}"
            );
        }
        assert_eq!(plane.line(plane.height()), &[]);
    }
}

#[test]
fn two_fields_are_one_picture() {
    for how in ["-sample 2x1", "-sample 2x2", "-sample 1x1", "-grayscale"] {
        let (top, bottom) = (jpeg(50, 31, (0, 2), how), jpeg(50, 31, (1, 2), how));
        let (upper, lower) = (alone(&top), alone(&bottom));
        // Which comes first is said by nobody, or by the film, or by the first field (as cards in computers have it); the film's word is the last.
        let own = [&top[..], &bottom].concat();
        let film = decoder().in_film(50, 62);
        let picture = film.picture(&own, &GO).unwrap();
        assert_eq!((picture.info.first, picture.complete), (Some(First::Top), true), "{how}");
        assert_eq!((picture.info.width, picture.info.height), (50, 62));
        is_woven(&picture, &upper, &lower, 0);
        assert_eq!(film.info(&own), Ok(picture.info));
        assert_eq!(decoder().picture(&own, &GO).as_ref(), Ok(&picture));
        let own = [&bottom[..], &top].concat();
        let picture = film.with_first(First::Bottom).picture(&own, &GO).unwrap();
        assert_eq!(picture.info.first, Some(First::Bottom));
        is_woven(&picture, &upper, &lower, 0);
        let own = [of_field(&bottom, 2), of_field(&top, 1)].concat();
        is_woven(&film.picture(&own, &GO).unwrap(), &upper, &lower, 0);
        let own = [of_field(&top, 1), of_field(&bottom, 2)].concat();
        is_woven(&film.picture(&own, &GO).unwrap(), &upper, &lower, 0);
        let own = [of_field(&bottom, 1), of_field(&top, 2)].concat();
        let film = film.with_first(First::Bottom);
        is_woven(&film.picture(&own, &GO).unwrap(), &upper, &lower, 0);
        // In memory that was used before it is the same.
        let mut room = picture;
        for _ in 0..2 {
            room = film.picture_in(&own, &GO, Some(room)).unwrap();
            is_woven(&room, &upper, &lower, 0);
        }
    }
}

#[test]
fn a_field_without_the_other_stands_for_both() {
    let how = "-sample 2x1";
    let (top, bottom) = (jpeg(64, 32, (0, 2), how), jpeg(64, 32, (1, 2), how));
    let upper = alone(&top);
    let film = decoder().in_film(64, 64);
    let scan = bottom.windows(2).position(|own| own == [0xFF, 0xDA]).unwrap();
    // Nothing after it, one that is cut off before its picture begins, and one whose scan names a table that is not there.
    let mut damaged = bottom.clone();
    damaged[scan + 6] = 0x33;
    for more in [&[][..], &bottom[..scan], &damaged] {
        let picture = film.picture(&[&top, more].concat(), &GO).unwrap();
        assert_eq!((picture.info.height, picture.complete), (64, false));
        is_woven(&picture, &upper, &upper, 0);
    }
    // A picture of the film's size is one, whatever comes after it; and so is one that is much smaller, or half as wide too.
    let two = [&top[..], &bottom].concat();
    for (width, height) in [(64, 32), (64, 40), (64, 200), (128, 64)] {
        let picture = decoder().in_film(width, height).picture(&two, &GO).unwrap();
        assert_eq!((picture.info.first, picture.info.height, picture.complete), (None, 32, true));
        assert_eq!(picture.planes, upper.planes);
    }
    // Two of different sizes are not fields.
    let two = [&top[..], &jpeg(48, 32, (1, 2), how)].concat();
    assert_eq!(decoder().picture(&two, &GO).unwrap().planes, upper.planes);
}

#[test]
fn avids_films_have_lines_above_and_alpha() {
    let how = "-sample 2x1 -restart 4b";
    let [top, bottom] = [0, 1].map(|from| jpeg(64, 32, (from, 2), how));
    let [clear, solid] = [jpeg(64, 32, (1, 2), "-sample 2x1"), jpeg(64, 32, (0, 2), "-sample 2x1")];
    let (upper, lower) = (alone(&top), alone(&bottom));
    let film = decoder().in_film(64, 54);
    // By the kind of television: 525 lines have the lower field first. No image but the last says where it ends.
    for (kind, first) in [(1, First::Bottom), (2, First::Top)] {
        let both = if kind == 1 { [&bottom, &top] } else { [&top, &bottom] };
        let all = [both[0], both[1], &clear, &solid];
        let all: Vec<Vec<u8>> = all.iter().map(|own| of_avid(own, kind)).collect();
        let own: Vec<u8> = all.iter().flat_map(|own| own[..own.len() - 2].to_vec()).collect();
        let picture = film.picture(&own, &GO).unwrap();
        let info = picture.info;
        assert_eq!((info.first, info.height, info.is_full), (Some(first), 54, false));
        assert!(picture.complete && info.has_alpha);
        is_woven(&picture, &upper, &lower, 10);
        let alpha = picture.alpha.unwrap();
        assert_eq!((alpha.width(), alpha.height()), (64, 54));
        let order = if kind == 1 { [&solid, &clear] } else { [&clear, &solid] };
        for y in 0..54 {
            let from = alone(order[y % 2]);
            let line: Vec<u8> =
                from.planes[0].line(usize::midpoint(y, 10)).iter().map(|own| !own).collect();
            assert_eq!(alpha.line(y), line, "{y}");
        }
        // One of two is none.
        let long = all[..3].iter().map(|own| own.len() - 2).sum::<usize>();
        let picture = film.picture(&own[..long], &GO).unwrap();
        assert_eq!((picture.alpha, picture.info.has_alpha), (None, false));
    }
    // A whole picture; and one whose film is far less high.
    let own = of_avid(&top, 1);
    let picture = decoder().in_film(64, 26).picture(&own, &GO).unwrap();
    assert_eq!((picture.info.first, picture.info.height), (None, 26));
    assert_eq!(picture.planes[1].line(0), upper.planes[1].line(6));
    // Others leave nothing out, and use all of the range unless they say otherwise.
    let picture = decoder().in_film(64, 26).picture(&top, &GO).unwrap();
    assert_eq!((picture.info.height, picture.info.is_full), (32, true));
    let own = with(&top, 0xFE, b"CS=ITU601\0");
    assert!(!decoder().info(&own).unwrap().is_full);
}

/// A field as `QuickTime`'s format B has it, and where the next one is, if there is one.
fn apple(own: &[u8], has_next: bool) -> Vec<u8> {
    let mut parts: [Vec<u8>; 4] = Default::default();
    let mut at = 2;
    let mut coded = Vec::new();
    while at < own.len() {
        let marker = own[at + 1];
        let long = usize::from(u16::from_be_bytes([own[at + 2], own[at + 3]]));
        let part = &own[at + 2..at + 2 + long];
        at += 2 + long;
        let Some(to) = [0xDB, 0xC4, 0xC0, 0xDA].iter().position(|own| *own == marker) else {
            continue;
        };
        if to < 2 && !parts[to].is_empty() {
            // (All tables are in one part.)
            parts[to].extend(&part[2..]);
            let long = u16::try_from(parts[to].len()).unwrap().to_be_bytes();
            parts[to][..2].copy_from_slice(&long);
        } else {
            parts[to] = part.to_vec();
        }
        if marker == 0xDA {
            for own in own[at..own.len() - 2].split_inclusive(|own| *own == 0xFF) {
                let skipped = usize::from(!coded.is_empty() && coded.last() == Some(&0xFF));
                coded.extend(&own[skipped..]);
            }
            break;
        }
    }
    let mut numbers = Vec::new();
    let mut from = 48;
    for part in &parts {
        numbers.push(from);
        from += part.len();
    }
    let size = from + coded.len();
    let next = if has_next { size + 5 } else { 0 };
    let all = [&[size, size + 5, next][..], &numbers, &[from]].concat();
    let mut to = [&[0; 4][..], b"mjpg"].concat();
    to.extend(all.iter().flat_map(|own| u32::try_from(*own).unwrap().to_be_bytes()));
    to.resize(48, 0);
    to.extend(parts.concat());
    to.extend(coded);
    to.extend([0xFF; 5]);
    to
}

#[test]
fn quicktimes_format_without_markers() {
    let how = "-sample 2x1 -quality 97";
    let (top, bottom) = (jpeg(80, 40, (0, 2), how), jpeg(80, 40, (1, 2), how));
    let (upper, lower) = (alone(&top), alone(&bottom));
    let one = apple(&top, false);
    assert!(top.windows(2).any(|own| own == [0xFF, 0]), "a byte that is written in another way");
    let picture = decoder().picture(&one, &GO).unwrap();
    assert_eq!((&picture.planes, picture.complete), (&upper.planes, true));
    let two = [apple(&top, true), apple(&bottom, false)].concat();
    let picture = decoder().in_film(80, 80).picture(&two, &GO).unwrap();
    assert!(picture.complete);
    is_woven(&picture, &upper, &lower, 0);
    // A field that says that it is the next itself is not read for ever.
    let mut own = two;
    own[16..20].copy_from_slice(&[0; 4]);
    assert!(!decoder().in_film(80, 80).picture(&own, &GO).unwrap().complete);
    for long in 8..one.len().min(1200) {
        let _none_or_grey = decoder().picture(&one[..long], &GO);
    }
}

#[test]
fn what_is_refused() {
    let own = jpeg(64, 32, (0, 1), "-sample 2x2");
    let film = |limits| Decoder::new(limits).picture(&own, &GO).map(|own| own.work);
    let usual = Limits::default();
    let work = film(usual).unwrap();
    assert_eq!(film(Limits { max_work: work, ..usual }), Ok(work));
    assert_eq!(film(Limits { max_work: work - 1, ..usual }), Err(Error::WorkLimit));
    assert_eq!(film(Limits { max_work: 9, ..usual }), Err(Error::WorkLimit));
    let large = Err(Error::TooLarge { width: 64, height: 32 });
    assert_eq!(film(Limits { max_side: 63, ..usual }), large);
    assert_eq!(film(Limits { max_pixels: 2047, ..usual }), large);
    // Two that are not too large are so together.
    let two = [&own[..], &own].concat();
    let large = Err(Error::TooLarge { width: 64, height: 64 });
    let got = Decoder::new(Limits { max_pixels: 4095, ..usual }).info(&two);
    assert_eq!(got.map(|own| own.height), large);
    let tall = jpeg(32, 64, (0, 1), "-sample 2x2").repeat(2);
    let large = Err(Error::TooLarge { width: 32, height: 128 });
    let got = Decoder::new(Limits { max_side: 127, ..usual }).info(&tall);
    assert_eq!(got.map(|own| own.height), large);

    assert_eq!(decoder().picture(&own, &AtomicBool::new(true)), Err(Error::Stopped));
    assert!(matches!(decoder().picture(b"nothing of the kind", &GO), Err(Error::Corrupt(_))));
    let ink = run("cjpeg", "-sample 1x4,4x1,1x1", &{
        let mut own = b"P6 16 16 255\n".to_vec();
        own.resize(own.len() + 768, 9);
        own
    });
    assert!(matches!(decoder().info(&ink), Err(Error::Unsupported(_))));
}

#[test]
fn films_of_ffmpeg_are_as_it_reads_them() {
    let kinds = [
        ("yuvj420p", Colours::YCbCr, (2, 2)),
        ("yuvj422p", Colours::YCbCr, (2, 1)),
        ("yuvj444p", Colours::YCbCr, (1, 1)),
    ];
    for (form, colours, each) in kinds {
        let source = "-v error -nostdin -f lavfi -i testsrc2=s=150x101:d=0.2,noise=alls=9:allf=t";
        let how = format!("{source} -pix_fmt {form} -c:v mjpeg -q:v 3 -f mjpeg -");
        let film = run("ffmpeg", &how, &[]);
        let how = "-v error -f mjpeg -i - -f rawvideo -";
        let theirs = run("ffmpeg", how, &film);
        let mut theirs = theirs.iter();
        let mut from = 0;
        let mut room = None;
        let mut count = 0;
        while from < film.len() {
            let end = film[from..].windows(2).position(|own| own == [0xFF, 0xD9]).unwrap();
            let sample = &film[from..from + end + 2];
            from += end + 2;
            let own = decoder().in_film(150, 101).picture_in(sample, &GO, room.take()).unwrap();
            assert_eq!((own.info.colours, own.info.each, own.complete), (colours, each, true));
            for plane in &own.planes {
                for y in 0..plane.height() {
                    let line = plane.line(y);
                    assert_eq!(line.len(), plane.width());
                    // (Its transform is another, and T.81 leaves open how it is done.)
                    assert!(line.iter().zip(&mut theirs).all(|(a, b)| a.abs_diff(*b) <= 1));
                }
            }
            room = Some(own);
            count += 1;
        }
        assert_eq!((theirs.next(), count), (None, 5), "{form}");
    }
}
