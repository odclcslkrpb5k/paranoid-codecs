//! Squares of 4 by 4 pixels, packed as graphics cards unpack them: BC1 to BC7 (DXT and what came after).

/// Bits, the lowest first.
struct Bits(u128);

impl Bits {
    fn take(&mut self, count: u32) -> u32 {
        let v =
            u32::try_from(self.0 & 0xFFFF).unwrap_or(0) & 1u32.wrapping_shl(count).wrapping_sub(1);
        self.0 = self.0.wrapping_shr(count);
        v
    }
}

/// Red, green, blue and alpha of each of 16 pixels, a row after the other.
pub(crate) type Square = [[u8; 4]; 16];

fn byte(v: u32) -> u8 {
    u8::try_from(v).unwrap_or(u8::MAX)
}

/// BC1, and the colours of BC2 and BC3 (`solid`): two colours of 16 bits, and for each pixel which of them, or
/// which of two between them. When the first is not the greater there is only one between, and nothing.
pub(crate) fn colours(data: [u8; 8], solid: bool) -> Square {
    let [low, high, low2, high2, which @ ..] = data;
    let (first, second) = (u16::from_le_bytes([low, high]), u16::from_le_bytes([low2, high2]));
    let parts = |v: u16| {
        let v = u32::from(v);
        [v.wrapping_shr(11), v.wrapping_shr(5) & 63, v & 31]
    };
    let ([r, g, b], [r2, g2, b2]) = (parts(first), parts(second));
    // So many 31sts (or 63rds) by a number, as the nearest of 255.
    let scaled = |v: u32, by: u32, more: u32, shift: u32| {
        byte(v.wrapping_mul(by).wrapping_add(more).wrapping_shr(shift))
    };
    let whole =
        |r, g, b| [scaled(r, 527, 23, 6), scaled(g, 259, 33, 6), scaled(b, 527, 23, 6), 255];
    let third =
        |r, g, b| [scaled(r, 351, 61, 7), scaled(g, 2763, 1039, 11), scaled(b, 351, 61, 7), 255];
    let half = |r, g, b| {
        [scaled(r, 1053, 125, 8), scaled(g, 4145, 1019, 11), scaled(b, 1053, 125, 8), 255]
    };
    let twice = |a: u32, b: u32| a.wrapping_mul(2).wrapping_add(b);
    let sum = |a: u32, b: u32| a.wrapping_add(b);
    let between = if first > second || solid {
        [
            third(twice(r, r2), twice(g, g2), twice(b, b2)),
            third(twice(r2, r), twice(g2, g), twice(b2, b)),
        ]
    } else {
        [half(sum(r, r2), sum(g, g2), sum(b, b2)), [0; 4]]
    };
    let [near, far] = between;
    let all = [whole(r, g, b), whole(r2, g2, b2), near, far];
    let mut bits = Bits(u32::from_le_bytes(which).into());
    [(); 16].map(|()| pick(&all, bits.take(2)))
}

fn pick<T: Copy + Default>(all: &[T], which: u32) -> T {
    usize::try_from(which).ok().and_then(|which| all.get(which)).copied().unwrap_or_default()
}

/// BC2's alpha: 16 steps.
pub(crate) fn steps(data: [u8; 8]) -> [u8; 16] {
    let mut bits = Bits(u64::from_le_bytes(data).into());
    [(); 16].map(|()| byte(bits.take(4).wrapping_mul(17)))
}

