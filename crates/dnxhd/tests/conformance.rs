//! What becomes of pictures that are damaged, cut short or too large. (What whole ones are is compared with others in `src/made.rs`.)
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made films and a program known to be good, where a failure is a test failure"
)]

use paranoid_dnxhd::{Decoder, Error, Limits, Picture};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn ffmpeg(before: &str, input: &[u8], after: &str) -> Vec<u8> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let at = |end| format!("{}/dx-{}-{own}.{end}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    let (from, to) = (at("in"), at("out"));
    std::fs::write(&from, input).unwrap();
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(before.replace("INPUT", &from).split_whitespace())
        .args(after.split_whitespace())
        .arg(&to)
        .output()
        .unwrap();
    let out = std::fs::read(&to).unwrap_or_default();
    let _gone = std::fs::remove_file(&from);
    let _gone = std::fs::remove_file(&to);
    assert!(ended.status.success(), "{after}: {}", String::from_utf8_lossy(&ended.stderr));
    out
}

/// A picture of this size, encoded so; of two that follow each other, if it has fields.
fn one(size: &str, rate: &str, how: &str) -> Vec<u8> {
    let source = format!("-f lavfi -i testsrc2=s={size}:r={rate},noise=alls=12:allf=t");
    let fields = if how.contains("ildct") { "-vf tinterlace=interleave_top" } else { "-vf null" };
    ffmpeg(&source, &[], &format!("{fields} -frames:v 1 -c:v dnxhd {how} -f rawvideo"))
}

fn picture(frame: &[u8]) -> Picture {
    Decoder::new(Limits::default()).picture(frame, &AtomicBool::new(false)).unwrap()
}

/// Where a row of macroblocks begins.
fn row(frame: &[u8], number: usize) -> usize {
    let head = u32::from_be_bytes(*frame.first_chunk().unwrap());
    let own = u32::from_be_bytes(*frame[0x170 + number * 4..].first_chunk().unwrap());
    usize::try_from(head + own).unwrap()
}

const HQ: &str = "-profile:v dnxhr_hq -pix_fmt yuv422p";

#[test]
fn what_is_damaged_says_so() {
    let frame = one("274x186", "25", HQ);
    let whole = picture(&frame);
    // A row that is not there is grey, and all others are as they were.
    let mut own = frame.clone();
    own[0x170 + 4 * 4..][..4].fill(0xFF);
    let own = picture(&own);
    assert!(!own.complete);
    for (own, whole) in own.planes.iter().zip(&whole.planes) {
        let lines = own.samples.chunks(own.width).zip(whole.samples.chunks(own.width));
        for (y, (own, whole)) in lines.enumerate() {
            if y / 16 == 4 {
                assert!(own.iter().all(|own| *own == 128), "{y}");
            } else {
                assert_eq!(own, whole, "{y}");
            }
        }
    }
    // One that ends too early is as it was up to there, and grey from there on.
    let (from, to) = (row(&frame, 2), row(&frame, 3));
    let mut own = frame.clone();
    own[from + (to - from) / 2..to].fill(0);
    let own = picture(&own);
    assert!(!own.complete);
    let line = |own: &Picture| own.planes[0].samples[274 * 40..274 * 41].to_vec();
    let (line, old) = (line(&own), line(&whole));
    assert_eq!(line[..64], old[..64]);
    assert!(line[258..].iter().all(|own| *own == 128));
    // The end is missing: what comes before is as it was.
    let own = picture(&frame[..row(&frame, 8)]);
    assert!(!own.complete);
    assert_eq!(own.planes[0].samples[..274 * 128], whole.planes[0].samples[..274 * 128]);
    // Only the last bytes of the last macroblock are missing, where nothing comes after it that could tell.
    let end = frame[..frame.len() - 4].iter().rposition(|own| *own > 0).unwrap();
    for less in [2, 8, 24] {
        assert!(!picture(&frame[..end - less]).complete, "{less}");
    }
    // Bytes changed by lot, wherever they are: never more than another picture, or none.
    let mut state = 1u64;
    for _ in 0..400 {
        let mut own = frame.clone();
        for _ in 0..3 {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let at = usize::try_from(state >> 33).unwrap() % row(&frame, 11);
            own[at] = state.to_be_bytes()[1];
        }
        let _own = Decoder::new(Limits::default()).picture(&own, &AtomicBool::new(false));
    }
}

/// Of two fields of which only the first is there, the lines of the other are grey; and in whichever order they come, each goes to its own lines.
#[test]
fn fields_go_where_they_belong() {
    let frame = one("1920x1080", "50", "-b:v 120M -pix_fmt yuv422p -flags +ildct");
    let whole = picture(&frame);
    let (first, second) = frame.split_at(frame.len() / 2);
    for (data, there) in [(first, 0), (second, 1)] {
        let own = picture(data);
        assert!(whole.complete && !own.complete);
        for (own, whole) in own.planes.iter().zip(&whole.planes) {
            let lines = own.samples.chunks(own.width).zip(whole.samples.chunks(own.width));
            for (y, (own, whole)) in lines.enumerate() {
                if y % 2 == there {
                    assert_eq!(own, whole);
                } else {
                    assert!(own.iter().all(|own| *own == 128));
                }
            }
        }
    }
    assert_eq!(picture(&[second, first].concat()), whole);
}

/// In the memory of any other picture, smaller or larger, a picture is as it is in new memory, damaged or not.
#[test]
fn what_was_in_its_memory_makes_no_difference() {
    let mut frames = vec![
        one("274x186", "25", HQ),
        one("256x120", "25", "-profile:v dnxhr_444 -pix_fmt yuv444p10le"),
        one("300x200", "25", "-profile:v dnxhr_hqx -pix_fmt yuv422p10le"),
    ];
    for at in [0, 2] {
        let mut broken = frames[at].clone();
        broken[0x170 + 3 * 4..][..4].fill(0xFF);
        frames.push(broken);
    }
    let go = AtomicBool::new(false);
    for before in &frames {
        for frame in &frames {
            let own = Decoder::new(Limits::default());
            let own = own.picture_in(frame, &go, Some(picture(before))).unwrap();
            assert_eq!(own, picture(frame));
        }
    }
}

#[test]
fn limits_hold() {
    let frame = one("274x186", "25", HQ);
    let go = AtomicBool::new(false);
    let of = |limits| Decoder::new(limits).picture(&frame, &go).err();
    let plain = Limits::default();
    let large = Some(Error::TooLarge { width: 274, height: 186 });
    assert_eq!(of(Limits { max_side: 273, ..plain }), large);
    assert_eq!(of(Limits { max_pixels: 274 * 186 - 1, ..plain }), large);
    assert_eq!(of(Limits { max_side: 274, max_pixels: 274 * 186, ..plain }), None);
    assert_eq!(of(Limits { max_work: 1000, ..plain }), Some(Error::WorkLimit));
    let own = Decoder::new(plain).picture(&frame, &AtomicBool::new(true));
    assert_eq!(own, Err(Error::Stopped));
    assert_eq!(Decoder::new(plain).picture(&frame[..300], &go), Err(Error::Truncated));
}
