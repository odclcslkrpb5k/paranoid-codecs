//! Films that are written are read again, by `paranoid-film` and by `FFmpeg`.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: a program known to be good, where a failure is a test failure"
)]

use paranoid_film::{Container, Limits, Reader, Shown};
use paranoid_toffv1 as ffv1;
use paranoid_tojpeg as jpeg;
use paranoid_tomkv::{Colour, End, Error, Kind, Sample, Track, Writer};
use std::process::Command;
use std::sync::atomic::AtomicBool;

const SECOND: u64 = 1_000_000_000;
/// How long a picture lasts: a 25th of a second.
const EACH: u64 = SECOND / 25;

/// The whole file.
fn finished(mut file: Vec<u8>, own: End) -> Vec<u8> {
    file.extend(own.last);
    for (at, own) in own.over {
        let at = usize::try_from(at).unwrap();
        file[at..][..own.len()].copy_from_slice(&own);
    }
    file
}

fn track(kind: Kind, codec: &str) -> Track<'_> {
    Track { kind, codec, setup: &[], each: None, language: None, name: None }
}

fn pictures(width: u32, height: u32) -> Kind {
    Kind::Pictures { width, height, shown: None, colour: None, fields: None }
}

fn sample(track: usize, time: u64, data: &[u8]) -> Sample<'_> {
    Sample { track, time, lasts: None, begins: true, data }
}

fn read(data: &[u8]) -> Reader {
    let mut reader = Reader::new(u64::try_from(data.len()).unwrap(), Limits::default());
    while let Some(own) = reader.wants() {
        let [from, to] = [own.start, own.end].map(|own| usize::try_from(own).unwrap());
        reader.give(&data[from..to]).unwrap();
    }
    reader
}

fn bytes<'a>(reader: &Reader, data: &'a [u8], track: usize, number: usize) -> &'a [u8] {
    let own = reader.film().sample(track, number).unwrap();
    &data[usize::try_from(own.at).unwrap()..][..usize::try_from(own.size).unwrap()]
}

