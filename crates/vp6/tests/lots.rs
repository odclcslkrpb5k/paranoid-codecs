//! Films by lot against `FFmpeg`'s decoder, to the last bit.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "a test: made films, where a failure is a test failure"
)]

mod made;

use made::{Kind, film};
use paranoid_vp6::{Limits, Part, Picture, Run, Shape, split};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// A Flash film of such samples: format 4 is VP6, and 5 is VP6 with transparency.
fn flash(format: u8, samples: &[Vec<u8>], less: u8) -> Vec<u8> {
    let mut own = b"FLV\x01\x01\0\0\0\x09\0\0\0\0".to_vec();
    for (at, sample) in samples.iter().enumerate() {
        let size = u32::try_from(sample.len() + 2).unwrap();
        own.push(9);
        own.extend(&size.to_be_bytes()[1..]);
        let time = u32::try_from(at * 40).unwrap().to_be_bytes();
        own.extend([time[1], time[2], time[3], time[0], 0, 0, 0]);
        own.extend([if at == 0 { 0x10 } else { 0x20 } | format, less]);
        own.extend(sample);
        own.extend((size + 11).to_be_bytes());
    }
    own
}

/// What `FFmpeg` makes of it: all planes of all pictures.
fn theirs(film: &[u8], form: &str) -> Vec<u8> {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("vp6-{}-{number}.flv", std::process::id()));
    std::fs::write(&path, film).unwrap();
    let own = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(&path)
        .args(["-fps_mode", "passthrough", "-pix_fmt", form, "-f", "rawvideo", "-"])
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(own.status.success(), "{}", String::from_utf8_lossy(&own.stderr));
    own.stdout
}

fn pictures(samples: &[&[u8]], shape: Shape) -> Vec<Picture> {
    let mut run = Run::new(Limits::default(), shape);
    for sample in samples {
        assert!(run.push(sample).unwrap().sound);
    }
    let go = AtomicBool::new(false);
    (0..samples.len()).map(|at| run.picture(at, |at| samples[at], &go).unwrap().unwrap()).collect()
}

/// All kinds there are.
fn kinds() -> impl Iterator<Item = Kind> {
    [6u8, 7, 8].into_iter().flat_map(|version| {
        [(false, false), (false, true), (true, false)].into_iter().map(
            move |(is_simple, is_apart)| Kind {
                version,
                is_simple,
                is_apart,
                has_fields: false,
                squares: (5, 4),
                fine: 63,
                long: 16_000,
            },
        )
    })
}

fn same(own: &[Picture], theirs: &[u8], what: &str) {
    let mut rest = theirs;
    for (at, own) in own.iter().enumerate() {
        assert!(own.complete, "{what}: {at} is not whole");
        for (number, plane) in own.planes.iter().enumerate() {
            let (first, next) = rest.split_at(plane.samples.len());
            assert!(first == plane.samples, "{what}: picture {at}, plane {number}");
            rest = next;
        }
    }
    assert!(rest.is_empty(), "{what}");
}

#[test]
fn films_by_lot_are_as_ffmpeg_sees_them() {
    for (number, kind) in kinds().enumerate() {
        for seed in 0..4 {
            let samples = film(seed * 100 + u64::try_from(number).unwrap(), kind, 8, 6);
            let less = Part::Less { columns: 5, rows: 3 };
            let all: Vec<_> = samples.iter().map(Vec::as_slice).collect();
            let own = pictures(&all, Shape { part: less, ..Shape::default() });
            assert_eq!((own[0].width, own[0].height), (75, 61));
            same(&own, &theirs(&flash(4, &samples, 0x53), "yuv420p"), &format!("{kind:?} {seed}"));
        }
    }
}

/// How light they are: for colours, `FFmpeg` smooths two rows too high in squares of two fields.
#[test]
fn films_of_two_fields_are_as_ffmpeg_sees_them() {
    for (number, kind) in kinds().enumerate() {
        let kind = Kind { has_fields: true, ..kind };
        let samples = film(900 + u64::try_from(number).unwrap(), kind, 8, 6);
        let all: Vec<_> = samples.iter().map(Vec::as_slice).collect();
        let own = pictures(&all, Shape::default());
        let theirs = theirs(&flash(4, &samples, 0), "yuv420p");
        let long = own[0].planes[0].samples.len();
        for (at, (own, theirs)) in own.iter().zip(theirs.chunks(long / 2 * 3)).enumerate() {
            assert!(own.complete && own.planes[0].samples == theirs[..long], "{kind:?}: {at}");
        }
    }
}

#[test]
fn what_flash_says_before_a_frame() {
    let less = Part::Less { columns: 5, rows: 3 };
    assert_eq!(paranoid_vp6::flash(&[0x53, 1, 2]), Some((less, [1, 2].as_slice())));
    assert_eq!(paranoid_vp6::flash(&[]), None);
}

#[test]
fn transparency_is_a_film_of_its_own() {
    let kind = kinds().nth(4).unwrap();
    let samples: Vec<_> = film(1, kind, 4, 4)
        .iter()
        .zip(film(2, kind, 4, 4))
        .map(|(own, other)| {
            let size = u32::try_from(own.len()).unwrap().to_be_bytes();
            [&size[1..], own, &other].concat()
        })
        .collect();
    let (first, second): (Vec<_>, Vec<_>) = samples.iter().map(|own| split(own).unwrap()).unzip();
    let own = pictures(&first, Shape::default());
    let clear = pictures(&second, Shape::default());
    let mut wanted: Vec<u8> = Vec::new();
    for (own, clear) in own.iter().zip(clear) {
        own.planes.iter().chain([&clear.planes[0]]).for_each(|own| wanted.extend(&own.samples));
    }
    let theirs = theirs(&flash(5, &samples, 0), "yuva420p");
    assert!(wanted == theirs, "transparency is another");
    assert_eq!(split(&samples[0][..2]), None);
    assert_eq!(split(&samples[0][..samples[0].len() / 3]), None);
}

/// The lowest row first, and not all of it.
#[test]
fn films_in_avi_are_turned() {
    let kind = kinds().next().unwrap();
    let samples = film(5, kind, 3, 3);
    let all: Vec<_> = samples.iter().map(Vec::as_slice).collect();
    let whole = pictures(&all, Shape::default());
    let part = Part::Most { width: 70, height: 900 };
    let turned = pictures(&all, Shape { from_below: true, part });
    for (whole, turned) in whole.iter().zip(turned) {
        assert_eq!((turned.width, turned.height), (70, 64));
        for (whole, turned) in whole.planes.iter().zip(&turned.planes) {
            let rows = whole.samples.chunks(whole.width).rev().map(|own| &own[..turned.width]);
            assert!(rows.eq(turned.samples.chunks(turned.width)));
        }
    }
}
