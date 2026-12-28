//! GSM of any bytes, in both packings. Never a panic; as many samples as there are whole frames that begin as they should; and a packet that is cut
//! between frames sounds as the whole one.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_gsm::Decoder;

fuzz_target!(|data: &[u8]| {
    let Some((which, packet)) = data.split_first() else { return };
    let codec = if which % 2 == 0 { *b"agsm" } else { *b"ms\0\x31" };
    // (Few bytes begin a frame as they should by chance.)
    let mut packet = packet.to_vec();
    let mut decoder = Decoder::new(codec).unwrap();
    let (long, samples) = decoder.block();
    if which % 4 == 0 {
        packet.iter_mut().step_by(long).for_each(|own| *own = *own & 15 | 0xD0);
    }
    let whole = decoder.frame(&packet).unwrap();
    assert!(whole.samples.len() <= packet.len() / long * samples);
    assert!(whole.is_damaged || whole.samples.len() == packet.len() / long * samples);
    let whole = (whole.samples.to_vec(), whole.is_damaged);
    decoder.reset();
    let (mut parts, mut is_damaged) = (Vec::new(), false);
    for own in packet.chunks(long) {
        let own = decoder.frame(own).unwrap();
        parts.extend_from_slice(own.samples);
        is_damaged |= own.is_damaged;
    }
    assert!(whole == (parts, is_damaged));
});
