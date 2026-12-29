//! Sound of one bit a sample, of any bytes, packed or not. Never a panic; as many samples as there are bytes, or as a packed frame has; and after a reset
//! the same. The first byte says how it is stored and how many channels it has, and the second how long a packed frame is.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_dsd::{Decoder, Form};

fuzz_target!(|data: &[u8]| {
    let [kind, long, packet @ ..] = data else { return };
    let form = if kind & 8 == 0 { Form::Packed } else { Form::Plain };
    let long = 4 * (1 + usize::from(*long));
    let channels = usize::from(kind % 8);
    let Ok(mut decoder) = Decoder::new(form, channels as u32, 75 * long as u32) else { return };
    let first = decoder.frame(packet).unwrap();
    let count = if form == Form::Packed { long } else { packet.len() / channels } * channels;
    assert!(first.samples.len() == count && first.bits.len() == count);
    assert!(first.samples.iter().all(|own| own.unsigned_abs() < 1 << 23));
    let first = (first.samples.to_vec(), first.is_damaged);
    decoder.reset();
    let again = decoder.frame(packet).unwrap();
    assert!((again.samples, again.is_damaged) == (&first.0[..], first.1));
});
