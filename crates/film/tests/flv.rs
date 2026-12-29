//! Flash's files, as `FFmpeg` writes them, and as it reads what is in them; and what it never writes, made here.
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
    format!("{}/flv-{}-{turn}.flv", env!("CARGO_TARGET_TMPDIR"), std::process::id())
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
        let from = own.at as usize;
        (own.shown, own.begins == Some(true), sum(&data[from..from + own.size as usize]))
    };
    (0..film.count(track)).map(one).collect()
}

fn theirs(data: &[u8], kind: Kind) -> List {
    let path = path();
    std::fs::write(&path, data).unwrap();
    let which = if kind == Kind::Picture { "v" } else { "a" };
    let what = "-show_data_hash crc32 -show_entries packet=pts,flags,data_hash -of csv=p=0";
    let own = run("ffprobe", &format!("-select_streams {which} -show_packets {what} {path}"));
    std::fs::remove_file(&path).unwrap();
    let one = |own: &str| {
        let own: Vec<_> = own.split(',').collect();
        // (What comes after a sample's hash is of its side.)
        let hash = own.iter().find_map(|own| own.strip_prefix("CRC32:")).unwrap().to_owned();
        (own[0].parse().unwrap(), own[1].starts_with('K'), hash)
    };
    own.lines().filter(|own| own.contains("CRC32:")).map(one).collect()
}

/// Films that `FFmpeg` makes; and the codecs that are found in them, with the name of what sets each up, if there is such a thing.
type Made = (&'static str, &'static [([u8; 4], Option<[u8; 4]>)]);
const FILMS: [Made; 8] = [
    ("-c:v flv1 -b:v 400k -g 50 -c:a libmp3lame", &[(*b"FLV1", None), (*b"mpga", None)]),
    (
        "-c:v libx264 -preset ultrafast -bf 2 -g 25 -c:a aac -flvflags add_keyframe_index",
        &[(*b"avc1", Some(*b"avcC")), (*b"mp4a", Some(*b"esds"))],
    ),
    (
        "-c:v libx265 -preset ultrafast -x265-params log-level=none -g 40 -c:a libspeex -ar 16000",
        &[(*b"hvc1", Some(*b"hvcC")), (*b"spex", None)],
    ),
    (
        "-c:v libvpx-vp9 -deadline realtime -cpu-used 8 -g 40 -c:a libopus -ar 48000",
        &[(*b"vp09", Some(*b"vpcC")), (*b"Opus", Some(*b"dOps"))],
    ),
    (
        "-c:v libsvtav1 -preset 12 -g 40 -c:a flac",
        &[(*b"av01", Some(*b"av1C")), (*b"fLaC", Some(*b"dfLa"))],
    ),
    ("-map 1:a -c:a adpcm_swf", &[(*b"SWFA", None)]),
    ("-map 1:a -c:a pcm_s16le", &[(*b"ipcm", Some(*b"pcmC"))]),
    ("-map 1:a -c:a nellymoser -ar 22050", &[(*b"NELL", None)]),
];

#[test]
fn films_are_as_ffmpeg_reads_them() {
    for (how, codecs) in FILMS {
        let data = made(how);
        let (reader, result) = read(&data, 1 << 20);
        result.unwrap();
        let film = reader.film();
        assert!(film.container() == Some(Container::Flv) && !film.is_packed(), "{how}");
        assert_eq!((film.tracks().len(), film.skipped()), (codecs.len(), 0), "{how}");
        for (codec, setup) in codecs {
            let track = film.tracks().iter().position(|own| own.codec == *codec);
            let track = track.unwrap_or_else(|| panic!("{how}: {:?}", film.tracks()));
            let own = &film.tracks()[track];
            assert_eq!(own.setup(*b"priv"), None);
            if let Some(name) = setup {
                assert!(own.setup(*name).is_some_and(|own| own.len() > 1), "{how}: {own:?}");
            }
            assert!(own.long.is_some_and(|own| (19_900..=20_200).contains(&own)), "{own:?}");
            let (ours, theirs) = (ours(film, &data, track), theirs(&data, own.kind));
            assert!(ours.len() > 90 && ours == theirs, "{how}: {:?} {:?}", ours[0], theirs[0]);
        }
        // It is the same however little is given at once.
        let (other, result) = read(&data, 1);
        result.unwrap();
        assert_eq!(film.tracks(), other.film().tracks());
        for track in 0..codecs.len() {
            assert_eq!(ours(other.film(), &data, track), ours(film, &data, track), "{how}");
        }
    }
}

