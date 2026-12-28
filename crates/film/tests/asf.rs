//! ASF, as `FFmpeg` writes it, and as it reads what is in it; and what it never writes, made here.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::disallowed_methods,
    reason = "a test: small made films, where a failure is a test failure"
)]

use paranoid_film::{About, Container, Error, Film, Key, Kind, Limits, Reader, Shown, Value};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

fn path() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let turn = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}/asf-{}-{turn}.asf", env!("CARGO_TARGET_TMPDIR"), std::process::id())
}

fn run(tool: &str, how: &str) -> String {
    let own = Command::new(tool).args(["-v", "error"]).args(how.split(' ')).output().unwrap();
    assert!(own.status.success(), "{how}: {}", String::from_utf8_lossy(&own.stderr));
    String::from_utf8(own.stdout).unwrap()
}

fn made(how: &str) -> Vec<u8> {
    let path = path();
    let films = "-f lavfi -i testsrc2=s=192x144:r=25:d=20 -f lavfi -i sine=r=44100:d=20";
    run("ffmpeg", &format!("-y {films} {how} {path}"));
    let own = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    own
}

fn go(reader: &mut Reader, data: &[u8]) -> Result<(), Error> {
    while let Some(own) = reader.wants() {
        reader.give(data.get(own.start as usize..own.end as usize).unwrap())?;
    }
    Ok(())
}

fn read(data: &[u8], range: usize) -> (Reader, Result<(), Error>) {
    let mut reader = Reader::new(data.len() as u64, Limits { range, ..Limits::default() });
    let own = go(&mut reader, data);
    (reader, own)
}

/// A sample's own bytes.
fn whole(film: &Film, data: &[u8], track: usize, number: usize) -> Vec<u8> {
    let own = film.sample(track, number).unwrap();
    let mut all = Vec::new();
    let from = own.at as usize;
    film.unpack(track, number, &data[from..from + own.size as usize], &mut all).unwrap();
    all
}

/// What CRC-32 makes of these bytes.
fn sum(own: &[u8]) -> String {
    let mut all = !0u32;
    for own in own {
        all ^= u32::from(*own);
        for _ in 0..8 {
            all = if all & 1 == 1 { (all >> 1) ^ 0xEDB8_8320 } else { all >> 1 };
        }
    }
    format!("{:08x}", !all)
}

/// When each sample is shown, whether one can begin with it, and its bytes.
type List = Vec<(i64, bool, String)>;

fn ours(film: &Film, data: &[u8], track: usize) -> List {
    let one = |number| {
        let own = film.sample(track, number).unwrap();
        (own.shown, own.begins == Some(true), sum(&whole(film, data, track, number)))
    };
    (0..film.count(track)).map(one).collect()
}

fn theirs(data: &[u8], track: usize) -> List {
    let path = path();
    std::fs::write(&path, data).unwrap();
    // (It takes the times for those of decoding, and does not say of all when they are shown.)
    let what = "-show_data_hash crc32 -show_entries packet=dts,flags,data_hash -of csv=p=0";
    let own = run("ffprobe", &format!("-select_streams {track} -show_packets {what} {path}"));
    std::fs::remove_file(&path).unwrap();
    let one = |own: &str| {
        let own: Vec<_> = own.split(',').collect();
        let hash = own.last().unwrap().trim_start_matches("CRC32:").to_owned();
        (own[0].parse().unwrap(), own[1].starts_with('K'), hash)
    };
    own.lines().map(one).collect()
}

/// Films with pictures and sound that `FFmpeg` makes: with samples in many packets, and many in one.
const FILMS: [&str; 4] = [
    "-c:v wmv2 -b:v 900k -g 50 -c:a wmav2 -b:a 128k",
    "-c:v msmpeg4 -b:v 100k -g 100 -c:a wmav1 -b:a 48k -packet_size 1000",
    "-c:v libx264 -preset ultrafast -g 25 -c:a libmp3lame -packet_size 20000",
    "-map 1:a -c:a wmav2 -b:a 32k",
];

#[test]
fn films_are_as_ffmpeg_reads_them() {
    for how in FILMS {
        let data = made(how);
        let (reader, result) = read(&data, 1 << 20);
        result.unwrap();
        let film = reader.film();
        assert!(film.container() == Some(Container::Asf) && film.is_packed(), "{how}");
        assert_eq!(film.tracks().len(), if how.starts_with("-map") { 1 } else { 2 });
        for track in 0..film.tracks().len() {
            assert_eq!(ours(film, &data, track), theirs(&data, track), "{how}: {track}");
        }
        // It is the same however little is given at once.
        let (other, result) = read(&data, 1);
        result.unwrap();
        for track in 0..film.tracks().len() {
            assert_eq!(ours(other.film(), &data, track), ours(film, &data, track), "{how}");
        }
    }
}

