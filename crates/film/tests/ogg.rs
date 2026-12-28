//! Ogg as `FFmpeg` writes it, compared with what it reads; joined, cut off and damaged.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::disallowed_methods,
    reason = "a test: small made films, where a failure is a test failure"
)]

use paranoid_film::{Container, Error, Film, Key, Kind, Limits, Reader, Shown, Value};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

/// A name for a file, that no other test has.
fn path(name: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let turn = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}/ogg-{}-{turn}-{name}", env!("CARGO_TARGET_TMPDIR"), std::process::id())
}

fn run(how: &str) {
    let all = ["-v", "error", "-y"].into_iter().chain(how.split(' '));
    assert!(Command::new("ffmpeg").args(all).status().unwrap().success(), "{how}");
}

/// What `FFmpeg` writes of three seconds of sound and pictures.
fn made(name: &str, how: &str) -> Vec<u8> {
    let path = path(name);
    let from =
        "-f lavfi -i testsrc2=s=350x280:r=25:d=3 -f lavfi -i anoisesrc=r=48000:d=3.1:a=0.2:seed=7";
    run(&format!("{from} {how} {path}"));
    let own = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    own
}

fn read(data: &[u8], range: usize) -> (Reader, Result<(), Error>) {
    let limits = Limits { range, ..Limits::default() };
    let mut reader = Reader::new(data.len() as u64, limits);
    while let Some(own) = reader.wants() {
        assert!(own.start < own.end && own.end <= data.len() as u64, "{own:?}");
        let own = reader.give(&data[own.start as usize..own.end as usize]);
        if own.is_err() {
            return (reader, own);
        }
    }
    (reader, Ok(()))
}

fn sample(film: &Film, data: &[u8], track: usize, number: usize) -> Vec<u8> {
    let own = film.sample(track, number).unwrap();
    let bytes = &data[own.at as usize..][..own.size as usize];
    let mut to = Vec::new();
    film.unpack(track, number, bytes, &mut to).unwrap();
    if !bytes.is_empty() {
        let cut = &bytes[..bytes.len() - 1];
        assert_eq!(film.unpack(track, number, cut, &mut Vec::new()), Err(Error::Truncated));
    }
    to
}

/// The packets of a stream as `FFmpeg` has them: when each is shown, how long, whether it can be begun at, and its bytes' sum.
fn theirs(data: &[u8], which: usize) -> Vec<(i64, String)> {
    let path = path("in.ogg");
    std::fs::write(&path, data).unwrap();
    let asked = "packet=pts,data_hash";
    let own = Command::new("ffprobe")
        .args(["-v", "error", "-show_data_hash", "adler32", "-of", "csv=p=0"])
        .args(["-select_streams", &which.to_string(), "-show_entries", asked, &path])
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    let text = String::from_utf8(own.stdout).unwrap();
    text.lines()
        .map(|line| {
            let mut all = line.split(',');
            let shown = all.next().unwrap().parse().unwrap();
            (shown, all.next().unwrap().rsplit(':').next().unwrap().to_owned())
        })
        .collect()
}

fn adler(own: &[u8]) -> String {
    let (mut a, mut b) = (1u32, 0u32);
    for own in own {
        a = (a + u32::from(*own)) % 65_521;
        b = (b + a) % 65_521;
    }
    format!("{:08x}", b << 16 | a)
}

fn ours(film: &Film, data: &[u8], track: usize) -> Vec<(i64, String)> {
    (0..film.count(track))
        .map(|at| (film.sample(track, at).unwrap().shown, adler(&sample(film, data, track, at))))
        .collect()
}

const VIDEO: &str = "-c:v libtheora -g 12 -q:v 9 -c:a libvorbis -ac 2";

