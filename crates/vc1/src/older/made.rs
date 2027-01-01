//! Films of the older kinds made by lot, as [`crate::made`] does it: what makes no sense is drawn again from that macroblock on. They have what the films at
//! hand lack, and what no encoder but Microsoft's writes.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "a test: films made here and a program known to be good, where a failure is a test failure"
)]

use super::frame::{Frame, Shape, make};
use super::head::Film as Setup;
use super::{Run, Version};
use crate::made::{Bits, Chance};
use crate::{Limits, Picture};
use std::cell::Cell;
use std::ops::Range;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

thread_local! {
    /// Where the last macroblock began that could be read, in bits, or where the last one ended.
        static PLACE: Cell<usize> = const { Cell::new(0) };
    /// And where the first one began, if any did.
    static FIRST: Cell<Option<usize>> = const { Cell::new(None) };
    /// A film is being drawn.
    static IS_DRAWN: Cell<bool> = const { Cell::new(false) };
}

/// Whether the first number of a block is one that no samples have. What comes of it is not the same in all decoders, and no encoder writes it, so such a
/// macroblock is drawn again.
pub(super) fn is_wild(first: i32) -> bool {
    IS_DRAWN.get() && !(0..=2048).contains(&first)
}

/// The same of any other number: one that says 0, for which zeros are passed over, or one that is too large for any samples.
pub(super) fn is_far(level: i16, scale: i32) -> bool {
    let most = i32::from(level).abs() * 2 * scale;
    IS_DRAWN.get() && !(1..2000).contains(&most)
}

/// Called before each macroblock, and after the last.
pub(super) fn trace(at: usize) {
    FIRST.set(FIRST.get().or(Some(at)));
    PLACE.set(at);
}

/// How often a picture is drawn before another is begun.
const TRIES: usize = 3000;

struct Film {
    version: Version,
    setup: [u8; 4],
    size: (u32, u32),
    samples: Vec<Vec<u8>>,
}

const VERSIONS: [Version; 5] =
    [Version::First, Version::Second, Version::Third, Version::Seven, Version::Eight];

fn small(own: u64) -> u32 {
    u32::try_from(own).unwrap()
}

/// What is sure of a picture: the bits that it begins with.
fn head(chance: &mut Chance, version: Version, is_alone: bool, down: u64) -> Bits {
    let mut own = Bits::default();
    if version == Version::First {
        own.put(32, 0x100);
        own.put(5, chance.below(32));
    }
    let kind = u64::from(!is_alone);
    own.put(if version == Version::Eight { 1 } else { 2 }, kind);
    if version == Version::Eight && is_alone {
        own.put(7, chance.below(128));
    }
    // (Seldom a large scale: with that all samples are soon black or white.)
    let most = if chance.below(4) == 0 { 31 } else { 6 };
    own.put(5, 1 + chance.below(most));
    if is_alone && version != Version::Eight {
        let slices = 1 + chance.below(down.min(8));
        own.put(5, if version == Version::First { slices } else { slices + 22 });
    }
    if is_alone && version == Version::Seven {
        rate(chance, &mut own);
    }
    own
}

/// Pictures a second, thousands of bits a second, and whether means are rounded in turns.
fn rate(chance: &mut Chance, to: &mut Bits) {
    to.put(5, 25);
    let most = if chance.is() { 129 } else { 2048 };
    to.put(11, chance.below(most));
    to.put(1, chance.below(2));
}

fn film(seed: u64, version: Version, count: usize) -> Film {
    let mut chance = Chance::new(
        seed * 8
            + u64::try_from(VERSIONS.iter().position(|own| *own == version).unwrap()).unwrap()
            + 1,
    );
    let size = (1 + small(chance.below(90)), 1 + small(chance.below(70)));
    let shape = Shape::of(size);
    let down = u64::try_from(shape.down).unwrap();
    let mut setup = Bits::default();
    rate(&mut chance, &mut setup);
    // (All but the other kind of pictures.)
    setup.put(5, chance.below(32) & 0b11011);
    setup.put(3, 1 + chance.below(down.min(7)));
    setup.put(7, 0);
    let setup: [u8; 4] = setup.bytes().try_into().unwrap();
    let told = if version == Version::Eight {
        Setup::read(&setup, shape.down).unwrap()
    } else {
        Setup::default()
    };
    let mut samples: Vec<Vec<u8>> = Vec::new();
    let mut last: Option<Frame> = None;
    while samples.len() < count {
        let is_alone = last.is_none() || chance.below(6) == 0;
        let (data, frame) = sample(&mut chance, (version, &told), size, is_alone, last.as_ref());
        samples.push(data);
        last = Some(frame);
    }
    Film { version, setup, size, samples }
}

