//! Opus sound of any bytes. Never a panic, and never without an end; every sample is a number, there are as many as the packet is long, and
//! what was reset is as good as new.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_opus::{Decoder, Frame};

/// Packets for a decoder at the most: 255 streams of 120 ms each are seconds of work, all paid for by their bytes but slow to try.
const PACKETS: usize = 24;

fn own(frame: &Frame<'_>, count: usize) -> (bool, Vec<u32>) {
    assert!(frame.samples.iter().all(|own| own.is_finite()));
    assert_eq!(frame.places.len(), count);
    // (2.5 to 120 ms, in steps of 2.5.)
    let each = frame.samples.len() / count;
    assert!(each * count == frame.samples.len() && (120..=5760).contains(&each) && each % 120 == 0);
    (frame.is_damaged, frame.samples.iter().map(|own| own.to_bits()).collect())
}

/// Packets, each after two bytes of how long it is; the last one is what is left.
fn packets(mut rest: &[u8]) -> Vec<&[u8]> {
    let mut all = Vec::new();
    while let Some((size, more)) = rest.split_first_chunk() {
        let size = usize::from(u16::from_le_bytes(*size)).min(more.len());
        let (own, more) = more.split_at(size);
        all.push(own);
        rest = more;
        if all.len() == PACKETS {
            break;
        }
    }
    all
}

fuzz_target!(|data: &[u8]| {
    // How long what a file says of its stream is, and that. (0 and 1: nothing, for one channel or two.)
    let Some((size, rest)) = data.split_first() else { return };
    let (head, rest) = rest.split_at(rest.len().min(usize::from(size & !1)));
    let decoder = if head.is_empty() { Decoder::plain(size & 1 == 1) } else { Decoder::new(head) };
    let Ok(mut decoder) = decoder else { return };
    let count = decoder.places().len();
    let packets = packets(rest);
    let first: Vec<_> = packets.iter().map(|own_| own(&decoder.frame(own_), count)).collect();
    decoder.reset();
    for (packet, first) in packets.iter().zip(first) {
        assert!(own(&decoder.frame(packet), count) == first);
    }
});
