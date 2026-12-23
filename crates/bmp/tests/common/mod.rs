//! Bitmaps as the tests make them.

/// A file of this second header and what comes after it: a header of 40 bytes, 24 bits a pixel unless said.
pub(crate) fn file(
    size: (i32, i32),
    bits: u16,
    packing: u32,
    colours: &[u8],
    pixels: &[u8],
) -> Vec<u8> {
    let own = bitmap(size, bits, packing, colours, &[]);
    let long = |v: usize| u32::try_from(v).unwrap_or(u32::MAX).to_le_bytes();
    let head = [&b"BM"[..], &long(14 + own.len() + pixels.len()), &[0; 4], &long(14 + own.len())];
    [head.concat(), own, pixels.to_vec()].concat()
}

/// The same without the file's own header, as icons have it.
pub(crate) fn bitmap(
    size: (i32, i32),
    bits: u16,
    packing: u32,
    colours: &[u8],
    pixels: &[u8],
) -> Vec<u8> {
    let count = u32::try_from(colours.len() / 4).unwrap_or(0);
    let mut out = 40u32.to_le_bytes().to_vec();
    out.extend([size.0.to_le_bytes(), size.1.to_le_bytes()].concat());
    out.extend([&1u16.to_le_bytes()[..], &bits.to_le_bytes(), &packing.to_le_bytes()].concat());
    out.extend([0; 12]);
    out.extend(if packing == 3 || bits > 8 { 0 } else { count }.to_le_bytes());
    out.extend([0; 4]);
    [out, colours.to_vec(), pixels.to_vec()].concat()
}
