//! Films drawn by lot (`src/picture/made.rs`), 96 by 64, and what the reference decoder makes of them.
#![expect(
    clippy::unwrap_used,
    clippy::disallowed_methods,
    reason = "a test: made films, where a failure is a test failure"
)]
#![allow(dead_code, reason = "each test uses some of it")]

use paranoid_h264::{Picture, Samples, cut};

/// One film: a sample for each frame, and the digest of its pictures.
pub(crate) struct Film {
    pub(crate) name: String,
    pub(crate) samples: Vec<Vec<u8>>,
    pub(crate) digest: u64,
}

/// All that there are, or those whose names have this in them.
pub(crate) fn films(part: &str) -> Vec<Film> {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/films");
    let list = std::fs::read_to_string(format!("{folder}/list.txt")).unwrap();
    let lines = list.lines().filter(|own| own.contains(part));
    let all: Vec<_> = lines
        .map(|line| {
            let mut words = line.split(' ');
            let name = words.next().unwrap().to_owned();
            let digest = u64::from_str_radix(words.next().unwrap(), 16).unwrap();
            let data = std::fs::read(format!("{folder}/{name}.bin")).unwrap();
            let samples = cut(&data)
                .unwrap()
                .into_iter()
                .map(|own| data.get(own).unwrap().to_vec())
                .collect();
            Film { name, samples, digest }
        })
        .collect();
    assert!(!all.is_empty(), "no film is named {part}");
    all
}

/// One film, by its whole name.
pub(crate) fn one(name: &str) -> Film {
    films(name).into_iter().find(|own| own.name == name).unwrap()
}

/// FNV-1a, of 64 bits (<http://www.isthe.com/chongo/tech/comp/fnv/>): enough to tell pictures that differ, and a few lines long.
#[derive(Debug)]
pub(crate) struct Digest(pub(crate) u64);

impl Digest {
    /// What it begins with, and what it is multiplied by for each byte.
    const FIRST: u64 = 0xCBF2_9CE4_8422_2325;
    const BY: u64 = 0x0100_0000_01B3;

    pub(crate) fn new() -> Self {
        Self(Self::FIRST)
    }

    pub(crate) fn add(&mut self, own: &Picture) {
        let mut one = |own: u8| self.0 = (self.0 ^ u64::from(own)).wrapping_mul(Self::BY);
        for plane in &own.planes {
            match &plane.samples {
                Samples::Narrow(own) => own.iter().for_each(|own| one(*own)),
                Samples::Wide(own) => {
                    own.iter().flat_map(|own| own.to_le_bytes()).for_each(&mut one);
                }
            }
        }
    }
}

/// Numbers drawn by lot, always the same for a seed (`splitmix64`).
pub(crate) struct Lot(pub(crate) u64);

impl Lot {
    pub(crate) fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut own = self.0;
        own = (own ^ own >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        own = (own ^ own >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
        usize::try_from((own ^ own >> 31) % u64::try_from(most).unwrap()).unwrap()
    }
}
