//! `RealMedia` made here, as nothing that is at hand writes it with sound of its own: what `FFmpeg` reads in it is what this reads.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "a test: small made films, where a failure is a test failure"
)]

use paranoid_film::{Container, Error, Film, Kind, Limits, Reader, Sample, Shown, Value};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

/// So many bytes of a woven packet of sound, of pieces of 60, and so many packets belong together.
const ROW: usize = 240;
const PIECE: usize = 60;
const ROWS: usize = 5;

fn go(reader: &mut Reader, data: &[u8]) -> Result<(), Error> {
    while let Some(own) = reader.wants() {
        // (If nothing were wanted, this would never end.)
        let own = data.get(own.start as usize..own.end as usize).filter(|own| !own.is_empty());
        reader.give(own.unwrap())?;
    }
    Ok(())
}

fn read(data: &[u8], range: usize) -> (Reader, Result<(), Error>) {
    let mut reader = Reader::new(data.len() as u64, Limits { range, ..Limits::default() });
    let own = go(&mut reader, data);
    (reader, own)
}

fn sample(film: &Film, data: &[u8], track: usize, number: usize) -> Vec<u8> {
    let own = film.sample(track, number).unwrap();
    let mut to = Vec::new();
    let bytes = &data[own.at as usize..][..own.size as usize];
    film.unpack(track, number, bytes, &mut to).unwrap();
    to
}

fn chunk(name: [u8; 4], own: &[u8]) -> Vec<u8> {
    [&name[..], &(own.len() as u32 + 10).to_be_bytes(), &[0, 0], own].concat()
}

fn text(own: &str) -> Vec<u8> {
    [&[own.len() as u8][..], own.as_bytes()].concat()
}

/// What is said of a stream.
fn stream(id: u16, rate: u32, kind: &str, own: &[u8]) -> Vec<u8> {
    let numbers: Vec<u8> =
        [rate, rate, 1000, 1000, 0, 0, 9000].iter().flat_map(|own| own.to_be_bytes()).collect();
    let long = (own.len() as u32).to_be_bytes();
    let all = [&id.to_be_bytes()[..], &numbers, &text("a stream"), &text(kind), &long, own];
    chunk(*b"MDPR", &all.concat())
}

fn pictures(codec: [u8; 4]) -> Vec<u8> {
    let own = [&b"VIDO"[..], &codec, &[0, 160, 0, 112, 0, 12, 0, 0, 0, 0, 0, 15, 0, 0]].concat();
    [&(own.len() as u32 + 4).to_be_bytes()[..], &own].concat()
}

/// The head of sound in the later version, with this order, so many packets that belong together of so many bytes, of which each piece has so many.
fn voice(order: [u8; 4], codec: [u8; 4], sizes: (u16, u16, u16, u32), setup: &[u8]) -> Vec<u8> {
    let (rows, row, piece, part) = sizes;
    let mut own = b".ra\xFD\x00\x05\x00\x00.ra5".to_vec();
    own.extend([0; 10]);
    own.extend(3u16.to_be_bytes());
    own.extend(part.to_be_bytes());
    own.extend([0; 12]);
    for own_number in [rows, row, piece, 0, 0, 0, 0, 44100, 0, 16, 2] {
        own.extend(own_number.to_be_bytes());
    }
    own.extend([order, codec].concat());
    own.extend([1, 7, 0, 0]);
    own.extend((setup.len() as u32).to_be_bytes());
    own.extend(setup);
    own
}

fn packet(id: u16, time: u32, begins: bool, own: &[u8]) -> Vec<u8> {
    let size = (own.len() as u16 + 12).to_be_bytes();
    let last = [0, if begins { 2 } else { 0 }];
    [&[0, 0][..], &size, &id.to_be_bytes(), &time.to_be_bytes(), &last, own].concat()
}

/// A number as short as it can be.
fn number(own: u32) -> Vec<u8> {
    if own < 0x4000 {
        (own as u16 | 0x4000).to_be_bytes().to_vec()
    } else {
        own.to_be_bytes().to_vec()
    }
}

/// Bytes that are not like others.
fn noise(seed: usize, count: usize) -> Vec<u8> {
    let mut own = seed as u32 * 7919 + 1;
    let mut next = || {
        own = own.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (own >> 16) as u8
    };
    (0..count).map(|_| next()).collect()
}

