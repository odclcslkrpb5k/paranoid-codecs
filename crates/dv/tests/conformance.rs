//! Films as `FFmpeg` encodes them, of every size and kind, compared with what it reads itself. Its transform is another than ours, and it rounds elsewhere:
//! so samples may differ a little, and not to one side.
#![expect(
    clippy::unwrap_used,
    clippy::disallowed_methods,
    reason = "a test: made films and a program known to be good, where a failure is a test failure"
)]

use paranoid_dv::{Error, Moment, Sampling, TimeCode, info, picture, sound};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

fn ffmpeg(before: &str, input: &[u8], after: &str) -> Vec<u8> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let at = |end| format!("{}/dv-{}-{own}.{end}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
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

const SOUND: &str = "-f lavfi -i aevalsrc=exprs='0.6*sin(2*PI*440*t)+0.3*random(0)|0.5*sin(2*PI*700*t)-0.2*random(1)':s=48000";

/// A film with much and with little in it, so that blocks go on in the room of others.
fn film(high: usize, rate: &str, format: &str, noise: u32, more: &str) -> Vec<u8> {
    made(high, rate, format, noise, &format!("-c:v dvvideo {more} -f dv"))
}

fn made(high: usize, rate: &str, format: &str, noise: u32, more: &str) -> Vec<u8> {
    let source = format!(
        "-f lavfi -i testsrc2=s=720x{high}:r={rate},noise=alls={noise}:allf=t:enable='lt(mod(t*100\\,3)\\,2)' {SOUND}"
    );
    ffmpeg(&source, &[], &format!("-frames:v 4 -t 0.16 -pix_fmt {format} {more}"))
}

fn check(high: usize, rate: &str, (format, sampling): (&str, Sampling), noise: u32, more: &str) {
    let film = film(high, rate, format, noise, more);
    let theirs = ffmpeg("-f dv -i INPUT", &film, "-an -f rawvideo");
    let own = info(&film).unwrap();
    assert_eq!((own.height, own.sampling), (high, sampling));
    assert!(!own.top_first && !own.is_progressive);
    let mut rest = &theirs[..];
    let mut count = 0;
    for frame in film.chunks_exact(own.size) {
        let own = picture(frame).unwrap();
        assert!(own.complete);
        for (number, plane) in own.planes.iter().enumerate() {
            let (wanted, more) = rest.split_at(plane.samples.len());
            rest = more;
            let (mut most, mut sum, mut far) = (0, 0i64, 0usize);
            for (own, theirs) in plane.samples.iter().zip(wanted) {
                let off = i32::from(*own) - i32::from(*theirs);
                most = most.max(off.abs());
                far += usize::from(off.abs() > 1);
                sum += i64::from(off);
            }
            let mean = sum * 1000 / i64::try_from(plane.samples.len()).unwrap();
            assert!(
                most <= 3 && far * 50 < plane.samples.len() && mean.abs() < 250,
                "{format} {high} {noise}: {number}: {most} {far} {mean}"
            );
        }
        count += 1;
    }
    assert!(rest.is_empty() && count >= 3, "{count}");
}

#[test]
fn of_every_kind() {
    let of = [
        (480, "30000/1001", ("yuv411p", Sampling::Four11)),
        (576, "25", ("yuv420p", Sampling::Four20)),
        (576, "25", ("yuv411p", Sampling::Four11)),
        (480, "30000/1001", ("yuv422p", Sampling::Four22)),
        (576, "25", ("yuv422p", Sampling::Four22)),
    ];
    for (high, rate, format) in of {
        for noise in [0, 12, 80] {
            check(high, rate, format, noise, "");
        }
        check(high, rate, format, 30, "-flags +ildct");
    }
}

#[test]
fn sound_is_the_same() {
    for (high, rate, format) in
        [(480, "30000/1001", "yuv411p"), (576, "25", "yuv420p"), (576, "25", "yuv422p")]
    {
        let film = film(high, rate, format, 0, "");
        let theirs = ffmpeg("-f dv -i INPUT", &film, "-vn -f s16le");
        let mut own = Vec::new();
        for frame in film.chunks_exact(info(&film).unwrap().size) {
            let sound = sound(frame).unwrap().unwrap();
            assert_eq!((sound.rate, sound.channels, sound.is_emphasized), (48000, 2, false));
            assert!(sound.complete);
            own.extend(sound.samples.iter().flat_map(|own| own.to_le_bytes()));
        }
        assert!(own.len() > 10_000);
        assert!(own == theirs, "{high}: {} {}", own.len(), theirs.len());
    }
}

/// Tapes for the home say in another place than others that high tones are louder, and what is in the other place is not that. (The bits are as in `libdv`,
/// which has them from IEC 61834.)
#[test]
fn louder_high_tones_are_told() {
    let home = film(576, "25", "yuv420p", 0, "");
    let studio = film(480, "30000/1001", "yuv411p", 0, "");
    assert_eq!((home[4] & 7, studio[4] & 7), (0, 1));
    // The two bits of the source, those of its control, and whether tapes for the home and others are.
    let of = [
        (0b10, 0b11, (false, false)),
        (0b01, 0b11, (true, false)),
        (0b11, 0b01, (false, true)),
        (0b01, 0b00, (true, false)),
        (0b00, 0b00, (false, false)),
    ];
    for (source, control, (at_home, elsewhere)) in of {
        for (film, wanted) in [(&home, at_home), (&studio, elsewhere)] {
            let mut film = film.clone();
            for block in film.as_chunks_mut::<80>().0.iter_mut().filter(|own| own[0] >> 5 == 3) {
                match block[3] {
                    0x50 => block[7] = block[7] & 0x3F | source << 6,
                    0x51 => block[4] = block[4] & 0xFC | control,
                    _ => {}
                }
            }
            let own = sound(&film).unwrap().unwrap().is_emphasized;
            assert_eq!(own, wanted, "{source:b} {control:b}");
        }
    }
}

/// Four channels of 12 bits, of which `FFmpeg` writes none: so a film's sound is said to be that, whatever its bytes are.
#[test]
fn sound_of_twelve_bits() {
    for (high, rate, format) in [(480, "30000/1001", "yuv411p"), (576, "25", "yuv420p")] {
        let mut film = film(high, rate, format, 0, "");
        for block in film.as_chunks_mut::<80>().0 {
            if block[0] >> 5 == 3 && block[3] == 0x50 {
                // The least number of samples, 32 kHz, and 12 bits.
                block[4] &= 0xC0;
                block[7] = block[7] & 0xC0 | 0b01_0001;
            }
        }
        let theirs = ffmpeg(
            "-f dv -i INPUT",
            &film,
            "-filter_complex [0:a:0][0:a:1]amerge=inputs=2 -f s16le",
        );
        let mut own = Vec::new();
        for frame in film.chunks_exact(info(&film).unwrap().size) {
            let sound = sound(frame).unwrap().unwrap();
            assert_eq!((sound.rate, sound.channels), (32000, 4));
            own.extend(sound.samples.iter().flat_map(|own| own.to_le_bytes()));
        }
        assert_eq!(own.len(), theirs.len());
        assert!(own == theirs, "{high}");
    }
}

#[test]
fn what_is_damaged_is_said() {
    let film = film(576, "25", "yuv420p", 30, "");
    let size = info(&film).unwrap().size;
    assert_eq!(info(&film[..480]).unwrap().size, size);
    assert_eq!(info(&film[..479]), Err(Error::Truncated));
    assert_eq!(picture(&film[..size - 1]), Err(Error::Truncated));
    assert_eq!(info(&film[80..]), Err(Error::Corrupt("not the first block of a frame")));
    let whole = picture(&film).unwrap();
    assert!(whole.complete);
    // A block that says that it is damaged.
    let mut own = film[..size].to_vec();
    own[80 * 7 + 3] |= 0xF0;
    assert!(!picture(&own).unwrap().complete);
    // Bytes changed by lot.
    let mut state = 1u64;
    for _ in 0..60 {
        let mut own = film[..size].to_vec();
        for _ in 0..200 {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let at = usize::try_from(state >> 33).unwrap() % (size - 480) + 480;
            own[at] = state.to_be_bytes()[1];
        }
        let _own = picture(&own).unwrap();
        let _own = sound(&own);
    }
}

/// Of strong noise the two differ by a fifth of a step on average in colour. Neither is nearer to what was filmed.
#[test]
fn as_near_to_the_source() {
    let film = film(480, "30000/1001", "yuv411p", 80, "");
    let theirs = ffmpeg("-f dv -i INPUT", &film, "-an -f rawvideo");
    let source = made(480, "30000/1001", "yuv411p", 80, "-an -f rawvideo");
    let frame = picture(&film).unwrap();
    let mut at = 0;
    for plane in &frame.planes {
        let end = at + plane.samples.len();
        let far = |of: &[u8]| {
            let all = of.iter().zip(&source[at..end]);
            all.map(|(a, b)| u64::from(a.abs_diff(*b)).pow(2)).sum::<u64>()
        };
        let (own, other) = (far(&plane.samples), far(&theirs[at..end]));
        assert!(own <= other + other / 1000, "{own} {other}");
        at = end;
    }
}

#[test]
fn when_it_was_recorded_is_told() {
    let of = |more: &str| info(&film(576, "25", "yuv420p", 0, more)).unwrap();
    for year in [1995, 1999, 2000, 2003, 2069] {
        let own =
            of(&format!("-timecode 11:22:33:04 -metadata creation_time={year}-04-25T16:57:38Z"));
        let wanted = Moment { year, month: 4, day: 25, time: Some((16, 57, 38)) };
        assert_eq!(own.recorded, Some(wanted));
        let code = TimeCode { hours: 11, minutes: 22, seconds: 33, frames: 4, is_drop: false };
        assert_eq!(own.time_code, Some(code));
    }
    // (Without a date it writes the first of 1970.)
    assert_eq!(of("").recorded, None);
}
