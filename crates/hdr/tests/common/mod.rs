//! Radiance pictures as the tests make them.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: small files made here, where a failure is a test failure"
)]

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Packing {
    None,
    /// So many of the pixel before.
    Old,
    /// Each colour by itself. (Rows of 8 pixels and more.)
    New,
}

/// Pixels without order: runs of the same, of all lengths, and of every exponent.
pub(crate) fn light(len: usize, seed: u32) -> Vec<[u8; 4]> {
    let mut v = seed.wrapping_mul(0x9E37_79B9) | 1;
    let mut next = || {
        v ^= v << 13;
        v ^= v >> 17;
        v ^= v << 5;
        v.to_be_bytes()
    };
    let mut out = Vec::new();
    while out.len() < len {
        let ([how, count, ..], mut pixel) = (next(), next());
        // (What would be a run is no pixel.)
        if pixel.starts_with(&[1; 3]) {
            pixel[0] = 2;
        }
        let count = if how % 4 == 0 { usize::from(count) * 3 } else { 1 };
        out.extend(std::iter::repeat_n(pixel, count.max(1).min(len - out.len())));
    }
    out
}

fn old(row: &[[u8; 4]], out: &mut Vec<u8>) {
    let mut rest = row;
    while let Some(first) = rest.first() {
        let same = rest.iter().take_while(|&pixel| pixel == first).count();
        out.extend(first);
        // (Its digits, the lowest first.)
        let mut more = same - 1;
        while more > 0 {
            out.extend([1, 1, 1, u8::try_from(more & 255).unwrap()]);
            more >>= 8;
        }
        rest = &rest[same..];
    }
}

fn new(row: &[[u8; 4]], out: &mut Vec<u8>) {
    out.extend([2, 2]);
    out.extend(u16::try_from(row.len()).unwrap().to_be_bytes());
    for which in 0..4 {
        let plane: Vec<u8> = row.iter().filter_map(|pixel| pixel.get(which)).copied().collect();
        let mut rest = &plane[..];
        while let Some(&first) = rest.first() {
            let same = rest.iter().take(127).take_while(|&&v| v == first).count();
            let len = if same > 2 { same } else { rest.len().min(100) };
            if same > 2 {
                out.extend([u8::try_from(128 + len).unwrap(), first]);
            } else {
                out.push(u8::try_from(len).unwrap());
                out.extend(&rest[..len]);
            }
            rest = &rest[len..];
        }
    }
}

/// A file, of rows this long.
pub(crate) fn file(size: &str, len: usize, pixels: &[[u8; 4]], packing: Packing) -> Vec<u8> {
    let head = format!("#?RADIANCE\n# made here\nFORMAT=32-bit_rle_rgbe\n\n{size}\n");
    let mut out = head.into_bytes();
    for row in pixels.chunks(len) {
        match packing {
            Packing::None => out.extend(row.as_flattened()),
            Packing::Old => old(row, &mut out),
            Packing::New if len < 8 => out.extend(row.as_flattened()),
            Packing::New => new(row, &mut out),
        }
    }
    out
}
