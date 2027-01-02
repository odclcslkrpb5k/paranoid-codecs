//! AVI, as `FFmpeg` writes it, and as it reads what is in it.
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

fn path() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let turn = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}/avi-{}-{turn}.avi", env!("CARGO_TARGET_TMPDIR"), std::process::id())
}

fn run(tool: &str, how: &str) -> String {
    let own = Command::new(tool).args(["-v", "error"]).args(how.split(' ')).output().unwrap();
    assert!(own.status.success(), "{how}: {}", String::from_utf8_lossy(&own.stderr));
    String::from_utf8(own.stdout).unwrap()
}

fn made(how: &str) -> Vec<u8> {
    let path = path();
    run(
        "ffmpeg",
        &format!(
            "-y -f lavfi -i testsrc2=s=192x144:r=25:d=2 -f lavfi -i sine=r=44100:d=2 {how} {path}"
        ),
    );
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

/// Where each sample is, how long, and whether one can begin with it.
type List = Vec<(u64, u32, bool)>;

fn ours(film: &Film, track: usize) -> List {
    let all = (0..film.count(track)).map(|own| film.sample(track, own).unwrap());
    all.map(|own| (own.at, own.size, own.begins == Some(true))).collect()
}

fn theirs(data: &[u8], track: usize) -> List {
    let path = path();
    std::fs::write(&path, data).unwrap();
    let how =
        format!("-select_streams {track} -show_entries packet=pos,size,flags -of csv=p=0 {path}");
    let text = run("ffprobe", &how);
    std::fs::remove_file(&path).unwrap();
    let mut all = Vec::new();
    for line in text.lines() {
        let mut parts = line.split(',');
        let size: u32 = parts.next().unwrap().parse().unwrap();
        let at: u64 = parts.next().unwrap().parse().unwrap();
        if size > 0 {
            all.push((at, size, parts.next().unwrap().starts_with('K')));
        }
    }
    all
}

/// When each picture is read, where that is told.
fn times(data: &[u8]) -> Vec<Option<i64>> {
    let path = path();
    std::fs::write(&path, data).unwrap();
    let how = format!("-select_streams 0 -show_entries packet=dts,size -of csv=p=0 {path}");
    let text = run("ffprobe", &how);
    std::fs::remove_file(&path).unwrap();
    let all = text.lines().filter(|own| !own.ends_with(",0"));
    all.map(|own| own.split(',').next().unwrap().parse().ok()).collect()
}

#[test]
fn samples_are_where_the_index_says() {
    for (how, picture, sound) in [
        ("-c:v mpeg4 -g 10 -c:a libmp3lame -b:a 128k", b"mp4v", b"mpga"),
        ("-c:v mpeg4 -vtag XVID -bf 2 -c:a pcm_s16le", b"mp4v", b"ipcm"),
        ("-c:v msmpeg4 -c:a adpcm_ms", b"MP43", b"ms\0\x02"),
        ("-c:v msmpeg4v2 -c:a adpcm_ima_wav", b"MP42", b"ms\0\x11"),
        ("-c:v mjpeg -c:a ac3", b"jpeg", b"ac-3"),
        ("-c:v libx264 -bf 0 -g 12 -c:a mp2", b"avc3", b"mpga"),
        ("-c:v mpeg2video -c:a libmp3lame -q:a 3", b"mpgv", b"mpga"),
        ("-c:v rawvideo -pix_fmt bgr24 -frames:v 4 -c:a pcm_u8", b"raw ", b"raw "),
        ("-c:v mpeg4 -c:a wmav2", b"mp4v", b"ms\x01\x61"),
    ] {
        let data = made(how);
        let (reader, result) = read(&data, 0);
        assert_eq!(result, Ok(()), "{how}");
        let film = reader.film();
        assert_eq!(film.container(), Some(Container::Avi));
        let [one, two] = film.tracks() else { panic!("{how}: {:?}", film.tracks()) };
        assert_eq!((&one.codec, &two.codec), (picture, sound), "{how}");
        assert_eq!((one.kind, one.size, one.second), (Kind::Picture, (192, 144), (25, 1)), "{how}");
        assert_eq!((two.kind, two.second), (Kind::Sound, (44_100, 1)), "{how}");
        assert!(one.is_counted && !two.is_counted);
        for track in 0..2 {
            assert_eq!(ours(film, track), theirs(&data, track), "{how}: {track}");
        }
        // Each picture has its time, and sound goes on to the end.
        // (`FFmpeg` puts an empty one after the first now and then, which takes a time and is no sample.)
        let times = times(&data);
        assert_eq!(times.len(), film.count(0), "{how}");
        for (number, wanted) in times.into_iter().enumerate() {
            let time = film.sample(0, number).unwrap().shown;
            assert!(wanted.is_none_or(|own| own == time), "{how}: {number} {time} {wanted:?}");
            assert_eq!(film.at(0, time), Shown::Sample(number));
        }
        let last = film.sample(1, film.count(1) - 1).unwrap().shown;
        assert!((70_000..90_000).contains(&last) || how.contains("raw"), "{how}: {last}");
        // Without its index, and as far as there is something, it is the same.
        let at = data.windows(4).rposition(|own| own == b"idx1").unwrap();
        for range in [0, 1 << 20] {
            let (walked, result) = read(&data[..at], range);
            assert_eq!(result, Ok(()), "{how}");
            for track in 0..2 {
                let (ours, all) = (ours(walked.film(), track), ours(film, track));
                assert_eq!(ours, all, "{how}: {track}");
            }
        }
    }
}

/// An index in parts, as films of more than a gigabyte have it: made of the old one.
#[test]
fn an_index_in_parts_is_read() {
    let mut data = made("-c:v mpeg4 -g 10 -c:a libmp3lame -b:a 128k");
    let wanted: Vec<_> = (0..2).map(|own| ours(read(&data, 0).0.film(), own)).collect();
    let times: Vec<_> = {
        let (reader, _) = read(&data, 0);
        let film = reader.film();
        (0..film.count(1)).map(|own| film.sample(1, own).unwrap().shown).collect()
    };
    let at = data.windows(4).rposition(|own| own == b"idx1").unwrap();
    data.truncate(at);
    // (`FFmpeg` leaves room for one in each stream's list, named as nothing.)
    let mut from = 0;
    for (track, all) in wanted.iter().enumerate() {
        let place = from + data[from..].windows(4).position(|own| own == b"JUNK").unwrap();
        from = place + 8;
        let mut parts = Vec::new();
        for (number, all) in all.chunks(20).enumerate() {
            parts.push((data.len() as u64, 24 + 8 * all.len() as u32 + 8));
            let base = all[0].0 - number as u64;
            data.extend_from_slice(format!("ix{track:02}").as_bytes());
            data.extend_from_slice(&(24 + 8 * all.len() as u32).to_le_bytes());
            data.extend_from_slice(&[2, 0, 0, 1]);
            data.extend_from_slice(&(all.len() as u32).to_le_bytes());
            data.extend_from_slice(b"00dc");
            data.extend_from_slice(&base.to_le_bytes());
            data.extend_from_slice(&[0; 4]);
            for own in all {
                data.extend_from_slice(&((own.0 - base) as u32).to_le_bytes());
                data.extend_from_slice(&(own.1 | u32::from(!own.2) << 31).to_le_bytes());
            }
        }
        let mut own = b"indx".to_vec();
        own.extend_from_slice(&data[place + 4..place + 8]);
        own.extend_from_slice(&[4, 0, 0, 0]);
        own.extend_from_slice(&(parts.len() as u32).to_le_bytes());
        own.extend_from_slice(b"00dc\0\0\0\0\0\0\0\0\0\0\0\0");
        for (at, size) in parts {
            own.extend_from_slice(&at.to_le_bytes());
            own.extend_from_slice(&size.to_le_bytes());
            own.extend_from_slice(&[0; 4]);
        }
        data[place..place + own.len()].copy_from_slice(&own);
    }
    let (reader, result) = read(&data, 0);
    assert_eq!(result, Ok(()));
    let film = reader.film();
    for (track, all) in wanted.iter().enumerate() {
        assert_eq!(&ours(film, track), all);
    }
    let shown: Vec<_> = (0..film.count(1)).map(|own| film.sample(1, own).unwrap().shown).collect();
    assert_eq!(shown, times);
}

#[test]
fn a_film_that_is_cut_off_or_damaged_goes_on() {
    let data = made("-c:v mpeg4 -g 10 -c:a libmp3lame -b:a 128k -metadata title=Ein_Film");
    let (whole, _) = read(&data, 0);
    let all = ours(whole.film(), 0);
    let title = whole.film().notes().iter().find(|own| own.key == Key::Title).unwrap();
    assert_eq!(title.value, Value::Text("Ein_Film".into()));
    let (cut, result) = read(&data[..all[30].0 as usize + 10], 0);
    assert_eq!((result, ours(cut.film(), 0)), (Err(Error::Truncated), all[..30].to_vec()));
    // Without an index, and with a head that is none.
    let at = data.windows(4).rposition(|own| own == b"idx1").unwrap();
    let mut data = data[..at].to_vec();
    let from = all[20].0 as usize - 8;
    data[from..from + 8].fill(0xFF);
    for range in [0, 1 << 20] {
        let (reader, result) = read(&data, range);
        assert_eq!(result, Ok(()));
        let mut wanted = all.clone();
        wanted.remove(20);
        assert_eq!(ours(reader.film(), 0), wanted);
    }
}

/// Every sample of a track, one after the other.
fn all(film: &Film, track: usize, data: &[u8]) -> Vec<Vec<u8>> {
    let own = (0..film.count(track)).map(|own| film.sample(track, own).unwrap());
    own.map(|own| data[own.at as usize..][..own.size as usize].to_vec()).collect()
}

#[test]
fn dv_as_it_comes_from_a_tape() {
    for (size, rate, format, second) in [
        (120_000, "30000/1001", "yuv411p", (30000, 1001)),
        (240_000, "30000/1001", "yuv422p", (30000, 1001)),
        (144_000, "25", "yuv420p", (25, 1)),
        (288_000, "25", "yuv422p", (25, 1)),
    ] {
        let high = if second.0 == 25 { 576 } else { 480 };
        let data = made(&format!(
            "-frames:v 5 -s 720x{high} -r {rate} -pix_fmt {format} -c:v dvvideo -ar 48000 -ac 2 -f dv"
        ));
        let (reader, result) = read(&data, 0);
        assert_eq!(result, Ok(()));
        let film = reader.film();
        assert_eq!(film.container(), Some(Container::Dv));
        let [one, two] = film.tracks() else { panic!("{:?}", film.tracks()) };
        assert_eq!((one.kind, two.kind), (Kind::Picture, Kind::Sound));
        assert_eq!((&one.codec, &two.codec), (b"dvc ", b"dvc "));
        assert_eq!((one.size, one.second, two.second), ((720, high), second, second));
        let count = data.len() / size;
        assert!(count >= 4 && data.len().is_multiple_of(size));
        for track in 0..2 {
            assert_eq!(film.count(track), count);
            assert!(all(film, track, &data).iter().eq(data.chunks_exact(size)));
            assert_eq!(film.at(track, 2), Shown::Sample(2));
            assert_eq!(film.at(track, 999), Shown::Sample(count - 1));
            assert_eq!(film.at(track, -1), Shown::Nothing);
            assert_eq!((film.begin(track, 3), film.begin(track, count)), (Some(3), None));
            let own = film.sample(track, 3).unwrap();
            assert_eq!((own.shown, own.until, own.begins), (3, Some(4), Some(true)));
        }
        assert_eq!((film.count(2), film.sample(2, 0)), (0, None));
        // Cut off within the last frame: all others are there.
        let (reader, result) = read(&data[..data.len() - 1], 0);
        assert_eq!((reader.film().count(0), result), (count - 1, Err(Error::Truncated)));
    }
}

/// `FFmpeg` writes none with the sound inside, but reads them: so a film is said to be one.
#[test]
fn dv_with_its_sound_inside() {
    let of = |format| {
        let how = "-an -frames:v 5 -s 720x576 -pix_fmt yuv420p -c:v dvvideo -f";
        made(&format!("{how} {format}"))
    };
    let data = of("avi");
    let (reader, result) = read(&data, 0);
    assert_eq!((result, reader.film().tracks().len()), (Ok(()), 1));
    assert_eq!(&reader.film().tracks()[0].codec, b"dvc ");
    let wanted = all(reader.film(), 0, &data);
    assert_eq!((wanted.len(), wanted[0].len()), (5, 144_000));
    let mut data = data;
    let at = data.windows(8).position(|own| own == b"vidsdvsd").unwrap();
    data[at..at + 4].copy_from_slice(b"iavs");
    let (reader, result) = read(&data, 0);
    assert_eq!(result, Ok(()));
    let [one, two] = reader.film().tracks() else { panic!("{:?}", reader.film().tracks()) };
    assert_eq!((one.kind, one.size, one.second), (Kind::Picture, (720, 576), (25, 1)));
    assert_eq!((two.kind, two.second, one.codec == two.codec), (Kind::Sound, (25, 1), true));
    for track in 0..2 {
        assert_eq!(all(reader.film(), track, &data), wanted);
        assert_eq!(reader.film().sample(track, 4).unwrap().begins, Some(true));
    }
}

/// Who begins later in a film has to know its settings, which AVI has in the first sample only.
#[test]
fn what_sets_a_codec_up_comes_from_the_first_sample() {
    for (how, name) in [
        ("-c:v libx264 -g 10 -bf 0 -pix_fmt yuv420p -c:a pcm_s16le", *b"avcC"),
        (
            "-c:a pcm_s16le -c:v libx265 -x265-params log-level=none -g 10 -pix_fmt yuv420p -tag:v HEVC",
            *b"hvcC",
        ),
    ] {
        let data = made(how);
        for range in [0, 100_000] {
            let (reader, result) = read(&data, range);
            assert_eq!(result, Ok(()));
            let film = reader.film();
            let own = film.tracks()[0].setup(name).unwrap();
            let first = &all(film, 0, &data)[0];
            assert!(first.starts_with(own) && own.len() < first.len());
            // Up to where its first slice is.
            assert!(first[own.len()..].starts_with(&[0, 0, 1]));
            let kind = first[own.len() + 3];
            assert!(if name == *b"avcC" { kind & 31 == 5 } else { kind >> 1 < 32 }, "{kind}");
        }
    }
    let data = made("-c:v mpeg4 -c:a pcm_s16le");
    let (reader, _) = read(&data, 0);
    assert_eq!(reader.film().tracks()[0].setup(*b"avcC"), None);
}

#[test]
fn pictures_that_go_by_a_palette() {
    for (how, name) in [
        ("-c:v msrle -pix_fmt pal8 -c:a pcm_s16le", *b"mrle"),
        ("-c:v msvideo1 -c:a pcm_s16le", *b"CRAM"),
        ("-c:v cinepak -frames:v 4 -c:a pcm_s16le", *b"cvid"),
    ] {
        let data = made(how);
        let (reader, result) = read(&data, 0);
        assert_eq!((result, reader.film().tracks()[0].codec), (Ok(()), name), "{how}");
        // All of Windows' description, as it is in the file.
        let own = reader.film().tracks()[0].setup(*b"strf").unwrap();
        let at = data.windows(4).position(|own| own == b"strf").unwrap() + 8;
        assert!(own.len() >= 40 && data[at..].starts_with(own), "{how}");
        assert!(name != *b"mrle" || own.len() == 40 + 1024);
        assert_eq!(reader.film().repaints(0), []);
    }
    // A sample that is made a palette of, in the index and where it is; and with the index away.
    let mut data = made("-c:v msvideo1 -c:a pcm_s16le");
    let (reader, _) = read(&data, 0);
    let (count, own) = (reader.film().count(0), reader.film().sample(0, 3).unwrap());
    let at = usize::try_from(own.at).unwrap();
    let index = data.windows(4).rposition(|own| own == b"idx1").unwrap();
    let of_pictures =
        data[index + 8..].chunks(16).enumerate().filter(|own| own.1.starts_with(b"00dc"));
    let entry = index + 8 + of_pictures.map(|own| own.0).nth(3).unwrap() * 16;
    for at in [at - 8, entry] {
        assert_eq!(data[at..at + 4], *b"00dc");
        data[at + 2] = b'p';
    }
    for data in [&data[..], &data[..index]] {
        let (reader, _) = read(data, 0);
        assert_eq!(reader.film().count(0), count - 1);
        let [one] = reader.film().repaints(0) else { panic!("not one") };
        assert_eq!((one.before, one.at, one.size), (3, own.at, own.size));
        assert_eq!((reader.film().repaints(1), reader.film().repaints(9)), (&[][..], &[][..]));
    }
}

/// An AVI with nothing but sound, in chunks of so many bytes: its stream's rate and scale, how many bytes a unit has, and when it begins; and what describes it.
fn heard(head: [u32; 4], wave: &[u8], chunks: &[usize]) -> Vec<u8> {
    let chunk = |name: &[u8; 4], own: &[u8]| {
        let mut to = [name.as_slice(), &(own.len() as u32).to_le_bytes(), own].concat();
        to.resize(to.len().next_multiple_of(2), 0);
        to
    };
    let [rate, scale, size, start] = head;
    let mut numbers = [0u32; 14];
    (numbers[5], numbers[6], numbers[7], numbers[11]) = (scale, rate, start, size);
    let mut stream: Vec<u8> = numbers.iter().flat_map(|own| own.to_le_bytes()).collect();
    stream[..4].copy_from_slice(b"auds");
    let stream = [b"strl".to_vec(), chunk(b"strh", &stream), chunk(b"strf", wave)].concat();
    let heads = [b"hdrl".to_vec(), chunk(b"LIST", &stream)].concat();
    let all = chunks.iter().flat_map(|own| chunk(b"00wb", &vec![0; *own]));
    let samples: Vec<u8> = b"movi".iter().copied().chain(all).collect();
    let own = [b"AVI ".to_vec(), chunk(b"LIST", &heads), chunk(b"LIST", &samples)].concat();
    chunk(b"RIFF", &own)
}

/// What describes sound: its number, channels, rate, bytes of a block, and what comes after the first 18 bytes.
fn wave(number: u16, channels: u16, rate: u32, block: u16, more: &[u16]) -> Vec<u8> {
    let mut to = [number.to_le_bytes(), channels.to_le_bytes()].concat();
    to.extend([rate, 0].iter().flat_map(|own| own.to_le_bytes()));
    to.extend([block, 4, more.len() as u16 * 2].iter().flat_map(|own| own.to_le_bytes()));
    to.extend(more.iter().flat_map(|own| own.to_le_bytes()));
    to
}

/// The head of a stream has a rounded rate; what describes the sound says how long it really is.
#[test]
fn sound_does_not_drift() {
    let intel = wave(0x0402, 2, 22_050, 128, &[]);
    let adpcm = wave(2, 1, 11_025, 256, &[500]);
    let phone = wave(0x31, 1, 44_100, 65, &[320]);
    // (MP3 with frames of 52 bytes, and no longer ones between them: 995.26 bytes each second. And where there may be longer ones.)
    let even = wave(0x55, 1, 11_025, 1, &[1, 2, 0, 52, 1, 0]);
    let uneven = wave(0x55, 1, 11_025, 1, &[1, 0, 0, 52, 1, 0]);
    for (head, wave, chunk, want) in [
        ([344, 4, 128, 0], &intel, 300 * 128, [0, 76_800]),
        // (It begins 86 units late, which are a second by the rate that they are told in.)
        ([344, 4, 128, 86], &intel, 300 * 128, [22_050, 98_850]),
        ([5644, 256, 256, 0], &adpcm, 1000 * 256, [0, 500_000]),
        ([8957, 65, 65, 0], &phone, 1000 * 65, [0, 320_000]),
        ([995, 1, 1, 0], &even, 52_000, [0, 576_000]),
        // (Here nothing says it, and the head counts.)
        ([995, 1, 1, 0], &uneven, 52_000, [0, 576_180]),
        // (Twice as fast: that is no rounding.)
        ([172, 1, 128, 0], &intel, 172 * 128, [0, 22_050]),
    ] {
        let data = heard(head, wave, &[chunk, chunk]);
        let (reader, ended) = read(&data, 1 << 20);
        ended.unwrap();
        let film = reader.film();
        let own: Vec<i64> = (0..2).map(|own| film.sample(0, own).unwrap().shown).collect();
        assert_eq!(
            (film.tracks()[0].second, own),
            ((film.tracks()[0].second.0, 1), want.to_vec()),
            "{head:?}"
        );
    }
}
