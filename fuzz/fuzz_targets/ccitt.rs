//! CCITT on arbitrary data in every variant. The first byte picks the variant, the next two the
//! width, the fourth the height (0: unknown). Never a panic; whole rows, nothing past the width,
//! and the same image when the height is what the data gave.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_ccitt::{Coding, Limits, Params, decode};

fuzz_target!(|data: &[u8]| {
    let [variant, w0, w1, rows, data @ ..] = data else { return };
    let params = Params {
        coding: match variant % 3 {
            0 => Coding::Group3,
            1 => Coding::Group3TwoD,
            _ => Coding::Group4,
        },
        columns: u32::from(u16::from_le_bytes([*w0, *w1])),
        rows: (*rows > 0).then(|| u32::from(*rows)),
        byte_align: variant & 0x40 != 0,
        lsb_first: variant & 0x80 != 0,
    };
    // Small limits: a bit can be a row, and big images only cost time.
    let limits = Limits { max_side: 1 << 16, max_pixels: 1 << 20, max_work: 1 << 28 };
    let Ok(image) = decode(data, params, limits) else { return };
    assert_eq!(image.stride, params.columns.div_ceil(8) as usize);
    assert_eq!(image.data.len(), image.stride * image.height as usize);
    assert!(image.rows <= image.height && image.consumed <= data.len());
    let past = if params.columns % 8 == 0 { 0 } else { 0xFFu8 >> (params.columns % 8) };
    assert!(image.data.chunks(image.stride).all(|row| row[row.len() - 1] & past == 0));
    if params.rows.is_none() {
        let known = decode(data, Params { rows: Some(image.rows), ..params }, limits);
        assert_eq!(known.map(|k| k.data), Ok(image.data));
    }
});
