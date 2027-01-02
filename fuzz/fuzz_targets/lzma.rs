//! XZ and LZMA alone: limits hold, and with less allowed the beginning of the same comes. The sums of XZ would let nothing
//! through that was changed: they are put right, where a stream and its first block have them.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_lzma::{Limits, Unpacked, unpack_lzma, unpack_xz};

/// The most bytes that are unpacked.
const MOST: usize = 1 << 20;
/// What may be done for one file: 64 million units.
const WORK: u64 = 1 << 26;

fn both(unpack: fn(&[u8], Limits) -> Unpacked, data: &[u8]) {
    let out = unpack(data, Limits { max_output: MOST, max_work: WORK });
    assert!(out.data.len() <= MOST);
    // (Filters change what is there in place, and a block whose end did not come has not been through them.)
    let half = Limits { max_output: out.data.len() / 2, max_work: WORK };
    let less = unpack(data, half);
    assert!(less.data.len() <= half.max_output);
}

fn mend(data: &mut [u8], from: usize, len: usize) {
    if let Some(own) = data.get_mut(from..)
        && let Some((own, sum)) = own.split_at_mut_checked(len)
        && let Some(sum) = sum.first_chunk_mut::<4>()
    {
        *sum = paranoid_inflate::crc32(&[own]).to_le_bytes();
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&how, data)) = data.split_first() else { return };
    if how & 1 == 0 {
        return both(unpack_lzma, data);
    }
    let mut own = data.to_vec();
    mend(&mut own, 6, 2);
    let len = own.get(12).map_or(0, |byte| usize::from(*byte) * 4);
    mend(&mut own, 12, len);
    both(unpack_xz, &own);
});
