//! From samples to waves, and how exactly each of these is kept.

/// The square root of 2 times the cosines of 1 to 7 sixteenths of half a turn, but the fourth, which is 1.
const WAVES: [f32; 8] =
    [0.0, 1.387_039_8, 1.306_563, 1.175_875_6, 1.0, 0.785_694_96, 0.541_196_1, 0.275_899_38];

/// Which place of the block each number has, by how it is written: first the slow waves, then the fast ones (T.81, figure 5).
const ORDER: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
/// How rough each wave is at quality 50: of light and dark, and of colours (T.81, tables K.1 and K.2), line by line.
const ROUGH: [[u8; 64]; 2] = [
    [
        16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69,
        56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81,
        104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
    ],
    [
        17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99,
        99, 47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
        99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    ],
];

/// How rough waves are: as the file says it, in the order in which they are written; and 1 by that, and by 8, in the order of the block.
pub(crate) struct Table {
    pub(crate) said: [u8; 64],
    by: [f32; 64],
}

/// The two tables of a quality, as libjpeg's programs understand it: 50 has those of the standard, 100 keeps all whole numbers.
pub(crate) fn tables(quality: u8) -> [Table; 2] {
    let quality = u32::from(quality.clamp(1, 100));
    let percent = if quality < 50 {
        5000u32.checked_div(quality).unwrap_or(0)
    } else {
        200u32.saturating_sub(quality.saturating_mul(2))
    };
    ROUGH.map(|own| {
        let own = own.map(|own| {
            let own = u32::from(own).saturating_mul(percent).saturating_add(50) / 100;
            u8::try_from(own.clamp(1, 255)).unwrap_or(255)
        });
        let said = ORDER.map(|at| own.get(usize::from(at)).copied().unwrap_or(1));
        Table { said, by: own.map(|own| 0.125 / f32::from(own)) }
    })
}

/// Eight numbers that the same is done with.
type Eight = [f32; 8];

/// Four numbers, each so many times, together.
#[inline]
fn mixed(own: [&Eight; 4], times: [f32; 4]) -> Eight {
    let mut to = [0.0; 8];
    for (own, times) in own.into_iter().zip(times) {
        for (to, own) in to.iter_mut().zip(own) {
            *to += own * times;
        }
    }
    to
}

/// Eight lines down: each place of eight is another line.
#[inline]
fn lines(own: &[Eight; 8]) -> [Eight; 8] {
    let [_, w1, w2, w3, w4, w5, w6, w7] = WAVES;
    // What is alike to both sides of the middle, and what is not.
    let (above, below) = own.split_at(4);
    let pairs = |times: f32| {
        let mut to = [[0.0; 8]; 4];
        for (to, (one, two)) in to.iter_mut().zip(above.iter().zip(below.iter().rev())) {
            for (to, (one, two)) in to.iter_mut().zip(one.iter().zip(two)) {
                *to = one + two * times;
            }
        }
        to
    };
    let (even, odd) = (pairs(1.0), pairs(-1.0));
    let (even, odd) = (even.each_ref(), odd.each_ref());
    [
        mixed(even, [w4, w4, w4, w4]),
        mixed(odd, [w1, w3, w5, w7]),
        mixed(even, [w2, w6, -w6, -w2]),
        mixed(odd, [w3, -w7, -w1, -w5]),
        mixed(even, [w4, -w4, -w4, w4]),
        mixed(odd, [w5, -w1, w7, w3]),
        mixed(even, [w6, -w2, w2, -w6]),
        mixed(odd, [w7, -w5, w3, -w1]),
    ]
}

#[inline]
fn turned(own: &[Eight; 8]) -> [Eight; 8] {
    let mut to = [[0.0; 8]; 8];
    for (at, to) in (0..usize::MAX).zip(to.iter_mut()) {
        for (to, own) in to.iter_mut().zip(own) {
            *to = own.get(at).copied().unwrap_or(0.0);
        }
    }
    to
}

/// The waves of a block, as roughly as the table says, in the order in which they are written.
pub(crate) fn waves(samples: &[[u8; 8]; 8], table: &Table) -> [i16; 64] {
    /// 1.5 * 2^23: what is added to it is rounded, and is in the lowest bits.
    const ROUND: f32 = 12_582_912.0;
    // (Down, and then across: each way makes the numbers the square root of 8 times as large.)
    let own = lines(&samples.map(|own| own.map(|own| f32::from(own) - 128.0)));
    let own = turned(&lines(&turned(&own)));
    let mut rough = [0i16; 64];
    for (to, (own, by)) in rough.iter_mut().zip(own.as_flattened().iter().zip(&table.by)) {
        let [a, b, ..] = (own * by + ROUND).to_bits().to_le_bytes();
        *to = i16::from_le_bytes([a, b]);
    }
    ORDER.map(|at| rough.get(usize::from(at)).copied().unwrap_or(0))
}
