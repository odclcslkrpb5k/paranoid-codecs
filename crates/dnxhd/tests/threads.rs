//! On threads the picture is the same.
#![expect(
    clippy::disallowed_methods,
    reason = "a test: made films, where a failure is a test failure"
)]

use paranoid_dnxhd::{Decoder, Limits};
use std::num::NonZeroUsize;
use std::process::Command;
use std::sync::atomic::AtomicBool;

#[test]
fn threads_change_nothing() {
    for (number, (size, how)) in [
        ("350x300", "-profile:v dnxhr_hq -pix_fmt yuv422p"),
        ("350x300", "-profile:v dnxhr_444 -pix_fmt yuv444p10le"),
        ("1920x1080", "-b:v 120M -pix_fmt yuv422p -flags +ildct"),
    ]
    .iter()
    .enumerate()
    {
        let to = format!("{}/dxt-{}-{number}.dnx", env!("CARGO_TARGET_TMPDIR"), std::process::id());
        let source = format!("testsrc2=s={size}:r=25");
        let ended = Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i", &source])
            .args(["-frames:v", "1", "-c:v", "dnxhd"])
            .args(how.split(' '))
            .args(["-f", "rawvideo"])
            .arg(&to)
            .status()
            .unwrap();
        assert!(ended.success());
        let frame = std::fs::read(&to).unwrap();
        std::fs::remove_file(&to).unwrap();
        let frame = &frame[..];
        let go = AtomicBool::new(false);
        let decoder = Decoder::new(Limits::default());
        let whole = decoder.picture(frame, &go).unwrap();
        assert!(whole.complete);
        for threads in [2, 3, 7, 64] {
            let own = decoder.on_threads(NonZeroUsize::new(threads).unwrap());
            assert!(own.picture(frame, &go).unwrap() == whole, "{how}: {threads}");
        }
    }
}
