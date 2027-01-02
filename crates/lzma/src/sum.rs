//! The checksums of XZ besides CRC-32: CRC-64, and SHA-256 (FIPS 180-4).

/// The polynomial of CRC-64 (ECMA-182), its bits turned round (the XZ format, section 6).
const POLYNOMIAL: u64 = 0xC96C_5795_D787_0F42;

/// For each of 8 places in a word, what each byte does to the sum.
static TABLES: [[u64; 256]; 8] = tables();

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    reason = "run by the compiler, where a fault is an error of the build"
)]
const fn tables() -> [[u64; 256]; 8] {
    let mut out = [[0; 256]; 8];
    let mut byte = 0;
    while byte < 256 {
        let mut sum = byte as u64;
        let mut i = 0;
        while i < 8 {
            sum = if sum & 1 == 1 { sum >> 1 ^ POLYNOMIAL } else { sum >> 1 };
            i += 1;
        }
        out[0][byte] = sum;
        byte += 1;
    }
    let mut at = 1;
    while at < 8 {
        let mut byte = 0;
        while byte < 256 {
            let before = out[at - 1][byte];
            out[at][byte] = before >> 8 ^ out[0][(before & 0xFF) as usize];
            byte += 1;
        }
        at += 1;
    }
    out
}

#[expect(clippy::many_single_char_names, reason = "the eight bytes of a word, in their order")]
pub(crate) fn crc64(data: &[u8]) -> u64 {
    let entry = |at: usize, byte: u8| {
        TABLES.get(at).and_then(|table| table.get(usize::from(byte))).copied().unwrap_or(0)
    };
    let (words, rest) = data.as_chunks::<8>();
    let mut sum = u64::MAX;
    for word in words {
        let [a, b, c, d, e, f, g, h] = (sum ^ u64::from_le_bytes(*word)).to_le_bytes();
        sum = entry(7, a)
            ^ entry(6, b)
            ^ entry(5, c)
            ^ entry(4, d)
            ^ entry(3, e)
            ^ entry(2, f)
            ^ entry(1, g)
            ^ entry(0, h);
    }
    for &byte in rest {
        let [low, ..] = sum.to_le_bytes();
        sum = sum.wrapping_shr(8) ^ entry(0, low ^ byte);
    }
    !sum
}

/// The first 32 bits after the point of the third roots of the first 64 primes.
const ROUNDS: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];
/// And of the square roots of the first 8.
const BEGIN: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

#[expect(clippy::many_single_char_names, reason = "the letters that the standard has for them")]
fn block(state: &mut [u32; 8], data: &[u8; 64]) {
    // The last 16 words: each new one is made of four of them.
    let mut words = [0u32; 16];
    for (to, from) in words.iter_mut().zip(data.as_chunks::<4>().0) {
        *to = u32::from_be_bytes(*from);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for (round, i) in ROUNDS.iter().zip(0usize..64) {
        let word = |back: usize| words.get(i.wrapping_sub(back) % 16).copied().unwrap_or(0);
        let own = if i < 16 {
            word(0)
        } else {
            let (old, new) = (word(15), word(2));
            let old = old.rotate_right(7) ^ old.rotate_right(18) ^ old.wrapping_shr(3);
            let new = new.rotate_right(17) ^ new.rotate_right(19) ^ new.wrapping_shr(10);
            word(16).wrapping_add(old).wrapping_add(word(7)).wrapping_add(new)
        };
        if let Some(to) = words.get_mut(i % 16) {
            *to = own;
        }
        let mixed = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let first = h
            .wrapping_add(mixed)
            .wrapping_add((e & f) ^ (!e & g))
            .wrapping_add(*round)
            .wrapping_add(own);
        let mixed = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let second = mixed.wrapping_add((a & b) ^ (a & c) ^ (b & c));
        (h, g, f, e) = (g, f, e, d.wrapping_add(first));
        (d, c, b, a) = (c, b, a, first.wrapping_add(second));
    }
    for (to, from) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *to = to.wrapping_add(from);
    }
}

pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    let mut state = BEGIN;
    let (blocks, rest) = data.as_chunks::<64>();
    for own in blocks {
        block(&mut state, own);
    }
    // What is left, a bit that is set, zeros, and the number of bits: in one block, or in two.
    let mut last = [[0u8; 64]; 2];
    let bits = u64::try_from(data.len()).unwrap_or(u64::MAX).wrapping_mul(8);
    let blocks = if rest.len() < 56 { 1usize } else { 2 };
    let flat = last.as_flattened_mut();
    for (to, from) in flat.iter_mut().zip(rest.iter().chain(&[0x80])) {
        *to = *from;
    }
    for (to, from) in flat.iter_mut().take(blocks.saturating_mul(64)).rev().zip(bits.to_le_bytes())
    {
        *to = from;
    }
    for own in last.iter().take(blocks) {
        block(&mut state, own);
    }
    let mut out = [0; 32];
    for (to, from) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *to = from.to_be_bytes();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{crc64, sha256};

    #[test]
    fn sums_that_are_known() {
        // The catalogue of CRCs has this as the check of CRC-64/XZ; those of SHA-256 are in FIPS 180-2.
        assert_eq!(crc64(b"123456789"), 0x995D_C9BB_DF19_39FA);
        let start =
            |data: &[u8]| sha256(data).first_chunk().map_or(0, |own| u32::from_be_bytes(*own));
        assert_eq!((start(b"abc"), start(b"")), (0xba78_16bf, 0xe3b0_c442));
        assert_eq!(start(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"), 0x248d_6a61);
        assert_eq!(start(&vec![b'a'; 1_000_000]), 0xcdc7_6e5c);
    }
}