/// BC4, and BC3's alpha: two levels, and for each pixel which of them, or which of those between. `signed` ones
/// are from -127 to 127; none (0) is then in the middle of what is shown.
pub(crate) fn levels(data: [u8; 8], signed: bool) -> [u8; 16] {
    let [a, b, ..] = data;
    let level = |v: u8| if signed { i32::from(v.cast_signed()).max(-127) } else { i32::from(v) };
    let (first, second) = (level(a), level(b));
    let mut all =
        [first, second, 0, 0, 0, 0, if signed { -127 } else { 0 }, if signed { 127 } else { 255 }];
    // (To the nearest.)
    let parts = if first > second { 7i32 } else { 5 };
    for (slot, i) in all.iter_mut().skip(2).zip(1..parts) {
        let sum = first.wrapping_mul(parts.wrapping_sub(i)).wrapping_add(second.wrapping_mul(i));
        let twice = sum.wrapping_mul(2).wrapping_add(parts);
        *slot = twice.div_euclid(if parts == 7 { 14 } else { 10 });
    }
    let shown = all.map(|v| {
        let v =
            if signed { v.wrapping_add(127).wrapping_mul(255).wrapping_add(127) / 254 } else { v };
        u8::try_from(v).unwrap_or(0)
    });
    let mut bits = Bits(u64::from_le_bytes(data).wrapping_shr(16).into());
    [(); 16].map(|()| pick(&shown, bits.take(3)))
}

/// How far a pixel is from one end to the other, of 64, by how many bits say so.
const TWO: [i32; 4] = [0, 21, 43, 64];
const THREE: [i32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];
const FOUR: [i32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

fn way(bits: u32, which: u32) -> i32 {
    match bits {
        2 => pick(&TWO, which),
        3 => pick(&THREE, which),
        _ => pick(&FOUR, which),
    }
}

fn between(a: i32, b: i32, way: i32) -> i32 {
    let sum = a.wrapping_mul(64i32.wrapping_sub(way)).wrapping_add(b.wrapping_mul(way));
    sum.wrapping_add(32).wrapping_shr(6)
}

/// Which of two groups each pixel is in, a bit for each; and the pixel in the second whose number has a bit
/// fewer (as the first pixel of all has).
const PAIRS: [u16; 64] = [
    0xCCCC, 0x8888, 0xEEEE, 0xECC8, 0xC880, 0xFEEC, 0xFEC8, 0xEC80, 0xC800, 0xFFEC, 0xFE80, 0xE800,
    0xFFE8, 0xFF00, 0xFFF0, 0xF000, 0xF710, 0x008E, 0x7100, 0x08CE, 0x008C, 0x7310, 0x3100, 0x8CCE,
    0x088C, 0x3110, 0x6666, 0x366C, 0x17E8, 0x0FF0, 0x718E, 0x399C, 0xAAAA, 0xF0F0, 0x5A5A, 0x33CC,
    0x3C3C, 0x55AA, 0x9696, 0xA55A, 0x73CE, 0x13C8, 0x324C, 0x3BDC, 0x6996, 0xC33C, 0x9966, 0x0660,
    0x0272, 0x04E4, 0x4E40, 0x2720, 0xC936, 0x936C, 0x39C6, 0x639C, 0x9336, 0x9CC6, 0x817E, 0xE718,
    0xCCF0, 0x0FCC, 0x7744, 0xEE22,
];
const PAIR_FIRST: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8,
    2, 2, 8, 8, 2, 2, 15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2,
    2, 15, 15, 15, 15, 15, 2, 2, 15,
];
/// The same for three groups: two bits for each pixel; and the pixels in the second and the third.
const TRIPLES: [u32; 64] = [
    0xAA68_5050,
    0x6A5A_5040,
    0x5A5A_4200,
    0x5450_A0A8,
    0xA5A5_0000,
    0xA0A0_5050,
    0x5555_A0A0,
    0x5A5A_5050,
    0xAA55_0000,
    0xAA55_5500,
    0xAAAA_5500,
    0x9090_9090,
    0x9494_9494,
    0xA4A4_A4A4,
    0xA9A5_9450,
    0x2A0A_4250,
    0xA594_5040,
    0x0A42_5054,
    0xA5A5_A500,
    0x55A0_A0A0,
    0xA8A8_5454,
    0x6A6A_4040,
    0xA4A4_5000,
    0x1A1A_0500,
    0x0050_A4A4,
    0xAAA5_9090,
    0x1469_6914,
    0x6969_1400,
    0xA085_85A0,
    0xAA82_1414,
    0x50A4_A450,
    0x6A5A_0200,
    0xA9A5_8000,
    0x5090_A0A8,
    0xA8A0_9050,
    0x2424_2424,
    0x00AA_5500,
    0x2492_4924,
    0x2449_9224,
    0x50A5_0A50,
    0x500A_A550,
    0xAAAA_4444,
    0x6666_0000,
    0xA5A0_A5A0,
    0x50A0_50A0,
    0x6928_6928,
    0x44AA_AA44,
    0x6666_6600,
    0xAA44_4444,
    0x54A8_54A8,
    0x9580_9580,
    0x9696_9600,
    0xA854_54A8,
    0x8095_9580,
    0xAA14_1414,
    0x9696_0000,
    0xAAAA_1414,
    0xA050_50A0,
    0xA0A5_A5A0,
    0x9600_0000,
    0x4080_4080,
    0xA9A8_A9A8,
    0xAAAA_AA44,
    0x2A4A_5254,
];
const TRIPLE_FIRST: [(u8, u8); 64] = [
    (3, 15),
    (3, 8),
    (15, 8),
    (15, 3),
    (8, 15),
    (3, 15),
    (15, 3),
    (15, 8),
    (8, 15),
    (8, 15),
    (6, 15),
    (6, 15),
    (6, 15),
    (5, 15),
    (3, 15),
    (3, 8),
    (3, 15),
    (3, 8),
    (8, 15),
    (15, 3),
    (3, 15),
    (3, 8),
    (6, 15),
    (10, 8),
    (5, 3),
    (8, 15),
    (8, 6),
    (6, 10),
    (8, 15),
    (5, 15),
    (15, 10),
    (15, 8),
    (8, 15),
    (15, 3),
    (3, 15),
    (5, 10),
    (6, 10),
    (10, 8),
    (8, 9),
    (15, 10),
    (15, 6),
    (3, 15),
    (15, 8),
    (5, 15),
    (15, 3),
    (15, 6),
    (15, 6),
    (15, 8),
    (3, 15),
    (15, 3),
    (5, 15),
    (5, 15),
    (5, 15),
    (8, 15),
    (5, 15),
    (10, 15),
    (5, 15),
    (10, 15),
    (8, 15),
    (13, 15),
    (15, 3),
    (12, 15),
    (3, 15),
    (3, 8),
];

