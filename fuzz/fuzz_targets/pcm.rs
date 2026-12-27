//! Plain sound of any bytes, of every kind. Never a panic, every sample has as many bits as is said and is a number, and there are no more than the
//! bytes have.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_pcm::{Decoder, Kind, Samples};

/// The kinds that films have, and what sets each up.
const KINDS: [([u8; 4], u32, &[u8]); 14] = [
    (*b"raw ", 8, &[]),
    (*b"twos", 8, &[]),
    (*b"twos", 16, &[]),
    (*b"sowt", 16, &[]),
    (*b"in24", 0, &[]),
    (*b"in24", 0, &[0, 1]),
    (*b"in32", 0, &[]),
    (*b"ipcm", 0, &[0, 0, 0, 0, 1, 32]),
    (*b"fl32", 0, &[]),
    (*b"fl64", 0, &[0, 1]),
    (*b"alaw", 0, &[]),
    (*b"ulaw", 0, &[]),
    (*b"dvdp", 0, &[]),
    (*b"blup", 0, &[]),
];

fuzz_target!(|data: &[u8]| {
    let Some(([which, channels], mut rest)) = data.split_first_chunk() else { return };
    let (codec, bits, setup) = KINDS[usize::from(*which) % KINDS.len()];
    let kind = Kind::of(codec, bits, Some(setup)).unwrap();
    let Ok(mut decoder) = Decoder::new(kind, u32::from(*channels)) else { return };
    let mut before = 0;
    while let Some((size, more)) = rest.split_first() {
        let (own, more) = more.split_at(usize::from(*size).min(more.len()));
        let frame = decoder.frame(own).unwrap();
        let count = match frame.samples {
            Samples::Whole { depth, own } => {
                let up = 32 - depth;
                assert!(own.iter().all(|own| own << up >> up == *own));
                own.len()
            }
            Samples::Real(own) => {
                assert!(own.iter().all(|own| own.is_finite()));
                own.len()
            }
            _ => 0,
        };
        assert!(count == 0 || count % frame.places.len() == 0);
        assert!(count <= own.len() + before);
        // (What a DVD's packet leaves is counted with the next.)
        before = own.len() + before - count;
        rest = more;
    }
});
