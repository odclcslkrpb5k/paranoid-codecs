//! Music that `FFmpeg` writes, out of files: what comes out is what went in, to the last bit.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::similar_names,
    clippy::disallowed_methods,
    reason = "a test: made sound, where a failure is a test failure"
)]

use paranoid_film::{Container, Key, Limits, Reader, Value};
use paranoid_tta::{Decoder, Error, Info, Place};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

/// Sound of so many channels and bits: waves, noise as loud as there can be, next to nothing, and nothing.
fn sound(channels: usize, depth: u32, count: usize) -> Vec<i32> {
    let (mut one, mut two, mut lot) = (1i64 << 29, 0i64, 0x9E37_79B9u32);
    let mut to = Vec::new();
    for at in 0..count {
        one -= (two * 2300) >> 16;
        two += (one * 2300) >> 16;
        for channel in 0..channels {
            lot ^= lot << 13;
            lot ^= lot >> 17;
            lot ^= lot << 5;
            let noise = i64::from(lot.cast_signed());
            let own = match at * 4 / count {
                0 => one + (noise >> 8) + channel as i64 * 9_999_999,
                1 => noise,
                2 => noise >> (32 - 24.min(depth) + 21.min(depth - 3)),
                _ => 0,
            };
            to.push(i32::try_from(own).unwrap() >> (32 - depth));
        }
    }
    to
}

/// A file of these samples of 8, 16 or 24 bits, with a tag.
fn file(own: &[i32], channels: usize, depth: u32, end: &str) -> Vec<u8> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let turn = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!("paranoid-tta-{}-{turn}", std::process::id());
    let from = std::env::temp_dir().join(format!("{name}.raw"));
    let to = std::env::temp_dir().join(format!("{name}.{end}"));
    let long = depth as usize / 8;
    let offset = if depth == 8 { 128 } else { 0 };
    let bytes = own.iter().flat_map(|own| (own + offset).to_le_bytes().into_iter().take(long));
    std::fs::write(&from, bytes.collect::<Vec<u8>>()).unwrap();
    let form = if depth == 8 { "u8".to_owned() } else { format!("s{depth}le") };
    let args = format!(
        "-hide_banner -loglevel error -nostdin -y -f {form} -ar 44100 -ac {channels} -i {} -c:a tta -metadata title=Rauschen {}",
        from.display(),
        to.display()
    );
    let made = Command::new("ffmpeg").args(args.split(' ')).output().unwrap();
    let file = std::fs::read(&to);
    let _gone = std::fs::remove_file(&from);
    let _gone = std::fs::remove_file(&to);
    assert!(made.status.success() && made.stderr.is_empty(), "{:?}", made.stderr.escape_ascii());
    file.unwrap()
}

fn opened(file: &[u8]) -> Reader {
    let mut reader = Reader::new(file.len() as u64, Limits::default());
    while let Some(own) = reader.wants() {
        reader.give(&file[own.start as usize..own.end as usize]).unwrap();
    }
    reader
}

/// Its frames, and how long each is said to be.
fn frames(reader: &Reader, file: &[u8]) -> Vec<(Vec<u8>, u32)> {
    let film = reader.film();
    let all = (0..film.count(0)).map(|number| {
        let own = film.sample(0, number).unwrap();
        let mut data = Vec::new();
        film.unpack(0, number, &file[own.at as usize..][..own.size as usize], &mut data).unwrap();
        (data, own.until.map_or(0, |until| (until - own.shown) as u32))
    });
    all.collect()
}

fn heard(mut decoder: Decoder, frames: &[(Vec<u8>, u32)], is_told: bool) -> Vec<i32> {
    let mut to = Vec::new();
    for (own, long) in frames {
        let own = decoder.frame(own, is_told.then_some(*long)).unwrap();
        assert!(!own.is_damaged);
        to.extend_from_slice(own.samples);
    }
    to
}

