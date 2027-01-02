//! Files of sound alone, as `FFmpeg` writes them and as it reads what is in them.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::disallowed_methods,
    reason = "a test: small made films, where a failure is a test failure"
)]

use paranoid_film::{Container, Error, Film, Key, Limits, Reader, Shown, Value};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

fn path(name: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let turn = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}/plain-{}-{turn}-{name}", env!("CARGO_TARGET_TMPDIR"), std::process::id())
}

fn ffmpeg(how: &str) -> Vec<u8> {
    let all = ["-v", "error", "-y"].into_iter().chain(how.split(' '));
    let own = Command::new("ffmpeg").args(all).output().unwrap();
    assert!(own.status.success(), "{how}: {}", String::from_utf8_lossy(&own.stderr));
    own.stdout
}

fn made(name: &str, how: &str) -> Vec<u8> {
    let path = path(name);
    ffmpeg(&format!("-f lavfi -i anoisesrc=r=44100:d=1.7:a=0.7:seed=7 {how} {path}"));
    let own = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    own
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

/// All samples, one after the other: their bytes, and where each begins and ends in time.
fn all(film: &Film, data: &[u8]) -> (Vec<u8>, Vec<(i64, Option<i64>)>) {
    let (mut to, mut times) = (Vec::new(), Vec::new());
    for number in 0..film.count(0) {
        let own = film.sample(0, number).unwrap();
        let bytes = &data[own.at as usize..][..own.size as usize];
        film.unpack(0, number, bytes, &mut to).unwrap();
        times.push((own.shown, own.until));
        assert_eq!(film.at(0, own.shown), Shown::Sample(number));
        assert_eq!(film.at(0, own.until.unwrap_or(own.shown + 1) - 1), Shown::Sample(number));
    }
    assert_eq!(film.sample(0, film.count(0)), None);
    (to, times)
}

/// What `FFmpeg` hands to a decoder.
fn theirs(name: &str, data: &[u8], form: &str) -> Vec<u8> {
    let path = path(name);
    std::fs::write(&path, data).unwrap();
    let own = ffmpeg(&format!("-i {path} -map 0 -c copy -f {form} -"));
    std::fs::remove_file(&path).unwrap();
    own
}

#[test]
fn plain_sound_is_where_it_is() {
    let moments = 74_970;
    for (name, how, form, codec, each, container) in [
        ("a.wav", "-c:a pcm_s16le -ac 2", "s16le", b"ipcm", 4, Container::Wav),
        ("b.wav", "-c:a pcm_s24le -ac 6", "s24le", b"ipcm", 18, Container::Wav),
        ("c.wav", "-c:a pcm_f32le -ac 1", "f32le", b"fpcm", 4, Container::Wav),
        ("d.wav", "-c:a pcm_u8 -ac 1", "u8", b"raw ", 1, Container::Wav),
        ("e.wav", "-c:a pcm_mulaw -ac 2", "mulaw", b"ulaw", 2, Container::Wav),
        ("f.wav", "-c:a pcm_s16le -rf64 always -ac 2", "s16le", b"ipcm", 4, Container::Wav),
        ("g.w64", "-c:a pcm_s32le -ac 2", "s32le", b"ipcm", 8, Container::Wav),
        ("h.aiff", "-c:a pcm_s16be -ac 2", "s16be", b"ipcm", 4, Container::Aiff),
        ("i.aiff", "-c:a pcm_s24be -ac 1", "s24be", b"ipcm", 3, Container::Aiff),
        ("j.aifc", "-c:a pcm_s16le -ac 2 -f aiff", "s16le", b"ipcm", 4, Container::Aiff),
        ("k.aifc", "-c:a pcm_f64be -ac 2 -f aiff", "f64be", b"fpcm", 16, Container::Aiff),
        ("l.caf", "-c:a pcm_s16be -ac 2", "s16be", b"ipcm", 4, Container::Caf),
        ("m.caf", "-c:a pcm_f32le -ac 2", "f32le", b"fpcm", 8, Container::Caf),
        ("n.au", "-c:a pcm_s16be -ac 2", "s16be", b"ipcm", 4, Container::Au),
        ("o.au", "-c:a pcm_alaw -ac 1", "alaw", b"alaw", 1, Container::Au),
    ] {
        let data = made(name, how);
        let (reader, result) = read(&data, 0);
        assert_eq!(result, Ok(()), "{name}");
        let film = reader.film();
        let track = &film.tracks()[0];
        assert_eq!((&track.codec, film.container()), (codec, Some(container)), "{name}");
        assert_eq!((track.second, track.ends), ((44_100, 1), Some(moments)), "{name}");
        // (Whether the lowest byte is the first, and how many bits there are.)
        if let Some(own) = track.setup(*b"pcmC") {
            let bits = each * 8 / i64::from(track.sound.unwrap().channels);
            assert_eq!(own[4..], [u8::from(form.ends_with("le")), u8::try_from(bits).unwrap()]);
        }
        let (bytes, times) = all(film, &data);
        assert!(bytes == theirs(name, &data, form), "{name}");
        assert_eq!(i64::try_from(bytes.len()).unwrap(), moments * each, "{name}");
        assert!(times.windows(2).all(|own| own[0].1 == Some(own[1].0)) && times[0].0 == 0);
        assert_eq!(times.last().unwrap().1, Some(moments), "{name}");
        // All is known from the first bytes.
        let mut early = Reader::new(data.len() as u64, Limits::default());
        let first = early.wants().unwrap();
        early.give(&data[..first.end as usize]).unwrap();
        if let Some(own) = early.wants() {
            early.give(&data[own.start as usize..own.end as usize]).unwrap();
        }
        assert_eq!(early.film().count(0), film.count(0), "{name}");
    }
}

/// Sound in blocks, and in packets that CAF has a table of.
#[test]
fn coded_sound_is_where_it_is() {
    for (name, how, form, codec) in [
        ("p.wav", "-c:a adpcm_ima_wav -ac 2", "data", b"ms\0\x11"),
        ("q.wav", "-c:a adpcm_ms -ac 1", "data", b"ms\0\x02"),
        ("r.caf", "-c:a alac -ac 2", "data", b"alac"),
        ("s.aifc", "-c:a adpcm_ima_qt -ac 2 -f aiff", "data", b"ima4"),
        ("t.caf", "-c:a libopus -ar 48000 -b:a 96k", "data", b"Opus"),
    ] {
        let data = made(name, how);
        let (reader, result) = read(&data, 0);
        assert_eq!(result, Ok(()), "{name}");
        let film = reader.film();
        let track = &film.tracks()[0];
        assert_eq!(&track.codec, codec, "{name}");
        let (bytes, times) = all(film, &data);
        assert!(bytes == theirs(name, &data, form), "{name}");
        let long = 1.7 * f64::from(track.second.0);
        let ends = f64::from(i32::try_from(track.ends.unwrap()).unwrap());
        // (`FFmpeg` counts whole blocks of IMA's in AIFF, and whole packets in CAF.)
        let most = match codec {
            b"ima4" => 64.0,
            b"alac" => 4096.0,
            b"Opus" => 960.0,
            _ => 1.0,
        };
        assert!((-1.0..most + 1.0).contains(&(ends - long)), "{name}: {ends} {long}");
        assert!(times.windows(2).all(|own| own[0].1 == Some(own[1].0)), "{name}");
        assert!(times[0].0 <= 0 && times.last().unwrap().1 >= track.ends, "{name}");
        let (other, _) = read(&data, 1 << 20);
        assert_eq!((film.tracks(), times), (other.film().tracks(), all(other.film(), &data).1));
    }
}

#[test]
fn files_say_what_they_are() {
    let more =
        "-metadata title=Ein.Lied -metadata artist=Wir -metadata comment=so -metadata date=2026";
    for (name, codec) in [("u.wav", "pcm_s16le"), ("v.aiff", "pcm_s16be"), ("w.caf", "pcm_s16le")] {
        let data = made(name, &format!("-c:a {codec} {more}"));
        let (reader, result) = read(&data, 0);
        assert_eq!(result, Ok(()));
        let find = |key| {
            reader.film().notes().iter().find(|own| own.key == key).map(|own| own.value.clone())
        };
        let text = |own: &str| Some(Value::Text(own.into()));
        assert_eq!(
            (find(Key::Title), find(Key::Comment)),
            (text("Ein.Lied"), text("so")),
            "{name}"
        );
        if name != "v.aiff" {
            assert_eq!((find(Key::Artist), find(Key::Date)), (text("Wir"), text("2026")), "{name}");
        }
    }
}

/// What is cut off has what there is, and what was sent while it was made ends where it ends.
#[test]
fn sizes_that_are_not_so() {
    let whole = made("x.wav", "-c:a pcm_s16le -ac 2");
    let cut = &whole[..100_001];
    let (reader, result) = read(cut, 0);
    assert_eq!(result, Err(Error::Truncated));
    let at = whole.windows(4).position(|own| own == b"data").unwrap() + 8;
    let film = reader.film();
    assert_eq!(film.tracks()[0].ends, Some(i64::try_from((cut.len() - at) / 4).unwrap()));
    assert_eq!(all(film, cut).0, cut[at..at + (cut.len() - at) / 4 * 4]);
    for size in [0u32, u32::MAX] {
        let mut sent = whole.clone();
        sent[4..8].copy_from_slice(&size.to_le_bytes());
        sent[at - 4..at].copy_from_slice(&size.to_le_bytes());
        let (reader, result) = read(&sent, 0);
        assert_eq!((result, reader.film().tracks()[0].ends), (Ok(()), Some(74_970)));
    }
    // Bits that are used of more; and 32 of them in a place of 64 is none that is known.
    let (_, result) = read(b"RIFF\x10\0\0\0WAVEfmt \x04\0\0\0\x01\0\x02\0", 0);
    assert!(result.is_err());
}

/// Files that have no more than a codec's frames: what `FFmpeg` finds in them, one after the other.
fn packets(name: &str, data: &[u8]) -> Vec<(u64, u32)> {
    let path = path(name);
    std::fs::write(&path, data).unwrap();
    let args = ["-v", "error", "-show_entries", "packet=pos,size", "-of", "csv=p=0", &path];
    let own = Command::new("ffprobe").args(args).output().unwrap();
    std::fs::remove_file(&path).unwrap();
    let text = String::from_utf8(own.stdout).unwrap();
    let mut all = Vec::new();
    for line in text.lines() {
        let mut parts = line.split(',');
        let size = parts.next().unwrap().parse().unwrap();
        all.push((parts.next().unwrap().parse().unwrap(), size));
    }
    all
}

fn places(film: &Film) -> Vec<(u64, u32)> {
    (0..film.count(0))
        .map(|own| film.sample(0, own).unwrap())
        .map(|own| (own.at, own.size))
        .collect()
}

#[test]
fn frames_are_found_one_after_the_other() {
    for (name, how, codec, rate, each) in [
        ("a.mp3", "-c:a libmp3lame -b:a 128k -ac 2", b"mpga", 44_100, 1152),
        ("b.mp3", "-c:a libmp3lame -q:a 2 -ac 1 -ar 22050", b"mpga", 22_050, 576),
        ("c.mp2", "-c:a mp2 -b:a 192k -ac 2", b"mpga", 44_100, 1152),
        ("d.aac", "-c:a aac -b:a 96k -ac 2", b"adts", 44_100, 1024),
        ("e.ac3", "-c:a ac3 -b:a 192k -ac 2", b"ac-3", 44_100, 1536),
        ("f.eac3", "-c:a eac3 -b:a 384k -ac 6 -ar 48000", b"ec-3", 48_000, 1536),
        ("g.dts", "-c:a dca -strict -2 -b:a 768k -ac 2 -ar 48000", b"dtsc", 48_000, 512),
        ("h.flac", "-c:a flac -ac 2", b"fLaC", 44_100, 4608),
    ] {
        let data = made(name, how);
        let (reader, result) = read(&data, 0);
        assert_eq!(result, Ok(()), "{name}");
        let film = reader.film();
        let track = &film.tracks()[0];
        assert_eq!((&track.codec, track.second), (codec, (rate, 1)), "{name}");
        let sound = track.sound.unwrap();
        let channels = if name == "f.eac3" {
            6
        } else if name == "b.mp3" {
            1
        } else {
            2
        };
        assert_eq!((sound.channels, sound.rate), (channels, rate), "{name}");
        assert_eq!(places(film), packets(name, &data), "{name}");
        let (_, times) = all(film, &data);
        assert!(times.windows(2).all(|own| own[0].1 == Some(own[1].0)), "{name}");
        assert_eq!(times[1].0 - times[0].0, each, "{name}");
        // Of these two it is known to a sample where the sound begins and ends.
        let long = 1.7 * f64::from(rate);
        if film.container() == Some(Container::Flac) {
            assert_eq!((track.ends, times[0].0), (Some(74_970), 0));
        } else if codec == b"mpga" && name != "c.mp2" {
            let ends = f64::from(i32::try_from(track.ends.unwrap()).unwrap());
            // (Two for what changes the rate.)
            assert!((ends - long).abs() <= 2.0, "{name}: {ends} {long}");
            // (`LAME` puts 576 before the sound, and every decoder 529.)
            assert_eq!(times[0].0, -1105, "{name}");
            assert!(times.last().unwrap().1 >= track.ends, "{name}");
        } else {
            assert_eq!((film.container(), times[0].0), (Some(Container::Frames), 0), "{name}");
        }
        let (other, _) = read(&data, 1 << 20);
        assert_eq!((film.tracks(), places(film)), (other.film().tracks(), places(other.film())));
        assert_eq!(film.notes(), other.film().notes());
        // The beginning is cut off, as of what was sent by radio; and there is something else in the middle.
        if codec != b"fLaC" {
            let whole = places(film);
            let mut cut = data[whole[0].0 as usize + 5..].to_vec();
            let (reader, result) = read(&cut, 0);
            assert_eq!(result, Ok(()), "{name}");
            let shift = whole[0].0 + 5;
            let moved: Vec<_> = whole[1..].iter().map(|own| (own.0 - shift, own.1)).collect();
            assert_eq!(places(reader.film()), moved, "{name}");
            let middle = (whole[9].0 - shift) as usize;
            cut.splice(middle..middle, (0..70_000u32).map(|own| (own % 251) as u8));
            let (reader, result) = read(&cut, 0);
            assert_eq!(result, Ok(()), "{name}");
            assert_eq!(reader.film().count(0), moved.len(), "{name}");
        }
    }
}

/// A file of AMR with frames of every kind, whose bytes have no meaning: what begins it, and each frame.
fn spoken(is_wide: bool) -> (&'static [u8], Vec<Vec<u8>>) {
    let narrow = [12usize, 13, 15, 17, 19, 20, 26, 31, 5];
    let wide = [17usize, 23, 32, 36, 40, 46, 50, 58, 60, 5];
    let sizes = if is_wide { &wide[..] } else { &narrow };
    let mut own = 7u32;
    let mut byte = || {
        own = own.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (own >> 24) as u8
    };
    let frames = (0..90).map(|number| {
        // (Every eleventh is nothing.)
        let kind = if number % 11 == 10 { 15 } else { number % sizes.len() };
        let size = sizes.get(kind).copied().unwrap_or(0);
        let mut frame = vec![(kind as u8) << 3 | 4];
        frame.extend((0..size).map(|_| byte()));
        frame
    });
    (if is_wide { b"#!AMR-WB\n" } else { b"#!AMR\n" }, frames.collect())
}

#[test]
fn speech_of_phones() {
    for (is_wide, codec, rate, each) in [(false, b"samr", 8000, 160), (true, b"sawb", 16_000, 320)]
    {
        let (mark, frames) = spoken(is_wide);
        let data = [mark, &frames.concat()].concat();
        let (reader, result) = read(&data, 0);
        assert_eq!(result, Ok(()));
        let film = reader.film();
        let track = &film.tracks()[0];
        assert_eq!((&track.codec, track.second), (codec, (rate, 1)));
        assert_eq!(film.container(), Some(Container::Frames));
        assert_eq!(track.sound.map(|own| (own.channels, own.rate)), Some((1, rate)));
        let sizes = |own: &[Vec<u8>]| own.iter().map(|own| own.len() as u32).collect::<Vec<_>>();
        let ours = |film: &Film| places(film).iter().map(|own| own.1).collect::<Vec<_>>();
        assert_eq!(ours(film), sizes(&frames));
        assert_eq!(places(film)[0].0, mark.len() as u64);
        let times = all(film, &data).1;
        assert_eq!((times[0].0, times[1].0, times.last().unwrap().1), (0, each, Some(each * 90)));
        // Something else on the way: all that comes after it is found again, but for the first ones maybe.
        let half = [mark, &frames[..45].concat(), &[0xFF; 1000], &frames[45..].concat()].concat();
        let (reader, result) = read(&half, 0);
        assert_eq!(result, Ok(()));
        let own = ours(reader.film());
        assert_eq!((&own[..45], &own[own.len() - 40..]), (&ours(film)[..45], &ours(film)[50..]));
        // What is cut off.
        let (reader, result) = read(&data[..data.len() - 2], 0);
        assert_eq!((result, reader.film().count(0)), (Err(Error::Truncated), 89));
        // In 3GP and MP4, as `FFmpeg` puts it there.
        let from = path("y.amr");
        std::fs::write(&from, &data).unwrap();
        for form in ["3gp", "mov"] {
            let to = path(form);
            ffmpeg(&format!("-i {from} -c copy -f {form} {to}"));
            let mut data = std::fs::read(&to).unwrap();
            std::fs::remove_file(&to).unwrap();
            // (Phones say that there are two channels.)
            let entry = data.windows(4).rposition(|own| own == codec).unwrap();
            data[entry + 20..entry + 22].copy_from_slice(&[0, 2]);
            let (reader, result) = read(&data, 0);
            assert_eq!(result, Ok(()));
            let film = reader.film();
            let track = &film.tracks()[0];
            assert_eq!((&track.codec, track.second), (codec, (rate, 1)), "{form}");
            assert_eq!(track.sound.map(|own| (own.channels, own.rate)), Some((1, rate)), "{form}");
            assert_eq!(all(film, &data).0, frames.concat(), "{form}");
        }
        std::fs::remove_file(&from).unwrap();
    }
}

/// The same in WAV, which only says what it is.
#[test]
fn frames_are_found_in_wav() {
    for (name, how, codec) in [
        ("a.wav", "-c:a libmp3lame -b:a 128k -ac 2", b"mpga"),
        ("b.wav", "-c:a ac3 -b:a 192k -ac 2", b"ac-3"),
    ] {
        let data = made(name, how);
        let (reader, result) = read(&data, 0);
        assert_eq!((result, reader.film().container()), (Ok(()), Some(Container::Wav)), "{name}");
        let film = reader.film();
        assert_eq!(&film.tracks()[0].codec, codec);
        let (bytes, _) = all(film, &data);
        assert!(bytes == theirs(name, &data, "data"), "{name}");
    }
}

#[test]
fn tags_say_what_it_is() {
    let more = "-metadata title=Grüße -metadata artist=Wir -metadata album=Alles -metadata comment=so \
        -metadata track=3/12 -metadata own=mehr";
    let more = more.split_whitespace().collect::<Vec<_>>().join(" ");
    for (name, how) in [
        ("a.mp3", "-c:a libmp3lame -id3v2_version 4"),
        ("b.mp3", "-c:a libmp3lame -id3v2_version 3"),
        ("d.flac", "-c:a flac"),
        ("e.aac", "-c:a aac -write_id3v2 1"),
    ] {
        let data = made(name, &format!("{how} {more}"));
        let (reader, result) = read(&data, 0);
        assert_eq!(result, Ok(()), "{name}");
        let notes = reader.film().notes();
        let find = |key| notes.iter().find(|own| own.key == key).map(|own| own.value.clone());
        let text = |own: &str| Some(Value::Text(own.into()));
        assert_eq!(find(Key::Number), text("3/12"), "{name}");
        let own = notes.iter().find(|own| own.name.eq_ignore_ascii_case("own"));
        assert_eq!(own.map(|own| own.value.clone()), text("mehr"), "{name}: {notes:?}");
        assert_eq!((find(Key::Title), find(Key::Artist)), (text("Grüße"), text("Wir")), "{name}");
        assert_eq!(find(Key::Album), text("Alles"), "{name}");
    }
}

/// A place in FLAC is found by the numbers of its frames, by reading little.
#[test]
fn a_place_in_flac_is_found() {
    let path = path("long.flac");
    ffmpeg(&format!("-f lavfi -i anoisesrc=r=48000:d=60:seed=3 -c:a flac -ac 2 {path}"));
    let data = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let (whole, result) = read(&data, 0);
    assert_eq!(result, Ok(()));
    let all = places(whole.film());
    for time in [0i64, 1, 47_999, 1_000_000, 2_000_001, 2_879_999, 9_000_000] {
        let mut near = whole.near(0, time).unwrap();
        let mut sum = 0;
        while near.film().at(0, time) == Shown::NotYet {
            let own = near.wants().unwrap();
            sum += own.end - own.start;
            near.give(&data[own.start as usize..own.end as usize]).unwrap();
        }
        let Shown::Sample(own) = near.film().at(0, time) else { panic!("{time}") };
        let own = near.film().sample(0, own).unwrap();
        let Shown::Sample(number) = whole.film().at(0, time) else { panic!("{time}") };
        assert_eq!(
            (own.at, own.shown),
            (all[number].0, whole.film().sample(0, number).unwrap().shown)
        );
        assert!(sum < 1 << 21, "{time}: {sum} of {}", data.len());
    }
}

/// A FLAC of which there is only its head has no place to look for: nothing is wanted past its end.
#[test]
fn a_flac_without_frames_has_no_places() {
    // (Its first note, and an empty one, the last.)
    let mut data = b"fLaC\0\0\0\x22".to_vec();
    data.extend([0x10, 0, 0x10, 0, 0, 0, 0, 0, 0, 0, 0x0B, 0xB8, 0x01, 0xF0, 0, 0, 0, 0]);
    data.extend([0; 16]);
    data.extend([0x84, 0, 0, 0]);
    let (whole, _) = read(&data, 0);
    assert_eq!((whole.film().tracks().len(), whole.film().count(0)), (1, 0));
    assert!(whole.near(0, 0).is_none() && whole.near(0, 1_000_000).is_none());
}

/// A tag as the oldest programs wrote it, at the end; and one of the first with a head, with letters and a cover in ways that others lack.
#[test]
fn old_tags_are_read() {
    let mut data = made("a.mp3", "-c:a libmp3lame -id3v2_version 0");
    let count = data.len();
    let mut old = b"TAG".to_vec();
    for (text, long) in
        [(&b"Gr\xFC\xDFe"[..], 30), (b"Wir  ", 30), (b"Alles", 30), (b"1999", 4), (b"so", 31)]
    {
        old.extend_from_slice(text);
        old.resize(old.len() - text.len() + long, 0);
    }
    assert_eq!(old.len(), 128);
    data.extend_from_slice(&old);
    let find = |film: &Film, key| {
        film.notes().iter().find(|own| own.key == key).map(|own| own.value.clone())
    };
    let text = |own: &str| Some(Value::Text(own.into()));
    let (reader, result) = read(&data, 0);
    assert_eq!(result, Ok(()));
    let film = reader.film();
    assert_eq!((find(film, Key::Title), find(film, Key::Artist)), (text("Grüße"), text("Wir")));
    assert_eq!((find(film, Key::Date), find(film, Key::Comment)), (text("1999"), text("so")));
    let last = places(film).pop().unwrap();
    assert_eq!(last.0 as usize + last.1 as usize, count);
    // Names of three letters; two bytes for each letter, the lowest or the highest first; a language; a cover.
    let mut own = Vec::new();
    for (name, body) in [
        (b"TT2", &b"\x01\xFF\xFEG\0r\0\xFC\0\0\0"[..]),
        (b"TP1", b"\x01\xFE\xFF\0W\0i\0r"),
        (b"COM", b"\0engname\0hidden"),
        (b"COM", b"\0deu\0so"),
        (b"PIC", b"\0PNG\x03front\0\x89PNG...."),
        (b"XYZ", b"1234"),
    ] {
        own.extend_from_slice(name);
        own.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
        own.extend_from_slice(body);
    }
    own.resize(200, 0);
    let mut whole = b"ID3\x02\0\0\0\0\x01\x48".to_vec();
    whole.extend_from_slice(&own);
    whole.extend_from_slice(&data);
    let (reader, result) = read(&whole, 0);
    assert_eq!(result, Ok(()));
    let film = reader.film();
    assert_eq!((find(film, Key::Title), find(film, Key::Artist)), (text("Grü"), text("Wir")));
    let comment = film.notes().iter().find(|own| own.key == Key::Comment).unwrap();
    assert_eq!((&comment.value, comment.language), (&text("so").unwrap(), Some(*b"deu")));
    let Some(Value::File { kind, at, size }) = find(film, Key::Cover) else { panic!("no cover") };
    assert_eq!(
        (kind.as_str(), &whole[at as usize..][..size as usize]),
        ("image/png", &b"\x89PNG...."[..])
    );
    assert!(film.notes().iter().any(|own| own.name == "XYZ" && own.key == Key::Other));
    assert_eq!(places(film)[0].0, 210 + places(read(&data, 0).0.film())[0].0);
}

#[test]
fn covers_are_found() {
    for (name, how) in [
        ("a.mp3", "-c:a libmp3lame -id3v2_version 3"),
        ("b.mp3", "-c:a libmp3lame -id3v2_version 4"),
        ("c.flac", "-c:a flac"),
    ] {
        let path = path(name);
        ffmpeg(&format!(
            "-f lavfi -i anoisesrc=r=44100:d=1 -f lavfi -i testsrc=s=320x240 -map 0 -map 1 {how} -c:v png \
             -frames:v 1 -disposition:v attached_pic {path}"
        ));
        let data = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let (reader, result) = read(&data, 0);
        assert_eq!(result, Ok(()), "{name}");
        let own = reader.film().notes().iter().find(|own| own.key == Key::Cover).unwrap();
        let Value::File { kind, at, size } = &own.value else { panic!("{own:?}") };
        let own = &data[*at as usize..][..*size as usize];
        assert_eq!(kind, "image/png", "{name}");
        assert!(own.starts_with(b"\x89PNG") && own.ends_with(b"IEND\xAE\x42\x60\x82"), "{name}");
    }
}

/// More channels than AC-3 has are in frames of their own, that are of one time with those before them.
#[test]
fn frames_that_belong_together_are_one() {
    let mut data = made("a.eac3", "-c:a eac3 -b:a 384k -ac 6 -ar 48000");
    let whole = places(read(&data, 0).0.film());
    for own in whole.iter().skip(1).step_by(2) {
        data[own.0 as usize + 2] |= 0x40;
    }
    let (reader, result) = read(&data, 0);
    assert_eq!(result, Ok(()));
    let pairs = whole.chunks(2);
    let wanted: Vec<_> =
        pairs.map(|own| (own[0].0, own.iter().map(|own| own.1).sum::<u32>())).collect();
    let film = reader.film();
    assert_eq!(places(film), wanted);
    assert_eq!(film.sample(0, 2).unwrap().shown, 3072);
}

/// A table of CAF that is longer than what is read at once, with sizes and lengths of its own for each packet.
#[test]
fn a_long_table_is_read_in_parts() {
    let number = |own: u32| -> Vec<u8> {
        let all = [own >> 14 | 128, own >> 7 & 127 | 128, own & 127].map(|own| own as u8);
        if own < 128 { all[2..].to_vec() } else { all.to_vec() }
    };
    let (mut table, mut wanted, mut at, mut shown) = (Vec::new(), Vec::new(), 0u64, -500i64);
    for own in 0..40_000u32 {
        let (size, long) = (own * 7919 % 300, 1 + own * 7919 % 5000);
        table.extend(number(size));
        table.extend(number(long));
        wanted.push((at, size, shown));
        at += u64::from(size);
        shown += i64::from(long);
    }
    let mut data = b"caff\0\x01\0\0desc\0\0\0\0\0\0\0\x20".to_vec();
    data.extend_from_slice(&48_000f64.to_be_bytes());
    data.extend_from_slice(b"opus");
    for own in [0u32, 0, 0, 2, 0] {
        data.extend_from_slice(&own.to_be_bytes());
    }
    data.extend_from_slice(b"pakt");
    data.extend_from_slice(&(table.len() as u64 + 24).to_be_bytes());
    data.extend_from_slice(&40_000u64.to_be_bytes());
    data.extend_from_slice(&1_000_000u64.to_be_bytes());
    data.extend_from_slice(&500u32.to_be_bytes());
    data.extend_from_slice(&0u32.to_be_bytes());
    data.extend_from_slice(&table);
    data.extend_from_slice(b"data");
    data.extend_from_slice(&(at + 4).to_be_bytes());
    data.extend_from_slice(&[0; 4]);
    let from = data.len() as u64;
    data.resize(data.len() + at as usize, 0);
    for range in [0, 1 << 20] {
        let (reader, result) = read(&data, range);
        assert_eq!(result, Ok(()));
        let film = reader.film();
        assert_eq!((film.count(0), film.tracks()[0].ends), (wanted.len(), Some(1_000_000)));
        for (number, own) in wanted.iter().enumerate() {
            let is = film.sample(0, number).unwrap();
            assert_eq!((is.at, is.size, is.shown), (from + own.0, own.1, own.2));
        }
    }
}

/// What is joined from pieces with rates and channels of their own goes on.
#[test]
fn sound_that_changes_goes_on() {
    let (one, two) = (
        made("a.mp3", "-c:a libmp3lame -write_xing 0 -id3v2_version 0"),
        made("b.mp3", "-c:a libmp3lame -write_xing 0 -id3v2_version 0 -ar 48000"),
    );
    let (first, second) = (places(read(&one, 0).0.film()), places(read(&two, 0).0.film()));
    let both = [&one[..], &two].concat();
    for range in [0, 1 << 20] {
        let (reader, result) = read(&both, range);
        assert_eq!(result, Ok(()));
        let film = reader.film();
        let mut wanted = first.clone();
        wanted.extend(second.iter().map(|own| (own.0 + one.len() as u64, own.1)));
        assert_eq!(places(film), wanted);
        // (1152 samples of 48,000 a second are 1058.4 of 44,100.)
        let shown = |own| film.sample(0, first.len() + own).unwrap().shown;
        assert_eq!((shown(10) - shown(0), shown(1) - shown(0)), (10_584, 1058));
    }
    // FLAC whose head says that it has other channels, and longer frames, than it has.
    let mut data = made("c.flac", "-c:a flac -ac 2");
    let wanted = places(read(&data, 0).0.film());
    data[4 + 4 + 12] ^= 4;
    data[4 + 4 + 2] = 0xFF;
    let (reader, _) = read(&data, 0);
    assert_eq!(places(reader.film()), wanted);
    assert_eq!(reader.film().sample(0, 3).unwrap().shown, 3 * 4608);
}

/// DTS without a core that was to be heard with another stream: its parts are numbered from after those of that one, and each frame begins
/// with the lowest number there is.
#[test]
fn frames_need_not_begin_with_the_first_number() {
    /// Bytes of a part: any number that can be divided by four.
    const SIZE: usize = 40;
    let part = |number: u32| {
        // (A head of 8 bytes, how long it is, 48,000 a second, and 4,096 samples.)
        let head = number << 30 | 7 << 21 | (SIZE as u32 - 1) << 5 | 1 << 4 | 2 << 2 | 0b11;
        let mut own = [&[0x64, 0x58, 0x20, 0x25, 0][..], &head.to_be_bytes(), &[0x80]].concat();
        own.resize(SIZE, 0);
        own
    };
    // For the numbers of the parts: where the first frame begins, how many parts a frame has, and how many frames there are.
    for (numbers, first, each, count) in [
        (&[2, 2, 2, 2, 2, 2, 2, 2][..], 0, 1, 8),
        (&[2, 3, 2, 3, 2, 3, 2, 3], 0, 2, 4),
        (&[0, 1, 0, 1, 0, 1, 0, 1], 0, 2, 4),
        (&[1, 0, 1, 0, 1, 0, 1, 0, 1], 1, 2, 4),
    ] {
        let data: Vec<u8> = numbers.iter().flat_map(|own| part(*own)).collect();
        let (reader, result) = read(&data, 0);
        assert_eq!(result, Ok(()), "{numbers:?}");
        let film = reader.film();
        assert_eq!((film.tracks()[0].codec, film.count(0)), (*b"dtsc", count), "{numbers:?}");
        for number in 0..count {
            let own = film.sample(0, number).unwrap();
            let at = (first + number * each) * SIZE;
            assert_eq!((own.at, own.size), (at as u64, (each * SIZE) as u32), "{numbers:?}");
            assert_eq!(own.shown, i64::try_from(number).unwrap() * 4096);
        }
    }
}

/// Monkey's Audio says how long its head is, after which there is a table of places: here far past the file's end.
#[test]
fn a_file_that_points_past_its_end() {
    let mut data = b"MAC \x96\x0F\0\0".to_vec();
    // (Of the first head, of the second, and of the table.)
    for size in [52u32, 0x0800_0018, 12] {
        data.extend(size.to_le_bytes());
    }
    data.resize(52, 0);
    data.extend([0xD0, 7, 0x20, 0]);
    for number in [250u32, 100, 3] {
        data.extend(number.to_le_bytes());
    }
    data.extend([16, 0, 2, 0, 0x44, 0xAC, 0, 0]);
    data.resize(1500, 1);
    let mut reader = Reader::new(1500, Limits::default());
    while let Some(own) = reader.wants() {
        assert!(own.start < own.end && own.end <= 1500, "{own:?}");
        let own = usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap();
        let _any = reader.give(&data[own]);
    }
    assert_eq!(reader.film().container(), Some(Container::Ape));
}

/// Sony's tag has a size that cannot be: then there is no sound, and nothing is wanted for ever.
#[test]
fn a_tag_of_no_size() {
    let mut data = b"ea3\x03\0\0\0\xFF\xFF\xFF".to_vec();
    data.resize(500, 0);
    let nothing = Error::Invalid("sound of which nothing is told");
    assert_eq!(read(&data, 0).1, Err(nothing));
}

/// A file that ends within the head of a chunk is the same, however few of its bytes are given at once.
#[test]
fn a_file_that_ends_in_a_head() {
    for filled in 0u8..60 {
        let mut data = b"RIFF\0\x06\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        data.extend_from_slice(&[0xC0, 0x5D, 0, 0, 0x80, 0xBB, 0, 0, 2, 0, 16, 0]);
        data.extend_from_slice(&[b'n', b'o', b'n', b'e', filled, 0, 0, 0]);
        data.resize(data.len() + usize::from(filled.next_multiple_of(2)), 0);
        data.extend_from_slice(b"fmt \x1E\0\0\0 and not all of it");
        for cut in 0..32 {
            let data = &data[..data.len().saturating_sub(cut)];
            // (More than is wanted can be given: here all that there is.)
            let mut reader = Reader::new(data.len() as u64, Limits::default());
            let mut told = Ok(());
            while let (Some(own), Ok(())) = (reader.wants(), &told) {
                told = reader.give(&data[own.start as usize..]);
            }
            assert_eq!(read(data, 0).1, told, "{filled} {cut}");
        }
    }
}

/// A head of Sony's `.oma`: what is said of encryption, the codec, and what sets it up.
fn sony(secret: u16, codec: u8, setup: u32) -> Vec<u8> {
    let mut own = b"EA3\x01\0\x60".to_vec();
    own.extend(secret.to_be_bytes());
    own.resize(32, 0);
    own.push(codec);
    own.extend(&setup.to_be_bytes()[1..]);
    own.resize(96, 0);
    own
}

/// Files that Sony's recorders and players had, against what `FFmpeg` reads in them.
#[test]
fn sound_of_sony_is_where_it_is() {
    let sound = |count: usize| (0..count).map(|own| (own * 7 % 251) as u8);
    // (Of a `MiniDisc`: a title, and channels at 264.)
    let mut disc = vec![0, 8, 0, 0];
    disc.extend(b"A song");
    disc.resize(2048, 0);
    disc[264] = 2;
    disc.extend(sound(424 * 50));
    let mut three = sony(0xFFFF, 0, 1 << 17 | 1 << 13 | 0x18);
    three.extend(sound(192 * 50));
    // (With a tag before it: a title in two bytes a letter.)
    let mut plus = b"ea3\x03\0\0\0\0\x07\x76TIT2\0\0\0\x05\0\0\x02\0H\0i".to_vec();
    plus.resize(1024, 0);
    plus.extend(sony(0xFF80, 1, 2 << 13 | 5 << 10 | 0x2F));
    plus.extend(sound(384 * 50));
    let mut numbers = sony(0xFFFF, 4, 0);
    numbers.extend(sound(4 * 9000));
    for (name, data, form, codec, (rate, channels, ends), title) in [
        ("u.aea", &disc, Container::Aea, b"atr1", (44_100, 2, 512 * 50), Some("A song")),
        ("v.oma", &three, Container::Oma, b"atr3", (44_100, 2, 1024 * 50), None),
        ("w.aa3", &plus, Container::Oma, b"at3p", (48_000, 6, 2048 * 50), Some("Hi")),
        ("x.oma", &numbers, Container::Oma, b"ipcm", (44_100, 2, 9000), None),
    ] {
        let (reader, result) = read(data, 0);
        assert_eq!(result, Ok(()), "{name}");
        let film = reader.film();
        let track = &film.tracks()[0];
        assert_eq!((&track.codec, film.container()), (codec, Some(form)), "{name}");
        let heard = track.sound.unwrap();
        assert_eq!(
            (heard.rate, heard.channels, track.ends),
            (rate, channels, Some(ends)),
            "{name}"
        );
        let told =
            film.notes().iter().find(|own| own.key == Key::Title).map(|own| own.value.clone());
        assert_eq!(told, title.map(|own| Value::Text(own.into())), "{name}");
        let (bytes, times) = all(film, data);
        assert!(bytes == theirs(name, data, "data"), "{name}");
        assert_eq!(times.last().unwrap().1, Some(ends), "{name}");
    }
    // What sets up ATRAC3 is as in WAV: the size of a frame, and that it is a pair.
    let (reader, _) = read(&three, 0);
    let own = reader.film().tracks()[0].setup(*b"priv").unwrap();
    assert_eq!(
        (&own[12..14], &own[18..]),
        (&[192, 0][..], &[1, 0, 0x44, 0xAC, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0][..])
    );
    // After a tag there is another head or nothing: that is no sound, and it ends.
    let mut none = b"ea3\x03\0\0\0\0\0\x20".to_vec();
    none.resize(400, 0);
    assert!(matches!(read(&none, 0).1, Err(Error::Invalid(_))));
    // Encrypted sound is not taken for sound.
    let mut secret = sony(1, 0, 1 << 13 | 0x18);
    secret.extend(sound(192 * 50));
    let (reader, result) = read(&secret, 0);
    let film = reader.film();
    assert_eq!((result, &film.tracks()[0].codec, film.count(0)), (Ok(()), b"enca", 0));
}

/// Intel's two: a block of 64 bytes for each channel is 256 samples of it, and no head says so.
#[test]
fn sound_of_intel_is_where_it_is() {
    for (number, channels) in [(0x0401u16, 1u16), (0x0402, 1), (0x0402, 2)] {
        let (block, blocks) = (channels * 64, 1000);
        let mut own = b"RIFF\0\0\0\0WAVEfmt \x12\0\0\0".to_vec();
        own.extend([number, channels].iter().flat_map(|own| own.to_le_bytes()));
        own.extend(
            [22_050, 22_050 * u32::from(block) / 256].iter().flat_map(|own| own.to_le_bytes()),
        );
        own.extend([block, 2, 0].iter().flat_map(|own| own.to_le_bytes()));
        own.extend(b"data");
        own.extend((u32::from(block) * blocks).to_le_bytes());
        own.resize(own.len() + usize::from(block) * 1000, 7);
        let size = own.len() as u32 - 8;
        own[4..8].copy_from_slice(&size.to_le_bytes());
        let (reader, ended) = read(&own, 1 << 20);
        ended.unwrap();
        let film = reader.film();
        assert_eq!(film.tracks()[0].codec, [b'm', b's', 4, number.to_le_bytes()[0]]);
        let (bytes, times) = all(film, &own);
        assert!(
            bytes.len() == usize::from(block) * 1000 && times.last().unwrap().1 == Some(256_000),
            "{:?}",
            times.last()
        );
    }
}
