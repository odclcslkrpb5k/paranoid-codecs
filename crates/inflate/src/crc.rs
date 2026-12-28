//! The checksum that the formats around deflate have: gzip, zip and PNG.

/// The CRC-32 tables for slicing by 8 (ISO 3309, the polynomial 0xEDB88320 reflected), built at
/// compile time: table 0 is the byte-at-a-time table; table k advances a byte through k more
/// zero bytes, so eight input bytes are folded in with eight lookups and no loop-carried shifts.
const CRC_TABLES: [[u32; 256]; 8] = crc_tables();

const fn crc_tables() -> [[u32; 256]; 8] {
    // The reflected CRC-32 polynomial of ISO 3309 and ITU-T V.42, as gzip, zip and PNG use it.
    const POLYNOMIAL: u32 = 0xEDB8_8320;
    let mut tables = [[0u32; 256]; 8];
    let mut n = 0usize;
    while n < 256 {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "n < 256 in a const fn, where From is not callable"
        )]
        let mut c = n as u32;
        let mut k = 0u32;
        while k < 8 {
            c = if c & 1 == 1 { POLYNOMIAL ^ (c >> 1) } else { c >> 1 };
            k = k.wrapping_add(1);
        }
        #[expect(clippy::indexing_slicing, reason = "n < 256, the table's length, in a const fn")]
        {
            tables[0][n] = c;
        }
        n = n.wrapping_add(1);
    }
    let mut t = 1usize;
    while t < 8 {
        let mut n = 0usize;
        while n < 256 {
            #[expect(
                clippy::indexing_slicing,
                clippy::as_conversions,
                clippy::arithmetic_side_effects,
                reason = "1 <= t < 8 and n < 256, the tables' sizes, and a byte's index, in a const fn"
            )]
            {
                let previous = tables[t - 1][n];
                tables[t][n] = (previous >> 8) ^ tables[0][(previous & 0xFF) as usize];
            }
            n = n.wrapping_add(1);
        }
        t = t.wrapping_add(1);
    }
    tables
}

/// Table `t`'s entry for `byte`.
fn crc_entry(t: usize, byte: u8) -> u32 {
    CRC_TABLES.get(t).and_then(|table| table.get(usize::from(byte))).copied().unwrap_or(0)
}

/// The CRC-32 of `parts`, in order as if joined: that of gzip, zip and PNG.
#[must_use]
pub fn crc32(parts: &[&[u8]]) -> u32 {
    let mut c = u32::MAX;
    for part in parts {
        let (words, rest) = part.as_chunks::<8>();
        for word in words {
            let [a0, a1, a2, a3, b0, b1, b2, b3] = *word;
            let [x0, x1, x2, x3] = (c ^ u32::from_le_bytes([a0, a1, a2, a3])).to_le_bytes();
            c = crc_entry(7, x0)
                ^ crc_entry(6, x1)
                ^ crc_entry(5, x2)
                ^ crc_entry(4, x3)
                ^ crc_entry(3, b0)
                ^ crc_entry(2, b1)
                ^ crc_entry(1, b2)
                ^ crc_entry(0, b3);
        }
        for &byte in rest {
            let [low, ..] = (c ^ u32::from(byte)).to_le_bytes();
            c = crc_entry(0, low) ^ (c >> 8);
        }
    }
    c ^ u32::MAX
}