/// One picture more.
fn sample(
    chance: &mut Chance,
    (version, told): (Version, &Setup),
    size: (u32, u32),
    is_alone: bool,
    last: Option<&Frame>,
) -> (Vec<u8>, Frame) {
    let go = AtomicBool::new(false);
    let shape = Shape::of(size);
    IS_DRAWN.set(true);
    for _ in 0..1000 {
        let mut bits = head(chance, version, is_alone, u64::try_from(shape.down).unwrap());
        let mut from = bits.len();
        for _ in 0..TRIES {
            bits.draw(chance, from);
            let data = bits.bytes();
            PLACE.set(from);
            FIRST.set(None);
            let Ok((_, is_whole)) = make((version, told), size, &data, last, &go) else {
                break;
            };
            from = PLACE.get();
            if !is_whole {
                continue;
            }
            if FIRST.get() == Some(from) {
                // (`FFmpeg` gives no picture at all where nothing changes.)
                break;
            }

            if is_alone && version < Version::Seven {
                bits.cut(from);
                rate(chance, &mut bits);
                if version < Version::Third {
                    bits.cut(from + 16);
                }
            } else {
                bits.cut(from);
            }
            let data = bits.bytes();
            let (frame, is_whole) = make((version, told), size, &data, last, &go).unwrap();
            assert!(is_whole);
            IS_DRAWN.set(false);
            return (data, frame);
        }
    }
    panic!("no picture of {version:?} could be drawn");
}

impl Film {
    fn pictures(&self) -> Vec<Picture> {
        let mut run = Run::new(self.version, self.size, &self.setup, Limits::default()).unwrap();
        for own in &self.samples {
            assert!(run.push(own).unwrap().shows);
        }
        let go = AtomicBool::new(false);
        let all = 0..self.samples.len();
        all.map(|at| run.picture(at, |at| &self.samples[at], &go).unwrap().unwrap()).collect()
    }

    /// As AVI.
    fn file(&self) -> Vec<u8> {
        let name = match self.version {
            Version::First => b"MPG4",
            Version::Second => b"MP42",
            Version::Third => b"MP43",
            Version::Seven => b"WMV1",
            Version::Eight => b"WMV2",
        };
        let (width, height) = self.size;
        let count = u32::try_from(self.samples.len()).unwrap();
        let words = |own: &[u32]| own.iter().flat_map(|own| own.to_le_bytes()).collect::<Vec<u8>>();
        let main = words(&[40000, 0, 0, 16, count, 0, 1, 1 << 20, width, height, 0, 0, 0, 0]);
        let stream = [
            b"vids".as_slice(),
            name,
            &words(&[0, 0, 0, 1, 25, 0, count, 1 << 20, u32::MAX, 0, 0, width | height << 16]),
        ]
        .concat();
        let format = [
            words(&[44, width, height, 1 | 24 << 16]).as_slice(),
            name,
            &words(&[width * height * 3, 0, 0, 0, 0]),
            &self.setup,
        ]
        .concat();
        let stream = [chunk(*b"strh", &stream), chunk(*b"strf", &format)].concat();
        let heads = [chunk(*b"avih", &main), list(*b"strl", &stream)].concat();
        let pictures: Vec<u8> = self.samples.iter().flat_map(|own| chunk(*b"00dc", own)).collect();
        let all = [b"AVI ".as_slice(), &list(*b"hdrl", &heads), &list(*b"movi", &pictures)];
        chunk(*b"RIFF", &all.concat())
    }

    /// As the tests of the folder `films` and the fuzz target read them: the version, the size less 1, the setup, and samples, each after its length.
    fn kept(&self) -> Vec<u8> {
        let side = |own: u32| u8::try_from(own - 1).unwrap();
        let which = VERSIONS.iter().zip(0..).find(|own| *own.0 == self.version).unwrap().1;
        let mut all = vec![which, side(self.size.0), side(self.size.1)];
        all.extend(self.setup);
        for own in &self.samples {
            all.extend(u16::try_from(own.len()).unwrap().to_le_bytes());
            all.extend(own);
        }
        all
    }
}

fn chunk(name: [u8; 4], own: &[u8]) -> Vec<u8> {
    let len = u32::try_from(own.len()).unwrap();
    let end = [0u8].repeat(own.len() % 2);
    [name.as_slice(), &len.to_le_bytes(), own, &end].concat()
}

