//! The films of this folder, which `src/made.rs` drew by lot: what is in each is chance, and all of it is valid.

#![allow(dead_code, reason = "each test file uses a part of it")]

use paranoid_vc1::{Error, Limits, Picture, Run};
use std::sync::atomic::AtomicBool;

pub(crate) const ALL: [&str; 9] =
    ["simple", "main", "old", "flat", "advanced", "slices", "interlaced", "fields", "frames"];

/// Nobody says that a picture is wanted no more.
pub(crate) static GO: AtomicBool = AtomicBool::new(false);

pub(crate) struct Film {
    /// What is said before all samples: four bytes and a size, or headers with start codes.
    pub(crate) head: Vec<u8>,
    pub(crate) size: Option<(u32, u32)>,
    pub(crate) samples: Vec<Vec<u8>>,
}

impl Film {
    pub(crate) fn read(name: &str) -> Self {
        let short = matches!(name, "simple" | "main" | "old" | "flat");
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/films");
        let path = format!("{folder}/{name}.{}.bin", if short { "rcv" } else { "vc1" });
        let data = std::fs::read(path).unwrap();
        if short { Self::short(&data) } else { Self::advanced(&data) }
    }

    /// One of the simple or the main profile (annex L).
    fn short(data: &[u8]) -> Self {
        let long = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        let mut samples = Vec::new();
        let mut at = 36;
        while at < data.len() {
            let len = usize::try_from(long(at)).unwrap();
            samples.push(data[at + 8..at + 8 + len].to_vec());
            at += 8 + len;
        }
        Self { head: data[8..12].to_vec(), size: Some((long(16), long(12))), samples }
    }

    /// One of the advanced profile: each sample begins with the start code of a picture.
    fn advanced(data: &[u8]) -> Self {
        let places = |own: &[u8]| own == [0, 0, 1, 0x0D];
        let mut starts: Vec<usize> =
            data.windows(4).zip(0..).filter_map(|(own, at)| places(own).then_some(at)).collect();
        starts.push(data.len());
        let samples = starts.windows(2).map(|own| data[own[0]..own[1]].to_vec()).collect();
        Self { head: data[..starts[0]].to_vec(), size: None, samples }
    }

    pub(crate) fn run(&self, limits: Limits) -> Run {
        let mut run = Run::new(limits);
        match self.size {
            Some(size) => run.setup_simple(&self.head, size).unwrap(),
            None => run.setup(&self.head).unwrap(),
        }
        run
    }

    /// All samples given, whatever is said of them.
    pub(crate) fn given(&self, limits: Limits) -> Run {
        let mut run = self.run(limits);
        for sample in &self.samples {
            let _said = run.push(sample);
        }
        assert_eq!(run.len(), self.samples.len());
        run
    }

    pub(crate) fn get(&self, run: &mut Run, at: usize) -> Result<Option<Picture>, Error> {
        run.picture(at, |at| &self.samples[at], &GO)
    }

    /// How many pixels a frame has as it is held.
    pub(crate) fn frame(&self) -> u64 {
        let mut run = self.given(Limits::default());
        self.get(&mut run, 0).unwrap();
        run.held()
    }
}
