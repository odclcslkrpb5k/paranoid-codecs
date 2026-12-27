//! ALAC sound of any bytes. Never a panic; every sample has as many bits as is said, there are no more than a frame can have, and a frame needs no
//! other.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_alac::Decoder;

/// Frames for a decoder at the most.
const FRAMES: usize = 24;
/// How long what a file says of its sound is.
const HEAD: usize = 24;

fuzz_target!(|data: &[u8]| {
    let Some((head, mut rest)) = data.split_at_checked(HEAD) else { return };
    let Ok(mut decoder) = Decoder::new(head) else { return };
    let mut other = decoder.clone();
    let info = *decoder.info();
    let up = 32 - info.depth;
    for _ in 0..FRAMES {
        // Each after two bytes of how long it is.
        let Some((size, more)) = rest.split_first_chunk() else { return };
        let (own, more) = more.split_at(usize::from(u16::from_be_bytes(*size)).min(more.len()));
        let frame = decoder.frame(own);
        assert_eq!(frame.places.len(), info.channels);
        assert!(frame.samples.len() <= info.long as usize * info.channels);
        assert!(frame.samples.iter().all(|own| own << up >> up == *own));
        assert!(!frame.is_damaged || frame.samples.iter().all(|own| *own == 0));
        assert!(other.frame(own) == frame);
        other.frame(&[]);
        rest = more;
    }
});
