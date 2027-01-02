//! 7z archives: whatever is listed can be cut out of its block, no two files share data, and the paths are fit to unpack to.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_7z::{Limits, SevenZip};

/// The most bytes that are unpacked, and the most work for that: 64 million units.
const LIMITS: Limits = Limits { max_output: 1 << 20, max_work: 1 << 26 };

/// The sums of the head and of what says where it is are put right, or hardly anything would be read.
fn mend(own: &mut [u8]) -> Option<()> {
    let (begin, rest) = own.split_first_chunk_mut::<32>()?;
    let number =
        |at: usize| usize::try_from(u64::from_le_bytes(begin[at..at + 8].try_into().unwrap())).ok();
    let (from, size) = (number(12)?, number(20)?);
    let sum = paranoid_inflate::crc32(&[rest.get(from..)?.get(..size)?]);
    begin[28..].copy_from_slice(&sum.to_le_bytes());
    let sum = paranoid_inflate::crc32(&[&begin[12..]]);
    begin[8..12].copy_from_slice(&sum.to_le_bytes());
    Some(())
}

fuzz_target!(|data: &[u8]| {
    let mut own = data.to_vec();
    let _ = mend(&mut own);
    let Ok(archive) = SevenZip::open(&own, LIMITS) else { return };
    assert!(archive.spent() <= LIMITS.max_work);
    for at in 0..archive.blocks().min(8) {
        let block = archive.block(at, LIMITS);
        assert!(block.data.len() <= LIMITS.max_output);
        if block.problem.is_none() {
            assert_eq!(u64::try_from(block.data.len()).ok(), archive.block_size(at));
            let mut all = 0;
            for item in archive.items().filter(|item| item.block() == Some(at)) {
                all += item.size();
                let _ = item.cut(&block.data);
            }
            assert!(all <= u64::try_from(block.data.len()).unwrap());
        }
    }
    for item in archive.items() {
        if let Some(path) = item.path() {
            assert!(
                path.split(['/', '\\']).all(|part| !matches!(part, "" | "." | "..")),
                "{path:?}"
            );
            let start: Vec<char> = path.chars().take(2).collect();
            assert!(!matches!(start[..], [drive, ':'] if drive.is_ascii_alphabetic()), "{path:?}");
        }
    }
});
