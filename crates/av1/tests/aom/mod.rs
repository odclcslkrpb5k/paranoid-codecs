//! Frames made by libaom's `aomenc`, of pictures drawn here.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    reason = "a test: made pictures and a program known to be good, where a failure is a test failure"
)]

use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// What is drawn: waves with noise here and there, or letters of a sort on flat colours, or all noise, or a few colours in
/// each square, some of them as bright as there are and many with as much of the last plane; or waves of which all turns and
/// grows at once, as a camera sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Drawn {
    Waves,
    Screen,
    Noise,
    Colours,
    Camera,
}

/// How samples are laid out, as `y4m` files name it: columns and rows of colours are half or not, or there are none.
pub(crate) const LAYOUTS: [(&str, Option<(u32, u32)>); 4] =
    [("420jpeg", Some((1, 1))), ("422", Some((1, 0))), ("444", Some((0, 0))), ("mono", None)];

/// One sample, of 8 bits.
fn sample(drawn: Drawn, (x, y): (u32, u32), plane: u32, chance: u32) -> u32 {
    let wave = |v: u32, long: u32| {
        let part = v % long;
        part.min(long - part) * 512 / long
    };
    match drawn {
        Drawn::Noise => chance % 256,
        Drawn::Colours => {
            let which = (x / 4 * 7919 + y / 4 * 104_729).wrapping_mul(2_654_435_761) >> 29;
            let square = x / 32 + y / 32 * 5;
            match plane {
                0 => 255 - which * (1 + square % 3) * (1 + which / 4 * 9),
                1 => 255 - which * (1 + square % 4),
                _ => 90 + square % 7 * 9 + which / 3 * 20,
            }
        }
        Drawn::Waves | Drawn::Camera => {
            let rough = if (x / 24 + y / 16).is_multiple_of(5) { chance % 60 } else { chance % 6 };
            (wave(x + y * (plane + 1) / 2, 90 + 20 * plane) / 2 + wave(y, 70) / 4 + rough + 20)
                .min(255)
        }
        Drawn::Screen => {
            let (line, letter) = (y / 10, x / 7 + y / 10 * 3);
            let stroke =
                letter.wrapping_mul(2_654_435_761).wrapping_shr((x % 7) * 3 + y % 10 / 3) & 1;
            let ink = y % 10 < 7 && x % 7 < 5 && line % 6 < 4 && stroke == 1;
            let paper = if x / 48 % 3 == 1 && y / 40 % 2 == 1 {
                90 + 40 * plane
            } else {
                235 - 50 * plane.min(1)
            };
            if ink { 20 + line % 3 * 60 * (plane + 1) / 2 } else { paper }
        }
    }
}

/// Where in the picture what is at a place was, in the frame `t`: a part of it turns, one slides fast, and one grows.
fn moved(drawn: Drawn, (x, y): (u32, u32), (width, height): (u32, u32), t: u32) -> (u32, u32) {
    let t = t % 32;
    if drawn == Drawn::Camera {
        (x + 1000 + (x * t + y * t * 2) / 256, y + 1000 + (y * t) / 256 - x * t * 2 / 256)
    } else if t == 0 {
        (x, y)
    } else if x + y / 2 < width / 2 {
        (x + y * t / 16 + 100, y + 200 - x * t / 16)
    } else if y > height / 2 {
        (x + t * 11, y + t * 5)
    } else {
        (x * (40 - t) / 40, y * (40 - t) / 40 + t)
    }
}

/// Pictures as a `y4m` file.
fn picture(
    drawn: Drawn,
    (width, height): (u32, u32),
    layout: (&str, Option<(u32, u32)>),
    depth: u32,
    count: u32,
) -> Vec<u8> {
    let more = if depth > 8 { format!("p{depth}") } else { String::new() };
    let name = layout.0.trim_end_matches(if depth > 8 { "jpeg" } else { "-" });
    let mut out = format!("YUV4MPEG2 W{width} H{height} F1:1 Ip A1:1 C{name}{more}\n").into_bytes();
    let mut chance = 0x9E37_79B9u32;
    let planes = if layout.1.is_some() { 3 } else { 1 };
    for (t, plane) in (0..count).flat_map(|t| (0..planes).map(move |plane| (t, plane))) {
        if plane == 0 {
            out.extend(b"FRAME\n");
        }
        let (x_half, y_half) = if plane > 0 { layout.1.unwrap() } else { (0, 0) };
        for y in 0..height.div_ceil(1 << y_half) {
            for x in 0..width.div_ceil(1 << x_half) {
                chance ^= chance << 13;
                chance ^= chance >> 17;
                chance ^= chance << 5;
                let at = moved(drawn, (x << x_half, y << y_half), (width, height), t);
                if count > 1 {
                    // (What is rough moves too.)
                    chance = (at.0 * 7919 + at.1 * 104_729 + plane + 1).wrapping_mul(0x9E37_79B9);
                    chance ^= chance >> 15;
                }
                let v = sample(drawn, at, plane, chance >> 8);
                let v = v << (depth - 8)
                    | if drawn == Drawn::Screen { 0 } else { chance >> 24 >> (16 - depth) };
                if depth > 8 {
                    out.extend(u16::try_from(v).unwrap().to_le_bytes());
                } else {
                    out.push(u8::try_from(v).unwrap());
                }
            }
        }
    }
    out
}

