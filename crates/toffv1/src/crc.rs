//! The sum that tells damage in FFV1 (4.9.3): CRC-32 of the polynomial `0x04C1_1DB7`, highest bit first, from 0.

/// What each byte does to it.
#[expect(clippy::indexing_slicing, reason = "less than 256; a const")]
const TABLE: [u32; 256] = {
    let mut all = [0; 256];
    let mut i = 0;
    while i < 256 {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "less than 256; a const"
        )]
        let mut own = (i as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            own = if own >> 31 > 0 { own << 1 ^ 0x04C1_1DB7 } else { own << 1 };
            bit += 1;
        }
        all[i] = own;
        i += 1;
    }
    all
};

/// The sum of bytes: 0, if the last four are the sum of those before.
#[expect(clippy::indexing_slicing, reason = "a byte is less than 256")]
pub(crate) fn sum(data: &[u8]) -> u32 {
    data.iter().fold(0u32, |sum, own| {
        let [high, ..] = sum.to_be_bytes();
        sum << 8 ^ TABLE[usize::from(high ^ own)]
    })
}

/// Puts the sum of bytes after them: whether there is memory for it.
pub(crate) fn close(own: &mut Vec<u8>) -> bool {
    let sum = sum(own).to_be_bytes();
    let has_room = own.try_reserve(sum.len()).is_ok();
    if has_room {
        own.extend_from_slice(&sum);
    }
    has_room
}