/// A picture of RV40 or RV20 of this kind (0, 2 or 3), that says when it is shown.
fn drawn(codec: [u8; 4], turn: usize, kind: u32, time: u32, count: usize) -> Vec<u8> {
    let (kind_at, time_at) = if codec == *b"RV20" { (30, 10) } else { (29, 6) };
    let head = kind << kind_at | (time & 0x1FFF) << time_at;
    let head = head.to_be_bytes();
    [&head[..], &noise(turn, count - 4)].concat()
}

/// Its pieces, of so many bytes each.
fn cut(turn: usize, own: &[u8], most: usize) -> Vec<Vec<u8>> {
    let count = own.len().div_ceil(most);
    let of = |(index, piece): (usize, &[u8])| {
        let is_last = index + 1 == count;
        let form = if is_last { 0x80u8 } else { 0 } | (count / 2) as u8;
        let at = if is_last { piece.len() } else { index * most };
        let all = number(own.len() as u32);
        [&[form, index as u8 + 1][..], &all, &number(at as u32), &[turn as u8], piece].concat()
    };
    (0..count).zip(own.chunks(most)).map(of).collect()
}

/// What a made film has: its bytes; when each picture is shown and what it is, as its codec has it; and the sound as it was before it was woven.
struct Made {
    data: Vec<u8>,
    pictures: Vec<(i64, bool, Vec<u8>)>,
    sound: Vec<Vec<u8>>,
}

/// Bytes of a packet of pictures, its time, and whether it begins one that is whole.
type Packed = (u32, bool, Vec<u8>);

/// A second of pictures.
fn filmed(
    codec: [u8; 4],
    second: usize,
    told: &mut Vec<(i64, bool, Vec<u8>)>,
    zero: u32,
) -> Vec<Packed> {
    let mut packets: Vec<Packed> = Vec::new();
    for turn in (0..10).map(|own| second * 10 + own) {
        // (Every third is shown before the one that is stored before it.)
        let at = turn % 20;
        let kind = match at {
            0 => 0,
            _ if at % 3 == 2 => 3,
            _ => 2,
        };
        let time = turn as u32 * 100;
        let shown = if kind == 3 { time - 150 } else { time };
        let own = drawn(codec, turn, kind, shown, 60 + noise(turn, 1)[0] as usize * 11);
        let mut table = vec![0u8];
        if turn % 7 == 3 {
            // (A whole one that says how long it is, and when.)
            table.extend([1, 0, 0, 0, 0, 0, 0, 0]);
            let size = number(own.len() as u32);
            packets.push((
                time,
                false,
                [&[0xC0][..], &size, &number(zero + time), &[1], &own].concat(),
            ));
        } else {
            let pieces = cut(turn, &own, 700);
            table[0] = pieces.len() as u8 - 1;
            for (index, piece) in (0u32..).zip(pieces) {
                table.extend(1u32.to_le_bytes());
                table.extend((index * 700).to_le_bytes());
                // The end of a picture and the beginning of the next lie in one packet, where the time of that is not needed.
                match packets.last_mut() {
                    Some(before) if index == 0 && kind == 3 && before.2.len() < 800 => {
                        before.2.extend(piece);
                    }
                    _ => packets.push((time, kind == 0, piece)),
                }
            }
        }
        told.push((i64::from(shown), kind == 0, [table, own].concat()));
    }
    packets
}

/// A second of sound: as it is, and what the packets have of it.
fn woven(second: usize) -> (Vec<u8>, Vec<Vec<u8>>) {
    let all = noise(second + 1000, ROWS * ROW);
    let row = |row: usize| {
        let place = row / 2 + if row % 2 == 1 { ROWS.div_ceil(2) } else { 0 };
        let at = |own: usize| (own * ROWS + place) * PIECE;
        (0..ROW / PIECE).flat_map(|own| all[at(own)..][..PIECE].to_vec()).collect()
    };
    let rows = (0..ROWS).map(row).collect();
    (all, rows)
}

/// Seconds of film, 10 pictures each of which every 20th is whole, with a list of these at the end, or none.
fn made(seconds: usize, has_list: bool) -> Made {
    made_of(*b"RV40", seconds, has_list)
}

fn made_of(codec: [u8; 4], seconds: usize, has_list: bool) -> Made {
    made_from(codec, seconds, has_list, 0)
}

