//! Tar archives: whatever is listed lies in the archive, no two share data, and the paths are fit to unpack to.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_tar::{Oddity, Tar};

/// What may be done for one file: 64 million units.
const WORK: u64 = 1 << 26;

fuzz_target!(|data: &[u8]| {
    // Sums are seldom right by chance: the last byte says whether those of all blocks that look like heads are put right.
    let Some((&how, rest)) = data.split_last() else { return };
    let mut own = rest.to_vec();
    if how & 1 == 1 {
        for block in own.as_chunks_mut::<512>().0 {
            if block[148..156].iter().any(|&b| b != 0) {
                block[148..156].fill(b' ');
                let sum: u32 = block.iter().map(|&b| u32::from(b)).sum();
                block[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
            }
        }
    }
    let Ok(tar) = Tar::open(&own, WORK) else { return };
    assert!(tar.spent() <= WORK);
    let begin = own.as_ptr().addr();
    let mut last = 0;
    for item in tar.items() {
        if let Ok(data) = item.data() {
            assert!(data.is_empty() || u64::try_from(data.len()) == Ok(item.size()));
            if !data.is_empty() {
                let at = data.as_ptr().addr() - begin;
                assert!(at >= last + 512 && at % 512 == 0, "data at {at} behind {last}");
                last = at + data.len();
                assert!(last <= own.len());
            }
        }
        assert_eq!(
            item.oddities().has(Oddity::NotText),
            str::from_utf8(&item.raw_name().unwrap()).is_err()
        );
        if let Ok(Some(path)) = item.path() {
            let fits = |part: &str| !matches!(part, "" | "." | "..");
            assert!(
                path.split(['/', '\\']).all(|part| part != "..") && path.split('/').all(fits),
                "{path:?}"
            );
            let start: Vec<char> = path.chars().take(2).collect();
            assert!(!matches!(start[..], [drive, ':'] if drive.is_ascii_alphabetic()), "{path:?}");
        }
    }
});
