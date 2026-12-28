//! Packed fonts: never a panic, never past the limits. If the first byte is 0, outlines taken apart follow, which are put into
//! a WOFF2 that is right otherwise, so that Brotli is no wall before them.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_woff::{Limits, unpack};

/// The most of a stream that is not packed: a length of 16 bits.
const PIECE: usize = 1 << 16;

/// A WOFF2 with outlines, their places, metrics that are left out, and what those go by.
fn packed(outlines: &[u8]) -> Vec<u8> {
    let count = usize::from(outlines.get(5).copied().unwrap_or(0));
    let is_long = outlines.get(7).is_some_and(|byte| byte & 1 == 1);
    let mut hhea = [0; 36];
    hhea[35] = 1;
    let metrics = [vec![3, 1, 2], vec![0; 8]].concat();
    let stream = [outlines, &[0; 54], &hhea, &metrics].concat();
    let long = |n: usize| [(n >> 14) as u8 | 128, (n >> 7) as u8 | 128, n as u8 & 127];
    // (A length may not begin with nothing: that is said in fewer bytes.)
    let long = |n: usize| {
        let bytes = long(n);
        bytes[bytes.iter().take(2).take_while(|byte| **byte == 128).count()..].to_vec()
    };
    let places = (count + 1) * if is_long { 4 } else { 2 };
    let directory = [
        vec![10, 1],
        long(outlines.len()),
        vec![11],
        long(places),
        vec![1, 54, 2, 36, 3 | 1 << 6, 4],
        long(metrics.len()),
    ]
    .concat();
    let bits = ((stream.len() as u32 - 1) << 3 | 1 << 19) << 1;
    let brotli = [&bits.to_le_bytes()[..3], &stream, &[3]].concat();
    let mut out = b"wOF2\0\x01\0\0\0\0\0\0\0\x05\0\0\0\0\0\0".to_vec();
    out.extend((brotli.len() as u32).to_be_bytes());
    out.extend([0; 24]);
    [out, directory, brotli].concat()
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_bytes: 1 << 20, max_work: 1 << 24 };
    let made = match data.split_first() {
        Some((0, outlines)) if outlines.len() < PIECE - 200 => Some(packed(outlines)),
        _ => None,
    };
    let mut work = 0;
    if let Ok(font) = unpack(made.as_deref().unwrap_or(data), limits, &mut work) {
        assert!(font.len() <= limits.max_bytes && work <= limits.max_work);
        assert!(font.len().is_multiple_of(4), "tables are filled up");
    }
});
