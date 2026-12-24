//! `DirectDraw` surfaces as the tests make them.

/// How a file says what its pixels are.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Said {
    /// Four letters, or a number in their place.
    Named([u8; 4]),
    /// DXGI's number, and what alpha is.
    Numbered(u32, u32),
    /// Flags, bits, and masks of red, green, blue and alpha.
    Bits(u32, u32, [u32; 4]),
}

/// A file, of pictures in so many sizes.
pub(crate) fn file(said: Said, size: (u32, u32), levels: u32, pixels: &[u8]) -> Vec<u8> {
    let mut head = [0u32; 31];
    [head[0], head[1], head[2], head[3], head[6]] = [124, 0x1007, size.1, size.0, levels];
    head[18] = 32;
    let mut more = Vec::new();
    match said {
        Said::Named(name) => [head[19], head[20]] = [4, u32::from_le_bytes(name)],
        Said::Numbered(number, alpha) => {
            [head[19], head[20]] = [4, u32::from_le_bytes(*b"DX10")];
            more.extend([number, 3, 0, 1, alpha].into_iter().flat_map(u32::to_le_bytes));
        }
        Said::Bits(flags, bits, [red, green, blue, alpha]) => {
            [head[19], head[21]] = [flags, bits];
            [head[22], head[23], head[24], head[25]] = [red, green, blue, alpha];
        }
    }
    let head: Vec<u8> = head.into_iter().flat_map(u32::to_le_bytes).collect();
    [&b"DDS "[..], &head, &more, pixels].concat()
}

/// Bytes without order.
pub(crate) fn noise(len: usize, seed: u32) -> Vec<u8> {
    let mut v = seed.wrapping_mul(0x9E37_79B9) | 1;
    let next = || {
        v ^= v << 13;
        v ^= v >> 17;
        v ^= v << 5;
        v.to_le_bytes()[2]
    };
    std::iter::repeat_with(next).take(len).collect()
}
