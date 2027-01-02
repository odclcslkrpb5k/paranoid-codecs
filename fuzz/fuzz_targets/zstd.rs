//! Zstandard: limits hold, and with less allowed the beginning of the same comes.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_zstd::{Limits, unpack};

/// The most bytes that are unpacked.
const MOST: usize = 1 << 20;
/// What may be done for one file: 64 million units.
const WORK: u64 = 1 << 26;

fuzz_target!(|data: &[u8]| {
    let out = unpack(data, Limits { max_output: MOST, max_work: WORK });
    assert!(out.data.len() <= MOST);
    assert!(out.problem.is_some() || out.frames > 0 || out.skipped > 0);
    let half = Limits { max_output: out.data.len() / 2, max_work: WORK };
    let less = unpack(data, half);
    assert!(less.data.len() <= half.max_output && out.data.starts_with(&less.data));
});