#[test]
fn ogg_that_ffmpeg_writes() {
    for (name, how, codecs) in [
        ("a.ogg", "-vn -c:a libvorbis -q:a 3", &[b"vorb"][..]),
        ("b.ogg", "-vn -c:a libvorbis -ac 6 -q:a 9 -page_duration 1", &[b"vorb"]),
        ("c.opus", "-vn -c:a libopus -frame_duration 20", &[b"Opus"]),
        ("d.opus", "-vn -c:a libopus -frame_duration 2.5 -b:a 40k", &[b"Opus"]),
        ("e.opus", "-vn -c:a libopus -frame_duration 60 -application voip -b:a 12k", &[b"Opus"]),
        ("f.oga", "-vn -c:a flac -ac 2", &[b"fLaC"]),
        ("g.oga", "-vn -c:a flac -frame_size 1000 -ar 44100", &[b"fLaC"]),
        ("h.spx", "-vn -c:a libspeex -ar 16000 -frames_per_packet 3", &[b"spex"]),
        ("i.ogv", VIDEO, &[b"theo", b"vorb"]),
        ("j.ogv", "-c:v libtheora -g 100 -q:v 1 -an", &[b"theo"]),
        (
            "k.ogg",
            "-c:v libtheora -c:a flac -map 0:v -map 1:a -map 1:a -c:a:1 libopus",
            &[b"theo", b"fLaC", b"Opus"],
        ),
    ] {
        let data = made(name, how);
        let (reader, result) = read(&data, 1 << 16);
        result.unwrap();
        let film = reader.film();
        assert_eq!((film.container(), film.skipped()), (Some(Container::Ogg), 0));
        let own: Vec<_> = film.tracks().iter().map(|own| &own.codec).collect();
        assert_eq!(own, codecs, "{name}");
        for (which, track) in film.tracks().iter().enumerate() {
            let (own, mut wanted) = (ours(film, &data, which), theirs(&data, which));
            if track.codec == *b"vorb" {
                // (The first packet has no sound of its own, for which `FFmpeg` puts it before the beginning.)
                assert!(wanted[0].0 < 0 && own[0].0 == 0 && own[1].0 == 0);
                wanted[0].0 = 0;
            }
            let differs = own.iter().zip(&wanted).position(|own| own.0 != own.1);
            let pair = differs.map(|at| (at, &own[at], &wanted[at]));
            assert_eq!((pair, own.len()), (None, wanted.len()), "{name} {which}");
            // It ends where it was made to, and that was known before all was read.
            let (rate, by) = track.second;
            let long = if track.kind == Kind::Sound { 3.1 } else { 3.0 };
            let ends = f64::from(i32::try_from(track.ends.unwrap()).unwrap()) * f64::from(by)
                / f64::from(rate);
            assert!(
                (ends - long).abs() < if track.codec == *b"spex" { 0.07 } else { 0.001 },
                "{name} {ends}"
            );
            // (The last page of the file is of one track.)
            assert!(track.long.is_none_or(|own| Some(own) == track.ends), "{name}");
            for at in [1, 2, film.count(which) / 2, film.count(which) - 1] {
                let one = film.sample(which, at).unwrap();
                assert_eq!(film.at(which, one.shown), Shown::Sample(at), "{name} {at}");
            }
        }
        let is_told = film.tracks().iter().any(|own| own.long.is_some());
        // (A short one is read whole at once.)
        assert!(is_told || data.len() < 150_000, "{name}");
        // However it is read, it is the same.
        let (other, _) = read(&data, 1 << 20);
        assert_eq!(film.tracks(), other.film().tracks());
        for which in 0..film.tracks().len() {
            let all = |film: &Film| {
                (0..film.count(which)).map(|at| film.sample(which, at)).collect::<Vec<_>>()
            };
            assert_eq!(all(film), all(other.film()));
        }
    }
}

