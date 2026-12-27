//! Sound as `FFmpeg` writes it in every kind of plain numbers, against what it hears in it.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made sound and a program known to be good, where a failure is a test failure"
)]

use paranoid_pcm::{Bytes, Decoder, Error, Kind, Place, Samples};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Numbers by chance, always the same.
fn lot(own: &mut u32) -> u32 {
    *own ^= *own << 13;
    *own ^= *own >> 17;
    *own ^= *own << 5;
    *own >> 3
}

fn bytes(count: usize) -> Vec<u8> {
    let mut own = 0x9E37_79B9;
    (0..count).map(|_| lot(&mut own).to_le_bytes()[1]).collect()
}

/// Bytes that a program makes of others.
fn ffmpeg(args: &str, more: &str, input: &[u8]) -> Vec<u8> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let at = |end: &str| {
        let name = format!("paranoid-pcm-{}-{own}.{end}", std::process::id());
        std::env::temp_dir().join(name)
    };
    let (from, to) = (at("in"), at("out"));
    std::fs::write(&from, input).unwrap();
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(args.split_whitespace())
        .arg("-i")
        .arg(&from)
        .args(more.split_whitespace())
        .arg(&to)
        .output()
        .unwrap();
    let out = std::fs::read(&to);
    let _gone = std::fs::remove_file(&from);
    let _gone = std::fs::remove_file(&to);
    assert!(ended.status.success(), "{args} {more}: {}", String::from_utf8_lossy(&ended.stderr));
    out.unwrap()
}

fn whole(samples: Samples<'_>) -> (u32, Vec<i32>) {
    let Samples::Whole { depth, own } = samples else { return (0, Vec::new()) };
    (depth, own.to_vec())
}

/// Numbers of 32 bits, the lowest byte first.
fn all(own: &[u8]) -> Vec<i32> {
    own.as_chunks::<4>().0.iter().map(|own| i32::from_le_bytes(*own)).collect()
}

const fn stored(count: u32, is_low_first: bool) -> Bytes {
    Bytes { count, is_low_first }
}

#[test]
fn whole_numbers_are_as_they_were() {
    let from = bytes(60_000);
    for (name, kind, depth) in [
        ("u8", Kind::Unsigned, 8),
        ("s8", Kind::Signed(stored(1, true)), 8),
        ("s16le", Kind::Signed(stored(2, true)), 16),
        ("s16be", Kind::Signed(stored(2, false)), 16),
        ("s24le", Kind::Signed(stored(3, true)), 24),
        ("s24be", Kind::Signed(stored(3, false)), 24),
        ("s32le", Kind::Signed(stored(4, true)), 32),
        ("s32be", Kind::Signed(stored(4, false)), 32),
        ("alaw", Kind::ALaw, 16),
        ("mulaw", Kind::MuLaw, 16),
    ] {
        let wanted = all(&ffmpeg(&format!("-f {name} -ac 2 -ar 48000"), "-f s32le", &from));
        let mut decoder = Decoder::new(kind, 2).unwrap();
        let own = decoder.frame(&from).unwrap();
        assert_eq!((own.places, own.rate), (&[Place::Left, Place::Right][..], None));
        let (found, own) = whole(own.samples);
        assert_eq!(found, depth);
        let own: Vec<i32> = own.iter().map(|own| own << (32 - depth)).collect();
        assert!(own == wanted && own.len() == from.len() / kind.bytes(), "{name}");
    }
}

#[test]
fn numbers_with_a_point_are_as_they_were() {
    let values = [0.0f64, 1.0, -1.0, 0.1, -0.3, 1e-30, 3.5, f64::NAN, f64::INFINITY, 1e300];
    for is_low_first in [true, false] {
        let as_four = |own: &f64| {
            let own: f32 = format!("{own}").parse().unwrap();
            if is_low_first { own.to_le_bytes() } else { own.to_be_bytes() }
        };
        let as_eight = |own: &f64| if is_low_first { own.to_le_bytes() } else { own.to_be_bytes() };
        let four: Vec<u8> = values.iter().flat_map(as_four).collect();
        let eight: Vec<u8> = values.iter().flat_map(as_eight).collect();
        // (What no player can play is silent.)
        let wanted = [0.0, 1.0, -1.0, 0.1, -0.3, 1e-30, 3.5, 0.0, 0.0, 0.0];
        for (count, from) in [(4, four), (8, eight)] {
            let kind = Kind::Real(stored(count, is_low_first));
            let mut decoder = Decoder::new(kind, 1).unwrap();
            let own = decoder.frame(&from).unwrap().samples;
            assert_eq!(own, Samples::Real(&wanted), "{count} {is_low_first}");
        }
    }
}

