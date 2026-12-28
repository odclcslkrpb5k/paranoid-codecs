//! On threads the picture is the same.
#![expect(
    clippy::disallowed_methods,
    reason = "a test: made films, where a failure is a test failure"
)]

use paranoid_prores::{Decoder, Limits};
use std::num::NonZeroUsize;
use std::process::Command;
use std::sync::atomic::AtomicBool;

#[test]
fn threads_change_nothing() {
    for (number, how) in [
        "-pix_fmt yuv422p10le",
        "-pix_fmt yuv422p10le -flags +ildct",
        "-profile:v 4 -pix_fmt yuva444p10le",
    ]
    .iter()
    .enumerate()
    {
        let to = format!("{}/prt-{}-{number}.mov", env!("CARGO_TARGET_TMPDIR"), std::process::id());
        let ended = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-nostdin",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=350x300",
                "-frames:v",
                "1",
                "-c:v",
                "prores_ks",
            ])
            .args(how.split(' '))
            .arg(&to)
            .status()
            .unwrap();
        assert!(ended.success());
        let film = std::fs::read(&to).unwrap();
        std::fs::remove_file(&to).unwrap();
        let start = film.windows(4).position(|own| own == b"icpf").unwrap() - 4;
        let frame = film.get(start..).unwrap();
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
