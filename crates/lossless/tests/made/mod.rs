//! Films that `FFmpeg` makes, and what it reads in films itself: it is another program than ours, by other people.
#![allow(dead_code, reason = "each test file uses its own part")]

use paranoid_film::{Kind, Limits, Reader};
use paranoid_lossless::{Colours, Picture, Samples};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

fn ffmpeg(own: &str) {
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(own.split_whitespace())
        .output()
        .unwrap();
    assert!(ended.status.success(), "{own}: {}", String::from_utf8_lossy(&ended.stderr));
}

pub(crate) struct Made {
    pub samples: Vec<Vec<u8>>,
    /// What is said of the codec.
    pub setup: Vec<u8>,
    pub size: (u32, u32),
    /// The samples of all planes of all pictures, as `FFmpeg` reads them.
    pub theirs: Vec<u8>,
}

fn place(end: &str) -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}/ll-{}-{own}.{end}", env!("CARGO_TARGET_TMPDIR"), std::process::id())
}

/// Encodes some pictures: `how` is for the codec, `kind` is what the pixels are, `size` how large (`51x37`).
pub(crate) fn film(kind: &str, size: &str, how: &str) -> Made {
    let at = place(if how.contains("ffv1") { "mkv" } else { "avi" });
    // (Cut to its size while all planes are as large: so sides may be odd.)
    let source = "-f lavfi -i testsrc2=r=10:s=400x310,format=gbrp,noise=alls=9:allf=t,crop=";
    let size = size.replace('x', ":");
    ffmpeg(&format!("{source}{size} -frames:v 4 -pix_fmt {kind} {how} {at}"));
    let theirs = read(&at, kind);
    let all = std::fs::read(&at).unwrap();
    std::fs::remove_file(&at).unwrap();
    let mut own = Reader::new(u64::try_from(all.len()).unwrap(), Limits::default());
    let part = |from: u64, end: u64| {
        let place = |own| usize::try_from(own).unwrap().min(all.len());
        &all[place(from)..place(end)]
    };
    while let Some(wants) = own.wants() {
        own.give(part(wants.start, wants.end)).unwrap();
    }
    let film = own.film();
    let track = &film.tracks()[0];
    assert_eq!(track.kind, Kind::Picture);
    let mut samples = Vec::new();
    for number in 0..film.count(0) {
        let own = film.sample(0, number).unwrap();
        samples.push(part(own.at, own.at + u64::from(own.size)).to_vec());
    }
    let setup = if how.contains("ffv1") {
        track.setup(*b"priv").unwrap_or_default().to_vec()
    } else {
        // (Windows' description, wherever it is.)
        let at = all.windows(4).position(|own| own == b"strf").unwrap() + 4;
        let long = u32::from_le_bytes(*all[at..].first_chunk().unwrap());
        part(u64::try_from(at).unwrap() + 4, u64::try_from(at).unwrap() + 4 + u64::from(long))
            .to_vec()
    };
    Made { samples, setup, size: track.size, theirs }
}

/// What `FFmpeg` reads in a film. Red, green and blue it gives in planes, in another order.
fn read(at: &str, kind: &str) -> Vec<u8> {
    let kind = match kind {
        "bgr0" | "rgb24" => "gbrp",
        "bgra" => "gbrap",
        own => own,
    };
    let to = place("raw");
    ffmpeg(&format!("-i {at} -fps_mode passthrough -f rawvideo -pix_fmt {kind} {to}"));
    let own = std::fs::read(&to).unwrap();
    std::fs::remove_file(&to).unwrap();
    own
}

/// An AVI file of these samples, which is read by `FFmpeg`.
pub(crate) fn read_in_avi(samples: &[Vec<u8>], format: &[u8], kind: &str) -> Vec<u8> {
    let four = |own: usize| u32::try_from(own).unwrap().to_le_bytes();
    let part = |name: &[u8], own: &[u8]| [name, &four(own.len()), own].concat();
    let list = |own: &[u8]| part(b"LIST", own);
    let count = four(samples.len());
    let rate = [25, 0, 0, 0];
    let head = [&[0x40, 0x9C, 0, 0][..], &[0; 8], &[0x10, 0, 0, 0], &count, &[0; 4], &[1, 0, 0, 0]];
    let head = [&head.concat()[..], &[0; 4], &format[4..12], &[0; 16]].concat();
    let stream =
        [&b"vidsHFYU"[..], &[0; 12], &[1, 0, 0, 0], &rate, &[0; 4], &count, &[0; 20]].concat();
    let stream = [part(b"strh", &stream), part(b"strf", format)].concat();
    let heads =
        [&b"hdrl"[..], &part(b"avih", &head), &list(&[b"strl", &stream[..]].concat())].concat();
    let mut all = b"movi".to_vec();
    for own in samples {
        all.extend(part(b"00dc", own));
    }
    let film = part(b"RIFF", &[&b"AVI "[..], &list(&heads), &list(&all)].concat());
    let at = place("avi");
    std::fs::write(&at, film).unwrap();
    let own = read(&at, kind);
    std::fs::remove_file(&at).unwrap();
    own
}

/// The samples of a picture as `FFmpeg` writes them: green, blue and red, and two bytes each if they have more than 8 bits.
pub(crate) fn stored(own: &Picture) -> Vec<u8> {
    let order = if own.info.colours == Colours::Rgb { [1, 2, 0, 3] } else { [0, 1, 2, 3] };
    let mut all = Vec::new();
    for number in order {
        let Some(plane) = own.planes.get(number) else { continue };
        let before = all.len();
        match &plane.samples {
            Samples::Eight(own) => all.extend_from_slice(own),
            Samples::More(own) => all.extend(own.iter().flat_map(|own| own.to_le_bytes())),
        }
        let each = if own.info.depth > 8 { 2 } else { 1 };
        assert_eq!(all.len() - before, plane.width * plane.height * each);
    }
    all
}