#[test]
fn what_the_tracks_are_is_known() {
    let data = made(&format!("{} -metadata title=Föhn", FILMS[1].0));
    let (reader, _) = read(&data, 1 << 20);
    let film = reader.film();
    let find = |kind| film.tracks().iter().find(|own| own.kind == kind).unwrap();
    let (picture, sound) = (find(Kind::Picture), find(Kind::Sound));
    assert_eq!((picture.size, picture.second), ((192, 144), (1000, 1)));
    assert_eq!(sound.sound.map(|own| (own.rate, own.channels)), Some((44_100, 1)));
    let note = |key| film.notes().iter().find(|own| own.key == key).map(|own| &own.value);
    assert_eq!(note(Key::Title), Some(&Value::Text("Föhn".to_owned())));
    assert!(matches!(note(Key::Encoder), Some(Value::Text(own)) if own.starts_with("Lavf")));
    let named = |name| film.notes().iter().find(|own| own.name == name).map(|own| &own.value);
    assert_eq!(named("stereo"), Some(&Value::Whole(0)));
    assert_eq!(named("framerate"), Some(&Value::Whole(25)));
}

/// The sample shown at a time: where it is, and when it begins.
fn shown(film: &Film, track: usize, time: i64) -> Option<(u64, i64)> {
    let Shown::Sample(own) = film.at(track, time) else { return None };
    film.sample(track, own).map(|own| (own.at, own.shown))
}

#[test]
fn a_time_is_found_without_the_index() {
    for (how, _) in FILMS {
        let data = made(how);
        let (reader, _) = read(&data, 1 << 20);
        let film = reader.film();
        // As a player has it: the tracks are known, and hardly more.
        let mut first = Reader::new(data.len() as u64, Limits { range: 1, ..Limits::default() });
        while first.film().tracks().len() < film.tracks().len() || first.near(0, 0).is_none() {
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
                assert!(had < 3 << 19, "{how}: {had} bytes for {time}");
                // (Where the film says it, no place is tried.)
                if how.contains("keyframe_index") && track == 0 {
                    assert!(had < 200_000, "{had} bytes for {time}");
                }
            }
        }
    }
}

#[test]
fn a_film_that_is_cut_off_has_what_is_there() {
    let data = made(FILMS[0].0);
    let (whole, _) = read(&data, 1 << 20);
    let all = ours(whole.film(), &data, 0);
    for part in [2, 3, 5] {
        let cut = &data[..data.len() / part];
        let (reader, result) = read(cut, 1 << 20);
        result.unwrap();
        let own = ours(reader.film(), cut, 0);
        assert!(own.len() > all.len() / (2 * part) && own[..] == all[..own.len()], "{part}");
    }
}

fn tag(kind: u8, time: u32, own: &[u8]) -> Vec<u8> {
    let [high, a, b, c] = time.to_be_bytes();
    let size = &(own.len() as u32).to_be_bytes()[1..];
    let all = [&[kind], size, &[a, b, c, high, 0, 0, 0], own].concat();
    [&all[..], &(all.len() as u32).to_be_bytes()].concat()
}

/// A film with these tags.
fn handmade(tags: &[Vec<u8>]) -> Vec<u8> {
    [&b"FLV\x01\x05\0\0\0\x09\0\0\0\0"[..], &tags.concat()].concat()
}

/// A picture of Sorenson's, one to begin with or not.
fn picture(time: u32, begins: bool) -> Vec<u8> {
    let head = if begins { 0x12 } else { 0x22 };
    tag(9, time, &[&[head], &time.to_be_bytes()[..], &[7; 100]].concat())
}

fn times(data: &[u8]) -> Vec<i64> {
    let (reader, result) = read(data, 1);
    result.unwrap();
    let film = reader.film();
    (0..film.count(0)).map(|own| film.sample(0, own).unwrap().shown).collect()
}

