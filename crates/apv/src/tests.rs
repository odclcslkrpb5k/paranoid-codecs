//! Frames by lot, against `FFmpeg`, and what is damaged or beside the picture.

use crate::made::{How, Lot, frame, sample};
use crate::{Decoder, Error, Kind, Limits, Picture, Room, What, units};
use std::process::Command;
use std::sync::atomic::AtomicBool;

const PLAIN: How = How {
    size: (70, 50),
    kind: 2,
    depth: 10,
    tile: (16, 8),
    has_matrix: false,
    is_told_twice: false,
    tail: 0,
    waves: (6, 30),
};

fn picture(sample: &[u8]) -> Result<Picture, Error> {
    Decoder::new(Limits::default()).picture(sample, &AtomicBool::new(false))
}

/// All samples, a plane after the other.
fn bytes(own: &Picture) -> Vec<u8> {
    own.planes.iter().flat_map(|own| &own.samples).flat_map(|own| own.to_le_bytes()).collect()
}

/// What `FFmpeg` makes of it. (Its green, blue and red come in this order already.)
fn by_another(name: &str, sample: &[u8]) -> Vec<u8> {
    let at = std::env::temp_dir().join(format!("apv-{}-{name}.apv", std::process::id()));
    std::fs::write(&at, sample).unwrap();
    let own = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-f", "apv", "-i"])
        .arg(&at)
        .args(["-f", "rawvideo", "-"])
        .output()
        .unwrap();
    std::fs::remove_file(&at).unwrap();
    assert!(own.status.success(), "{name}: {}", String::from_utf8_lossy(&own.stderr));
    own.stdout
}

#[test]
fn every_kind_is_as_ffmpeg_has_it() {
    let mut lot = Lot(1);
    let all = [
        PLAIN,
        How { size: (1, 1), kind: 0, ..PLAIN },
        How { size: (640, 272), kind: 0, waves: (20, 9), ..PLAIN },
        How { size: (514, 264), depth: 12, has_matrix: true, ..PLAIN },
        How { size: (530, 150), kind: 3, is_told_twice: true, waves: (0, 90), ..PLAIN },
        How { size: (272, 130), kind: 3, depth: 12, waves: (1, 300), ..PLAIN },
        How { size: (257, 129), kind: 4, has_matrix: true, waves: (31, 4), ..PLAIN },
        How { size: (300, 200), kind: 4, depth: 12, tile: (19, 9), ..PLAIN },
    ];
    for (number, how) in all.into_iter().enumerate() {
        let data = sample(&[(1, 1, &frame(&mut lot, how))]);
        let own = picture(&data).unwrap();
        assert!(own.complete, "{how:?}");
        assert_eq!((own.info.colour.matrix, own.info.colour.is_full), (9, true));
        let want = by_another(&number.to_string(), &data);
        assert_eq!(bytes(&own).len(), want.len(), "{how:?}");
        assert!(bytes(&own) == want, "{how:?}");
    }
}

/// Bytes after a tile's last plane mean nothing. (`FFmpeg` 8.0.1 refuses them, which the standard allows.)
#[test]
fn what_is_after_a_tile_is_passed_over() {
    let of = |tail| {
        let own = frame(&mut Lot(9), How { size: (600, 300), tail, ..PLAIN });
        picture(&sample(&[(1, 1, &own)])).unwrap()
    };
    assert!(of(5).complete);
    assert_eq!(of(5), of(0));
}

/// Whatever the bits look like that are not there: a block that lacks one is none.
#[test]
fn a_cut_tile_says_so_wherever_it_is_cut() {
    let mut lot = Lot(9);
    let data = sample(&[(1, 1, &frame(&mut lot, How { size: (64, 32), ..PLAIN }))]);
    assert!(picture(&data).unwrap().complete);
    for less in 1..200 {
        assert!(!picture(&data[..data.len() - less]).unwrap().complete, "{less}");
    }
}

/// Of damaged samples as much is there as can be, and the rest is grey, whatever was in the memory before.
#[test]
fn what_is_damaged_says_so() {
    let mut lot = Lot(2);
    let how = How { size: (300, 260), tile: (16, 8), ..PLAIN };
    let data = sample(&[(1, 1, &frame(&mut lot, how))]);
    let whole = picture(&data).unwrap();
    let go = AtomicBool::new(false);
    let decoder = Decoder::new(Limits::default());
    for turn in 1..60 {
        let mut bad = data.clone();
        if turn % 2 == 0 {
            bad.truncate(data.len() * turn / 60);
        } else {
            let at =
                120 + usize::try_from(lot.below(u32::try_from(data.len() - 120).unwrap())).unwrap();
            bad[at] ^= 0x55;
        }
        let Ok(own) = picture(&bad) else {
            assert!(turn < 4);
            continue;
        };
        let mut room = Room::default();
        room.take(whole.clone());
        assert_eq!(decoder.picture_in(&bad, &go, &mut room).unwrap(), own);
        if turn % 2 == 0 {
            assert!(!own.complete && own.planes[2].samples.last() == Some(&512), "{turn}");
            assert!(turn < 10 || own.planes[0].samples[..256] == whole.planes[0].samples[..256]);
        }
    }
    assert_eq!(decoder.picture(&data, &AtomicBool::new(true)), Err(Error::Stopped));
    // (A tile that says to be another is none.)
    let mut bad = data;
    let at = bad.windows(4).position(|own| own == [0, 20, 0, 1]).unwrap();
    bad[at + 3] = 2;
    let own = picture(&bad).unwrap();
    assert!(!own.complete && own.planes[0].samples[256..300].iter().all(|own| *own == 512));
}

