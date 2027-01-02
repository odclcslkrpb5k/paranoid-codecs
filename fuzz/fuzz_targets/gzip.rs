//! Gzip: limits hold, and what is called whole is what another inflate makes of it.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_gzip::{Limits, unpack};

/// The most bytes that are unpacked.
const MOST: usize = 1 << 20;
/// What may be done for one file: 64 million units.
const WORK: u64 = 1 << 26;

fuzz_target!(|data: &[u8]| {
    let out = unpack(data, Limits { max_output: MOST, max_work: WORK });
    assert!(out.data.len() <= MOST);
    // Less is allowed, and what comes is the beginning of the same.
    let half = Limits { max_output: out.data.len() / 2, max_work: WORK };
    let less = unpack(data, half);
    assert!(less.data.len() <= half.max_output && out.data.starts_with(&less.data));
    if out.problem.is_none() && out.members == 1 && data[3] == 0 {
        let end = data.len() - out.behind;
        let other = miniz_oxide::inflate::decompress_to_vec_with_limit(&data[10..end], MOST);
        assert!(other.is_ok_and(|other| other == out.data));
    }
});
