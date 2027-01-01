//! Films from before VC-1, which `src/older/made.rs` drew by lot and compared with `FFmpeg`: in any order, and with parts lost, damaged or refused.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: kept films, where a failure is a test failure"
)]

use paranoid_vc1::older::{Run, Version};
use paranoid_vc1::{Error, Limits, Picture};
use std::sync::atomic::AtomicBool;

const ALL: [&str; 7] = ["first", "second", "third", "seven", "eight", "fine", "cuts"];
/// In the order of the first byte of a kept film.
const VERSIONS: [Version; 5] =
    [Version::First, Version::Second, Version::Third, Version::Seven, Version::Eight];
/// Nobody says that a picture is wanted no more.
static GO: AtomicBool = AtomicBool::new(false);

struct Film {
    version: Version,
    size: (u32, u32),
    setup: Vec<u8>,
    samples: Vec<Vec<u8>>,
}

impl Film {
    fn read(name: &str) -> Self {
        let path = format!("{}/tests/older/{name}.bin", env!("CARGO_MANIFEST_DIR"));
        let data = std::fs::read(path).unwrap();
        let mut samples = Vec::new();
        let mut rest = &data[7..];
        while let Some((len, more)) = rest.split_first_chunk() {
            let (own, more) = more.split_at(u16::from_le_bytes(*len).into());
            samples.push(own.to_vec());
            rest = more;
        }
        let size = (u32::from(data[1]) + 1, u32::from(data[2]) + 1);
        let version = VERSIONS[usize::from(data[0])];
        Self { version, size, setup: data[3..7].to_vec(), samples }
    }

    fn run(&self, limits: Limits) -> Run {
        Run::new(self.version, self.size, &self.setup, limits).unwrap()
    }

    fn get(&self, run: &mut Run, at: usize) -> Result<Option<Picture>, Error> {
        run.picture(at, |at| &self.samples[at], &GO)
    }

    fn all(&self) -> Vec<Picture> {
        let mut run = self.run(Limits::default());
        for own in &self.samples {
            assert!(run.push(own).unwrap().shows);
        }
        (0..self.samples.len()).map(|at| self.get(&mut run, at).unwrap().unwrap()).collect()
    }
}

/// A number that is another if any sample is (FNV-1a).
fn sum(pictures: &[Picture]) -> u64 {
    let samples = pictures.iter().flat_map(|own| &own.planes).flat_map(|own| &own.samples);
    samples.fold(0xCBF2_9CE4_8422_2325, |sum, own| {
        (sum ^ u64::from(*own)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// Taken on 2026-12-31, when `src/older/made.rs` had compared 600 films of each version.
const SUMS: [(&str, u64); 7] = [
    ("first", 0x6FC0_66D9_65DA_A861),
    ("second", 0x0E1B_EE19_92E5_D3DB),
    ("third", 0xA4B1_B165_4623_D672),
    ("seven", 0x12F2_20DE_22B2_66F0),
    ("eight", 0x5FE9_1063_B7FC_11D6),
    ("fine", 0x99C9_8178_C35F_8F61),
    ("cuts", 0x089A_718D_D2A3_E236),
];

#[test]
fn older_films_are_as_they_were() {
    let sums = ALL.map(|name| (name, sum(&Film::read(name).all())));
    assert_eq!(sums, SUMS);
}

#[test]
fn any_order_gives_the_same() {
    for name in ALL {
        let film = Film::read(name);
        let whole = film.all();
        assert!(whole.iter().all(|own| own.complete));
        // (Room for two frames, which is the least, or for all.)
        let frame = u64::from(film.size.0.next_multiple_of(16) * film.size.1.next_multiple_of(16));
        for frames in [2, 100] {
            let limits = Limits { max_pixels: frame * frames, ..Limits::default() };
            let mut run = film.run(limits);
            for own in &film.samples {
                let _said = run.push(own).unwrap();
            }
            for step in [1, 2, 3] {
                for at in (0..whole.len()).rev().step_by(step) {
                    assert!(film.get(&mut run, at) == Ok(Some(whole[at].clone())), "{name} {at}");
                    assert!(run.held() <= limits.max_pixels);
                }
            }
        }
    }
}

#[test]
fn what_is_lost_is_said() {
    for name in ALL {
        let film = Film::read(name);
        let mut run = film.run(Limits::default());
        let _first = run.push(&film.samples[0]).unwrap();
        // One is missing, and one that is made of it comes.
        assert!(!run.push(&[]).unwrap().shows);
        for own in &film.samples[2..] {
            let said = run.push(own).unwrap();
            if said.begins {
                break;
            }
            assert!(!said.sound, "{name}");
            let at = run.len() - 1;
            assert!(!film.get(&mut run, at).unwrap().unwrap().complete, "{name}");
        }
        // Half of a picture: the rest is as before, and it says so.
        let mut short = Film::read(name);
        let half = short.samples[0].len() / 2;
        short.samples[0].truncate(half);
        let mut run = short.run(Limits::default());
        let _first = run.push(&short.samples[0]).unwrap();
        assert!(!short.get(&mut run, 0).unwrap().unwrap().complete, "{name}");
    }
}

/// WMV 8 has pictures of another kind, which nobody has described: 1 bit for a picture made of nothing else, 7 that say nothing, 5 of the scale and 1 for
/// them.
const OTHER: [u8; 4] = [0b0000_0000, 0b0100_0100, 0, 0];

#[test]
fn pictures_of_the_other_kind_are_refused_at_once() {
    let film = Film::read("eight");
    // (The bit that says that there are such.)
    let mut setup = film.setup.clone();
    setup[2] |= 0b0001_0000;
    let mut run = Run::new(film.version, film.size, &setup, Limits::default()).unwrap();
    assert!(matches!(run.push(&OTHER), Err(Error::Unsupported(_))));
    assert_eq!(run.len(), 1);
    assert_eq!(film.get(&mut run, 0), Ok(None));
    // Where there are none, the same bit says something else.
    let mut run = film.run(Limits::default());
    assert!(run.push(&OTHER).unwrap().begins);
}

#[test]
fn limits_and_wishes_are_kept() {
    let film = Film::read("eight");
    let few = Limits { max_pixels: 100, ..Limits::default() };
    assert!(matches!(
        Run::new(film.version, film.size, &film.setup, few),
        Err(Error::TooLarge { .. })
    ));
    assert!(Run::new(film.version, (0, 5), &film.setup, Limits::default()).is_err());
    assert_eq!(
        Run::new(film.version, film.size, &[], Limits::default()).err(),
        Some(Error::Truncated)
    );
    let mut run = film.run(Limits { max_work: 5000, ..Limits::default() });
    let _first = run.push(&film.samples[0]).unwrap();
    assert_eq!(film.get(&mut run, 0), Err(Error::WorkLimit));
    let mut run = film.run(Limits::default());
    let _first = run.push(&film.samples[0]).unwrap();
    let stop = AtomicBool::new(true);
    assert_eq!(run.picture(0, |at| &film.samples[at], &stop), Err(Error::Stopped));
    assert!(film.get(&mut run, 0).unwrap().unwrap().complete);
}

#[test]
fn names_of_films() {
    for (name, version) in [
        (*b"MPG4", Version::First),
        (*b"mp42", Version::Second),
        (*b"DIV3", Version::Third),
        (*b"wmv1", Version::Seven),
        (*b"WMV2", Version::Eight),
    ] {
        assert_eq!(Version::of(name), Some(version));
    }
    assert_eq!(Version::of(*b"WMV3"), None);
}
