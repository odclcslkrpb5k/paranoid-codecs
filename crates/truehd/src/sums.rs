//! Sums that tell whether bytes are what they were. All are what is left of a long number of bits when it is divided by a short one, where
//! subtraction is "one or the other".

/// The divisor of the sum over the bytes of a substream, without its highest bit.
const BYTES: u32 = 0x63;
/// What that sum begins with.
const FIRST: u8 = 0xA2;
/// The divisor of the sum of the head of a stream: 16 bits.
const HEAD: u32 = 0x2D;
/// The divisor of the sum of what a substream begins anew with.
const ANEW: u32 = 0x1D;

/// The sum over the bytes of a substream.
pub(crate) fn bytes(data: &[u8]) -> u32 {
    let first = u32::from(FIRST);
    data.iter()
        .fold(first, |sum, own| (0..8).fold(sum, |sum, _| next(sum, 0, 8, BYTES)) ^ u32::from(*own))
}

/// All bytes, each bit being whether an odd number of them has it.
pub(crate) fn odd(data: &[u8]) -> u8 {
    data.iter().fold(0, |all, own| all ^ own)
}

/// Takes one more bit into a sum of so many.
fn next(sum: u32, bit: u32, bits: u32, divisor: u32) -> u32 {
    let own = sum.wrapping_shl(1) | bit;
    let top = 1u32.wrapping_shl(bits);
    if own & top == 0 { own } else { own ^ top ^ divisor }
}

/// The sum of the head of a stream.
pub(crate) fn head(data: &[u8]) -> u32 {
    data.iter().fold(0, |sum, own| {
        (0..8)
            .rev()
            .fold(sum, |sum, bit| next(sum, u32::from(*own).wrapping_shr(bit) & 1, 16, HEAD))
    })
}

/// The sum of what a substream begins anew with: of the bits from one on, up to another.
pub(crate) fn anew(data: &[u8], from: usize, to: usize) -> u32 {
    (from..to).fold(0, |sum, at| {
        let own = data.get(at.wrapping_shr(3)).copied().unwrap_or(0);
        let skip = u32::try_from(at & 7).unwrap_or(0);
        next(sum, u32::from(own).wrapping_shr(7u32.wrapping_sub(skip)) & 1, 8, ANEW)
    })
}
