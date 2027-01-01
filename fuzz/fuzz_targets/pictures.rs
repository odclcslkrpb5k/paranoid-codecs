//! Subtitles that are pictures, of any bytes. Never a panic; all that is shown lies within the whole, limits hold, and a decoder that is reset is
//! as new.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_subtitles::pictures::{Decoder, Event, Limits};

/// Looks at what is to be shown, and makes a number of it.
fn check(own: &Event<'_>, limits: Limits) -> u64 {
    let mut sum = u64::from(own.is_damaged) + own.until.map_or(0, |own| own.as_micros() as u64);
    assert!(own.canvas.0.max(own.canvas.1) <= limits.side);
    assert!(own.until.is_none_or(|until| own.from < until));
    for object in own.objects() {
        assert!(object.width > 0 && object.height > 0);
        assert!(
            object.x + object.width <= own.canvas.0 && object.y + object.height <= own.canvas.1
        );
        assert!(object.width as usize * object.height as usize <= limits.pixels);
        for y in 0..object.height {
            let row = object.row(y);
            assert!(row.len() == object.width as usize);
            for one in row {
                let colour = u32::from_le_bytes(object.palette[usize::from(*one)]);
                sum = sum.wrapping_mul(0x100_0000_01B3).wrapping_add(colour.into());
            }
        }
    }
    sum
}

// (The kind, how long a setup is, and then packets with two bytes before each that say how long it is.)
fuzz_target!(|data: &[u8]| {
    let Some((&[kind, long], rest)) = data.split_first_chunk() else { return };
    let limits = Limits { side: 1000, pixels: 1 << 18, memory: 1 << 18 };
    let codec = [*b"pgs ", *b"mp4s", *b"dvbs", *b"mp4s"][usize::from(kind & 3)];
    let (setup, mut rest) = rest.split_at(usize::from(long).min(rest.len()));
    let Ok(mut decoder) = Decoder::new(codec, setup, limits) else { return };
    let mut packets = Vec::new();
    while let (Some((long, after)), true) = (rest.split_first_chunk(), packets.len() < 20) {
        let (own, after) = after.split_at(usize::from(u16::from_be_bytes(*long)).min(after.len()));
        packets.push(own);
        rest = after;
    }
    let mut read = |own: &[u8]| decoder.packet(own).map(|own| check(&own, limits));
    let all: Vec<_> = packets.iter().map(|own| read(own)).collect();
    decoder.reset();
    for (own, before) in packets.iter().zip(all) {
        assert!(decoder.packet(own).map(|own| check(&own, limits)) == before);
    }
});
