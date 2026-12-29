//! Sound that the format's own program made, and what is like that of older ones: what comes out is what went in, to the last bit.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::similar_names,
    clippy::disallowed_methods,
    clippy::panic,
    reason = "a test: made sound, where a failure is a test failure"
)]

use paranoid_ape::{Decoder, Error, Place, Samples};
use paranoid_film::{Container, Key, Limits, Reader, Value};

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
                2 => noise >> 29,
                _ => 0,
            };
            to.push((own >> (32 - depth)) as i32);
        }
    }
    to
}

/// The same, but for its end as loud as can be, and turned over again and again: sums do not fit in 32 bits.
fn loud(channels: usize) -> Vec<i32> {
    let mut own = sound(channels, 24, 400);
    let end = own.len() * 3 / 4;
    for (own, at) in own[..end].iter_mut().zip(0..) {
        *own = if at / channels / 9 % 2 == 1 { 0x7F_FFFF } else { -0x80_0000 };
    }
    own
}

/// How long a frame is; what a decoder is made of; and the frame.
fn seed(name: &str) -> (u32, Vec<u8>, Vec<u8>) {
    let path = format!("{}/../../fuzz/seeds/ape/{name}", env!("CARGO_MANIFEST_DIR"));
    let own = std::fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let long = u32::from_le_bytes(own[..4].try_into().unwrap());
    let is_old = u16::from_le_bytes(own[8..10].try_into().unwrap()) < 3980;
    let (head, frame) = own[4..].split_at(if is_old { 32 } else { 76 });
    (long, head.to_vec(), frame.to_vec())
}

/// All samples of a frame, and whether any of it is said to be damaged.
fn heard(decoder: &mut Decoder, long: u32, frame: &[u8]) -> (Vec<i32>, bool) {
    let (mut to, mut is_damaged) = (Vec::new(), false);
    decoder.begin(long);
    while let Some(own) = decoder.next(frame).unwrap() {
        is_damaged |= own.is_damaged;
        match own.samples {
            Samples::Whole(own) => to.extend_from_slice(own),
            Samples::Real(own) => to.extend(own.iter().map(|own| own.to_bits().cast_signed())),
        }
    }
    (to, is_damaged)
}

fn same(name: &str, wanted: &[i32]) {
    let (long, head, frame) = seed(name);
    let mut decoder = Decoder::new(&head).unwrap();
    // (Twice, as nothing may be left of the first.)
    for _ in 0..2 {
        let (own, is_damaged) = heard(&mut decoder, long, &frame);
        let wrong = own.iter().zip(wanted).position(|(own, wanted)| own != wanted);
        assert_eq!((own.len(), wrong, is_damaged), (wanted.len(), None, false), "{name}");
    }
}

#[test]
fn all_depths_and_channels() {
    for (channels, depth, level) in [
        (1, 8, 2),
        (2, 8, 4),
        (1, 16, 1),
        (2, 16, 1),
        (2, 16, 2),
        (2, 16, 3),
        (2, 16, 4),
        (2, 16, 5),
        (3, 16, 2),
        (4, 16, 2),
        (6, 16, 2),
        (7, 16, 1),
        (8, 16, 2),
        (2, 24, 3),
        (6, 24, 1),
        (1, 32, 2),
        (2, 32, 5),
    ] {
        same(&format!("{channels}-{depth}-{level}"), &sound(channels, depth, 600));
    }
    // (With fractions: up to 1.)
    let own = sound(2, 32, 600).into_iter().map(|own| (own as f32 / (1u32 << 31) as f32).to_bits());
    same("2-real-2", &own.map(u32::cast_signed).collect::<Vec<i32>>());
}

#[test]
fn older_versions() {
    for version in [3930, 3950, 3970, 3980] {
        for (channels, depth, level) in [(1, 8, 1), (2, 16, 2), (2, 16, 4), (2, 24, 3)] {
            let name = format!("v{version}-{channels}-{depth}-{level}");
            same(&name, &sound(channels, depth, 600));
        }
    }
}

/// Of 24 bits there are two kinds, which nothing in a file tells apart, but that the sum is right.
#[test]
fn sums_that_do_not_fit() {
    for channels in [1, 2] {
        for level in [1, 4] {
            same(&format!("narrow-{channels}-{level}"), &loud(channels));
            same(&format!("between-{channels}-{level}"), &loud(channels));
        }
    }
}

/// Where the end is missing, that cannot tell it: what there is of the frame is still heard.
#[test]
fn a_frame_that_is_cut_off() {
    let (long, head, frame) = seed("between-long");
    let mut decoder = Decoder::new(&head).unwrap();
    let (all, is_damaged) = heard(&mut decoder, long, &frame);
    assert!(!is_damaged);
    let mut decoder = Decoder::new(&head).unwrap();
    let (own, is_damaged) = heard(&mut decoder, long, &frame[..frame.len() - 100]);
    assert!(is_damaged && own[..4096] == all[..4096], "{:?}", &own[..9]);
    assert!(own[4096..].iter().all(|own| *own == 0));
}

