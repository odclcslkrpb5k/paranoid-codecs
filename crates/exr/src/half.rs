//! Numbers of 16 bits (IEEE 754's binary16).

pub(crate) use paranoid_pixels::from_half;

/// To the nearest there is; of two as near, the even one. What is too large is endless.
pub(crate) fn to_half(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = u16::try_from(bits.wrapping_shr(16) & 0x8000).unwrap_or(0);
    let size = bits & 0x7FFF_FFFF;
    let own = if size > 0x7F80_0000 {
        0x7E00
    } else if size >= 0x4780_0000 {
        0x7C00
    } else if size >= 0x3880_0000 {
        // Ordinary numbers: another start for the exponent, and 13 bits fewer.
        let v = size.wrapping_sub(0x3800_0000);
        let up = v.wrapping_add(0x0FFF).wrapping_add(v.wrapping_shr(13) & 1);
        up.wrapping_shr(13)
    } else {
        // The least ones are so many of two to the power of -24.
        let many = f32::from_bits(size) * 16_777_216.0;
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "from 0 to 1024"
        )]
        let many = many.round_ties_even() as u32;
        many
    };
    sign | u16::try_from(own).unwrap_or(0x7C00)
}
