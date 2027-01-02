//! The checksum: that of zip, but with the bits of each byte from the highest on.

/// The polynomial of CRC-32 (IEEE 802.3, 3.2.9).
const POLYNOMIAL: u32 = 0x04C1_1DB7;

/// For each of 4 places in a word, what each byte does to the sum.
static TABLES: [[u32; 256]; 4] = tables();

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "run by the compiler, where a fault is an error of the build"
)]
const fn tables() -> [[u32; 256]; 4] {
    let mut out = [[0; 256]; 4];
    let mut byte = 0;
    while byte < 256 {
        let mut sum = (byte as u32) << 24;
        let mut i = 0;
        while i < 8 {
            sum = if sum >> 31 == 1 { sum << 1 ^ POLYNOMIAL } else { sum << 1 };
            i += 1;
        }
        out[0][byte] = sum;
        byte += 1;
    }
    let mut at = 1;
    while at < 4 {
        let mut byte = 0;
        while byte < 256 {
            let before = out[at - 1][byte];
            out[at][byte] = before << 8 ^ out[0][(before >> 24) as usize];
            byte += 1;
        }
        at += 1;
    }
    out
}

pub(crate) fn crc32(data: &[u8]) -> u32 {
    let entry = |at: usize, byte: u8| {
        TABLES.get(at).and_then(|table| table.get(usize::from(byte))).copied().unwrap_or(0)
    };
    let (words, rest) = data.as_chunks::<4>();
    let mut sum = u32::MAX;
    for word in words {
        let [a, b, c, d] = (sum ^ u32::from_be_bytes(*word)).to_be_bytes();
        sum = entry(3, a) ^ entry(2, b) ^ entry(1, c) ^ entry(0, d);
    }
    for &byte in rest {
        let [high, ..] = sum.to_be_bytes();
        sum = sum.wrapping_shl(8) ^ entry(0, high ^ byte);
    }
    !sum
}

#[cfg(test)]
mod tests {
    use super::crc32;

    #[test]
    fn sums_that_are_known() {
        // Of the description, 2.2.3.1, and A.2; and the check of the catalogue of CRCs.
        assert_eq!(crc32(b"Hello, world!"), 0x8e9a_7706);
        let peter = b"If Peter Piper picked a peck of pickled peppers, where's the peck of pickled peppers Peter Piper picked?????";
        assert_eq!((crc32(peter), crc32(b"123456789")), (0x5a55_c41e, 0xFC89_1918));
    }
}