/// The same, cut out of a longer film: all times are so much later.
fn made_from(codec: [u8; 4], seconds: usize, has_list: bool, zero: u32) -> Made {
    let mut data = [&b".RMF\0\0\0\x12\0\0\0\0\0\0\0\0\0\x05"[..]].concat();
    let place = data.len();
    data.extend(chunk(*b"PROP", &[0; 40]));
    let said = [&[0u8, 7][..], b"A title", &[0, 4], b"Name", &[0, 0], &[0, 2], b"\xE9!"].concat();
    data.extend(chunk(*b"CONT", &said));
    data.extend(stream(0, 5000, "video/x-pn-realvideo", &pictures(codec)));
    let sizes = (ROWS as u16, ROW as u16, PIECE as u16, 0);
    let voice = voice(*b"genr", *b"cook", sizes, &[1, 0, 0, 3, 8, 0, 0, 37]);
    data.extend(stream(1, 1000, "audio/x-pn-realaudio", &voice));
    let property = [&[0, 0, 0, 0, 0, 0][..], &text("Generated By"), &[0, 0, 0, 2, 0, 3], b"me\0"];
    let mut property = property.concat();
    property[3] = property.len() as u8;
    let size = (property.len() as u32 + 12).to_be_bytes();
    let info = [&size[..], &[0; 6], &[0, 1], &property].concat();
    data.extend(stream(2, 0, "logical-fileinfo", &info));
    let first = data.len();
    data.extend(chunk(*b"DATA", &[0; 8]));
    let (mut told, mut sound, mut list) = (Vec::new(), Vec::new(), Vec::new());
    for second in 0..seconds {
        let packets = filmed(codec, second, &mut told, zero);
        let (all, woven) = woven(second);
        let mut row = 0;
        for (index, own) in (0..).zip(packets) {
            if own.1 && own.2[1] & 0x7F == 1 {
                list.extend([&[0, 0][..], &(zero + own.0).to_be_bytes()].concat());
                list.extend((data.len() as u32).to_be_bytes());
                list.extend([0; 4]);
            }
            data.extend(packet(0, zero + own.0, own.1, &own.2));
            if index % 2 == 0 && row < ROWS {
                let time = zero + second as u32 * 1000;
                data.extend(packet(1, time + row as u32 * 200, row == 0, &woven[row]));
                row += 1;
            }
        }
        for (row, woven) in (0u32..).zip(&woven).skip(row) {
            let time = zero + second as u32 * 1000;
            data.extend(packet(1, time + row * 200, row == 0, woven));
        }
        sound.push(all);
    }
    let size = (data.len() - first) as u32;
    data[first + 4..first + 8].copy_from_slice(&size.to_be_bytes());
    if has_list {
        let at = (data.len() as u32).to_be_bytes();
        data[place + 38..place + 42].copy_from_slice(&at);
        let mut own = chunk(
            *b"INDX",
            &[&((list.len() / 14) as u32).to_be_bytes()[..], &[0; 6], &list].concat(),
        );
        own[7] = 20;
        data.extend(own);
    }
    Made { data, pictures: told, sound }
}