fn list(name: [u8; 4], own: &[u8]) -> Vec<u8> {
    chunk(*b"LIST", &[name.as_slice(), own].concat())
}

/// The pictures of a film as `FFmpeg` reads them, by its plain path.
fn theirs(film: &Film) -> Vec<u8> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let at = format!("{}/older-{}-{own}", std::env::temp_dir().display(), std::process::id());
    std::fs::write(&at, film.file()).unwrap();
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-cpuflags", "0", "-threads", "1"])
        .args(["-ec", "0", "-flags", "+output_corrupt", "-i", &at])
        .args(["-fps_mode", "passthrough", "-pix_fmt", "yuv420p", "-f", "rawvideo", "-"])
        .output()
        .unwrap();
    let _gone = std::fs::remove_file(&at);
    ended.stdout
}

/// Where the first difference is: picture, plane, column, row, and both samples.
fn difference(film: &Film) -> Option<String> {
    let theirs = theirs(film);
    let mut rest = theirs.as_slice();
    for (picture, number) in film.pictures().iter().zip(0..) {
        for (layer, plane) in picture.planes.iter().zip(0..) {
            let Some((now, later)) = rest.split_at_checked(layer.samples.len()) else {
                return Some(format!("picture {number} is not there: {} bytes left", rest.len()));
            };
            if let Some(at) = now.iter().zip(&layer.samples).position(|(a, b)| a != b) {
                let (x, y) = (at % layer.width, at / layer.width);
                let (a, b) = (layer.samples[at], now[at]);
                return Some(format!("picture {number} plane {plane} at {x}, {y}: {a} for {b}"));
            }
            rest = later;
        }
    }
    (!rest.is_empty()).then(|| format!("{} bytes more", rest.len()))
}

fn check(version: Version, seeds: Range<u64>) {
    let differing = |seed| {
        let film = film(seed, version, 6);
        let setup = u32::from_be_bytes(film.setup);
        difference(&film)
            .map(|own| format!("{version:?} {seed} {:?} {setup:032b}: {own}", film.size))
    };
    let all: Vec<String> = seeds.filter_map(differing).collect();
    assert!(all.is_empty(), "{} differ\n{}", all.len(), all.join("\n"));
}

#[test]
fn chance_of_version_1_is_as_ffmpeg_has_it() {
    check(Version::First, 0..24);
}

#[test]
fn chance_of_version_2_is_as_ffmpeg_has_it() {
    check(Version::Second, 0..24);
}

#[test]
fn chance_of_version_3_is_as_ffmpeg_has_it() {
    check(Version::Third, 0..24);
}

#[test]
fn chance_of_wmv_7_is_as_ffmpeg_has_it() {
    check(Version::Seven, 0..24);
}

#[test]
fn chance_of_wmv_8_is_as_ffmpeg_has_it() {
    check(Version::Eight, 0..24);
}

/// Some of these have halves of blocks that are 4 wide, where how they are rounded can be seen.
#[test]
fn chance_of_wmv_8_once_more() {
    check(Version::Eight, 224..248);
}

/// What is kept for the tests that have no `FFmpeg`, and for the fuzz target: name, version, seed, and how many pictures.
const KEPT: [(&str, Version, u64, usize); 7] = [
    ("first", Version::First, 18, 4),
    ("second", Version::Second, 18, 4),
    ("third", Version::Third, 13, 4),
    ("seven", Version::Seven, 7, 4),
    ("eight", Version::Eight, 184, 5),
    ("fine", Version::Eight, 248, 5),
    ("cuts", Version::Eight, 226, 2),
];

/// With `VC1_FILMS` set they are written.
#[test]
fn kept_films_are_those_drawn_here() {
    for (name, version, seed, count) in KEPT {
        let film = film(seed, version, count);
        assert_eq!(difference(&film), None);
        let kept = film.kept();
        let path = format!("{}/tests/older/{name}.bin", env!("CARGO_MANIFEST_DIR"));
        if std::env::var_os("VC1_FILMS").is_some() {
            std::fs::write(&path, &kept).unwrap();
        }
        assert!(std::fs::read(&path).unwrap() == kept, "{name}");
    }
}

/// How many films of each version a longer run looks at.
const MORE: u64 = 600;

#[test]
#[ignore = "for longer runs: CHANCE_FROM says which films, by thousands"]
fn chance_of_more_films() {
    let from = std::env::var("CHANCE_FROM").map_or(1, |own| own.parse().unwrap()) * 1000;
    for version in VERSIONS {
        check(version, from..from + MORE);
    }
}
