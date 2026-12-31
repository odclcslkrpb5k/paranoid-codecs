//! The codes of the first versions of `HuffYUV`, whose films do not tell them.
//!
//! Nobody has written them down but in programs. These were measured: ffmpeg was given films of random bits, and from the pictures that it made of them it was found
//! which bits mean what (README, "Decisions").

use crate::Error;
use crate::codes::{Code, One};

/// Codes of all 256 numbers. The longest are the lowest, and those of one length follow each other.
struct Table {
    /// How many there are of each length, from 0 bits on.
    counts: [u8; 27],
    /// What they mean, from the lowest on.
    means: [u8; 256],
}

/// Of light, and of red, green and blue. Measured.
const LIGHT: Table = Table {
    counts: [
        0, 0, 1, 1, 3, 4, 2, 10, 15, 39, 45, 31, 23, 16, 14, 14, 18, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ],
    means: [
        139, 136, 134, 141, 132, 146, 143, 137, 138, 133, 145, 135, 144, 131, 142, 147, 140, 129,
        148, 130, 150, 149, 128, 151, 127, 152, 153, 126, 125, 154, 155, 124, 156, 123, 157, 122,
        121, 158, 120, 159, 119, 118, 160, 117, 161, 116, 162, 115, 163, 114, 164, 113, 165, 112,
        111, 166, 110, 109, 167, 108, 168, 107, 169, 106, 105, 170, 104, 171, 103, 102, 172, 101,
        173, 100, 99, 174, 98, 175, 97, 96, 176, 95, 94, 177, 93, 92, 178, 91, 90, 179, 89, 88,
        180, 87, 86, 181, 85, 84, 83, 182, 82, 81, 80, 183, 79, 78, 77, 184, 76, 75, 74, 185, 73,
        72, 71, 186, 70, 69, 68, 187, 67, 66, 65, 64, 188, 63, 62, 61, 189, 60, 59, 190, 58, 57,
        56, 191, 55, 54, 53, 192, 52, 51, 193, 50, 49, 194, 48, 47, 195, 46, 45, 196, 44, 197, 43,
        198, 42, 41, 199, 40, 200, 201, 39, 202, 38, 203, 37, 204, 205, 36, 206, 207, 35, 208, 34,
        209, 33, 210, 211, 32, 212, 213, 31, 214, 30, 215, 216, 29, 217, 218, 28, 219, 27, 220,
        221, 26, 25, 222, 223, 24, 224, 225, 23, 226, 22, 227, 228, 21, 229, 230, 20, 19, 231, 232,
        18, 233, 17, 234, 235, 16, 15, 236, 14, 237, 13, 238, 239, 12, 11, 240, 241, 10, 242, 9,
        243, 244, 8, 245, 7, 246, 247, 6, 248, 249, 5, 250, 251, 4, 252, 3, 253, 254, 255, 1, 2, 0,
    ],
};

/// Of the two colours beside light. Measured.
const COLOUR: Table = Table {
    counts: [0, 0, 3, 0, 2, 2, 2, 2, 2, 2, 0, 4, 3, 4, 5, 9, 6, 3, 4, 4, 5, 9, 9, 8, 10, 10, 148],
    means: [
        128, 127, 126, 123, 116, 98, 99, 192, 190, 189, 188, 186, 185, 184, 97, 180, 183, 96, 177,
        176, 173, 94, 95, 168, 166, 165, 207, 92, 157, 163, 93, 202, 164, 200, 199, 198, 191, 187,
        182, 181, 179, 175, 174, 172, 171, 170, 167, 102, 162, 161, 103, 104, 160, 105, 101, 55,
        56, 151, 58, 155, 60, 156, 150, 63, 148, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76,
        77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 119, 154, 120, 153, 159, 158,
        169, 178, 100, 149, 152, 125, 147, 195, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115,
        197, 117, 118, 133, 132, 121, 122, 196, 124, 135, 134, 194, 193, 129, 130, 131, 145, 146,
        143, 144, 136, 137, 138, 139, 140, 141, 142, 64, 57, 201, 205, 62, 61, 54, 50, 47, 206,
        203, 59, 51, 53, 208, 204, 48, 212, 49, 52, 213, 209, 210, 211, 46, 214, 44, 43, 45, 216,
        215, 42, 41, 218, 217, 219, 40, 220, 38, 39, 221, 222, 223, 224, 37, 225, 226, 227, 36,
        228, 229, 35, 230, 34, 231, 232, 33, 233, 234, 32, 235, 31, 30, 236, 29, 237, 28, 27, 238,
        26, 25, 239, 24, 23, 240, 22, 21, 20, 19, 18, 241, 17, 16, 242, 15, 243, 14, 13, 244, 12,
        245, 11, 246, 10, 247, 9, 248, 8, 249, 7, 250, 6, 5, 251, 4, 252, 3, 253, 2, 254, 1, 255,
        0,
    ],
};

impl Table {
    fn code(&self) -> Result<Code, Error> {
        let mut all = Vec::new();
        all.try_reserve_exact(self.means.len()).map_err(|_e| Error::OutOfMemory)?;
        let mut means = self.means.iter();
        let mut bits = 0u32;
        for (count, long) in self.counts.iter().rev().zip((0u8..27).rev()) {
            for own in means.by_ref().take(usize::from(*count)) {
                all.push(One { bits, long, means: u16::from(*own) });
                bits = bits.wrapping_add(1u32.wrapping_shl(32u32.saturating_sub(long.into())));
            }
        }
        Code::of(all)
    }
}

/// The codes of the three planes.
pub(crate) fn codes(is_rgb: bool) -> Result<Vec<Code>, Error> {
    let mut all = Vec::new();
    all.try_reserve_exact(3).map_err(|_e| Error::OutOfMemory)?;
    let other = if is_rgb { &LIGHT } else { &COLOUR };
    for table in [&LIGHT, other, other] {
        all.push(table.code()?);
    }
    Ok(all)
}
