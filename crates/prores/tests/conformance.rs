//! Films as `FFmpeg` encodes them, of every kind of `ProRes`, compared with what it reads itself. The standard lets a transform be a little off, and
//! `FFmpeg`'s is another than ours: so samples may differ by one here and there, or by two of 12 bits, and not to one side.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made films and a program known to be good, where a failure is a test failure"
)]

use paranoid_prores::{Decoder, Error, Limits, Picture};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn ffmpeg(before: &str, input: &[u8], after: &str) -> Vec<u8> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let at = |end| format!("{}/pr-{}-{own}.{end}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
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

/// The frames of a file: each has its size, and then `icpf`.
fn frames(file: &[u8]) -> Vec<Vec<u8>> {
    let mut all = Vec::new();
    let mut at = 0;
    while let Some(next) = file[at..].windows(4).position(|own| own == b"icpf") {
        let start = at + next - 4;
        let size = u32::from_be_bytes(*file[start..].first_chunk().unwrap());
        at = start + usize::try_from(size).unwrap();
        all.push(file[start..at].to_vec());
    }
    all
}

const SOURCE: &str = "-f lavfi -i testsrc2=s=200x120:r=25:d=0.2,noise=alls=20:allf=t,format=yuva444p10le,crop=SIZE,geq=lum='lum(X,Y)':cb='cb(X,Y)':cr='cr(X,Y)':a='mod(X*7+Y*Y,1024)*lt(X,90)+1023*gte(X,120)'";

fn picture(frame: &[u8]) -> Picture {
    Decoder::new(Limits::default()).picture(frame, &AtomicBool::new(false)).unwrap()
}

/// How far samples are from others at the most, and on average, in thousandths.
fn apart(own: &[u16], theirs: &[u8], depth: u32) -> (i32, i64) {
    // (The standard leaves open whether the very first and last are used: we do, and it does not.)
    const ENDS: u16 = 4;
    let (mut most, mut sum) = (0, 0i64);
    for (own, theirs) in own.iter().zip(theirs.as_chunks::<2>().0) {
        let own = (*own).clamp(ENDS, (1 << depth) - 1 - ENDS);
        let off = i32::from(own) - i32::from(u16::from_le_bytes(*theirs));
        most = most.max(off.abs());
        sum += i64::from(off);
    }
    (most, sum * 1000 / i64::try_from(own.len()).unwrap())
}

fn check(size: &str, how: &str, format: &str) {
    let source = SOURCE.replace("SIZE", size);
    let film = ffmpeg(&source, &[], &format!("-c:v prores_ks {how} -f mov"));
    let theirs = ffmpeg("-i INPUT", &film, &format!("-pix_fmt {format} -f rawvideo"));
    let frames = frames(&film);
    assert_eq!(frames.len(), 5);
    let mut rest = &theirs[..];
    for frame in &frames {
        let own = picture(frame);
        assert!(own.complete, "{how}");
        let most = if own.info.is_full { 2 } else { 1 };
        for (number, plane) in own.planes.iter().enumerate() {
            let (wanted, more) = rest.split_at(plane.samples.len() * 2);
            rest = more;
            let (far, mean) = apart(&plane.samples, wanted, own.info.depth);
            assert!(
                far <= most && (mean.abs() < 90 || plane.samples.len() < 2000),
                "{size} {how}: {number}: {far} {mean}"
            );
        }
        if format.contains('a') {
            let alpha = own.alpha.as_ref().unwrap();
            let (wanted, more) = rest.split_at(alpha.samples.len() * 2);
            rest = more;
            // (Ours is as it is stored, and theirs of 12 bits.)
            for (own_sample, theirs) in alpha.samples.iter().zip(wanted.as_chunks::<2>().0) {
                let theirs = u16::from_le_bytes(*theirs);
                let down = if own.info.alpha_depth == Some(16) { 4 } else { 0 };
                let ours =
                    if down > 0 { own_sample >> down } else { own_sample << 4 | own_sample >> 4 };
                assert_eq!(ours, theirs, "{how}");
            }
        }
    }
    assert_eq!(rest.len(), 0);
}

#[test]
fn of_ten_bits() {
    for kind in 0..4 {
        for size in ["200:120", "178:100", "34:18", "16:120"] {
            check(size, &format!("-profile:v {kind} -pix_fmt yuv422p10le"), "yuv422p10le");
        }
    }
}

#[test]
fn of_twelve_bits() {
    for kind in 4..6 {
        check("178:100", &format!("-profile:v {kind} -pix_fmt yuv444p10le"), "yuv444p12le");
        for bits in [8, 16] {
            let how = format!("-profile:v {kind} -pix_fmt yuva444p10le -alpha_bits {bits}");
            check("178:100", &how, "yuva444p12le");
        }
    }
}

#[test]
fn of_fields() {
    for size in ["200:120", "178:98", "50:36"] {
        for how in ["-flags +ildct -top 1", "-flags +ildct -top 0"] {
            check(size, &format!("-pix_fmt yuv422p10le {how}"), "yuv422p10le");
            check(size, &format!("-profile:v 4 -pix_fmt yuv444p10le {how}"), "yuv444p12le");
        }
    }
}

#[test]
fn of_slices_of_every_size() {
    for wide in [1, 2, 4, 8] {
        check("200:120", &format!("-pix_fmt yuv422p10le -mbs_per_slice {wide}"), "yuv422p10le");
    }
}

fn one(how: &str) -> Vec<u8> {
    let source = SOURCE.replace("SIZE", "178:100");
    let film = ffmpeg(&source, &[], &format!("-frames:v 1 -c:v prores_ks {how} -f mov"));
    frames(&film).remove(0)
}

#[test]
fn what_is_damaged_says_so() {
    let frame = one("-pix_fmt yuv422p10le");
    let whole = picture(&frame);
    let info = Decoder::new(Limits::default()).info(&frame[..200]).unwrap();
    assert_eq!((info.width, info.height, info.depth, info.is_full), (178, 100, 10, false));
    assert_eq!((info.is_progressive, info.alpha_depth), (true, None));
    // The last of it is missing: what comes before is as it was.
    let own = picture(&frame[..frame.len() * 3 / 4]);
    assert!(!own.complete);
    assert_eq!(own.planes[0].samples[..178 * 48], whole.planes[0].samples[..178 * 48]);
    assert_ne!(own, whole);
    // The last slice makes no sense within: it says so, and all rows before it are as they were.
    let mut own = frame.clone();
    let from = own.len() - 40;
    own[from..].fill(0);
    let own = picture(&own);
    assert!(!own.complete);
    assert_eq!(own.planes[0].samples[..178 * 96], whole.planes[0].samples[..178 * 96]);
    // Bytes changed by lot, wherever they are: never more than another picture, or none.
    let mut state = 1u64;
    for _ in 0..400 {
        let mut own = frame.clone();
        for _ in 0..3 {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let at = usize::try_from(state >> 33).unwrap() % own.len();
            own[at] = state.to_be_bytes()[1];
        }
        let _own = Decoder::new(Limits::default()).picture(&own, &AtomicBool::new(false));
    }
}

/// Where a slice begins in a frame of whole pictures without tables of its own, and how long it is.
fn slice(frame: &[u8], number: usize) -> std::ops::Range<usize> {
    let head = 8 + usize::from(u16::from_be_bytes([frame[8], frame[9]]));
    let count = usize::from(u16::from_be_bytes([frame[head + 5], frame[head + 6]]));
    let sizes = head + usize::from(frame[head] >> 3);
    let long = |own: usize| {
        usize::from(u16::from_be_bytes([frame[sizes + own * 2], frame[sizes + own * 2 + 1]]))
    };
    let start = sizes + count * 2 + (0..number).map(long).sum::<usize>();
    start..start + long(number)
}

/// A slice whose head makes no sense is grey and all may be seen through nothing of it; all others are as they were.
#[test]
fn a_slice_that_is_not_there_is_grey() {
    let frame = one("-profile:v 4 -pix_fmt yuva444p10le -alpha_bits 8 -mbs_per_slice 8");
    let whole = picture(&frame);
    // (Of 178 samples 12 macroblocks: a slice of 8, and one of 4. The fourth is the second of the second row.)
    let mut broken = frame.clone();
    let at = slice(&frame, 3);
    broken[at.start + 2..at.start + 4].fill(0xFF);
    let own = picture(&broken);
    assert!(!own.complete);
    let all = own.planes.iter().chain(&own.alpha).zip(whole.planes.iter().chain(&whole.alpha));
    for ((own, whole), nothing) in all.zip([2048, 2048, 2048, 255]) {
        for (y, (own, whole)) in own.samples.chunks(178).zip(whole.samples.chunks(178)).enumerate()
        {
            let is_there = |x: usize| x < 128 || !(16..32).contains(&y);
            for (x, (own, whole)) in own.iter().zip(whole).enumerate() {
                assert_eq!(*own, if is_there(x) { *whole } else { nothing }, "{x} {y}");
            }
        }
    }
    // And where only the end of its alpha is missing, that much is opaque.
    let mut broken = frame.clone();
    broken[at.end - 2..at.end].fill(0xFF);
    let own = picture(&broken);
    let alpha = &own.alpha.unwrap().samples;
    assert!(alpha.iter().all(|own| *own < 256));
    assert_eq!(own.planes, whole.planes);
}

/// Of a frame of two fields that ends after the first, the lines of the other are grey, and those of the first as they were.
#[test]
fn a_field_that_is_not_there_is_grey() {
    for (how, first) in [("-top 1", 0), ("-top 0", 1)] {
        let frame = one(&format!("-pix_fmt yuv422p10le -flags +ildct {how}"));
        let whole = picture(&frame);
        let head = 8 + usize::from(u16::from_be_bytes([frame[8], frame[9]]));
        let long = u32::from_be_bytes(*frame[head + 1..].first_chunk().unwrap());
        let own = picture(&frame[..head + usize::try_from(long).unwrap()]);
        assert!(whole.complete && !own.complete);
        for (own, whole) in own.planes.iter().zip(&whole.planes) {
            let lines = own.samples.chunks(own.width).zip(whole.samples.chunks(own.width));
            for (y, (own, whole)) in lines.enumerate() {
                assert!(if y % 2 == first {
                    own == whole
                } else {
                    own.iter().all(|own| *own == 512)
                });
            }
        }
    }
}

/// In the memory of any other picture, smaller, larger, with alpha or without, a picture is as it is in new memory, damaged or not.
#[test]
fn what_was_in_its_memory_makes_no_difference() {
    let small = ffmpeg(&SOURCE.replace("SIZE", "50:36"), &[], "-frames:v 1 -c:v prores_ks -f mov");
    let fields = one("-pix_fmt yuv422p10le -flags +ildct");
    let frames = [
        one("-pix_fmt yuv422p10le"),
        one("-profile:v 4 -pix_fmt yuva444p10le -alpha_bits 16"),
        fields[..fields.len() / 2].to_vec(),
        frames(&small).remove(0),
        fields,
        one("-profile:v 4 -pix_fmt yuva444p10le -alpha_bits 8"),
    ];
    let mut frames = frames.to_vec();
    for at in [0, 5] {
        let mut broken = frames[at].clone();
        let from = slice(&broken, 3).start;
        broken[from + 2..from + 4].fill(0xFF);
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
    let frame = one("-pix_fmt yuv422p10le");
    let go = AtomicBool::new(false);
    let of = |limits| Decoder::new(limits).picture(&frame, &go).err();
    let plain = Limits::default();
    let large = Some(Error::TooLarge { width: 178, height: 100 });
    assert_eq!(of(Limits { max_side: 177, ..plain }), large);
    assert_eq!(of(Limits { max_pixels: 178 * 100 - 1, ..plain }), large);
    assert_eq!(of(Limits { max_side: 178, max_pixels: 178 * 100, ..plain }), None);
    assert_eq!(of(Limits { max_work: 1000, ..plain }), Some(Error::WorkLimit));
    let own = Decoder::new(plain).picture(&frame, &AtomicBool::new(true));
    assert_eq!(own, Err(Error::Stopped));
    assert_eq!(Decoder::new(plain).picture(&frame[..30], &go), Err(Error::Truncated));
}