#[test]
fn times_go_on() {
    // One that was cut out of what was sent begins at 0, also where the clock begins again after its 32 bits.
    let from = u32::MAX - 99;
    let all: Vec<_> = (0..5).map(|own| picture(from.wrapping_add(own * 50), own == 0)).collect();
    assert_eq!(times(&handmade(&all)), [0, 50, 100, 150, 200]);
    // Two films after each other.
    let all = [0, 1000, 2000, 0, 1000].map(|own| picture(own, true));
    assert_eq!(times(&handmade(&all)), [0, 1000, 2000, 3000, 4000]);
    // And as they are, each with its own beginning.
    let one = handmade(&[0, 40, 80].map(|own| picture(own, true)));
    assert_eq!(times(&[&one[..], &one].concat()), [0, 40, 80, 120, 160, 200]);
    assert_eq!(times(&[&one[..one.len() - 4], &one].concat()), [0, 40, 80, 120, 160, 200]);
    // Who looks for a time there comes to an end as well, wherever it begins.
    let two = [&one[..], &one].concat();
    let (reader, _) = read(&two, 1);
    for time in [0, 60, 160, 1 << 40] {
        go(&mut reader.near(0, time).unwrap(), &two).unwrap();
    }
    // The highest of the four bytes of a time comes after the others.
    let all = [0, (1 << 24) - 40, (1 << 24) + 40].map(|own| picture(own, true));
    assert_eq!(times(&handmade(&all)), [0, 16_777_176, 16_777_256]);
    // A little out of order is as it is.
    let all = [500, 900, 800, 1000].map(|own| picture(own, true));
    assert_eq!(times(&handmade(&all)), [500, 900, 800, 1000]);
}

#[test]
fn what_is_broken_is_passed_over() {
    let all: Vec<_> = (0..6).map(|own| picture(own * 40, own % 3 == 0)).collect();
    // (What looks like a tag, and is none, is within.)
    let noise = [&[9, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0][..], &[1; 3000]].concat();
    let data = handmade(&[&all[..2], &[noise], &all[2..]].concat());
    assert_eq!(times(&data), [0, 40, 80, 120, 160, 200]);
    // One that is locked, one of a kind that nobody knows, and an empty one.
    let odd = [tag(0x29, 50, &[1; 40]), tag(15, 50, b"what"), tag(9, 50, &[])];
    let data = handmade(&[&all[..2], &odd, &all[2..]].concat());
    assert_eq!(times(&data), [0, 40, 80, 120, 160, 200]);
    // (Screen video of a kind that has no number here.)
    let (reader, _) = read(&handmade(&[tag(9, 0, &[0x1F; 20]), tag(9, 40, &[0x1F; 20])]), 1);
    assert_eq!((reader.film().tracks().len(), reader.film().skipped()), (0, 1));
}

#[test]
fn four_letters_may_have_more_before_them() {
    // HEVC with a time, one without, and one with something for the packet first, which says a time in billionths.
    let setup = tag(9, 0, b"\x90hvc1\x01setup");
    let one = tag(9, 0, b"\x91hvc1\0\0\x28first");
    let other = tag(9, 40, b"\xA3hvc1second");
    let third = tag(9, 80, b"\xA7\x02\0\0\0\x01hvc1\xFF\xFF\xD8third");
    let end = tag(9, 120, b"\x92hvc1");
    let data = handmade(&[setup, one, other, third, end]);
    let (reader, result) = read(&data, 1);
    result.unwrap();
    let film = reader.film();
    assert_eq!(film.tracks()[0].setup(*b"hvcC"), Some(&b"\x01setup"[..]));
    let own = |number| {
        let own = film.sample(0, number).unwrap();
        (own.shown, own.begins, &data[own.at as usize..][..own.size as usize])
    };
    assert_eq!(film.count(0), 3);
    assert_eq!(own(0), (40, Some(true), &b"first"[..]));
    assert_eq!(own(1), (40, Some(false), &b"second"[..]));
    assert_eq!(own(2), (40, Some(false), &b"third"[..]));
}