/// Packets of a film as a disc has them, each with its head.
fn packets(film: &[u8], start: [u8; 4], skipped: usize) -> Vec<Vec<u8>> {
    let mut all = Vec::new();
    let mut at = 0;
    while let Some(found) = film[at..].windows(4).position(|own| own == start) {
        at += found;
        let long = usize::from(u16::from_be_bytes([film[at + 4], film[at + 5]]));
        let own = &film[at + 6..at + 6 + long];
        // (What is said of its time, and how long that is.)
        let own = &own[3 + usize::from(own[2])..];
        if own[0] & 0xF8 == 0xA0 {
            all.push(own[skipped..].to_vec());
        }
        at += 6 + long;
    }
    all
}

#[test]
fn a_dvd_sounds_as_it_did() {
    for (channels, places) in [
        (1, &[Place::Center][..]),
        (2, &[Place::Left, Place::Right]),
        (
            6,
            &[
                Place::Left,
                Place::Right,
                Place::Center,
                Place::Low,
                Place::BackLeft,
                Place::BackRight,
            ],
        ),
    ] {
        for (name, depth) in [("s16", 16), ("s32 -bits_per_raw_sample 24", 24)] {
            let from = bytes(24_000 * channels);
            let film = ffmpeg(
                &format!("-f s16le -ac {channels} -ar 48000"),
                &format!("-c:a pcm_dvd -sample_fmt {name} -f vob"),
                &from,
            );
            let mut decoder = Decoder::new(Kind::Dvd, 0).unwrap();
            let mut heard = Vec::new();
            for own in packets(&film, [0, 0, 1, 0xBD], 4) {
                let own = decoder.frame(&own).unwrap();
                assert_eq!((own.places, own.rate, own.is_damaged), (places, Some(48_000), false));
                let (found, own) = whole(own.samples);
                assert_eq!(found, depth);
                heard.extend(own.iter().map(|own| own >> (depth - 16)));
            }
            let wanted =
                from.as_chunks::<2>().0.iter().map(|own| i32::from(i16::from_le_bytes(*own)));
            assert!(heard.iter().copied().eq(wanted.take(heard.len())), "{channels} {name}");
            assert!(heard.len() > 11_000 * channels, "{}", heard.len());
        }
    }
}

/// A block that one packet begins and the next one ends, of every number of channels and bits; numbers that say where they are.
#[test]
fn what_is_left_of_a_packet_goes_on_in_the_next() {
    for channels in 1..=8usize {
        for (code, depth) in [(0u8, 16u32), (1, 20), (2, 24)] {
            let group = if channels == 1 { 2 } else { 4 };
            let wanted: Vec<i32> = (0..i32::try_from(24 * channels).unwrap())
                .map(|at| (at * 7919 - 900) << (depth - 16) | at & ((1 << (depth - 16)) - 1))
                .map(|own| own << (32 - depth) >> (32 - depth))
                .collect();
            let mut own = Vec::new();
            for some in wanted.chunks(if depth == 16 { 1 } else { group }) {
                for one in some {
                    own.extend_from_slice(&(one >> (depth - 16)).to_be_bytes()[2..]);
                }
                if depth == 20 {
                    for two in some.chunks(2) {
                        own.push(u8::try_from((two[0] & 15) << 4 | two[1] & 15).unwrap());
                    }
                } else if depth == 24 {
                    own.extend(some.iter().map(|own| own.to_le_bytes()[0]));
                }
            }
            let before = [0, code << 6 | u8::try_from(channels - 1).unwrap(), 0x80];
            for cut in 1..own.len() - 1 {
                let mut decoder = Decoder::new(Kind::Dvd, 2).unwrap();
                let mut heard = Vec::new();
                let (one, two) = own.split_at(cut);
                let (two, three) = two.split_at(1);
                for own in [one, two, three] {
                    let own = decoder.frame(&[&before, own].concat()).unwrap();
                    heard.extend(whole(own.samples).1);
                }
                assert_eq!(heard, wanted, "{channels} {depth} {cut}");
            }
            // (What does not follow it has none of it.)
            let mut decoder = Decoder::new(Kind::Dvd, 2).unwrap();
            decoder.frame(&[&before, &own[..own.len() - 1]].concat()).unwrap();
            decoder.reset();
            let again = decoder.frame(&[&before[..], &own].concat()).unwrap();
            assert_eq!(whole(again.samples).1, wanted);
        }
    }
}