/// Units other than the picture are found, and so are notes.
#[test]
fn what_else_is_in_a_sample() {
    let mut lot = Lot(3);
    let light = frame(&mut lot, PLAIN);
    let alpha = frame(&mut lot, How { kind: 0, ..PLAIN });
    let long = vec![7; 300];
    let mut notes = vec![6, 4, 1, 2, 3, 4, 255, 9, 255, 45];
    notes.extend(&long);
    let mut more = u32::try_from(notes.len()).unwrap().to_be_bytes().to_vec();
    more.extend(notes);
    more.extend([0xFF; 3]);
    let data = sample(&[(66, 1, &more), (27, 1, &alpha), (1, 1, &light), (200, 0, &[])]);
    // (With its length before it and without, it is the same.)
    for data in [&data[..], &data[4..]] {
        let all: Vec<_> = units(data).unwrap().collect();
        let what = [What::Notes, What::Alpha, What::Primary, What::Other(200)];
        assert_eq!(all.iter().map(|own| own.what).collect::<Vec<_>>(), what);
        assert_eq!(all[0].notes().collect::<Vec<_>>(), [(6, &[1, 2, 3, 4][..]), (264, &long)]);
        assert_eq!(all[1].notes().count(), 0);
        let decoder = Decoder::new(Limits::default());
        let go = AtomicBool::new(false);
        let own = decoder.frame(&all[1], &go, &mut Room::default()).unwrap();
        assert!(own.info.kind == Kind::Grey && own.complete);
        assert_eq!(picture(data).unwrap().info.kind, Kind::Half);
        assert_eq!(decoder.frame(&all[0], &go, &mut Room::default()), Err(Error::NoPicture));
    }
    assert_eq!(picture(&sample(&[(27, 1, &alpha)])), Err(Error::NoPicture));
    assert_eq!(picture(b"aPv2aPv2aPv2"), Err(Error::Corrupt("no signature")));
}

/// Of a picture with more planes nothing is left in the next one that has its memory.
#[test]
fn memory_used_again_has_nothing_of_before() {
    let mut lot = Lot(6);
    let mut room = Room::default();
    for kind in [4, 0, 2, 3, 0] {
        let data = sample(&[(1, 1, &frame(&mut lot, How { kind, ..PLAIN }))]);
        let (decoder, go) = (Decoder::new(Limits::default()), AtomicBool::new(false));
        let own = decoder.picture_in(&data, &go, &mut room).unwrap();
        assert_eq!(own, picture(&data).unwrap());
        room.take(own);
    }
}

#[test]
fn limits_are_kept() {
    let data = sample(&[(1, 1, &frame(&mut Lot(4), PLAIN))]);
    let of = |limits: Limits| {
        Decoder::new(limits).picture(&data, &AtomicBool::new(false)).map(|own| own.complete)
    };
    let all = Limits::default();
    let units = Decoder::new(all).work(&data).unwrap();
    assert_eq!(of(Limits { max_side: 70, max_pixels: 3500, max_work: units }), Ok(true));
    assert_eq!(of(Limits { max_work: units - 1, ..all }), Err(Error::WorkLimit));
    let large = Err(Error::TooLarge { width: 70, height: 50 });
    assert_eq!(of(Limits { max_side: 69, ..all }), large);
    assert_eq!(of(Limits { max_pixels: 3499, ..all }), large);
}

#[cfg(feature = "threads")]
#[test]
fn threads_change_nothing() {
    let mut lot = Lot(5);
    for (kind, tile) in [(0, (16, 8)), (2, (16, 8)), (4, (40, 40))] {
        let how = How { size: (600, 400), kind, tile, ..PLAIN };
        let data = sample(&[(1, 1, &frame(&mut lot, how))]);
        for data in [&data[..], &data[..data.len() / 2]] {
            let whole = picture(data).unwrap();
            for threads in [2, 3, 7, 64] {
                let decoder = Decoder::new(Limits::default())
                    .on_threads(std::num::NonZeroUsize::new(threads).unwrap());
                assert_eq!(decoder.picture(data, &AtomicBool::new(false)).unwrap(), whole);
            }
        }
    }
}