#[test]
fn tracks_of_one_kind_have_numbers() {
    let sound =
        |number: u8, own: &[u8]| tag(8, 0, &[&b"\x95\x01Opus"[..], &[number], own].concat());
    let plain = tag(8, 0, b"\x91Opusplain");
    let setup = tag(8, 0, b"\x95\0Opus\x02OpusHead");
    // Many at once: of one codec, and each of its own. (The last would go past the end.)
    let many = tag(8, 20, b"\x95\x11Opus\x01\0\0\x01a\x02\0\0\x03bcd\x01\0\0\x09e");
    let other = tag(9, 20, b"\x96\x20hvc1\x01\0\0\x03one????\x01\0\0\x01xavc1\x02\0\0\x03two");
    let coded = tag(9, 40, b"\xA6\x21avc1\x02\0\0\x06\0\0\x05yeshvc1\x01\0\0\x06\0\0\0yes");
    let data = handmade(&[plain, sound(2, b"second"), many, setup, other, coded]);
    let (reader, result) = read(&data, 1);
    result.unwrap();
    let film = reader.film();
    let counts: Vec<_> = (0..film.tracks().len()).map(|own| film.count(own)).collect();
    assert_eq!(counts, [1, 2, 1, 1, 1]);
    let bytes = |track, number| {
        let own = film.sample(track, number).unwrap();
        (own.shown, &data[own.at as usize..][..own.size as usize])
    };
    assert_eq!((bytes(1, 1), bytes(2, 0)), ((20, &b"bcd"[..]), (20, &b"a"[..])));
    assert_eq!((bytes(3, 0), bytes(4, 0)), ((40, &b"yes"[..]), (45, &b"yes"[..])));
    assert_eq!(film.tracks()[3].setup(*b"hvcC"), Some(&b"one"[..]));
    assert_eq!(film.tracks()[4].setup(*b"avcC"), Some(&b"two"[..]));
    assert_eq!(film.tracks()[0].setup(*b"dOps"), None);
    // It may come after the first sample.
    assert_eq!(film.tracks()[1].setup(*b"dOps"), Some(&b"OpusHead"[..]));
    assert_eq!(bytes(1, 0), (0, &b"second"[..]));
}

fn text(own: &str) -> Vec<u8> {
    [&(own.len() as u16).to_be_bytes()[..], own.as_bytes()].concat()
}

fn number(own: f64) -> Vec<u8> {
    [&[0][..], &own.to_be_bytes()].concat()
}

fn object(kind: u8, all: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let head = if kind == 8 { vec![8, 0, 0, 0, 0] } else { vec![kind] };
    let all = all.iter().flat_map(|own| [text(own.0), own.1.clone()]).collect::<Vec<_>>();
    [&head[..], &all.concat(), &[0, 0, 9]].concat()
}

#[test]
fn what_is_said_of_a_film_is_read() {
    let point = object(3, &[("name", [vec![2], text("within")].concat()), ("time", number(1.5))]);
    let said = object(
        8,
        &[
            ("duration", number(12.34)),
            ("width", number(320.0)),
            ("height", number(240.0)),
            ("nothing", vec![5]),
            ("cuePoints", [&[10, 0, 0, 0, 2][..], &point, &point].concat()),
            ("creationdate", [vec![2], text("some day")].concat()),
            ("description", [&[12, 0, 0, 0, 4][..], b"long"].concat()),
            ("lastkeyframe", [&[11][..], &1_500_000_000_250f64.to_be_bytes(), &[0, 0]].concat()),
            ("canSeekToEnd", vec![1, 1]),
            ("framerate", number(29.97)),
        ],
    );
    let said = tag(18, 0, &[&[2][..], &text("onMetaData"), &said].concat());
    let data = handmade(&[said, picture(0, true)]);
    let (reader, result) = read(&data, 1);
    result.unwrap();
    let film = reader.film();
    assert_eq!((film.tracks()[0].size, film.tracks()[0].long), ((320, 240), Some(12_340)));
    let all: Vec<_> = film.notes().iter().map(|own| (own.name.as_str(), &own.value)).collect();
    let time = Value::Time { seconds: 1_500_000_000, nanoseconds: 250_000_000 };
    let wanted = [
        ("duration", Value::Real(12.34)),
        ("width", Value::Whole(320)),
        ("height", Value::Whole(240)),
        ("creationdate", Value::Text("some day".to_owned())),
        ("description", Value::Text("long".to_owned())),
        ("lastkeyframe", time),
        ("canSeekToEnd", Value::Whole(1)),
        ("framerate", Value::Real(29.97)),
    ];
    assert!(all.iter().map(|own| (own.0, own.1.clone())).eq(wanted), "{all:?}");
}