/// What `FFmpeg` says or makes of a file.
fn ffmpeg(name: &str, data: &[u8], program: &str, before: &str, after: &str) -> Vec<u8> {
    let at = format!("{}/mkv-{}-{name}.mkv", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::write(&at, data).unwrap();
    let ended = Command::new(program)
        .args(["-v", "warning"])
        .args(before.split_whitespace())
        .arg(&at)
        .args(after.split_whitespace())
        .output()
        .unwrap();
    std::fs::remove_file(&at).unwrap();
    // (The first it says of any sound of Matroska, which names no loudspeakers, and the second also of files by libjpeg's `cjpeg`.)
    let usual = ["Guessed Channel Layout: mono", "EOI missing, emulating"];
    let said = String::from_utf8_lossy(&ended.stderr);
    let is_well = said.lines().all(|own| usual.iter().any(|usual| own.ends_with(usual)));
    assert!(ended.status.success() && is_well, "{name}: {said}");
    ended.stdout
}

const WIDTH: u32 = 64;
const HEIGHT: u32 = 48;

/// Light of a picture, and both colours together.
fn drawn(number: usize) -> (Vec<u8>, Vec<u8>) {
    let light = (0..64 * 48).map(|own| (own % 64 * 2 + own / 64 + number * 3).to_le_bytes()[0]);
    (light.collect(), vec![(100 + number).to_le_bytes()[0]; 32 * 24])
}

/// Three seconds of FFV1, with plain sound and a line of text.
fn made() -> Vec<u8> {
    let colours = ffv1::Colours::Yuv { across: 1, down: 1 };
    let info = ffv1::Info { width: WIDTH, height: HEIGHT, depth: 8, colours, has_alpha: false };
    let encoder = ffv1::Encoder::new(info, &ffv1::Ways::default()).unwrap();
    let colour = Colour { primaries: 1, transfer: 1, matrix: 1, is_full: false };
    let kind = Kind::Pictures {
        width: WIDTH,
        height: HEIGHT,
        shown: Some((128, 48)),
        colour: Some(colour),
        fields: None,
    };
    let sound = Kind::Sound { rate: 48_000, channels: 1, depth: Some(16) };
    let tracks = [
        Track { setup: encoder.description(), each: Some(EACH), ..track(kind, "V_FFV1") },
        Track { language: Some("nld"), ..track(sound, "A_PCM/INT/LIT") },
        Track {
            name: Some("Ondertitels"),
            language: Some("nl-BE"),
            ..track(Kind::Text, "S_TEXT/UTF8")
        },
    ];
    let (mut writer, mut file) = Writer::new(&tracks).unwrap();
    for number in 0..75usize {
        let (light, colour) = drawn(number);
        let plane = |samples, pitch| ffv1::Plane { samples: ffv1::Samples::Eight(samples), pitch };
        let planes = [plane(&light, 64), plane(&colour, 32), plane(&colour, 32)];
        let picture = encoder.picture(&planes, &AtomicBool::new(false)).unwrap();
        let time = u64::try_from(number).unwrap() * EACH;
        file.extend(writer.sample(&sample(0, time, &picture)).unwrap());
        let sound: Vec<u8> = (0..1920 * 2).map(|own| (own * number).to_le_bytes()[0]).collect();
        file.extend(writer.sample(&sample(1, time, &sound)).unwrap());
        if number == 30 {
            let own = Sample { lasts: Some(SECOND), ..sample(2, time, "één".as_bytes()) };
            file.extend(writer.sample(&own).unwrap());
        }
    }
    finished(file, writer.end().unwrap())
}

#[test]
fn a_film_is_read_as_it_was() {
    let data = made();
    let reader = read(&data);
    let film = reader.film();
    assert_eq!(film.container(), Some(Container::Matroska));
    assert!(film.is_whole());
    assert_eq!([0, 1, 2].map(|own| film.count(own)), [75, 75, 1]);
    let [first, second, third] = [0, 1, 2].map(|own| &film.tracks()[own]);
    assert_eq!((first.size, first.pixel), ((WIDTH, HEIGHT), (2, 1)));
    let colour = first.colour.unwrap();
    assert_eq!((colour.primaries, colour.matrix, colour.is_full), (1, 1, Some(false)));
    assert_eq!([first, second].map(|own| own.language), [Some(*b"und"), Some(*b"nld")]);
    assert_eq!(second.sound.unwrap().rate, 48_000);
    assert_eq!(bytes(&reader, &data, 2, 0), "één".as_bytes());
    let text = film.sample(2, 0).unwrap();
    let unit = i64::from(third.second.0) / i64::from(third.second.1);
    assert_eq!((text.shown, text.until), (unit * 12 / 10, Some(unit * 22 / 10)));
    // All pictures are there, each at its time.
    let setup = first.setup(*b"priv").unwrap();
    let limits = paranoid_lossless::Limits::default();
    let mut run = paranoid_lossless::ffv1::Run::new(limits, (WIDTH, HEIGHT), Some(setup)).unwrap();
    let unit = i64::from(first.second.0) / i64::from(first.second.1);
    for number in 0..75 {
        assert!(run.push(bytes(&reader, &data, 0, number)).unwrap().sound);
        let time = i64::try_from(number).unwrap() * unit / 25;
        assert_eq!(film.sample(0, number).unwrap().shown, time);
        assert!(matches!(film.at(0, time), Shown::Sample(own) if own == number));
        let stop = AtomicBool::new(false);
        let own = run.picture(number, |own| bytes(&reader, &data, 0, own), &stop).unwrap().unwrap();
        let paranoid_lossless::Samples::Eight(own) = &own.planes[0].samples else { continue };
        assert_eq!(*own, drawn(number).0);
    }
}

/// `FFmpeg` has nothing to warn of, and finds the same; also after it was told to go to a place.
#[test]
fn ffmpeg_reads_the_same() {
    let data = made();
    let own = ffmpeg("a", &data, "ffmpeg", "-nostdin -i", "-map 0:v -f rawvideo -");
    let want =
        (0..75).map(drawn).flat_map(|(light, colour)| [light, colour.clone(), colour].concat());
    assert!(own.into_iter().eq(want));
    let own =
        ffmpeg("b", &data, "ffmpeg", "-nostdin -ss 1.96 -i", "-map 0:v -frames:v 1 -f rawvideo -");
    assert_eq!(own[..64 * 48], drawn(49).0);
    let shown = "-show_entries format=duration:stream=codec_name,r_frame_rate,sample_aspect_ratio,color_space:stream_tags=language -of csv=p=0";
    let own = String::from_utf8(ffmpeg("c", &data, "ffprobe", "", shown)).unwrap();
    let want = ["ffv1,2:1,bt709,25/1", "pcm_s16le,0/0,nld", "subrip,0/0", "3.000000"];
    assert_eq!(own.split_whitespace().collect::<Vec<_>>(), want);
}

/// Motion JPEG, and a film that nobody finished: what was written can be played.
#[test]
fn what_was_not_finished_can_be_played() {
    let ways = jpeg::Ways { is_progressive: false, ..jpeg::Ways::default() };
    let (mut writer, mut file) = Writer::new(&[track(pictures(64, 48), "V_MJPEG")]).unwrap();
    for number in 0..100usize {
        let (light, colour) = drawn(number);
        let plane = |samples, pitch| jpeg::Plane { samples, pitch };
        let planes = [plane(&light, 64), plane(&colour, 32), plane(&colour, 32)];
        let colours = jpeg::Colours::Half;
        let own =
            jpeg::Planes { width: WIDTH, height: HEIGHT, planes: &planes, colours, is_full: true };
        let own = jpeg::encode_planes(&own, &ways, &jpeg::Facts::default()).unwrap();
        let time = u64::try_from(number).unwrap() * EACH;
        file.extend(writer.sample(&sample(0, time, &own)).unwrap());
    }
    // (The last second is not given yet.)
    let reader = read(&file);
    assert_eq!(reader.film().count(0), 75);
    let own = ffmpeg("d", &file, "ffmpeg", "-nostdin -i", "-f rawvideo -pix_fmt yuvj420p -");
    assert_eq!(own.len(), 75 * 64 * 48 * 3 / 2);
}

/// Pictures that are stored after those they are made of have earlier times; long pauses and large samples begin anew.
#[test]
fn times_and_sizes_of_all_kinds() {
    let (mut writer, mut written) = Writer::new(&[track(pictures(16, 16), "V_TEST")]).unwrap();
    let large = vec![7; 6 << 20];
    let all = [
        (0, true, 10),
        (3, false, 200),
        (1, false, 20_000),
        (2, false, 0),
        (400, false, 3),
        (399, true, large.len()),
        (401, true, 5),
        (400, false, 6),
        (1_000_000, false, 1),
        (1_000_001, false, 123),
    ];
    for (time, begins, long) in all {
        let own = Sample { begins, ..sample(0, time * EACH, &large[..long]) };
        written.extend(writer.sample(&own).unwrap());
    }
    // One that is much too early is refused, and the others stay.
    assert_eq!(writer.sample(&sample(0, 0, &[])), Err(Error::BadSample));
    assert_eq!(writer.sample(&sample(1, 0, &[])), Err(Error::BadSample));
    let data = finished(written, writer.end().unwrap());
    let reader = read(&data);
    let film = reader.film();
    assert!(film.is_whole());
    assert_eq!(film.count(0), all.len());
    let unit = i64::from(film.tracks()[0].second.0) / i64::from(film.tracks()[0].second.1);
    for (number, (time, begins, long)) in all.into_iter().enumerate() {
        let own = film.sample(0, number).unwrap();
        assert_eq!(own.shown, i64::try_from(time).unwrap() * unit / 25, "{number}");
        assert_eq!(own.begins, Some(begins), "{number}");
        assert_eq!(bytes(&reader, &data, 0, number), &large[..long], "{number}");
    }
}

#[test]
fn what_is_no_film_is_refused() {
    let sound = |rate, channels| track(Kind::Sound { rate, channels, depth: None }, "A_FLAC");
    let is_bad = |own: &[Track<'_>]| Writer::new(own).err() == Some(Error::BadTrack);
    assert!(is_bad(&[]) && is_bad(&[sound(0, 1)]) && is_bad(&[sound(8000, 0)]));
    assert!(is_bad(&[track(pictures(0, 1), "V_TEST")]));
    assert!(is_bad(&[sound(8000, 1); 127]) && !is_bad(&[sound(8000, 1); 126]));
    // One without samples is a film all the same.
    let (writer, file) = Writer::new(&[sound(8000, 1)]).unwrap();
    let data = finished(file, writer.end().unwrap());
    assert_eq!(read(&data).film().count(0), 0);
}