/// Which group each pixel is in, and whether its number has a bit fewer.
fn groups(count: u32, which: u32) -> [(usize, bool); 16] {
    let mut out = [(0, false); 16];
    let (second, third) = match count {
        2 => (pick(&PAIR_FIRST, which), 0),
        3 => pick(&TRIPLE_FIRST, which),
        _ => (0, 0),
    };
    for (slot, i) in out.iter_mut().zip(0u8..) {
        let group = match count {
            2 => u32::from(pick(&PAIRS, which)).wrapping_shr(i.into()) & 1,
            3 => pick(&TRIPLES, which).wrapping_shr(u32::from(i).wrapping_mul(2)) & 3,
            _ => 0,
        };
        let first = i == 0 || count > 1 && i == second || count > 2 && i == third;
        *slot = (usize::try_from(group).unwrap_or(0), first);
    }
    out
}

/// One of BC7's ways: how many groups there are, and bits for which they are; whether alpha changes places with
/// a colour, and numbers with each other; bits of colours and alpha; whether each end has one more bit that all
/// its numbers share, or each two ends; bits of a pixel's number, and of its second one.
struct Way {
    groups: u32,
    choice: u32,
    turned: bool,
    swapped: bool,
    colour: u32,
    alpha: u32,
    more: More,
    number: u32,
    second: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum More {
    None,
    Each,
    Pair,
}

const fn way7(
    (groups, choice): (u32, u32),
    (turned, swapped): (bool, bool),
    (colour, alpha): (u32, u32),
    more: More,
    (number, second): (u32, u32),
) -> Way {
    Way { groups, choice, turned, swapped, colour, alpha, more, number, second }
}

/// Which it is is how many bits are 0 before the first that is 1.
const WAYS: [Way; 8] = [
    way7((3, 4), (false, false), (4, 0), More::Each, (3, 0)),
    way7((2, 6), (false, false), (6, 0), More::Pair, (3, 0)),
    way7((3, 6), (false, false), (5, 0), More::None, (2, 0)),
    way7((2, 6), (false, false), (7, 0), More::Each, (2, 0)),
    way7((1, 0), (true, true), (5, 6), More::None, (2, 3)),
    way7((1, 0), (true, false), (7, 8), More::None, (2, 2)),
    way7((1, 0), (false, false), (7, 7), More::Each, (4, 0)),
    way7((2, 6), (false, false), (5, 5), More::Each, (2, 0)),
];

/// BC7: colours with alpha, in one of eight ways.
pub(crate) fn seven(data: [u8; 16]) -> Square {
    let all = u128::from_le_bytes(data);
    let which = usize::try_from(all.trailing_zeros()).unwrap_or(usize::MAX);
    // (There is no ninth way: nothing is shown.)
    let Some(way) = WAYS.get(which) else { return [[0; 4]; 16] };
    let mut bits = Bits(all);
    bits.take(all.trailing_zeros().wrapping_add(1));
    let choice = bits.take(way.choice);
    let turned = if way.turned { bits.take(2) } else { 0 };
    let swapped = way.swapped && bits.take(1) == 1;
    let count = usize::try_from(way.groups.wrapping_mul(2)).unwrap_or(0);
    let mut ends = [[0u32; 4]; 6];
    for (part, len) in [way.colour, way.colour, way.colour, way.alpha].into_iter().enumerate() {
        for end in ends.iter_mut().take(count) {
            if let Some(slot) = end.get_mut(part) {
                *slot = bits.take(len);
            }
        }
    }
    if way.more != More::None {
        for two in ends.as_chunks_mut::<2>().0.iter_mut().take(count / 2) {
            let mut more = bits.take(1);
            for (i, end) in two.iter_mut().enumerate() {
                if i == 1 && way.more == More::Each {
                    more = bits.take(1);
                }
                *end = end.map(|v| v.wrapping_mul(2) | more);
            }
        }
    }
    // To 8 bits: the highest are repeated below.
    let extra = u32::from(way.more != More::None);
    let full = |v: u32, len: u32| {
        let v = v.wrapping_shl(8u32.wrapping_sub(len));
        (v | v.wrapping_shr(len)).cast_signed()
    };
    let ends = ends.map(|[r, g, b, a]| {
        let len = way.colour.wrapping_add(extra);
        let alpha = if way.alpha == 0 { 255 } else { full(a, way.alpha.wrapping_add(extra)) };
        [full(r, len), full(g, len), full(b, len), alpha]
    });
    let groups = groups(way.groups, choice);
    let first = groups.map(|(_, short)| bits.take(way.number.wrapping_sub(short.into())));
    let second = groups.map(|(_, short)| {
        if way.second == 0 { 0 } else { bits.take(way.second.wrapping_sub(short.into())) }
    });
    let mut out = [[0; 4]; 16];
    for (((slot, (group, _)), number), other) in out.iter_mut().zip(groups).zip(first).zip(second) {
        let own = self::way(way.number, number);
        let other = if way.second == 0 { own } else { self::way(way.second, other) };
        let (colour, alpha) = if swapped { (other, own) } else { (own, other) };
        let two = ends.as_chunks::<2>().0.get(group).copied().unwrap_or_default();
        let [[r, g, b, a], [r2, g2, b2, a2]] = two;
        let mix = |a: i32, b: i32, way: i32| u8::try_from(between(a, b, way)).unwrap_or(0);
        let (r, g, b) = (mix(r, r2, colour), mix(g, g2, colour), mix(b, b2, colour));
        let a = mix(a, a2, alpha);
        *slot = match turned {
            1 => [a, g, b, r],
            2 => [r, a, b, g],
            3 => [r, g, a, b],
            _ => [r, g, b, a],
        };
    }
    out
}

/// One of BC6H's ways: its mark; how many bits the first end's numbers have, and those of the others, which say
/// how far they are from it; and where its bits go: which number (red's four ends, green's, blue's), from
/// which bit of it on, and how many.
struct Mode {
    code: u32,
    whole: u32,
    less: [u32; 3],
    places: &'static [(u8, u8, u8)],
}

/// (The last four have one group, and the third from the end back does not say how far, but where.)
const MODES: [Mode; 14] = [
    Mode {
        code: 0,
        whole: 10,
        less: [5, 5, 5],
        places: &[
            (6, 4, 1),
            (10, 4, 1),
            (11, 4, 1),
            (0, 0, 10),
            (4, 0, 10),
            (8, 0, 10),
            (1, 0, 5),
            (7, 4, 1),
            (6, 0, 4),
            (5, 0, 5),
            (11, 0, 1),
            (7, 0, 4),
            (9, 0, 5),
            (11, 1, 1),
            (10, 0, 4),
            (2, 0, 5),
            (11, 2, 1),
            (3, 0, 5),
            (11, 3, 1),
        ],
    },
    Mode {
        code: 1,
        whole: 7,
        less: [6, 6, 6],
        places: &[
            (6, 5, 1),
            (7, 4, 1),
            (7, 5, 1),
            (0, 0, 7),
            (11, 0, 1),
            (11, 1, 1),
            (10, 4, 1),
            (4, 0, 7),
            (10, 5, 1),
            (11, 2, 1),
            (6, 4, 1),
            (8, 0, 7),
            (11, 3, 1),
            (11, 5, 1),
            (11, 4, 1),
            (1, 0, 6),
            (6, 0, 4),
            (5, 0, 6),
            (7, 0, 4),
            (9, 0, 6),
            (10, 0, 4),
            (2, 0, 6),
            (3, 0, 6),
        ],
    },
    Mode {
        code: 2,
        whole: 11,
        less: [5, 4, 4],
        places: &[
            (0, 0, 10),
            (4, 0, 10),
            (8, 0, 10),
            (1, 0, 5),
            (0, 10, 1),
            (6, 0, 4),
            (5, 0, 4),
            (4, 10, 1),
            (11, 0, 1),
            (7, 0, 4),
            (9, 0, 4),
            (8, 10, 1),
            (11, 1, 1),
            (10, 0, 4),
            (2, 0, 5),
            (11, 2, 1),
            (3, 0, 5),
            (11, 3, 1),
        ],
    },
    Mode {
        code: 6,
        whole: 11,
        less: [4, 5, 4],
        places: &[
            (0, 0, 10),
            (4, 0, 10),
            (8, 0, 10),
            (1, 0, 4),
            (0, 10, 1),
            (7, 4, 1),
            (6, 0, 4),
            (5, 0, 5),
            (4, 10, 1),
            (7, 0, 4),
            (9, 0, 4),
            (8, 10, 1),
            (11, 1, 1),
            (10, 0, 4),
            (2, 0, 4),
            (11, 0, 1),
            (11, 2, 1),
            (3, 0, 4),
            (6, 4, 1),
            (11, 3, 1),
        ],
    },
    Mode {
        code: 10,
        whole: 11,
        less: [4, 4, 5],
        places: &[
            (0, 0, 10),
            (4, 0, 10),
            (8, 0, 10),
            (1, 0, 4),
            (0, 10, 1),
            (10, 4, 1),
            (6, 0, 4),
            (5, 0, 4),
            (4, 10, 1),
            (11, 0, 1),
            (7, 0, 4),
            (9, 0, 5),
            (8, 10, 1),
            (10, 0, 4),
            (2, 0, 4),
            (11, 1, 1),
            (11, 2, 1),
            (3, 0, 4),
            (11, 4, 1),
            (11, 3, 1),
        ],
    },
    Mode {
        code: 14,
        whole: 9,
        less: [5, 5, 5],
        places: &[
            (0, 0, 9),
            (10, 4, 1),
            (4, 0, 9),
            (6, 4, 1),
            (8, 0, 9),
            (11, 4, 1),
            (1, 0, 5),
            (7, 4, 1),
            (6, 0, 4),
            (5, 0, 5),
            (11, 0, 1),
            (7, 0, 4),
            (9, 0, 5),
            (11, 1, 1),
            (10, 0, 4),
            (2, 0, 5),
            (11, 2, 1),
            (3, 0, 5),
            (11, 3, 1),
        ],
    },
    Mode {
        code: 18,
        whole: 8,
        less: [6, 5, 5],
        places: &[
            (0, 0, 8),
            (7, 4, 1),
            (10, 4, 1),
            (4, 0, 8),
            (11, 2, 1),
            (6, 4, 1),
            (8, 0, 8),
            (11, 3, 1),
            (11, 4, 1),
            (1, 0, 6),
            (6, 0, 4),
            (5, 0, 5),
            (11, 0, 1),
            (7, 0, 4),
            (9, 0, 5),
            (11, 1, 1),
            (10, 0, 4),
            (2, 0, 6),
            (3, 0, 6),
        ],
    },
    Mode {
        code: 22,
        whole: 8,
        less: [5, 6, 5],
        places: &[
            (0, 0, 8),
            (11, 0, 1),
            (10, 4, 1),
            (4, 0, 8),
            (6, 5, 1),
            (6, 4, 1),
            (8, 0, 8),
            (7, 5, 1),
            (11, 4, 1),
            (1, 0, 5),
            (7, 4, 1),
            (6, 0, 4),
            (5, 0, 6),
            (7, 0, 4),
            (9, 0, 5),
            (11, 1, 1),
            (10, 0, 4),
            (2, 0, 5),
            (11, 2, 1),
            (3, 0, 5),
            (11, 3, 1),
        ],
    },
    Mode {
        code: 26,
        whole: 8,
        less: [5, 5, 6],
        places: &[
            (0, 0, 8),
            (11, 1, 1),
            (10, 4, 1),
            (4, 0, 8),
            (10, 5, 1),
            (6, 4, 1),
            (8, 0, 8),
            (11, 5, 1),
            (11, 4, 1),
            (1, 0, 5),
            (7, 4, 1),
            (6, 0, 4),
            (5, 0, 5),
            (11, 0, 1),
            (7, 0, 4),
            (9, 0, 6),
            (10, 0, 4),
            (2, 0, 5),
            (11, 2, 1),
            (3, 0, 5),
            (11, 3, 1),
        ],
    },
    Mode {
        code: 30,
        whole: 6,
        less: [6, 6, 6],
        places: &[
            (0, 0, 6),
            (7, 4, 1),
            (11, 0, 1),
            (11, 1, 1),
            (10, 4, 1),
            (4, 0, 6),
            (6, 5, 1),
            (10, 5, 1),
            (11, 2, 1),
            (6, 4, 1),
            (8, 0, 6),
            (7, 5, 1),
            (11, 3, 1),
            (11, 5, 1),
            (11, 4, 1),
            (1, 0, 6),
            (6, 0, 4),
            (5, 0, 6),
            (7, 0, 4),
            (9, 0, 6),
            (10, 0, 4),
            (2, 0, 6),
            (3, 0, 6),
        ],
    },
    Mode {
        code: 3,
        whole: 10,
        less: [10, 10, 10],
        places: &[(0, 0, 10), (4, 0, 10), (8, 0, 10), (1, 0, 10), (5, 0, 10), (9, 0, 10)],
    },
    Mode {
        code: 7,
        whole: 11,
        less: [9, 9, 9],
        places: &[
            (0, 0, 10),
            (4, 0, 10),
            (8, 0, 10),
            (1, 0, 9),
            (0, 10, 1),
            (5, 0, 9),
            (4, 10, 1),
            (9, 0, 9),
            (8, 10, 1),
        ],
    },
    Mode {
        code: 11,
        whole: 12,
        less: [8, 8, 8],
        places: &[
            (0, 0, 10),
            (4, 0, 10),
            (8, 0, 10),
            (1, 0, 8),
            (0, 11, 1),
            (0, 10, 1),
            (5, 0, 8),
            (4, 11, 1),
            (4, 10, 1),
            (9, 0, 8),
            (8, 11, 1),
            (8, 10, 1),
        ],
    },
    Mode {
        code: 15,
        whole: 16,
        less: [4, 4, 4],
        places: &[
            (0, 0, 10),
            (4, 0, 10),
            (8, 0, 10),
            (1, 0, 4),
            (0, 15, 1),
            (0, 14, 1),
            (0, 13, 1),
            (0, 12, 1),
            (0, 11, 1),
            (0, 10, 1),
            (5, 0, 4),
            (4, 15, 1),
            (4, 14, 1),
            (4, 13, 1),
            (4, 12, 1),
            (4, 11, 1),
            (4, 10, 1),
            (9, 0, 4),
            (8, 15, 1),
            (8, 14, 1),
            (8, 13, 1),
            (8, 12, 1),
            (8, 11, 1),
            (8, 10, 1),
        ],
    },
];

fn extended(v: i32, bits: u32) -> i32 {
    let spare = 32u32.wrapping_sub(bits);
    v.wrapping_shl(spare).wrapping_shr(spare)
}

/// An end's number to 16 bits.
fn widened(v: i32, bits: u32, signed: bool) -> i32 {
    if bits >= 15 && (!signed || bits >= 16) {
        return v;
    }
    let one = |bits: u32| 1i32.wrapping_shl(bits);
    if !signed {
        return if v == 0 {
            0
        } else if v == one(bits).wrapping_sub(1) {
            0xFFFF
        } else {
            v.wrapping_shl(16).wrapping_add(0x8000).wrapping_shr(bits)
        };
    }
    let size = v.wrapping_abs();
    let bits = bits.wrapping_sub(1);
    let wide = if size == 0 {
        0
    } else if size >= one(bits).wrapping_sub(1) {
        0x7FFF
    } else {
        size.wrapping_shl(15).wrapping_add(0x4000).wrapping_shr(bits)
    };
    if v < 0 { wide.wrapping_neg() } else { wide }
}

/// BC6H: light, as halves.
pub(crate) fn light(data: [u8; 16], signed: bool) -> [[u16; 3]; 16] {
    let mut bits = Bits(u128::from_le_bytes(data));
    let mut code = bits.take(2);
    if code > 1 {
        code |= bits.take(3).wrapping_mul(4);
    }
    // (Four marks are of no way: that is black.)
    let Some((number, mode)) = (0usize..).zip(&MODES).find(|(_, mode)| mode.code == code) else {
        return [[0; 3]; 16];
    };
    let mut ends = [0i32; 12];
    for &(which, from, count) in mode.places {
        let v = bits.take(count.into()).wrapping_shl(from.into()).cast_signed();
        if let Some(slot) = ends.get_mut(usize::from(which)) {
            *slot |= v;
        }
    }
    let count = if number < 10 { 2 } else { 1 };
    let choice = if count == 2 { bits.take(5) } else { 0 };
    let far = !matches!(number, 9 | 10);
    for (four, less) in ends.as_chunks_mut::<4>().0.iter_mut().zip(mode.less) {
        let [first, rest @ ..] = four;
        if signed {
            *first = extended(*first, mode.whole);
        }
        for v in rest {
            if signed || far {
                *v = extended(*v, less);
            }
            if far {
                let mask = 1i32.wrapping_shl(mode.whole).wrapping_sub(1);
                *v = v.wrapping_add(*first) & mask;
                if signed {
                    *v = extended(*v, mode.whole);
                }
            }
        }
        *four = four.map(|v| widened(v, mode.whole, signed));
    }
    let [red, green, blue] = [0, 1, 2].map(|i| pick(ends.as_chunks::<4>().0, i));
    let len = if count == 2 { 3 } else { 4 };
    groups(count, choice).map(|(group, short)| {
        let way = way(len, bits.take(len.wrapping_sub(short.into())));
        [red, green, blue].map(|[a, b, c, d]| {
            let v = if group == 0 { between(a, b, way) } else { between(c, d, way) };
            // (All there are end at the greatest half.)
            let size = v.wrapping_abs().wrapping_mul(31).wrapping_shr(if signed { 5 } else { 6 });
            let own = u16::try_from(size).unwrap_or(0);
            if v < 0 && size > 0 { own | 0x8000 } else { own }
        })
    })
}
