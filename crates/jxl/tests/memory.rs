//! Running out of memory anywhere in a decode is an error, never an abort: decodes run in a child process under an
//! address-space cap, raised step by step from too little to enough (as paranoid-jpeg's test of the same name).
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    clippy::print_stderr,
    reason = "a test: a child process under a cap, told what to do by its environment, where a failure is a test failure"
)]

mod enc;

use enc::Kind;
use paranoid_jxl::{Error, Limits, decode, decode_light};
use std::path::Path;
use std::process::Command;

/// The child's exit statuses: it finished, or was told there was no memory. (An abort is a signal, a panic 101.)
const DONE: i32 = 10;
const NO_MEMORY: i32 = 11;
/// How much the cap grows from one run to the next, in KiB: pictures here take 10 MiB and more.
const STEP_KIB: usize = 384;

/// The child: does nothing unless the test below started it.
#[test]
#[ignore = "run by memory_running_out_is_an_error_not_an_abort, in a process of its own"]
fn child() {
    let Ok(file) = std::env::var("CODECS_MEMORY_FILE") else { return };
    // (There may be too little even for that, now and then: how much a program begins with is not always the same.)
    let Ok(data) = std::fs::read(file) else { std::process::exit(NO_MEMORY) };
    let result = match std::env::var("CODECS_MEMORY_JOB").unwrap().as_str() {
        "idle" => Ok(()),
        "half" => decode(&data, Some((500, 2000)), Limits::default()).map(drop),
        "light" => decode_light(&data, Limits::default()).map(drop),
        _ => decode(&data, None, Limits::default()).map(drop),
    };
    std::process::exit(match result {
        Ok(()) => DONE,
        Err(Error::OutOfMemory) => NO_MEMORY,
        Err(why) => {
            eprintln!("{why}");
            1
        }
    });
}

/// The child's exit status under a cap of `kib` (`None` when a signal ended it), and what it said.
fn run(job: &str, file: &Path, kib: usize) -> (Option<i32>, String) {
    let script = format!("ulimit -c 0 -v {kib} && exec \"$0\" \"$@\"");
    let child = Command::new("bash")
        .args(["-c", &script])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "child", "--ignored", "--test-threads=1"])
        .env("CODECS_MEMORY_JOB", job)
        .env("CODECS_MEMORY_FILE", file)
        .output()
        .unwrap();
    (
        child.status.code(),
        String::from_utf8_lossy(&[child.stdout, child.stderr].concat()).into_owned(),
    )
}

fn check(name: &str, job: &str, data: &[u8]) {
    let file = format!("jxl-memory-{}-{name}.jxl", std::process::id());
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join(file);
    std::fs::write(&file, data).unwrap();
    // The least the child itself needs, then every step until the decode has enough.
    let mut kib = idle(name, &file);
    let mut refused = 0;
    loop {
        // A little over the least: the child's own small allocations are not the decoder's.
        kib += STEP_KIB;
        let (status, said) = run(job, &file, kib);
        if status == Some(DONE) {
            break;
        }
        assert_eq!(status, Some(NO_MEMORY), "{name} under {kib} KiB: {said}");
        refused += 1;
        assert!(kib < 1 << 20, "{name}: never enough");
    }
    assert!(refused >= 10, "{name}: memory ran out in only {refused} runs");
    std::fs::remove_file(file).unwrap();
}

/// How many KiB the child needs before it does anything.
fn idle(name: &str, file: &Path) -> usize {
    let mut kib = STEP_KIB;
    while run("idle", file, kib).0 != Some(DONE) {
        kib += STEP_KIB;
        assert!(kib < 1 << 20, "{name}: the child never starts");
    }
    kib
}

/// A photo is made some rows at a time: what it takes is little more than the bytes shown, 3 for each pixel.
#[test]
fn a_photo_takes_a_few_bytes_a_pixel() {
    let (w, h) = (1000, 4000);
    let data = enc::file(Kind::Rgb, (w, h), "-d 1 -e 3");
    let file = format!("jxl-memory-{}-photo.jxl", std::process::id());
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join(file);
    std::fs::write(&file, data).unwrap();
    let least = idle("photo", &file);
    for (job, bytes) in [("decode", 8), ("half", 3)] {
        let kib = least + usize::try_from(w * h * bytes / 1024).unwrap();
        let (status, said) = run(job, &file, kib);
        assert_eq!(status, Some(DONE), "{job} in {bytes} bytes a pixel: {said}");
    }
    std::fs::remove_file(file).unwrap();
}

#[test]
fn memory_running_out_is_an_error_not_an_abort() {
    std::thread::scope(|scope| {
        for (name, job, kind, more) in [
            ("lossy", "decode", Kind::Rgba, "-d 1 -p --photon_noise_iso=3200"),
            ("patches", "decode", Kind::Rgb, "-d 4 -e 9 --dots=1 --patches=1 --resampling=2"),
            ("lossless", "decode", Kind::Deep, "-d 0 -e 7 -R 1"),
            ("grey", "decode", Kind::GreyAlpha, "-d 0 -e 3"),
            ("lossy grey", "decode", Kind::Grey, "-d 1"),
            ("jpeg", "decode", Kind::Jpeg("-quality 80"), "-j 1"),
            ("light", "light", Kind::Deep, "-d 1 -x color_space=RGB_D65_202_Rel_PeQ"),
        ] {
            scope.spawn(move || check(name, job, &enc::file(kind, (600, 400), more)));
        }
    });
}