/// What its pictures and sound are.
#[test]
fn what_a_stream_says_of_itself() {
    let data = made("l.ogv", &format!("{VIDEO} -metadata title=Kö.lsch -metadata ALBUM=two=2"));
    let (reader, _) = read(&data, 0);
    let film = reader.film();
    let own = &film.tracks()[0];
    assert_eq!((own.size, own.second), ((352, 288), (25, 1)));
    let crop = own.crop.unwrap();
    assert_eq!((crop.width, crop.height), (350, 280));
    let begins: Vec<_> =
        (0..75).filter(|at| film.sample(0, *at).unwrap().begins == Some(true)).collect();
    assert!(begins.len() >= 7 && begins[1] == 12, "{begins:?}");
    assert_eq!(film.begin(0, 23), Some(12));
    let sound = film.tracks()[1].sound.unwrap();
    assert_eq!((sound.rate, sound.channels), (48_000, 2));
    let find = |key| film.notes().iter().find(|own| own.key == key).map(|own| own.value.clone());
    assert_eq!(find(Key::Title), Some(Value::Text("Kö.lsch".into())));
    assert_eq!(find(Key::Album), Some(Value::Text("two=2".into())));
    // Its first packets are as Matroska has them.
    let path = path("m.mkv");
    let from = format!("{path}.ogv");
    std::fs::write(&from, &data).unwrap();
    run(&format!("-i {from} -c copy {path}"));
    let other = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(&from).unwrap();
    let (other, _) = read(&other, 0);
    for (one, other) in film.tracks().iter().zip(other.film().tracks()) {
        assert_eq!(one.codec, other.codec);
        let [one, other] = [one, other].map(|own| own.setup(*b"priv").unwrap());
        // (Of the sound's comments `FFmpeg` leaves some out.)
        assert!(one.starts_with(&[2]) && one[one.len() - 3000..] == other[other.len() - 3000..]);
    }
}

/// Streams after each other are one film, whose times go on.
#[test]
fn streams_that_follow_each_other() {
    let one = made("n.ogg", "-vn -c:a libvorbis -q:a 3 -serial_offset 5");
    let two = made("o.ogg", "-vn -c:a libvorbis -q:a 9 -ac 2 -serial_offset 6");
    let (alone, _) = read(&one, 0);
    let count = alone.film().count(0);
    let data = [&one[..], &one, &two].concat();
    let (reader, result) = read(&data, 0);
    result.unwrap();
    let film = reader.film();
    assert_eq!((film.tracks().len(), film.skipped()), (1, 0));
    let ends = alone.film().tracks()[0].ends.unwrap();
    for turn in 0..count {
        let first = film.sample(0, turn).unwrap();
        let next = film.sample(0, turn + count).unwrap();
        assert_eq!((first.shown + ends, first.form, next.form), (next.shown, 0, 0));
        assert_eq!(sample(film, &data, 0, turn), sample(film, &data, 0, turn + count));
    }
    let last = film.sample(0, 2 * count).unwrap();
    assert_eq!((last.shown, last.form), (2 * ends, 1));
    assert_eq!(film.tracks()[0].ends, Some(3 * ends));
}

/// A part cut out of a stream begins at 0, what is damaged is left out, and all else keeps its time.
#[test]
fn damage_is_left_out() {
    let data = made("p.ogg", "-vn -c:a libvorbis -q:a 5");
    let (whole, _) = read(&data, 0);
    let whole = whole.film();
    // Where pages begin.
    let pages: Vec<usize> =
        data.windows(5).enumerate().filter(|own| own.1 == b"OggS\0").map(|own| own.0).collect();
    assert!(pages.len() > 4);
    let all = |film: &Film, data: &[u8]| ours(film, data, 0);
    let right = all(whole, &data);
    for (turn, page) in pages[3..pages.len() - 2].iter().enumerate() {
        let mut own = data.clone();
        own[page + 50 + turn] ^= 1 << (turn % 8);
        let (reader, result) = read(&own, 0);
        assert_eq!(result, Ok(()));
        let left = all(reader.film(), &own);
        assert!(
            left.len() < right.len() && left.len() + 60 > right.len(),
            "{} {}",
            left.len(),
            right.len()
        );
        // (The first after it is a little too long, as nobody knows what was before it.)
        let odd = left.iter().filter(|own| !right.contains(own)).count();
        assert!(odd <= 60, "{odd}");
        assert_eq!(left.last(), right.last());
    }
    // Cut off, and with something before it that is none.
    let (reader, result) = read(&data[..data.len() - 5], 0);
    assert_eq!(result, Err(Error::Truncated));
    assert!(reader.film().count(0) > 100 && reader.film().is_whole());
    // A broadcast that someone came to late.
    let mut late = data.clone();
    for page in &pages[2..] {
        let until = i64::from_le_bytes(late[page + 6..page + 14].try_into().unwrap());
        late[page + 6..page + 14].copy_from_slice(&(until + 480_000_000).to_le_bytes());
        let size = 27 + usize::from(late[page + 26]);
        let long: usize = late[page + 27..page + size].iter().map(|own| usize::from(*own)).sum();
        late[page + 22..page + 26].fill(0);
        let mut sum = 0u32;
        for own in &late[*page..page + size + long] {
            sum ^= u32::from(*own) << 24;
            for _ in 0..8 {
                sum = sum << 1 ^ if sum >> 31 == 1 { 0x04C1_1DB7 } else { 0 };
            }
        }
        late[page + 22..page + 26].copy_from_slice(&sum.to_le_bytes());
    }
    let (reader, _) = read(&late, 0);
    assert_eq!(all(reader.film(), &late), right);
    assert_eq!(reader.film().tracks()[0].ends, whole.tracks()[0].ends);
}

