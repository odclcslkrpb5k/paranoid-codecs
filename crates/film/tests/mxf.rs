//! MXF, as `FFmpeg` writes it, and as it reads what is in it.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::disallowed_methods,
    reason = "a test: small made films, where a failure is a test failure"
)]

use paranoid_film::{Container, Error, Film, Kind, Limits, Reader, Shown};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

/// MPEG-2 with pictures that are stored before others which are shown first, and two tracks of sound.
const LONG: &str = "-map 0 -map 1 -map 1 -c:v mpeg2video -bf 2 -g 12 -b:v 2M -ac 1 -c:a pcm_s16le";
/// Two seconds of a picture and a tone.
const SOURCE: &str = "-y -f lavfi -i testsrc2=s=192x144:r=25:d=2 -f lavfi -i sine=r=48000:d=2";

fn path(end: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let turn = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}/mxf-{}-{turn}.{end}", env!("CARGO_TARGET_TMPDIR"), std::process::id())
}

fn run(tool: &str, how: &str) -> String {
    let own = Command::new(tool).args(["-v", "error"]).args(how.split(' ')).output().unwrap();
    assert!(own.status.success(), "{how}: {}", String::from_utf8_lossy(&own.stderr));
    String::from_utf8(own.stdout).unwrap()
}

fn taken(path: &str) -> Vec<u8> {
    let own = std::fs::read(path).unwrap();
    std::fs::remove_file(path).unwrap();
    own
}

fn made(how: &str) -> Vec<u8> {
    let path = path("mxf");
    run("ffmpeg", &format!("{SOURCE} {how} {path}"));
    taken(&path)
}

fn read(data: &[u8], range: usize) -> (Reader, Result<(), Error>) {
    let mut reader = Reader::new(data.len() as u64, Limits { range, ..Limits::default() });
    while let Some(own) = reader.wants() {
        assert!(own.start < own.end && own.end <= data.len() as u64, "{own:?}");
        let own = reader.give(&data[own.start as usize..own.end as usize]);
        if own.is_err() {
            return (reader, own);
        }
    }
    (reader, Ok(()))
}

/// Each sample of a track: its bytes, when it is shown, and whether decoding can begin with it.
fn ours(film: &Film, data: &[u8], track: usize) -> Vec<(Vec<u8>, i64, bool)> {
    let all = (0..film.count(track)).map(|number| {
        let own = film.sample(track, number).unwrap();
        let mut to = Vec::new();
        let bytes = &data[own.at as usize..][..own.size as usize];
        film.unpack(track, number, bytes, &mut to).unwrap();
        (to, own.shown, own.begins == Some(true))
    });
    all.collect()
}

/// All bytes of a track as `FFmpeg` hands them on, and when each of its samples is shown, and whether one can begin with it.
fn theirs(data: &[u8], track: usize) -> (Vec<u8>, Vec<(i64, bool)>) {
    let (from, to) = (path("mxf"), path("bin"));
    std::fs::write(&from, data).unwrap();
    run("ffmpeg", &format!("-y -i {from} -map 0:{track} -c copy -f data {to}"));
    let how = format!("-select_streams {track} -show_entries packet=pts,flags -of csv=p=0 {from}");
    let text = run("ffprobe", &how);
    std::fs::remove_file(&from).unwrap();
    let all = text.lines().map(|line| {
        let (time, flags) = line.split_once(',').unwrap();
        (time.parse().unwrap(), flags.starts_with('K'))
    });
    (taken(&to), all.collect())
}

fn joined(all: &[(Vec<u8>, i64, bool)]) -> Vec<u8> {
    all.iter().flat_map(|own| own.0.iter().copied()).collect()
}