/// A frame, and what more the encoder is told.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asked {
    pub(crate) drawn: Drawn,
    pub(crate) size: (u32, u32),
    /// Which of [`LAYOUTS`].
    pub(crate) layout: usize,
    pub(crate) depth: u32,
    /// From 0 (without loss) to 63.
    pub(crate) coarse: u32,
    pub(crate) more: &'static str,
}

/// The units of one frame.
pub(crate) fn frame(asked: Asked) -> Vec<u8> {
    made(asked, 1)
}

/// The units of so many frames that move, those of each time by themselves.
pub(crate) fn film(asked: Asked, count: u32) -> Vec<Vec<u8>> {
    let data = made(asked, count);
    let (mut all, mut at) = (Vec::<Vec<u8>>::new(), 0);
    while at < data.len() {
        let start = at;
        let (mut len, mut shift) = (0, 0);
        at += 1 + usize::from(data[at] >> 2 & 1);
        loop {
            len |= usize::from(data[at] & 127) << shift;
            shift += 7;
            at += 1;
            if data[at - 1] < 128 {
                break;
            }
        }
        at += len;
        if data[start] >> 3 & 15 == 2 {
            all.push(Vec::new());
        }
        all.last_mut().unwrap().extend(&data[start..at]);
    }
    all
}

fn made(asked: Asked, count: u32) -> Vec<u8> {
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let Asked { drawn, size, layout, depth, coarse, more } = asked;
    let layout = LAYOUTS[layout];
    let grey = layout.1.is_none();
    let layout = if grey { LAYOUTS[0] } else { layout };
    let profile = match (layout.0, depth) {
        (_, 12) | ("422", _) => 2,
        ("444", _) => 1,
        _ => 0,
    };
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let out = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("av1-{}-{number}.obu", std::process::id()));
    let mut command;
    let speed = if more.contains("--cpu-used") { "" } else { "--cpu-used=6 " };
    let more = format!("{speed}{more}");
    // (aomenc does not take 12 bits with colours at more than a quarter of places; avifenc does.)
    let boxed = depth == 12 && !grey && layout.1 != Some((1, 1));
    if boxed {
        command = Command::new("avifenc");
        command.args(["-c", "aom", "-j", "1", "-q"]).arg((100 - coarse * 100 / 63).to_string());
        for own in more.split_whitespace() {
            match own.trim_start_matches("--").split_once('=').unwrap() {
                ("cpu-used", speed) => command.args(["-s", speed]),
                ("tile-columns", count) => command.args(["--tilecolslog2", count]),
                ("tile-rows", count) => command.args(["--tilerowslog2", count]),
                (name, v) => command.arg("-a").arg(format!("{name}={v}")),
            };
        }
        command.arg("--stdin").arg(&out).stdout(Stdio::null());
    } else {
        command = Command::new("aomenc");
        command.args(["--passes=1", "--threads=1", "--obu", "--end-usage=q", "--quiet"]);
        command.args(if count > 1 { &["--good"][..] } else { &["--allintra", "--limit=1"] });
        command.args([
            format!("--profile={profile}"),
            format!("--cq-level={coarse}"),
            format!("--bit-depth={depth}"),
        ]);
        command.arg(format!("--input-bit-depth={depth}")).args(if coarse == 0 {
            &["--lossless=1"][..]
        } else {
            &[]
        });
        command.args(if grey { &["--monochrome"][..] } else { &[] });
        command.args(more.split_whitespace()).arg("-o").arg(&out).arg("-");
    }
    let mut child = command.stdin(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // (When it does not like what it is told it does not read: it then says why.)
    let _written =
        child.stdin.take().unwrap().write_all(&picture(drawn, size, layout, depth, count));
    let ended = child.wait_with_output().unwrap();
    assert!(ended.status.success(), "{asked:?}: {}", String::from_utf8_lossy(&ended.stderr));
    let mut data = std::fs::read(&out).unwrap();
    if boxed {
        // One picture: it is all there is in the box of data.
        let at = data.windows(4).position(|own| own == b"mdat").unwrap();
        data.drain(..at + 4);
    }
    std::fs::remove_file(&out).unwrap();
    data
}