#[test]
fn what_the_tracks_are_is_known() {
    let data = made(FILMS[0]);
    let (reader, _) = read(&data, 1 << 20);
    let [picture, sound] = reader.film().tracks() else { panic!("not two tracks") };
    assert_eq!((picture.kind, &picture.codec, picture.size), (Kind::Picture, b"WMV2", (192, 144)));
    assert_eq!(picture.second, (1000, 1));
    assert_eq!(picture.setup(*b"priv").map(<[u8]>::len), Some(4));
    assert_eq!((sound.kind, &sound.codec), (Kind::Sound, b"ms\x01\x61"));
    assert_eq!(sound.sound.map(|own| (own.rate, own.channels)), Some((44_100, 1)));
    // (Its head as Windows has it, and 10 bytes after that.)
    assert_eq!(sound.setup(*b"priv").map(<[u8]>::len), Some(28));
    assert!(picture.long.is_some_and(|own| (19_900..=20_100).contains(&own)), "{picture:?}");
}

/// The sample shown at a time: where it is, and when it begins.
fn shown(film: &Film, track: usize, time: i64) -> Option<(u64, i64)> {
    let Shown::Sample(own) = film.at(track, time) else { return None };
    film.sample(track, own).map(|own| (own.at, own.shown))
}

#[test]
fn a_time_is_found_without_the_index() {
    for how in FILMS {
        let data = made(how);
        let (reader, _) = read(&data, 1 << 20);
        let film = reader.film();
        // As a player has it: the tracks are known, and hardly more.
        let mut first = Reader::new(data.len() as u64, Limits { range: 1, ..Limits::default() });
        while first.film().tracks().is_empty() || first.near(0, 0).is_none() {
            let own = first.wants().unwrap();
            first.give(&data[own.start as usize..own.end as usize]).unwrap();
        }
        for track in 0..film.tracks().len() {
            for time in (0..=21_000).step_by(700) {
                let mut near = first.near(track, time).unwrap();
                let mut had = 0;
                while near.film().at(track, time) == Shown::NotYet {
                    let own = near.wants().unwrap();
                    had += own.end - own.start;
                    near.give(&data[own.start as usize..own.end as usize]).unwrap();
                }
                let own = near.film();
                assert_eq!(shown(own, track, time), shown(film, track, time), "{how}: {time}");
                assert_eq!(own.sample(track, 0).and_then(|own| own.begins), Some(true), "{how}");
                assert!(had < 3 << 20, "{how}: {had} bytes for {time}");
            }
        }
    }
}

#[test]
fn a_film_that_is_cut_off_has_what_is_there() {
    let data = made(FILMS[0]);
    let (whole, _) = read(&data, 1 << 20);
    let all = ours(whole.film(), &data, 0);
    for part in [2, 3, 5] {
        let cut = &data[..data.len() / part];
        let (reader, result) = read(cut, 1 << 20);
        assert_eq!(result, Err(Error::Truncated));
        let own = ours(reader.film(), cut, 0);
        assert!(own.len() > all.len() / (2 * part) && own[..] == all[..own.len()], "{part}");
    }
}

#[test]
fn notes_are_read() {
    let how = "-metadata title=Föhn -metadata author=Somebody -metadata comment=Said \
               -metadata album=Whole -metadata track=7 -metadata genre=Tests";
    let data = made(&format!("{} {how}", FILMS[3]));
    let (reader, _) = read(&data, 1 << 20);
    let text = |key| {
        let mut all = reader.film().notes().iter().filter(|own| own.key == key);
        all.find_map(|own| if let Value::Text(own) = &own.value { Some(own.clone()) } else { None })
    };
    assert_eq!(text(Key::Title).as_deref(), Some("Föhn"));
    assert_eq!(text(Key::Artist).as_deref(), Some("Somebody"));
    assert_eq!(text(Key::Album).as_deref(), Some("Whole"));
    assert_eq!(text(Key::Genre).as_deref(), Some("Tests"));
    assert_eq!(text(Key::Number).as_deref(), Some("7"));
}

/// The first four bytes of the names of objects; what follows is one of a few endings.
const ENDS: [&[u8; 12]; 5] = [
    b"\x8E\x66\xCF\x11\xA6\xD9\x00\xAA\x00\x62\xCE\x6C",
    b"\x47\xA9\xCF\x11\x8E\xE4\x00\xC0\x0C\x20\x53\x65",
    b"\xB7\xA9\xCF\x11\x8E\xE6\x00\xC0\x0C\x20\x53\x65",
    b"\x2E\xA9\xCF\x11\x8E\xE3\x00\xC0\x0C\x20\x53\x65",
    b"\x4D\x5B\xCF\x11\xA8\xFD\x00\x80\x5F\x5C\x44\x2B",
];

