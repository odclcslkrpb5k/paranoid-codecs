//! On threads the picture is the same.
#![expect(
    clippy::disallowed_methods,
    reason = "a test: made films, where a failure is a test failure"
)]

use paranoid_cineform::{Decoder, Limits};
use std::num::NonZeroUsize;
use std::process::Command;
use std::sync::atomic::AtomicBool;

#[test]
fn threads_change_nothing() {
    for (number, (size, how)) in
        [("352x306", "-pix_fmt yuv422p10le"), ("352x306", "-pix_fmt gbrap12le")].iter().enumerate()
    {
        let to = format!("{}/cft-{}-{number}.cf", env!("CARGO_TARGET_TMPDIR"), std::process::id());
        let source = format!("testsrc2=s={size}:r=25");
        let ended = Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i", &source])
            .args(["-frames:v", "1", "-c:v", "cfhd"])
            .args(how.split(' '))
            .args(["-f", "rawvideo"])
            .arg(&to)
            .status()
            .unwrap();
        assert!(ended.success());
        let frame = std::fs::read(&to).unwrap();
        std::fs::remove_file(&to).unwrap();
        let go = AtomicBool::new(false);
        let decoder = Decoder::new(Limits::default());
        // (Also of one that is cut off.)
        for frame in [&frame[..], &frame[..frame.len() / 2]] {
            let whole = decoder.picture(frame, 0, &go);
            for threads in [2, 3, 7, 64] {
                let own = decoder.on_threads(NonZeroUsize::new(threads).unwrap());
                assert!(own.picture(frame, 0, &go) == whole, "{how}: {threads}");
            }
        }
    }
}