/// Compares all tracks of a film: what each is, its bytes, and the times of its pictures.
fn same(data: &[u8], codecs: &[&[u8; 4]]) {
    let (reader, ended) = read(data, 1 << 16);
    ended.unwrap();
    let film = reader.film();
    assert_eq!(film.container(), Some(Container::Mxf));
    let tracks = film.tracks();
    assert_eq!(tracks.iter().map(|own| &own.codec).collect::<Vec<_>>(), codecs);
    for (number, track) in tracks.iter().enumerate() {
        let own = ours(film, data, number);
        let (bytes, times) = theirs(data, number);
        assert!(joined(&own) == bytes, "{number}: {} {}", joined(&own).len(), bytes.len());
        if track.kind == Kind::Picture {
            assert!(track.size == (192, 144) && track.second == (25, 1));
            // (What `FFmpeg` writes does not tell the order of H.264.)
            assert_eq!(track.is_counted, track.codec == *b"avc3");
            let time = |own, stored| if track.is_counted { stored } else { own };
            let times = times.iter().zip(0..).map(|(own, stored)| (time(own.0, stored), own.1));
            assert_eq!(
                own.iter().map(|own| (own.1, own.2)).collect::<Vec<_>>(),
                times.collect::<Vec<_>>()
            );
            let at = own.iter().position(|own| own.1 == 7).unwrap();
            assert_eq!(film.at(number, 7), Shown::Sample(at));
        } else {
            let sound = track.sound.unwrap();
            assert_eq!((sound.channels, sound.rate, sound.bits), (1, 48000, 16));
        }
    }
}

#[test]
fn pictures_and_sound_side_by_side() {
    same(&made(LONG), &[b"mpg2", b"ipcm", b"ipcm"]);
}

#[test]
fn pictures_of_other_codecs() {
    let h264 = "-map 0 -c:v libx264 -preset ultrafast -bf 2 -b_strategy 0 -g 12";
    same(&made(h264), &[b"avc3"]);
    same(&made("-map 0 -c:v prores -profile:v 2"), &[b"apch"]);
}

/// As editors have them: each track in a file of its own, and in one piece.
#[test]
fn a_file_for_each_track() {
    let dnxhd = "-c:v dnxhd -b:v 36M -s 1920x1080 -pix_fmt yuv422p -frames:v 4 -f mxf_opatom";
    let data = made(&format!("-map 0 {dnxhd}"));
    let (reader, ended) = read(&data, 1 << 16);
    ended.unwrap();
    let film = reader.film();
    let own = ours(film, &data, 0);
    assert_eq!((film.tracks()[0].codec, own.len()), (*b"AVdn", 4));
    assert!(own.iter().all(|own| own.0.len() == 188_416 && own.2));
    let is_same = joined(&own) == theirs(&data, 0).0;
    assert!(is_same);
    let data = made("-map 1 -ac 1 -c:a pcm_s16le -f mxf_opatom");
    let (reader, ended) = read(&data, 1 << 16);
    ended.unwrap();
    let film = reader.film();
    // (4,096 moments each: 96,000 are 23 of these and 1,792.)
    assert_eq!((film.count(0), film.tracks()[0].second), (24, (48000, 1)));
    assert_eq!(film.sample(0, 23).unwrap().shown, 23 * 4096);
    let is_same = joined(&ours(film, &data, 0)) == theirs(&data, 0).0;
    assert!(is_same);
}

/// Without what comes at the end nothing tells where samples are, and each is found by itself; also if other bytes come before the first part.
#[test]
fn without_an_index() {
    let data = made(LONG);
    let (whole, _) = read(&data, 1 << 16);
    let last = whole.film().sample(0, 47).unwrap();
    let cut = &data[..last.at as usize];
    for before in [0, 100] {
        let cut = [&vec![7; before][..], cut].concat();
        let (reader, ended) = read(&cut, 1 << 16);
        ended.unwrap();
        for track in 0..3 {
            let (own, whole) = (ours(reader.film(), &cut, track), ours(whole.film(), &data, track));
            assert_eq!(own.len(), 47, "{track}");
            assert!(
                own.iter().zip(&whole).all(|(own, whole)| own.0 == whole.0 && own.2 == whole.2)
            );
        }
        // (In what order they are shown is then not known.)
        assert!(reader.film().tracks()[0].is_counted);
    }
}