/// Any time can be come to without all that is before it, and what is found there is what the whole film has.
#[test]
fn any_time_is_found_without_an_index() {
    for (name, how) in [
        ("q.opus", "-vn -c:a libopus -b:a 200k"),
        ("r.ogg", "-vn -c:a libvorbis -q:a 9"),
        ("s.oga", "-vn -c:a flac"),
        ("t.ogv", VIDEO),
        ("u.ogv", "-c:v libtheora -g 100 -q:v 5 -c:a libopus"),
    ] {
        let path = path(name);
        run(&format!(
            "-f lavfi -i testsrc2=s=320x240:r=25:d=40 -f lavfi -i anoisesrc=r=48000:d=40:a=0.2:seed=3 {how} {path}"
        ));
        let data = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let (whole, _) = read(&data, 1 << 16);
        let film = whole.film();
        // (What is known as soon as the first pages were read is enough.)
        let mut early =
            Reader::new(data.len() as u64, Limits { range: 1 << 16, ..Limits::default() });
        while early.film().tracks().iter().all(|own| own.long.is_none()) {
            let own = early.wants().unwrap();
            early.give(&data[own.start as usize..own.end as usize]).unwrap();
        }
        for track in 0..film.tracks().len() {
            let second = i64::from(film.tracks()[track].second.0);
            for tenth in [0, 1, 57, 130, 133, 211, 305, 398, 399] {
                let time = tenth * second / 10;
                let mut near = early.near(track, time).unwrap();
                let mut bytes = 0;
                while near.film().at(track, time) == Shown::NotYet {
                    let Some(own) = near.wants() else { break };
                    bytes += own.end - own.start;
                    near.give(&data[own.start as usize..own.end as usize]).unwrap();
                }
                let (Shown::Sample(at), Shown::Sample(right)) =
                    (near.film().at(track, time), film.at(track, time))
                else {
                    panic!("{name} {track} {tenth}")
                };
                let own = near.film().sample(track, at).unwrap();
                let wanted = film.sample(track, right).unwrap();
                assert_eq!(
                    (own.at, own.size, own.shown),
                    (wanted.at, wanted.size, wanted.shown),
                    "{name} {tenth}"
                );
                let first = |film: &Film, at| {
                    film.sample(track, film.begin(track, at).unwrap()).unwrap().shown
                };
                assert_eq!(first(near.film(), at), first(film, right), "{name} {tenth}");
                // Sound has as much before it as decoders need.
                if film.tracks()[track].kind == Kind::Sound {
                    assert!(
                        near.film().sample(track, 0).unwrap().shown <= (time - second / 5).max(0),
                        "{name} {tenth}"
                    );
                }
                assert!(bytes < 1 << 21, "{name} {tenth}: {bytes}");
                assert_eq!(
                    sample(near.film(), &data, track, at),
                    sample(film, &data, track, right)
                );
            }
        }
    }
}
