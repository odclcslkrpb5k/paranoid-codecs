//! Copied from <https://github.com/odclcslkrpb5k/mainsheet/blob/ef1998bbcdab5b9c58c600640dc524f044f2bb8c/fuzz/fuzz_targets/inflate.rs>
//! (MIT, the same owner); the crate renamed (docs/provenance.md).
//!
//! Inflate against miniz_oxide: never past the limit, and wherever both decode cleanly they agree.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let limit = 1 << 20;
    let ours = paranoid_inflate::inflate(data, limit);
    assert!(ours.data.len() <= limit);
    if ours.problem.is_none()
        && let Ok(theirs) = miniz_oxide::inflate::decompress_to_vec_with_limit(data, limit)
    {
        assert_eq!(ours.data, theirs, "inflate disagrees with miniz_oxide");
    }
    let wrapped = paranoid_inflate::zlib(data, limit);
    assert!(wrapped.data.len() <= limit);
    // The same stream cut into parts (at points the first byte chooses) inflates as the whole.
    let step = usize::from(data.first().copied().unwrap_or(1)).max(1);
    let parts: Vec<&[u8]> = data.chunks(step).collect();
    let options = paranoid_inflate::Options {
        limit,
        max_work: u64::MAX,
        reserve: 0,
        verify: true,
        accept_raw: true,
    };
    let split = paranoid_inflate::zlib_parts(&parts, options, &mut 0);
    assert_eq!(split, wrapped, "a stream in parts inflates differently from the whole");
});