#[test]
fn all_depths_and_channels() {
    for (channels, depth) in
        [(1, 8), (2, 8), (1, 16), (2, 16), (3, 16), (6, 16), (8, 16), (1, 24), (2, 24), (5, 24)]
    {
        // (Of 46,080 samples in a frame.)
        let own = sound(channels, depth, 100_000);
        let data = file(&own, channels, depth, "tta");
        let reader = opened(&data);
        let film = reader.film();
        assert_eq!(film.container(), Some(Container::Tta));
        let track = &film.tracks()[0];
        assert_eq!((track.codec, track.ends), (*b"TTA1", Some(100_000)));
        let said = track.sound.unwrap();
        assert_eq!((said.channels as usize, said.rate, said.bits), (channels, 44_100, depth));
        let title = film.notes().iter().find(|own| own.key == Key::Title).unwrap();
        assert_eq!(title.value, Value::Text("Rauschen".to_owned()));
        let decoder = Decoder::new(track.setup(*b"priv").unwrap()).unwrap();
        assert_eq!(*decoder.info(), Info { channels, rate: 44_100, depth });
        let frames = frames(&reader, &data);
        let longs: Vec<u32> = frames.iter().map(|own| own.1).collect();
        assert_eq!(longs, [46_080, 46_080, 7_840]);
        for is_told in [true, false] {
            let all = heard(decoder.clone(), &frames, is_told);
            // (That ends in silence: without its length there may be a few samples more.)
            let more = all.len() - own.len();
            assert!(more < 8 && !(is_told && more > 0), "{channels} {depth}: {more}");
            let wrong = all.iter().zip(&own).position(|(own, wanted)| own != wanted);
            assert_eq!(wrong, None, "{channels} {depth}");
            assert!(all[own.len()..].iter().all(|own| *own == 0));
        }
    }
}

/// A Matroska has no head for it, but the same frames; and a tag may come before the head.
#[test]
fn other_files_have_the_same() {
    let own = sound(2, 16, 60_000);
    let data = file(&own, 2, 16, "mka");
    let reader = opened(&data);
    let track = &reader.film().tracks()[0];
    assert_eq!(track.codec, *b"TTA1");
    let decoder = Decoder::of(Info { channels: 2, rate: 44_100, depth: 16 }).unwrap();
    assert_eq!(heard(decoder, &frames(&reader, &data), false)[..own.len()], own);

    let data = file(&own, 2, 16, "tta");
    let tag = b"ID3\x04\0\0\0\0\0\x0DTPE1\0\0\0\x03\0\0\x03Ab";
    let data = [tag, &data[..]].concat();
    let reader = opened(&data);
    let film = reader.film();
    let keys: Vec<Key> = film.notes().iter().map(|own| own.key).take(2).collect();
    assert_eq!(keys, [Key::Artist, Key::Title]);
    let decoder = Decoder::new(film.tracks()[0].setup(*b"priv").unwrap()).unwrap();
    assert_eq!(heard(decoder, &frames(&reader, &data), true), own);
}

/// Without its length, the last frame ends where what is left is less than a sample: which is more bits than fill a byte, where it is loud.
#[test]
fn a_last_frame_that_ends_loudly() {
    let mut lengths = [0; 8];
    for (channels, depth) in [(1, 16), (2, 16), (6, 16), (2, 24)] {
        for count in 300..310 {
            let mut own = sound(channels, depth, count);
            for (at, own) in (0..).zip(own.iter_mut().rev()).take(100 * channels) {
                *own = if at % 7 < 3 { 1 } else { -1 } * ((9000 + at * 37 % 5000) << (depth - 16));
            }
            let data = file(&own, channels, depth, "tta");
            let reader = opened(&data);
            let head = reader.film().tracks()[0].setup(*b"priv").unwrap();
            let decoder = Decoder::new(head).unwrap();
            let frames = frames(&reader, &data);
            for is_told in [true, false] {
                assert_eq!(heard(decoder.clone(), &frames, is_told), own, "{channels} {count}");
            }
            lengths[frames[0].0.len() % 8] += 1;
        }
    }
    assert!(lengths.iter().all(|own| *own > 0), "{lengths:?}");
}

/// Every bit of a short frame, and every length.
#[test]
fn damage_is_told() {
    let own = sound(2, 16, 300);
    let data = file(&own, 2, 16, "tta");
    let reader = opened(&data);
    let head = reader.film().tracks()[0].setup(*b"priv").unwrap();
    let mut decoder = Decoder::new(head).unwrap();
    let (mut frame, long) = frames(&reader, &data).remove(0);
    for bit in 0..frame.len() * 8 {
        frame[bit / 8] ^= 1 << (bit % 8);
        let made = decoder.frame(&frame, Some(long)).unwrap();
        assert!(made.is_damaged && made.samples == [0; 600]);
        frame[bit / 8] ^= 1 << (bit % 8);
    }
    for end in 0..frame.len() {
        assert!(decoder.frame(&frame[..end], Some(long)).unwrap().is_damaged);
    }
    assert_eq!(decoder.frame(&frame, Some(long)).unwrap().places, [Place::Left, Place::Right]);
    let mut head = head.to_vec();
    for bit in 0..head.len() * 8 {
        head[bit / 8] ^= 1 << (bit % 8);
        assert!(Decoder::new(&head).is_err());
        head[bit / 8] ^= 1 << (bit % 8);
    }
    assert_eq!(Decoder::new(&head[..21]).err(), Some(Error::Unknown));
}