#[test]
fn frames_that_say_more() {
    let one = sound(1, 16, 600);
    same("twin", &one.iter().flat_map(|own| [*own, *own]).collect::<Vec<i32>>());
    same("silent-one", &[0; 600]);
    same("silent-two", &[0; 1200]);
}

/// Every bit of a frame, and every length.
#[test]
fn damage_is_told() {
    for name in ["2-16-2", "narrow-1-1", "v3950-2-16-2"] {
        let (long, head, mut frame) = seed(name);
        let mut decoder = Decoder::new(&head).unwrap();
        let right = heard(&mut decoder, long, &frame).0;
        // (The byte after the sum is of no use, and what comes after the last number that is read may be anything.)
        let mut unsaid = 0;
        for bit in 0..frame.len() * 8 {
            frame[bit / 8] ^= 1 << (bit % 8);
            let (own, is_damaged) = heard(&mut decoder.clone(), long, &frame);
            assert_eq!(own.len(), right.len());
            assert!(is_damaged || own.eq(&right), "{name} {bit}");
            unsaid += usize::from(!is_damaged);
            frame[bit / 8] ^= 1 << (bit % 8);
        }
        assert!(unsaid < 12 * 8, "{name}: {unsaid}");
        let mut told = 0;
        for end in 0..frame.len() {
            let (own, is_damaged) = heard(&mut decoder, long, &frame[..end]);
            assert!(is_damaged || own.eq(&right), "{name} {end}");
            told += usize::from(is_damaged);
        }
        assert!(told > frame.len() - 24, "{name}: {told}");
        assert_eq!(heard(&mut decoder, long, &frame), (right, false));
    }
}

#[test]
fn heads_that_are_not_read() {
    let (_, head, _) = seed("2-16-2");
    let decoder = Decoder::new(&head).unwrap();
    let own = decoder.info();
    assert_eq!((own.version, own.level, own.channels), (3990, 2000, 2));
    assert_eq!((own.rate, own.depth, own.is_real, own.long), (44_100, 16, false, 73_728));
    for end in 0..head.len() {
        assert_eq!(Decoder::new(&head[..end]).err(), Some(Error::Unknown));
    }
    let with = |at: usize, own: [u8; 2]| {
        let mut head = head.clone();
        head[at..at + 2].copy_from_slice(&own);
        Decoder::new(&head).err()
    };
    // Its version, its level, how long a frame is, bits, and channels.
    let (_, old, _) = seed("v3930-2-16-2");
    let old = [&old[..4], &3920u16.to_le_bytes(), &old[6..]].concat();
    assert_eq!(Decoder::new(&old).err(), Some(Error::Old));
    for (at, own) in [(52, 2001), (52, 6000), (58, 19), (68, 12), (70, 0), (70, 33)] {
        assert_eq!(with(at, u16::to_le_bytes(own)), Some(Error::Unknown), "{at} {own}");
    }
    assert_eq!(with(70, [32, 0]), None);
}

/// Whole files, with a tag at the end: one of three frames, that begin anywhere; and an old one, with all that its head may have.
#[test]
fn music_is_played_out_of_files() {
    for (name, count) in [("frames.ape", 3), ("old.ape", 1)] {
        let path = format!("{}/../../fuzz/seeds/film/{name}", env!("CARGO_MANIFEST_DIR"));
        let file = std::fs::read(path).unwrap();
        let mut reader = Reader::new(file.len() as u64, Limits::default());
        while let Some(own) = reader.wants() {
            reader.give(&file[own.start as usize..own.end as usize]).unwrap();
        }
        let film = reader.film();
        assert_eq!((film.container(), film.is_packed()), (Some(Container::Ape), true));
        let title = film.notes().iter().find(|own| own.key == Key::Title).unwrap();
        assert_eq!(title.value, Value::Text("Rauschen".to_owned()));
        let track = &film.tracks()[0];
        assert_eq!((track.codec, track.ends), (*b"MAC ", Some(600)));
        let said = track.sound.unwrap();
        assert_eq!((said.channels, said.rate, said.bits), (2, 44_100, 16));
        let mut decoder = Decoder::new(track.setup(*b"priv").unwrap()).unwrap();
        let mut all = Vec::new();
        for number in 0..film.count(0) {
            let own = film.sample(0, number).unwrap();
            let mut data = Vec::new();
            let bytes = &file[own.at as usize..][..own.size as usize];
            film.unpack(0, number, bytes, &mut data).unwrap();
            let long = (own.until.unwrap() - own.shown) as u32;
            decoder.begin(long);
            while let Some(own) = decoder.next(&data).unwrap() {
                assert_eq!((own.is_damaged, own.places), (false, &[Place::Left, Place::Right][..]));
                let Samples::Whole(own) = own.samples else { panic!("fractions") };
                all.extend_from_slice(own);
            }
        }
        assert_eq!(film.count(0), count, "{name}");
        assert!(all.eq(&sound(2, 16, 600)), "{name}");
    }
}