/// How `FFmpeg` tells of the packets of a file: when each is shown, and what is in it.
fn theirs(data: &[u8], kind: &str) -> Vec<(i64, String)> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let turn = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = format!("{}/real-{}-{turn}.rm", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::write(&path, data).unwrap();
    let how = ["-v", "quiet", "-select_streams", kind, "-show_data_hash", "crc32"];
    let what = ["-show_entries", "packet=pts,data_hash", "-of", "csv=p=0"];
    let own = Command::new("ffprobe").args(how).args(what).arg(&path).output().unwrap();
    std::fs::remove_file(&path).unwrap();
    let own = String::from_utf8(own.stdout).unwrap();
    let line = |own: &str| {
        let (time, sum) = own.split_once(',')?;
        Some((time.parse().unwrap_or(-1), sum.strip_prefix("CRC32:")?.trim().to_owned()))
    };
    own.lines().filter_map(line).collect()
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

/// Those that `RealVideo` 2 has between others are stored after the later of both, and say when they are shown, in bits that begin again every
/// eight seconds.
#[test]
fn pictures_of_real_video_2_say_when_they_are_shown() {
    let Made { data, pictures, .. } = made_of(*b"RV20", 40, true);
    let (reader, result) = read(&data, 5000);
    assert_eq!(result, Ok(()));
    for (number, own) in (0..).zip(&pictures) {
        let told = reader.film().sample(0, number).unwrap();
        assert_eq!((told.shown, told.begins), (own.0, Some(own.1)), "{number}");
    }
    assert_eq!(reader.film().count(0), 400);
}

#[test]
fn pictures_and_sound_are_put_together() {
    let Made { data, pictures, sound } = made(6, true);
    for range in [1, 5000, 1 << 20] {
        let (reader, result) = read(&data, range);
        assert_eq!(result, Ok(()));
        let film = reader.film();
        assert_eq!(film.container(), Some(Container::Real));
        assert_eq!((film.count(0), film.count(1), film.skipped()), (60, 6, 0));
        for (number, own) in (0..).zip(&pictures) {
            let told = film.sample(0, number).unwrap();
            assert_eq!((told.shown, told.begins), (own.0, Some(own.1)), "{number}");
            assert_eq!(sample(film, &data, 0, number), own.2, "{number}");
        }
        for (number, own) in (0..).zip(&sound) {
            assert_eq!(film.sample(1, number).unwrap().shown, number as i64 * 1000);
            assert_eq!(&sample(film, &data, 1, number), own);
        }
    }
    // (That it is right by itself is not enough.)
    let ours: Vec<_> = pictures.iter().map(|own| (own.0, sum(&own.2))).collect();
    assert_eq!(theirs(&data, "v"), ours);
    let ours: Vec<_> = sound.iter().flat_map(|own| own.chunks(PIECE)).map(sum).collect();
    assert_eq!(theirs(&data, "a").into_iter().map(|own| own.1).collect::<Vec<_>>(), ours);
}

#[test]
fn what_the_tracks_are_is_known() {
    let Made { data, .. } = made(1, false);
    let (reader, _) = read(&data, 1 << 20);
    let film = reader.film();
    let [picture, sound] = film.tracks() else { panic!("two tracks") };
    assert_eq!((picture.kind, picture.codec, picture.size), (Kind::Picture, *b"RV40", (160, 112)));
    assert_eq!((picture.second, picture.long), ((1000, 1), Some(9000)));
    assert_eq!(picture.setup(*b"priv").unwrap(), pictures(*b"RV40"));
    let own = sound.sound.unwrap();
    assert_eq!((sound.codec, own.rate, own.channels), (*b"cook", 44100, 2));
    assert!(sound.setup(*b"priv").unwrap().starts_with(b".ra\xFD"));
    let notes: Vec<_> = film.notes().iter().map(|own| (own.name.as_str(), &own.value)).collect();
    let text = |own: &str| Value::Text(own.to_owned());
    let wanted = [
        ("title", &text("A title")),
        ("author", &text("Name")),
        ("comment", &text("é!")),
        ("Generated By", &text("me")),
    ];
    assert_eq!(notes.len(), wanted.len());
    for own in wanted {
        assert!(notes.contains(&own), "{own:?}");
    }
}

#[test]
fn a_time_is_found_with_the_list_and_without() {
    for has_list in [true, false] {
        let Made { data, .. } = made(120, has_list);
        assert!(data.len() > 1 << 20);
        let (reader, _) = read(&data, 1 << 20);
        let film = reader.film();
        // (Of a film that was only begun. So far its list is read, too.)
        let mut begun =
            Reader::new(data.len() as u64, Limits { range: 1 << 14, ..Limits::default() });
        while begun.film().count(0) < 3 {
            let own = begun.wants().unwrap();
            begun.give(&data[own.start as usize..own.end as usize]).unwrap();
        }
        for (track, time) in
            [(0, 0), (0, 99), (0, 65_000), (0, 63_950), (0, 119_900), (1, 77_777), (1, 500)]
        {
            let mut near = begun.near(track, time).unwrap();
            let mut bytes = 0;
            let found = loop {
                if let Shown::Sample(own) = near.film().at(track, time) {
                    break own;
                }
                let own = near.wants().unwrap();
                bytes += own.end - own.start;
                near.give(&data[own.start as usize..own.end as usize]).unwrap();
            };
            let Shown::Sample(number) = film.at(track, time) else { panic!("{time}") };
            let (own, wanted) =
                (near.film().sample(track, found).unwrap(), film.sample(track, number).unwrap());
            assert_eq!(
                (own.at, own.size, own.shown),
                (wanted.at, wanted.size, wanted.shown),
                "{time}"
            );
            assert_eq!(near.film().sample(track, 0).unwrap().begins, Some(true));
            assert_eq!(
                sample(near.film(), &data, track, found),
                sample(film, &data, track, number)
            );
            assert!(bytes < if has_list { 1 << 18 } else { 1 << 21 }, "{time}: {bytes}");
        }
    }
}

/// The picture of a time in a film that was only begun, and how often more of the file was wanted for it.
fn looked_for(data: &[u8], time: i64) -> (Sample, usize) {
    let mut begun = Reader::new(data.len() as u64, Limits { range: 1 << 14, ..Limits::default() });
    while begun.film().count(0) < 3 {
        let own = begun.wants().unwrap();
        begun.give(&data[own.start as usize..own.end as usize]).unwrap();
    }
    let mut near = begun.near(0, time).unwrap();
    let mut steps = 0;
    loop {
        if let Shown::Sample(own) = near.film().at(0, time) {
            return (near.film().sample(0, own).unwrap(), steps);
        }
        let own = near.wants().unwrap();
        steps += 1;
        near.give(&data[own.start as usize..own.end as usize]).unwrap();
    }
}

#[test]
fn what_was_cut_out_of_a_longer_film_begins_at_0() {
    for has_list in [true, false] {
        let whole = made(20, has_list).data;
        // (An hour and more; and less than a second, which is how some films begin.)
        for (zero, less) in [(3_951_048, 0), (600, 600)] {
            let data = made_from(*b"RV40", 20, has_list, zero).data;
            let (reader, wanted) = (read(&data, 1 << 16).0, read(&whole, 1 << 16).0);
            for track in 0..2 {
                assert_eq!(reader.film().count(track), wanted.film().count(track));
                for number in 0..wanted.film().count(track) {
                    let own = reader.film().sample(track, number).unwrap().shown;
                    let then = wanted.film().sample(track, number).unwrap().shown;
                    assert_eq!(own, then + less);
                    let own = sample(reader.film(), &data, track, number);
                    assert_eq!(own, sample(wanted.film(), &whole, track, number));
                }
            }
            // A time that is looked for is counted in the same way, and the list helps as much.
            let (found, steps) = looked_for(&data, 15_000);
            assert_eq!(steps, looked_for(&whole, 15_000 - less).1);
            let Shown::Sample(number) = reader.film().at(0, 15_000) else { panic!("{zero}") };
            let wanted = reader.film().sample(0, number).unwrap();
            assert_eq!((found.at, found.shown), (wanted.at, wanted.shown));
        }
    }
}

#[test]
fn what_is_broken_is_passed_over() {
    let Made { mut data, pictures, sound } = made(8, false);
    // (In the middle some bytes are others, and at the end some are missing.)
    let middle = data.len() / 2;
    data[middle..middle + 3000].copy_from_slice(&noise(1, 3000));
    // (Among them are some that look like packets with a whole picture, but no packet follows them.)
    for own in 0..10 {
        let one = packet(0, 0, false, &[&[0x40, 1][..], &noise(own, 40)].concat());
        let at = middle + 100 + own * 280;
        data[at..at + one.len()].copy_from_slice(&one);
    }
    data.truncate(data.len() - 200);
    let (reader, _) = read(&data, 1 << 20);
    let film = reader.film();
    let count = film.count(0);
    assert!((60..80).contains(&count), "{count}");
    let ours: Vec<_> = (0..count).map(|own| sample(film, &data, 0, own)).collect();
    // (All that there are were there, but one or two that were hit; and so with the sound.)
    let known = ours.iter().filter(|own| pictures.iter().any(|told| told.2 == **own)).count();
    assert!(known + 2 >= count, "{known} of {count}");
    let count = film.count(1);
    let known = (0..count).filter(|own| sound.contains(&sample(film, &data, 1, *own))).count();
    assert!(count >= 6 && known == count, "{known} of {count}");
}

/// What is said of a stream ends after the file, as it would in one that was cut off or is damaged: nothing is wanted from there.
#[test]
fn what_goes_on_after_the_end_is_not_wanted() {
    let own = stream(0, 1000, "video/x-pn-realvideo", &pictures(*b"RV40"));
    let mut data = [&chunk(*b".RMF", &[0; 8])[..], &own].concat();
    let at = data.len() - own.len() + 4;
    for size in [own.len() as u32 + 1, 1000, 100_000, u32::MAX] {
        data[at..at + 4].copy_from_slice(&size.to_be_bytes());
        for range in [64, 1 << 20] {
            let (reader, _) = read(&data, range);
            assert_eq!(reader.film().tracks().len(), 1, "{size}");
        }
    }
}

#[test]
fn sound_is_in_other_orders_too() {
    // Frames of AAC, several in a packet, and of AC-3 with the bytes of each two turned.
    let mut data = b".RMF\0\0\0\x12\0\0\0\0\0\0\0\0\0\x05".to_vec();
    let voice = [
        voice(*b"vbrs", *b"raac", (1, 1, 1, 0), &[2, 0x12, 0x10]),
        voice(*b"Int0", *b"dnet", (1, 1, 1, 0), &[]),
    ];
    data.extend(stream(0, 0, "audio/x-pn-realaudio", &voice[0]));
    data.extend(stream(1, 0, "audio/x-pn-realaudio", &voice[1]));
    data.extend(chunk(*b"DATA", &[0; 8]));
    let frames: Vec<_> = (0..12).map(|own| noise(own, 40 + own * 9)).collect();
    for (turn, own) in (0..).zip(frames.chunks(4)) {
        let mut all = vec![0, 0x40];
        for own in own {
            all.extend((own.len() as u16).to_be_bytes());
        }
        data.extend(packet(0, turn * 92, true, &[all, own.concat()].concat()));
        data.extend(packet(1, turn * 32, true, &[2, 1, 4, 3, 6, 5]));
    }
    let (reader, _) = read(&data, 1 << 20);
    let film = reader.film();
    assert_eq!((film.count(0), film.count(1)), (12, 3));
    for (number, own) in (0..).zip(&frames) {
        assert_eq!(&sample(film, &data, 0, number), own);
        assert_eq!(film.sample(0, number).unwrap().shown, number as i64 * 23);
    }
    assert_eq!(sample(film, &data, 1, 2), [1, 2, 3, 4, 5, 6]);
    assert_eq!(film.tracks()[0].setup(*b"esds"), Some(&[0x12, 0x10][..]));
    assert_eq!((film.tracks()[0].codec, film.tracks()[1].codec), (*b"mp4a", *b"ac-3"));
}

/// The head of sound alone, and its texts.
fn alone(
    order: &[u8],
    codec: &[u8],
    (kind, part): (u16, u32),
    sizes: [u16; 3],
    rate: u16,
) -> Vec<u8> {
    let mut own = b".ra\xFD\x00\x04\x00\x00.ra4".to_vec();
    own.extend([0; 10]);
    own.extend(kind.to_be_bytes());
    own.extend(part.to_be_bytes());
    own.extend([0; 12]);
    for own_number in [sizes[0], sizes[1], sizes[2], 0, rate, 0, 16, 1] {
        own.extend(own_number.to_be_bytes());
    }
    own.extend(
        [&[4][..], order, &[4], codec, &[0, 0, 0], &text("A song"), &text("me"), &[0, 0]].concat(),
    );
    own
}

#[test]
fn sound_alone_is_read() {
    // (Of RealAudio 2, which FFmpeg puts in order the same way; and Sipro's, of which parts change places.)
    let old = alone(b"Int4", b"28_8", (2, 38), [12, 228, 0], 8000);
    let voice = alone(b"sipr", b"sipr", (3, 160), [6, 80, 0], 16000);
    for (head, all, step) in [(old, 12 * 228, 11520), (voice, 6 * 80, 3840)] {
        let sound = noise(5, all * 3);
        let data = [&head[..], &sound].concat();
        let (reader, result) = read(&data, 1 << 20);
        assert_eq!(result, Ok(()));
        let film = reader.film();
        assert_eq!((film.container(), film.count(0)), (Some(Container::RealAudio), 3));
        assert_eq!(film.sample(0, 2).unwrap().shown, step * 2);
        assert_eq!(film.tracks()[0].long, Some(step * 3));
        let ours: Vec<u8> = (0..3).flat_map(|own| sample(film, &data, 0, own)).collect();
        assert_ne!(ours, sound);
        let count = theirs(&data, "a").len();
        assert!(count > 0);
        let sums: Vec<_> = ours.chunks(ours.len() / count).map(sum).collect();
        assert_eq!(theirs(&data, "a").into_iter().map(|own| own.1).collect::<Vec<_>>(), sums);
        assert_eq!(film.notes().len(), 2);
    }
    // The first version, whose head says how long it is.
    let head = [&b".ra\xFD\0\x03\0\x1C"[..], &[0; 14], &text("A song"), &[0, 0, 0], &[0, 0, 0, 0]]
        .concat();
    let data = [&head[..], &noise(3, 1050)].concat();
    let (reader, result) = read(&data, 1 << 20);
    assert_eq!((result, reader.film().count(0)), (Ok(()), 2));
    assert_eq!(reader.film().sample(0, 0).unwrap().at, 36);
    assert_eq!(reader.film().tracks()[0].long, Some(52 * 160));
}