#[test]
fn a_blu_ray_sounds_as_it_did() {
    for (channels, name, count) in [
        (1u32, "mono", 1usize),
        (3, "stereo", 2),
        (4, "3.0", 3),
        (5, "3.0(back)", 3),
        (6, "4.0", 4),
        (7, "quad(side)", 4),
        (8, "5.0(side)", 5),
        (9, "5.1(side)", 6),
        (10, "7.0", 7),
        (11, "7.1", 8),
    ] {
        // (FFmpeg's names for what discs have; `pan` leaves the numbers as they are.)
        let from = bytes(24_000 * count);
        let input = format!("-f s16le -ch_layout {name} -ar 48000");
        let film = ffmpeg(&input, "-map 0 -c:a pcm_bluray -f data", &from);
        let mut decoder = Decoder::new(Kind::BluRay, 0).unwrap();
        // (The packets come one after the other: all are as long, but for the last.)
        let long = 4 + usize::from(u16::from_be_bytes([film[0], film[1]]));
        let mut heard = Vec::new();
        for own in film.chunks(long) {
            assert_eq!(u32::from(own[2] >> 4), channels);
            let own = decoder.frame(own).unwrap();
            assert_eq!((own.rate, own.places.len(), own.is_damaged), (Some(48_000), count, false));
            assert!(own.places.is_sorted());
            heard.extend(whole(own.samples).1);
        }
        let wanted: Vec<i32> =
            from.as_chunks::<2>().0.iter().map(|own| i16::from_le_bytes(*own).into()).collect();
        assert!(heard == wanted, "{name} {} {}", heard.len(), wanted.len());
    }
}

#[test]
fn what_cannot_be_is_told() {
    for kind in [Kind::Dvd, Kind::BluRay] {
        let mut decoder = Decoder::new(kind, 2).unwrap();
        for own in [&[][..], &[0, 0], &[0xFF; 40]] {
            let own = decoder.frame(own).unwrap();
            assert!(own.is_damaged && whole(own.samples).1.is_empty() && own.places.is_empty());
        }
    }
    for kind in
        [Kind::Signed(stored(0, true)), Kind::Signed(stored(5, true)), Kind::Real(stored(3, true))]
    {
        assert_eq!(Decoder::new(kind, 2).unwrap_err(), Error::Unknown);
    }
    assert!(Decoder::new(Kind::ALaw, 0).is_err() && Decoder::new(Kind::ALaw, 256).is_err());
    // (What is no whole number of samples is left out.)
    let mut decoder = Decoder::new(Kind::Unsigned, 9).unwrap();
    let own = decoder.frame(&[200; 20]).unwrap();
    assert_eq!(
        (own.places[8], own.samples),
        (Place::Further(8), Samples::Whole { depth: 8, own: &[72; 18] })
    );
}

#[test]
fn films_name_them_as_they_do() {
    let signed = |count, is_low| Some(Kind::Signed(stored(count, is_low)));
    let real = |count, is_low| Some(Kind::Real(stored(count, is_low)));
    let setup = |low, bits| [0, 0, 0, 0, low, bits];
    for (codec, bits, setup, wanted) in [
        (b"ipcm", 0, &setup(1, 24)[..], signed(3, true)),
        (b"ipcm", 0, &setup(0, 16), signed(2, false)),
        (b"ipcm", 0, &setup(0, 40), None),
        (b"ipcm", 16, &[], None),
        (b"fpcm", 0, &setup(1, 32), real(4, true)),
        (b"fpcm", 0, &setup(1, 24), None),
        (b"raw ", 8, &[], Some(Kind::Unsigned)),
        (b"raw ", 16, &[], signed(2, false)),
        (b"twos", 8, &[], signed(1, false)),
        (b"twos", 16, &[], signed(2, false)),
        (b"sowt", 16, &[], signed(2, true)),
        (b"in24", 16, &[], signed(3, false)),
        (b"in24", 16, &[0, 1], signed(3, true)),
        (b"in32", 16, &[0, 0], signed(4, false)),
        (b"fl32", 16, &[0, 1], real(4, true)),
        (b"fl64", 16, &[], real(8, false)),
        (b"alaw", 16, &[], Some(Kind::ALaw)),
        (b"ulaw", 16, &[], Some(Kind::MuLaw)),
        (b"dvdp", 0, &[], Some(Kind::Dvd)),
        (b"blup", 0, &[], Some(Kind::BluRay)),
        (b"mp4a", 16, &[], None),
    ] {
        let setup = (!setup.is_empty()).then_some(setup);
        assert_eq!(Kind::of(*codec, bits, setup), wanted, "{} {bits}", codec.escape_ascii());
    }
}
