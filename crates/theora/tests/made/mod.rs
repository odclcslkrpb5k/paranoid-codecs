//! Films made by `libtheora`, of what is drawn here, and what `FFmpeg` makes of them.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    reason = "a test: made pictures and programs known to be good, where a failure is a test failure"
)]
#![allow(dead_code, reason = "each test uses some of it")]

use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What is drawn: waves with noise here and there, or letters of a sort on flat colours, or all noise; or waves without any, so that
/// blocks and filters are as large as they can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Drawn {
    Waves,
    Screen,
    Noise,
    Soft,
    /// Grey but for a small square of noise in its middle.
    Spot,
}

/// One sample, of 8 bits.
fn sample(Asked { drawn, size, .. }: Asked, (x, y): (u32, u32), plane: u32, chance: u32) -> u32 {
    let wave = |v: u32, long: u32| {
        let part = v % long;
        part.min(long - part) * 512 / long
    };
    match drawn {
        Drawn::Noise => chance % 256,
        Drawn::Spot => {
            let is_near = |own: u32, side: u32| own.abs_diff(side / 2) < 20;
            if is_near(x, size.0) && is_near(y, size.1) { chance % 256 } else { 90 }
        }
        Drawn::Soft => wave(x + y / 2, 300) / 2 + wave(y * 2 + x, 210) / 4 + 20,
        Drawn::Waves => {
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

/// A film, and what more the encoder is told.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asked {
    pub(crate) drawn: Drawn,
    pub(crate) size: (u32, u32),
    /// Of what kind colours are, as `FFmpeg` names it.
    pub(crate) colours: &'static str,
    /// How good it is to be, from 0 to 10.
    pub(crate) good: u32,
    /// How many pictures, and by how many samples what is drawn moves from each to the next.
    pub(crate) count: usize,
    pub(crate) by: (u32, u32),
    pub(crate) more: &'static str,
}

/// The samples of a picture, of what is so many further left and up.
fn picture(asked: Asked, (left, up): (u32, u32), out: &mut Vec<u8>) {
    let (width, height) = asked.size;
    // (Other noise in each.)
    let mut chance = 0x9E37_79B9u32 ^ left ^ up << 8;
    for plane in 0..3 {
        let is_half = |own: &str| u32::from(plane > 0 && asked.colours.contains(own));
        let (across, down) = (is_half("42"), is_half("420"));
        for y in 0..height.div_ceil(1 << down) {
            for x in 0..width.div_ceil(1 << across) {
                chance ^= chance << 13;
                chance ^= chance >> 17;
                chance ^= chance << 5;
                let place = ((x << across) + left, (y << down) + up);
                out.push(u8::try_from(sample(asked, place, plane, chance >> 8)).unwrap());
            }
        }
    }
}

/// What `FFmpeg` makes of what is given to it.
fn ffmpeg(args: &[&str], given: &[u8]) -> Vec<u8> {
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let to = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let (from, to) = (["in", "out"])
        .map(|own| to.join(format!("theora-{}-{number}.{own}", std::process::id())))
        .into();
    std::fs::write(&from, given).unwrap();
    let at = args.iter().position(|own| *own == "-i").unwrap() + 1;
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(&args[..at])
        .arg(&from)
        .args(&args[at..])
        .arg(&to)
        .output()
        .unwrap();
    assert!(ended.status.success(), "{args:?}: {}", String::from_utf8_lossy(&ended.stderr));
    // (It goes on after errors, and says so only there.)
    assert!(ended.stderr.is_empty(), "{args:?}: {}", String::from_utf8_lossy(&ended.stderr));
    let own = std::fs::read(&to).unwrap();
    std::fs::remove_file(&from).unwrap();
    std::fs::remove_file(&to).unwrap();
    own
}

/// The packets of a film as `libtheora` makes it: three of its head, and its samples.
pub(crate) fn film(asked: Asked) -> Vec<Vec<u8>> {
    let mut pictures = Vec::new();
    for turn in 0..u32::try_from(asked.count).unwrap() {
        picture(asked, (asked.by.0 * turn, asked.by.1 * turn), &mut pictures);
    }
    let (size, good) = (format!("{}x{}", asked.size.0, asked.size.1), asked.good.to_string());
    let mut args = vec!["-f", "rawvideo", "-pix_fmt", asked.colours, "-s", &size, "-r", "25"];
    args.extend(["-i", "-c:v", "libtheora", "-q:v", &good]);
    args.extend(asked.more.split_whitespace());
    args.extend(["-f", "ogg"]);
    let packets = split(&ffmpeg(&args, &pictures));
    assert_eq!(packets.len(), asked.count + 3, "{asked:?}");
    packets
}

/// A film as it is read here, of packets as [`film`] gives them.
pub(crate) fn run(packets: &[Vec<u8>], limits: paranoid_theora::Limits) -> paranoid_theora::Run {
    paranoid_theora::Run::of(&packets[0], &packets[2], limits).unwrap()
}

/// The packets of an Ogg file with one stream.
fn split(mut own: &[u8]) -> Vec<Vec<u8>> {
    let (mut packets, mut open) = (Vec::new(), Vec::new());
    while !own.is_empty() {
        assert_eq!(&own[..4], b"OggS");
        let count = usize::from(own[26]);
        let (table, mut rest) = own[27..].split_at(count);
        for long in table {
            let (piece, after) = rest.split_at(usize::from(*long));
            open.extend_from_slice(piece);
            rest = after;
            if *long < 255 {
                packets.push(std::mem::take(&mut open));
            }
        }
        own = rest;
    }
    packets
}

/// An Ogg file with these packets, each in pages of its own.
fn joined(packets: &[Vec<u8>]) -> Vec<u8> {
    let (mut file, mut number) = (Vec::new(), 0u32);
    for (packet, at) in packets.iter().zip(0u64..) {
        // How long each piece is; the last is of less than 255 bytes.
        let mut table = vec![255u8; packet.len() / 255];
        table.push(u8::try_from(packet.len() % 255).unwrap());
        let (mut rest, pages) = (&packet[..], table.chunks(255));
        let last = pages.len() - 1;
        for (table, page) in pages.zip(0..) {
            let is_end = at + 1 == u64::try_from(packets.len()).unwrap() && page == last;
            let flags = u8::from(page > 0) | u8::from(number == 0) << 1 | u8::from(is_end) << 2;
            // (All are said to begin anew: so the number of each is above six bits.)
            let time = if page < last { u64::MAX } else { at.saturating_sub(2) << 6 };
            let from = file.len();
            file.extend([&b"OggS\0"[..], &[flags]].concat());
            file.extend(time.to_le_bytes());
            file.extend([7, number, 0].map(u32::to_le_bytes).as_flattened());
            file.push(u8::try_from(table.len()).unwrap());
            file.extend(table);
            let long = table.iter().map(|own| usize::from(*own)).sum();
            let (own, after) = rest.split_at(long);
            (rest, number) = (after, number + 1);
            file.extend(own);
            let sum = check_sum(&file[from..]).to_le_bytes();
            file[from + 22..from + 26].copy_from_slice(&sum);
        }
    }
    file
}

/// The sum of a page, as Ogg has it.
fn check_sum(own: &[u8]) -> u32 {
    /// The polynomial of its remainders.
    const BY: u32 = 0x04C1_1DB7;
    own.iter().fold(0, |sum, own| {
        (0..8).fold(sum ^ u32::from(*own) << 24, |sum, _| {
            if sum >> 31 == 1 { sum << 1 ^ BY } else { sum << 1 }
        })
    })
}

/// All pictures of a film as `FFmpeg`'s own decoder has them, one after the other. (On one thread: with more, 8.0 now and then smooths an
/// edge of a frame that is made of another before that is done.)
pub(crate) fn wanted(colours: &str, packets: &[Vec<u8>]) -> Vec<u8> {
    let args =
        ["-threads", "1", "-c:v", "theora", "-i", "-fps_mode", "passthrough", "-pix_fmt", colours];
    ffmpeg(&[&args[..], &["-f", "rawvideo"]].concat(), &joined(packets))
}

/// The same of a picture that was decoded here.
pub(crate) fn plain(own: &paranoid_theora::Picture, to: &mut Vec<u8>) {
    for plane in &own.planes {
        assert_eq!(plane.samples.len(), plane.width * plane.height);
        to.extend(&plane.samples);
    }
}
