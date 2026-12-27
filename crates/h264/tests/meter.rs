//! The work meter against the clock (docs/plan.md §3): every kind of film there is, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

mod films;

use films::{films, one};
use paranoid_h264::{Limits, Run};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// The units of a sample: a start code each, and where it begins.
fn units(sample: &[u8]) -> Vec<&[u8]> {
    let begins = |at: &usize| sample[*at..at + 3] == [0, 0, 1];
    let mut all: Vec<_> = (0..sample.len() - 3).filter(begins).collect();
    all.push(sample.len());
    all.windows(2).map(|own| &sample[own[0]..own[1]]).collect()
}

/// A film whose samples have their units of this kind so many times, as they are or cut to so many bytes.
fn repeated(name: &str, is: fn(u8) -> bool, times: usize, most: usize) -> Vec<Vec<u8>> {
    let samples = one(name).samples;
    let own = |sample: &Vec<u8>| {
        let mut out = Vec::new();
        for unit in units(sample) {
            let is_meant = is(unit[3] & 31);
            for _ in 0..if is_meant { times } else { 1 } {
                out.extend(&unit[..if is_meant { most.min(unit.len()) } else { unit.len() }]);
            }
        }
        out
    };
    samples.iter().map(own).collect()
}

/// Bits, written out one by one or as numbers of variable length (§9.1).
#[derive(Default)]
struct Out(Vec<bool>);

impl Out {
    fn put(&mut self, value: u32, bits: u32) -> &mut Self {
        self.0.extend((0..bits).rev().map(|at| value >> at & 1 == 1));
        self
    }

    fn long(&mut self, value: u32) -> &mut Self {
        let bits = (value + 1).ilog2();
        self.put(0, bits).put(value + 1, bits + 1)
    }

    /// The unit: with its end, and what keeps it from looking like a start code.
    fn unit(&self, head: u8) -> Vec<u8> {
        let mut bits = self.0.clone();
        bits.push(true);
        let mut own = vec![0, 0, 1, head];
        let mut zeros = 0;
        for byte in bits.chunks(8) {
            let byte = (0..8).fold(0, |sum, at| sum << 1 | u8::from(byte.get(at) == Some(&true)));
            if zeros >= 2 && byte <= 3 {
                own.push(3);
                zeros = 0;
            }
            own.push(byte);
            zeros = if byte == 0 { zeros + 1 } else { 0 };
        }
        own
    }
}

/// A film of `side` by `side` macroblocks whose frames say nothing but that they are as the one before; their numbers rise by `step`,
/// which leaves some out if it is not 1.
fn still(side: u32, step: u32, frames: u32) -> Vec<Vec<u8>> {
    let mut sequence = Out::default();
    // Main profile, level 5.1; numbers of 16 bits, order as stored, 16 frames held, and some may be left out.
    sequence.put(77, 8).put(0, 8).put(51, 8).long(0).long(12).long(2).long(16).put(1, 1);
    sequence.long(side - 1).long(side - 1).put(0b1100, 4);
    let mut parameters = Out::default();
    parameters.long(0).long(0).put(0, 2).long(0).long(0).long(0).put(0, 3).long(0).long(0);
    parameters.long(0).put(0, 3);
    let mut all = Vec::new();
    for at in 0..frames {
        let mut slice = Out::default();
        slice.long(0).long(if at == 0 { 2 } else { 0 }).long(0).put((at * step) & 0xFFFF, 16);
        if at == 0 {
            // A key, all of whose macroblocks are grey: made whole, with nothing left over.
            slice.long(0).put(0, 2).long(0);
            for _ in 0..side * side {
                slice.long(3).long(0).long(0).put(1, 1);
            }
            all.push([sequence.unit(0x67), parameters.unit(0x68), slice.unit(0x65)].concat());
        } else {
            slice.put(0, 3).long(0).long(side * side);
            all.push(slice.unit(0x41));
        }
    }
    all
}

fn cases() -> Vec<(String, Vec<Vec<u8>>)> {
    let is_slice = |own: u8| own == 1 || own == 5;
    let is_header = |own: u8| own == 7 || own == 8;
    let mut all: Vec<_> = films("").into_iter().map(|own| (own.name, own.samples)).collect();
    let name = "usual-420-8-cabac-kppbbibbp";
    for (what, samples) in [
        ("slices again and again", repeated(name, is_slice, 40, usize::MAX)),
        ("their headers only", repeated(name, is_slice, 10_000, 14)),
        ("parameters again and again", repeated(name, is_header, 4_000, usize::MAX)),
        ("no slices", repeated(name, is_slice, 0, 0)),
        ("empty units", vec![[0, 0, 1, 0x61].repeat(50_000); 4]),
        ("messages", vec![[0, 0, 1, 6, 1, 1, 1, 0x80].repeat(30_000); 4]),
        ("still, small", still(1, 1, 400)),
        ("still, large", still(68, 1, 24)),
        ("numbers left out", still(20, 14, 60)),
        ("all numbers left out", still(1, 60_000, 60)),
    ] {
        all.push((what.to_owned(), samples));
    }
    all
}

/// All of a film: its units.
fn read(samples: &[Vec<u8>]) -> u64 {
    let mut run = Run::new(Limits::default());
    let go = AtomicBool::new(false);
    let mut units = 0;
    for sample in samples {
        let _said = std::hint::black_box(run.push(sample));
        units += run.spent();
    }
    for at in 0..samples.len() {
        let _own = std::hint::black_box(run.picture(at, |at| &samples[at], &go));
        units += run.spent();
    }
    units
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    for (name, samples) in cases() {
        let (mut best, mut units) = (f64::MAX, 0);
        // What is too dear is timed again after a while: the machine may have been busy with something else.
        for round in 0..6 {
            if round > 0 {
                if best / units as f64 <= 4.0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(400));
            }
            for _ in 0..3 {
                // (So often that it takes some 10 ms: the time a thread has had is not told more finely.)
                units = read(&samples);
                let times = (ENOUGH / units).max(1);
                let start = on_processor();
                for _ in 0..times {
                    units = read(&samples);
                }
                best = best.min((on_processor() - start) / times as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:34} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
