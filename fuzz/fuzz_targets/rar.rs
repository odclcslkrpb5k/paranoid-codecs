//! RAR archives: whatever is listed can be cut out of its block, no two files share data, and the paths are fit to unpack to.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_rar::{Limits, Rar};

/// The most bytes that are unpacked, and the most work for that: 4 million units, also enough for a model of 15 MB.
const LIMITS: Limits = Limits { max_output: 1 << 18, max_work: 1 << 22 };

/// Reads a number of RAR 5.
fn number(rest: &[u8], at: &mut usize) -> Option<usize> {
    let mut out = 0usize;
    for shift in [0, 7, 14, 21] {
        let own = *rest.get(*at)?;
        *at += 1;
        out |= usize::from(own & 127) << shift;
        if own < 128 {
            return Some(out);
        }
    }
    None
}

/// The sums of all heads and of the blocks of packed data are put right, or hardly anything would be read.
fn mend_new(mut rest: &mut [u8]) -> Option<()> {
    loop {
        let (sum, own) = rest.split_first_chunk_mut::<4>()?;
        let mut at = 0;
        let size = number(own, &mut at)?;
        let end = at + size;
        *sum = paranoid_inflate::crc32(&[own.get(..end)?]).to_le_bytes();
        number(own, &mut at)?;
        let flags = number(own, &mut at)?;
        if flags & 1 != 0 {
            number(own, &mut at)?;
        }
        let packed = if flags & 2 != 0 { number(own, &mut at)? } else { 0 };
        let (mut data, after) = own.get_mut(end..)?.split_at_mut_checked(packed)?;
        while let Some(&mut [flags, ref mut sum, a, b, c]) = data.first_chunk_mut::<5>() {
            let (size, head) = match flags >> 3 & 3 {
                0 => ([a, 0, 0], 3),
                1 => ([a, b, 0], 4),
                _ => ([a, b, c], 5),
            };
            *sum = 0x5A ^ flags ^ size[0] ^ size[1] ^ size[2];
            let len = u32::from_le_bytes([size[0], size[1], size[2], 0]);
            let Some(more) = data.get_mut(head + usize::try_from(len).ok()?..) else { break };
            data = more;
        }
        rest = after;
    }
}

fn mend_old(mut rest: &mut [u8]) -> Option<()> {
    loop {
        let &mut [_, _, kind, low, high, c, d] = rest.first_chunk_mut::<7>()?;
        let size = usize::from(u16::from_le_bytes([c, d]));
        let sum = paranoid_inflate::crc32(&[rest.get(2..size)?]).to_le_bytes();
        rest[..2].copy_from_slice(&sum[..2]);
        let has_data = kind == 0x74 || kind == 0x7A || high & 0x80 != 0;
        let packed = rest.get(7..11).filter(|_| has_data && low < 255);
        let packed = packed.map_or(0, |own| u32::from_le_bytes(own.try_into().unwrap()));
        rest = rest.get_mut(size.max(7)..)?.get_mut(usize::try_from(packed).ok()?..)?;
    }
}

fuzz_target!(|data: &[u8]| {
    let mut own = data.to_vec();
    // Each signature begins a volume.
    let is_begin = |at: &usize| own[*at..].starts_with(b"Rar!\x1A\x07");
    let begins: Vec<usize> = (0..own.len()).filter(is_begin).take(4).collect();
    let mut volumes = Vec::new();
    let mut rest = own.as_mut_slice();
    for (at, begin) in begins.iter().enumerate() {
        let end = begins.get(at + 1).copied().unwrap_or(data.len());
        let (volume, after) = if at == 0 {
            let (volume, after) = rest.split_at_mut(end);
            (&mut volume[*begin..], after)
        } else {
            rest.split_at_mut(end - begin)
        };
        rest = after;
        if volume.get(6) == Some(&0) {
            let _ = mend_old(&mut volume[7..]);
        } else {
            let _ = volume.get_mut(8..).and_then(mend_new);
        }
        volumes.push(&*volume);
    }
    let Ok(archive) = Rar::open(&volumes, LIMITS) else { return };
    assert!(archive.spent() <= LIMITS.max_work);
    for at in 0..archive.blocks().min(4) {
        let block = archive.block(at, LIMITS);
        assert!(block.data.len() <= LIMITS.max_output);
        if block.problem.is_none() {
            assert_eq!(u64::try_from(block.data.len()).ok(), archive.block_size(at));
            let mut all = 0;
            for item in archive.items().filter(|item| item.block() == Some(at)) {
                all += item.size();
                let _ = item.cut(&block.data);
            }
            assert_eq!(all, u64::try_from(block.data.len()).unwrap());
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
