//! Pictures that `FFmpeg` encodes are read as it reads them, to the last bit. (What it cannot encode is in `src/made.rs`.)
#![expect(
    clippy::unwrap_used,
    clippy::disallowed_methods,
    reason = "a test: made films and a program known to be good, where a failure is a test failure"
)]

use paranoid_cineform::{Decoder, Kind, Limits};
use std::process::Command;
use std::sync::atomic::AtomicBool;

fn ffmpeg(from: &str, how: &str, to: &str) -> Vec<u8> {
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(from.split_whitespace())
        .args(how.split_whitespace())
        .arg(to)
        .output()
        .unwrap();
    assert!(ended.status.success(), "{how}: {}", String::from_utf8_lossy(&ended.stderr));
    std::fs::read(to).unwrap()
}

#[test]
fn what_ffmpeg_encodes() {
    let alpha = ",geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='mod(X*13+Y*29,4096)'";
    let cases = [
        ("48x32", "yuv422p10le", "film3+", "", Kind::Half, &[0, 1, 2][..]),
        ("320x242", "yuv422p10le", "low", "", Kind::Half, &[0, 1, 2]),
        ("336x250", "gbrp12le", "film1", "", Kind::Rgb, &[1, 2, 0]),
        ("176x144", "gbrap12le", "high", alpha, Kind::Rgba, &[1, 2, 0, 3]),
    ];
    for (number, (size, pixels, quality, more, kind, order)) in cases.into_iter().enumerate() {
        let to = |end| {
            let own = std::process::id();
            format!("{}/cf-{own}-{number}.{end}", env!("CARGO_TARGET_TMPDIR"))
        };
        let (film, sample, raw) = (to("mov"), to("cfhd"), to("raw"));
        let source =
            format!("-f lavfi -i testsrc2=s={size}:r=25,noise=alls=9:allf=t,format={pixels}{more}");
        let how = format!("-frames:v 1 -c:v cfhd -quality {quality}");
        let _film = ffmpeg(&source, &how, &film);
        let own = ffmpeg(&format!("-i {film}"), "-c copy -f rawvideo", &sample);
        let want = ffmpeg(&format!("-i {film}"), "-f rawvideo", &raw);
        for name in [film, sample, raw] {
            std::fs::remove_file(name).unwrap();
        }
        let decoder = Decoder::new(Limits::default());
        let own = decoder.picture(&own, 0, &AtomicBool::new(false)).unwrap();
        assert!(own.complete && own.info.kind == kind, "{size}");
        let planes = order.iter().flat_map(|number| &own.planes[*number].samples);
        let got: Vec<u8> = planes.flat_map(|own| own.to_le_bytes()).collect();
        assert!(got == want, "{size} {pixels}: {} {}", got.len(), want.len());
    }
}
