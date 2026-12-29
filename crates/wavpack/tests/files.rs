//! Music out of files, as a player has it: what `paranoid-film` hands over is what the decoder takes, and all is heard as `FFmpeg` has it.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::similar_names,
    clippy::panic,
    reason = "a test: made files, where a failure is a test failure"
)]

use paranoid_film::{Container, Error, Key, Limits, Reader, Shown, Value};
use paranoid_wavpack::{Decoder, Samples};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

fn ffmpeg(args: &str) -> Vec<u8> {
    let args = format!("-hide_banner -loglevel error -nostdin -y {args}");
    let made = Command::new("ffmpeg").args(args.split(' ')).output().unwrap();
    assert!(made.status.success() && made.stderr.is_empty(), "{:?}", made.stderr.escape_ascii());
    made.stdout
}

/// Seven seconds of noise in a file of this kind, and what `FFmpeg` reads of it.
fn made(end: &str, how: &str) -> (Vec<u8>, Vec<u8>) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let turn = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!("paranoid-wavpack-{}-{turn}.{end}", std::process::id());
    let path = std::env::temp_dir().join(name);
    let shown = path.to_str().unwrap();
    ffmpeg(&format!("-f lavfi -i anoisesrc=r=44100:d=7:a=0.7:seed=7 {how} {shown}"));
    let theirs = ffmpeg(&format!("-i {shown} -f s16le -"));
    let file = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    (file, theirs)
}

/// Goes on to the end; and how many bytes were asked for.
fn go(reader: &mut Reader, file: &[u8]) -> (usize, Result<(), Error>) {
    let mut all = 0;
    while let Some(own) = reader.wants() {
        let own = own.start as usize..own.end as usize;
        all += own.len();
        if let Err(error) = reader.give(&file[own]) {
            return (all, Err(error));
        }
    }
    (all, Ok(()))
}

fn opened(file: &[u8]) -> (Reader, Result<(), Error>) {
    let mut reader = Reader::new(file.len() as u64, Limits::default());
    let ended = go(&mut reader, file).1;
    (reader, ended)
}

/// All samples of a file from this one on.
fn heard(reader: &Reader, file: &[u8], from: usize) -> Vec<u8> {
    let film = reader.film();
    let is_file = film.container() == Some(Container::WavPack);
    let mut decoder = if is_file { Decoder::new() } else { Decoder::matroska() };
    let mut to = Vec::new();
    for number in from..film.count(0) {
        let own = film.sample(0, number).unwrap();
        let mut data = Vec::new();
        film.unpack(0, number, &file[own.at as usize..][..own.size as usize], &mut data).unwrap();
        let frame = decoder.frame(&data).unwrap();
        assert!(!frame.is_damaged && frame.bytes == data.len(), "{number}");
        assert!(frame.first.is_none_or(|first| first == own.shown as u64));
        let Samples::Whole { depth: 16, own } = frame.samples else { panic!("{number}") };
        to.extend(own.iter().flat_map(|own| i16::try_from(*own).unwrap().to_le_bytes()));
    }
    to
}

const TAGS: &str = "-metadata title=Rauschen -metadata artist=Niemand -metadata track=3/9";

#[test]
fn music_is_played_out_of_files() {
    for (end, how, channels) in [
        ("wv", "-ac 2 -sample_fmt s16p", 2),
        ("wv", "-ac 1 -sample_fmt s16p", 1),
        ("mka", "-ac 2 -c:a wavpack -sample_fmt s16p", 2),
    ] {
        let (file, theirs) = made(end, &format!("{how} {TAGS}"));
        let (reader, ended) = opened(&file);
        ended.unwrap();
        let film = reader.film();
        let track = &film.tracks()[0];
        assert_eq!((track.codec, track.sound.unwrap().channels), (*b"wvpk", channels));
        assert!(heard(&reader, &file, 0) == theirs, "{end} {how}");
        let title = film.notes().iter().find(|own| own.key == Key::Title).unwrap();
        assert_eq!(title.value, Value::Text("Rauschen".to_owned()));
        if end == "wv" {
            let sound = track.sound.unwrap();
            assert_eq!((sound.rate, sound.bits, track.ends), (44_100, 16, Some(308_700)));
            assert_eq!(track.second, (44_100, 1));
            assert_eq!(film.notes().len(), 4);
        }
    }
}

/// A place is found without all that lies before it, and is the one that all of the index has.
#[test]
fn places_are_found() {
    let (file, theirs) = made("wv", "-ac 2 -sample_fmt s16p");
    let (reader, _) = opened(&file);
    for time in [0, 1, 40_000, 100_000, 222_222, 300_000, 308_699, 999_999_999] {
        let mut near = reader.near(0, time).unwrap();
        // (Until it is found: what comes after it is read as it would be anyway.)
        let mut all = 0;
        while matches!(near.film().at(0, time), Shown::NotYet) && near.film().count(0) == 0 {
            let own = near.wants().unwrap();
            all += own.end - own.start;
            near.give(&file[own.start as usize..own.end as usize]).unwrap();
        }
        assert!(all < 700_000, "{time}: {all} of {}", file.len());
        go(&mut near, &file).1.unwrap();
        let Shown::Sample(found) = near.film().at(0, time) else { panic!("{time}") };
        let Shown::Sample(wanted) = reader.film().at(0, time) else { panic!("{time}") };
        let (found, wanted) = (near.film().sample(0, found), reader.film().sample(0, wanted));
        assert_eq!(found, wanted, "{time}");
        let first = near.film().sample(0, 0).unwrap();
        assert!(heard(&near, &file, 0) == theirs[first.shown as usize * 4..], "{time}");
    }
}

/// With something else in it, all other blocks are there; without its end, all before that.
#[test]
fn files_that_are_damaged() {
    let (file, theirs) = made("wv", "-ac 2 -sample_fmt s16p");
    let (reader, _) = opened(&file);
    let count = reader.film().count(0);
    let third = reader.film().sample(0, 2).unwrap();
    let (from, long) = (third.at as usize, third.size as usize);
    let (first, last) = (third.shown as usize * 4, third.until.unwrap() as usize * 4);
    let rest = [&theirs[..first], &theirs[last..]].concat();
    // (Its head is not one; it lost some bytes; and something was put before it that looks like one.)
    let mut one = file.clone();
    one[from] = b'x';
    let two = [&file[..from + 40], &file[from + 47..]].concat();
    let (reader, ended) = opened(&one);
    ended.unwrap();
    assert_eq!(reader.film().count(0), count - 1);
    assert!(rest.eq(&heard(&reader, &one, 0)));
    // (Where the next one is was told by this: so that is not found, but the one after it.)
    let (reader, ended) = opened(&two);
    ended.unwrap();
    let last = reader.film().sample(0, count - 2).unwrap();
    let wanted = opened(&file).0.film().sample(0, count - 1).unwrap();
    assert_eq!((last.at + 7, last.size, last.shown), (wanted.at, wanted.size, wanted.shown));
    let put = [&file[..from], b"wvpkwvp", &file[from..]].concat();
    assert!(theirs.eq(&heard(&opened(&put).0, &put, 0)));
    let cut = &file[..from + long / 2];
    let (reader, ended) = opened(cut);
    assert_eq!((ended, reader.film().count(0)), (Err(Error::Truncated), 2));
}
