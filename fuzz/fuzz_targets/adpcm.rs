//! Sound of differences, of any bytes, of every kind. Never a panic; no more than two samples to a byte, or four of Flash's; and a packet that is cut between blocks sounds
//! as the whole one.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_adpcm::Decoder;

/// All that the crate reads, as `paranoid-film` names them.
const KINDS: [[u8; 4]; 4] = [*b"ms\0\x02", *b"ms\0\x11", *b"ima4", *b"SWFA"];

fuzz_target!(|data: &[u8]| {
    let Some(([which, channels, long], rest)) = data.split_first_chunk() else { return };
    let codec = KINDS[usize::from(*which) % KINDS.len()];
    // The head of a WAV: how long a block is, 4 bits, and pairs of which the data tells some.
    let (own, packet) = rest.split_at(rest.len().min(usize::from(*which / 3) % 9));
    let mut setup = vec![0; 22];
    setup[12..14].copy_from_slice(&(u16::from(*long) * 5).to_le_bytes());
    setup[14] = 4;
    setup[20] = own.len() as u8 / 4;
    setup.extend(own);
    let Ok(mut decoder) = Decoder::new(codec, u32::from(*channels) % 10, &setup) else { return };
    let block = decoder.block();
    let whole = decoder.frame(packet).unwrap();
    let count = whole.channels;
    assert!(
        whole.samples.len().is_multiple_of(count)
            && whole.samples.len() <= if codec == *b"SWFA" { 4 } else { 2 } * packet.len()
    );
    if block == 0 {
        return;
    }
    let whole = (whole.samples.to_vec(), whole.is_damaged);
    decoder.reset();
    let (mut parts, mut is_damaged) = (Vec::new(), false);
    for own in packet.chunks(block) {
        let own = decoder.frame(own).unwrap();
        parts.extend_from_slice(own.samples);
        is_damaged |= own.is_damaged;
    }
    assert!(whole == (parts, is_damaged));
});
