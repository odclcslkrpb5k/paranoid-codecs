//! Films drawn by lot, each picture compared to the last bit with what `FFmpeg` reads.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made films and a program known to be good, where a failure is a test failure"
)]

mod made;

use made::{Asked, FOURTH, THIRD, avi, film};
use paranoid_realvideo::{Limits, Run};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// The pictures of a film as `FFmpeg` reads them, one after the other, and what it says besides. Without the machine's special instructions: with them
/// `FFmpeg` 8.0.1 loses the highest bits of large numbers.
fn theirs(asked: Asked, input: &[u8]) -> (Vec<u8>, String) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let at = |end| format!("{}/rv-{}-{own}.{end}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    let (from, to) = (at("avi"), at("yuv"));
    std::fs::write(&from, input).unwrap();
    let name = if asked.is_fourth { "rv40" } else { "rv30" };
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "info", "-nostdin", "-y", "-cpuflags", "0"])
        .args(["-threads", "1", "-f", "avi", "-c:v", name, "-i", &from, "-noautoscale"])
        .args(["-fps_mode", "passthrough", "-pix_fmt", "yuv420p", "-f", "rawvideo", &to])
        .output()
        .unwrap();
    let out = std::fs::read(&to).unwrap_or_default();
    let _gone = std::fs::remove_file(&from);
    let _gone = std::fs::remove_file(&to);
    let words = String::from_utf8_lossy(&ended.stderr).into_owned();
    assert!(ended.status.success(), "{words}");
    (out, words)
}

/// Whether a film could be compared, and then that it is the same. (`FFmpeg` 8.0.1 refuses a run of unchanged macroblocks as long as the picture, though films
/// have them, and says that it makes something up.)
fn same(asked: Asked) -> bool {
    let (setup, samples) = film(asked);
    let (theirs, words) = theirs(asked, &avi(asked, &setup, &samples));
    if words.contains("concealing") {
        return false;
    }
    let mut run = Run::new(Limits::default(), &setup).unwrap();
    for own in &samples {
        assert!(run.push(own).unwrap().sound, "{asked:?}");
    }
    let mut all = vec![None; samples.len()];
    for number in 0..samples.len() {
        let own = run.picture(number, |own| &samples[own], &AtomicBool::new(false)).unwrap();
        all[run.place(number).unwrap_or(samples.len() - 1)] = own;
    }
    let mut rest = &theirs[..];
    let all: Vec<_> = all.into_iter().flatten().collect();
    for (number, own) in all.iter().enumerate() {
        // (It does not give the last picture before the size changes.)
        if all.get(number + 1).is_some_and(|next| next.info.width != own.info.width) {
            continue;
        }
        assert!(own.complete, "{asked:?}: {number}");
        let own: Vec<u8> = own.planes.iter().flat_map(|own| own.samples.clone()).collect();
        let theirs = rest.split_off(..own.len()).unwrap();
        let off = own.iter().zip(theirs).position(|(one, two)| one != two);
        assert_eq!(off, None, "{asked:?}: picture {number}");
    }
    assert!(rest.is_empty(), "{asked:?}");
    true
}

/// Films of several sizes and pieces, of which `FFmpeg` can read most.
fn all(plain: Asked, seeds: std::ops::Range<u64>, least: usize) {
    let count = seeds.filter(|seed| {
        let size = [(64, 48), (96, 64), (40, 100), (16, 80)][usize::try_from(seed % 4).unwrap()];
        let kinds = if seed % 3 == 0 { "IPPIPPPP" } else { plain.kinds };
        let most = if seed % 5 == 0 { 2 } else { 24 };
        same(Asked { seed: *seed, size, kinds, most, ..plain })
    });
    let count = count.count();
    assert!(count >= least, "only {count}");
}

#[test]
fn of_real_video_3() {
    all(THIRD, 0..16, 16);
}

#[test]
fn more_of_real_video_3() {
    all(THIRD, 16..32, 16);
}

#[test]
fn of_real_video_4() {
    all(FOURTH, 0..20, 12);
}

#[test]
fn more_of_real_video_4() {
    all(FOURTH, 20..40, 12);
}

/// Pictures of two sizes in one film.
#[test]
fn that_change_their_size() {
    for plain in [THIRD, FOURTH] {
        let of = |seed| Asked { seed, kinds: "IPBPIPBBP", other: Some((32, 64)), ..plain };
        assert!((1..6).filter(|seed| same(of(*seed))).count() > 2);
    }
}