/// An index whose last entry is wrong is not believed.
#[test]
fn an_index_that_lies() {
    let data = made(LONG);
    let (whole, _) = read(&data, 1 << 16);
    let mut own = data.clone();
    // (Entries of 15 bytes each, whose last 12 say where the unit is, and where the sound in it.)
    let key = [6, 0x0E, 0x2B, 0x34, 2, 0x53, 1, 1, 0x0D, 1, 2, 1, 1, 0x10, 1, 0];
    let at = own.windows(16).rposition(|own| *own == key).unwrap();
    let list = own[at..].windows(4).position(|own| *own == [0x3F, 0x0A, 2, 0xF6]).unwrap();
    own[at + list + 12 + 49 * 15 + 10] ^= 1;
    let (reader, ended) = read(&own, 1 << 16);
    ended.unwrap();
    for track in 0..3 {
        let bytes = joined(&ours(whole.film(), &data, track));
        assert!(joined(&ours(reader.film(), &own, track)) == bytes, "{track}");
    }
}

/// Of the tape format D-10: each sound beside the others, in 32 bits with marks.
#[test]
fn sound_of_tapes() {
    let picture = "-c:v mpeg2video -s 720x608 -pix_fmt yuv422p -g 1 -b:v 30M -minrate 30M -maxrate 30M -bufsize 1200000 -rc_init_occupancy 1200000 -ps 1 -qmin 1 -qmax 12 -dc 10 -flags +ildct+low_delay -intra_vlc 1 -non_linear_quant 1";
    let data =
        made(&format!("-map 0 -map 1 {picture} -ac 2 -c:a pcm_s16le -frames:v 5 -f mxf_d10"));
    let (reader, ended) = read(&data, 1 << 16);
    ended.unwrap();
    let film = reader.film();
    assert_eq!(film.tracks()[0].codec, *b"mpg2");
    let (own, sound) = (joined(&ours(film, &data, 1)), film.tracks()[1].sound.unwrap());
    assert_eq!((film.count(0), own.len()), (5, 5 * 1920 * sound.channels as usize * 2));
    let (theirs, _) = theirs(&data, 1);
    assert!(own == theirs, "{} {}", own.len(), theirs.len());
}

/// However little is given at once, and wherever a film is cut off or damaged, it ends, and never with a panic.
#[test]
fn any_damage_ends() {
    let data = made(LONG);
    let (whole, _) = read(&data, 1 << 16);
    let (small, ended) = read(&data, 64);
    ended.unwrap();
    for track in 0..3 {
        assert_eq!(ours(small.film(), &data, track), ours(whole.film(), &data, track));
    }
    for cut in (0..data.len()).step_by(data.len() / 97) {
        let _ended = read(&data[..cut], 1 << 16);
    }
    let mut state = 1u64;
    for _ in 0..600 {
        let mut own = data.clone();
        for turn in 0..4 {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            // (Mostly in the sets and the index, which are at both ends.)
            let at = (state >> 33) as usize % 12_000;
            let at = if turn % 2 == 0 { at } else { own.len() - 1 - at };
            own[at] = state.to_be_bytes()[1];
        }
        let (reader, _) = read(&own, 1 << 16);
        for track in 0..reader.film().tracks().len() {
            for number in 0..reader.film().count(track) {
                assert!(reader.film().sample(track, number).is_some());
            }
        }
    }
}

/// A first part that says to have nothing in it is no part, however much of what comes after it is at hand.
#[test]
fn a_part_of_no_size() {
    let mut own = vec![6, 0x0E, 0x2B, 0x34, 2, 5, 1, 1, 0x0D, 1, 2, 1, 1, 2, 0, 0, 0];
    own.resize(400, 0);
    let want = Err(Error::Invalid("the first part of a film in MXF"));
    assert_eq!(read(&own, 0).1, want);
    // (All of it at once, which is more than is wanted.)
    let mut reader = Reader::new(400, Limits::default());
    assert!(reader.wants().is_some_and(|own| own.start == 0 && own.end < 100));
    assert_eq!(reader.give(&own), want);
    // (And with its size it is one, in which there is nothing.)
    own[16] = 88;
    assert_eq!(read(&own, 0).1, Err(Error::Invalid("a film without tracks")));
}