fn name(first: [u8; 4], end: usize) -> Vec<u8> {
    [&first[..], ENDS[end]].concat()
}

fn object(name: &[u8], own: &[u8]) -> Vec<u8> {
    [name, &(own.len() as u64 + 24).to_le_bytes(), own].concat()
}

fn wide(own: &str) -> Vec<u8> {
    own.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// The size of the packets of the film that is made here.
const PACKET: usize = 600;

/// How the sound of that film is strewn: over 4 samples of 40 bytes, in pieces of 10.
const STREWN: (usize, usize, usize) = (4, 40, 10);

/// A film with strewn sound and pictures, whose stream of pictures is described within another object, and what is said of it before that.
fn handmade(packets: &[Vec<u8>]) -> Vec<u8> {
    let mut file = vec![0; 80];
    file[40..48].copy_from_slice(&50_000_000u64.to_le_bytes());
    file[56..64].copy_from_slice(&1000u64.to_le_bytes());
    file[68..72].copy_from_slice(&(PACKET as u32).to_le_bytes());
    file[72..76].copy_from_slice(&(PACKET as u32).to_le_bytes());
    let stream = |kind: [u8; 4], guard: &[u8], own: &[u8], after: &[u8], id: u16| {
        let sizes = [(own.len() as u32).to_le_bytes(), (after.len() as u32).to_le_bytes()];
        let head = [&name(kind, 4)[..], guard, &[0; 8], &sizes.concat()].concat();
        let own = [&head[..], &id.to_le_bytes(), &[0; 4], own, after].concat();
        object(&name([0x91, 0x07, 0xDC, 0xB7], 2), &own)
    };
    // (GSM, whose name is a number that everybody has; and MPEG-4 of Microsoft.)
    let wave = [0x31, 0, 1, 0, 0x40, 0x1F, 0, 0, 0, 0, 0, 0, 40, 0, 0, 0, 2, 0, 0x40, 1];
    let spread = b"\x50\xCD\xC3\xBF\x8F\x61\xCF\x11\x8B\xB2\x00\xAA\x00\xB4\xE2\x20";
    let after = [STREWN.0 as u8, STREWN.1 as u8, 0, STREWN.2 as u8, 0, 0, 0, 0];
    let sound = stream([0x40, 0x9E, 0x69, 0xF8], spread, &wave, &after, 1);
    let mut head = vec![0; 11 + 40];
    head[..11].copy_from_slice(&[64, 0, 0, 0, 48, 0, 0, 0, 2, 40, 0]);
    (head[11], head[15], head[19]) = (40, 64, 48);
    head[27..31].copy_from_slice(b"WMV3");
    let picture = stream([0xC0, 0xEF, 0x19, 0xBC], &[0; 16], &head, &[], 2);
    let languages = {
        let all = ["en-us", "de-de"].map(wide);
        let all = all.map(|own| [&[own.len() as u8][..], &own].concat()).concat();
        let name = b"\xA9\x46\x43\x7C\xE0\xEF\xFC\x4B\xB2\x29\x39\x3E\xDE\x41\x5C\x85";
        object(name, &[&[2, 0][..], &all].concat())
    };
    let more = {
        // (One name and one system are passed over.)
        let mut own = vec![0; 64];
        (own[48], own[50], own[60], own[62]) = (2, 1, 1, 1);
        own.extend([0, 0, 4, 0, b'a', 0, 0, 0]);
        own.extend([[0; 18].as_slice(), &[3, 0, 0, 0], &[1, 2, 3]].concat());
        own.extend(picture);
        object(b"\xCB\xA5\xE6\x14\x72\xC6\x32\x43\x83\x99\xA9\x69\x52\x06\x5B\x5A", &own)
    };
    let said = {
        let one = |stream: u8, name: &str, kind: u8, own: &[u8]| {
            let name = wide(name);
            let head = [0, 0, stream, 0, name.len() as u8, 0, kind, 0];
            [&head[..], &(own.len() as u32).to_le_bytes(), &name, own].concat()
        };
        let cover = [&[3, 4, 0, 0, 0][..], &wide("image/png"), &wide("front"), b"\x89PNG"].concat();
        let all = [
            one(2, "AspectRatioX", 3, &[16, 0, 0, 0]),
            one(2, "AspectRatioY", 3, &[11, 0, 0, 0]),
            one(9, "Nobody", 0, &wide("knows")),
            one(0, "WM/Picture", 1, &cover),
            one(0, "WM/Year", 0, &wide("2003")),
        ];
        let name = b"\x94\x1C\x23\x44\x98\x94\xD1\x49\xA1\x41\x1D\x13\x4E\x45\x70\x54";
        object(name, &[&[5, 0][..], &all.concat()].concat())
    };
    let inside = [said, more, languages].concat();
    let extension = [&[0; 18][..], &(inside.len() as u32).to_le_bytes(), &inside].concat();
    let extension = object(&name([0xB5, 0x03, 0xBF, 0x5F], 3), &extension);
    let file = object(&name([0xA1, 0xDC, 0xAB, 0x8C], 1), &file);
    let all = [&[3, 0, 0, 0, 1, 2][..], &file, &extension, &sound].concat();
    let mut own = object(&name([0x30, 0x26, 0xB2, 0x75], 0), &all);
    let packets = [&[0; 26][..], &packets.concat()].concat();
    own.extend(object(&name([0x36, 0x26, 0xB2, 0x75], 0), &packets));
    own
}

/// A packet with several pieces, each with its length: and nothing after them, which it says.
fn packet(pieces: &[Vec<u8>]) -> Vec<u8> {
    // (Two bytes that could mend others; the length of what is empty has two bytes, all others are as they mostly are.)
    let mut own = vec![0x82, 0, 0, 0x11, 0x5D, 0, 0, 0, 0, 0, 0, 0, 0, 0x80 | pieces.len() as u8];
    own.extend(pieces.concat());
    let left = (PACKET - own.len()) as u16;
    own[5..7].copy_from_slice(&left.to_le_bytes());
    own.resize(PACKET, 0xEE);
    own
}

fn piece(stream: u8, object: u8, from: u32, more: &[u8], own: &[u8]) -> Vec<u8> {
    let head = [&[stream, object][..], &from.to_le_bytes(), &[more.len() as u8], more].concat();
    [&head[..], &(own.len() as u16).to_le_bytes(), own].concat()
}

#[test]
fn what_ffmpeg_never_writes_is_read_too() {
    let (span, size, long) = STREWN;
    let sound: Vec<u8> = (0..(span * size) as u8).collect();
    // The first piece of each sample comes first, then the second of each.
    let mut strewn = Vec::new();
    for column in 0..size / long {
        for row in 0..span {
            strewn.extend(&sound[row * size + column * long..][..long]);
        }
    }
    let more = |size: usize, time: u32| [(size as u32).to_le_bytes(), time.to_le_bytes()].concat();
    let pictures: Vec<u8> = (0..500u32).map(|own| (own % 251) as u8).collect();
    let small = [&[3, 1, 2, 3][..], &[2, 4, 5], &[1, 6]].concat();
    let data = handmade(&[
        packet(&[
            piece(1, 0, 0, &more(160, 1000), &strewn[..100]),
            piece(0x82, 7, 0, &more(500, 1040), &pictures[..300]),
        ]),
        packet(&[
            piece(1, 0, 100, &more(160, 1000), &strewn[100..]),
            piece(0x82, 7, 300, &more(500, 1040), &pictures[300..]),
            // Three pictures in one piece, each 40 later than the last.
            piece(2, 8, 1080, &[40], &small),
        ]),
    ]);
    let (reader, result) = read(&data, 1 << 20);
    result.unwrap();
    let film = reader.film();
    let [picture, voice] = film.tracks() else { panic!("not two tracks") };
    assert_eq!((&picture.codec, picture.size, picture.pixel), (b"WMV3", (64, 48), (16, 11)));
    assert_eq!((picture.language, picture.is_counted), (Some(*b"ger"), true));
    assert_eq!((voice.kind, voice.long, voice.is_counted), (Kind::Sound, Some(4000), false));
    assert_eq!((film.count(0), film.count(1)), (4, 1));
    assert_eq!(whole(film, &data, 1, 0), sound);
    assert_eq!(whole(film, &data, 0, 0), pictures);
    for (number, time, own) in [(1, 80, &[1, 2, 3][..]), (2, 120, &[4, 5]), (3, 160, &[6])] {
        assert_eq!(whole(film, &data, 0, number), own);
        assert_eq!(film.sample(0, number).unwrap().shown, time);
    }
    let note = |name: &str| film.notes().iter().find(|own| own.name == name).unwrap();
    assert_eq!(note("AspectRatioX").about, About::Track(0));
    assert_eq!(note("Nobody").about, About::Other);
    assert_eq!((note("WM/Year").about, note("WM/Year").key), (About::Film, Key::Date));
    let cover = note("WM/Picture");
    let Value::File { kind, at, size } = &cover.value else { panic!("{cover:?}") };
    assert_eq!((cover.key, kind.as_str(), size), (Key::Cover, "image/png", &4));
    assert_eq!(&data[*at as usize..][..4], b"\x89PNG");
}
