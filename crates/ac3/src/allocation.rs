//! How many bits each number has: not stored, but found from how loud its neighbours are, as an ear hears them (ETSI TS 102 366, 6.2).
//! All of it is whole numbers, 128 of which are 6 dB.

/// How many bands an ear has here.
const BANDS: usize = 50;
/// The first bin of each band, and the end (Table 6.12).
const EDGES: [usize; BANDS + 1] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 31, 34, 37, 40, 43, 46, 49, 55, 61, 67, 73, 79, 85, 97, 109, 121, 133, 157, 181,
    205, 229, 253,
];
/// How much two sounds together are louder than the louder one, for each two that they are apart (Table 6.14); further apart it is 0.
const TOGETHER: [u8; 210] = [
    64, 63, 62, 61, 60, 59, 58, 57, 56, 55, 54, 53, 52, 52, 51, 50, 49, 48, 47, 47, 46, 45, 44, 44,
    43, 42, 41, 41, 40, 39, 38, 38, 37, 36, 36, 35, 35, 34, 33, 33, 32, 32, 31, 30, 30, 29, 29, 28,
    28, 27, 27, 26, 26, 25, 25, 24, 24, 23, 23, 22, 22, 21, 21, 21, 20, 20, 19, 19, 19, 18, 18, 18,
    17, 17, 17, 16, 16, 16, 15, 15, 15, 14, 14, 14, 13, 13, 13, 13, 12, 12, 12, 12, 11, 11, 11, 11,
    10, 10, 10, 10, 10, 9, 9, 9, 9, 9, 8, 8, 8, 8, 8, 8, 7, 7, 7, 7, 7, 7, 6, 6, 6, 6, 6, 6, 6, 6,
    5, 5, 5, 5, 5, 5, 5, 5, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3,
    3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
];
/// What an ear hears at all, in each band, at 48,000, 44,100 and 32,000 samples a second (Table 6.15).
const HEARD: [[i32; BANDS]; 3] = [
    [
        0x4D0, 0x4D0, 0x440, 0x400, 0x3E0, 0x3C0, 0x3B0, 0x3B0, 0x3A0, 0x3A0, 0x3A0, 0x3A0, 0x3A0,
        0x390, 0x390, 0x390, 0x380, 0x380, 0x370, 0x370, 0x360, 0x360, 0x350, 0x350, 0x340, 0x340,
        0x330, 0x320, 0x310, 0x300, 0x2F0, 0x2F0, 0x2F0, 0x2F0, 0x300, 0x310, 0x340, 0x390, 0x3E0,
        0x420, 0x460, 0x490, 0x4A0, 0x460, 0x440, 0x440, 0x520, 0x800, 0x840, 0x840,
    ],
    [
        0x4F0, 0x4F0, 0x460, 0x410, 0x3E0, 0x3D0, 0x3C0, 0x3B0, 0x3B0, 0x3A0, 0x3A0, 0x3A0, 0x3A0,
        0x3A0, 0x390, 0x390, 0x390, 0x380, 0x380, 0x380, 0x370, 0x370, 0x360, 0x360, 0x350, 0x350,
        0x340, 0x340, 0x320, 0x310, 0x300, 0x2F0, 0x2F0, 0x2F0, 0x2F0, 0x300, 0x320, 0x350, 0x390,
        0x3E0, 0x420, 0x450, 0x4A0, 0x490, 0x460, 0x440, 0x480, 0x630, 0x840, 0x840,
    ],
    [
        0x580, 0x580, 0x4B0, 0x450, 0x420, 0x3F0, 0x3E0, 0x3D0, 0x3C0, 0x3B0, 0x3B0, 0x3B0, 0x3A0,
        0x3A0, 0x3A0, 0x3A0, 0x3A0, 0x3A0, 0x3A0, 0x3A0, 0x390, 0x390, 0x390, 0x390, 0x380, 0x380,
        0x380, 0x370, 0x360, 0x350, 0x340, 0x330, 0x320, 0x310, 0x300, 0x2F0, 0x2F0, 0x2F0, 0x300,
        0x310, 0x330, 0x350, 0x3C0, 0x410, 0x470, 0x4A0, 0x460, 0x440, 0x450, 0x4E0,
    ],
];
/// What the codes of a [`Model`] mean (Tables 6.6 to 6.10).
const SLOW_DECAYS: [i32; 4] = [0x0F, 0x11, 0x13, 0x15];
const FAST_DECAYS: [i32; 4] = [0x3F, 0x53, 0x67, 0x7B];
const SLOW_GAINS: [i32; 4] = [0x540, 0x4D8, 0x478, 0x410];
const KNEES: [i32; 4] = [0, 0x700, 0x900, 0xB00];
const FLOORS: [i32; 8] = [0x2F0, 0x2B0, 0x270, 0x230, 0x1F0, 0x170, 0x0F0, -0x800];
/// The kind of number for each 32 by which it is louder than what hides it (Table 6.16).
pub(crate) const PLAIN: [u8; 64] = [
    0, 1, 1, 1, 1, 1, 2, 2, 3, 3, 3, 4, 4, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8, 8, 9, 9, 9, 9,
    10, 10, 10, 10, 11, 11, 11, 11, 12, 12, 12, 12, 13, 13, 13, 13, 14, 14, 14, 14, 14, 14, 14, 14,
    15, 15, 15, 15, 15, 15, 15, 15, 15,
];
/// And for numbers that are six blocks' at once (Table E.2.1).
pub(crate) const HYBRID: [u8; 64] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 8, 8, 8, 9, 9, 9, 10, 10, 10, 10, 11, 11, 11, 11, 12, 12, 12, 12,
    13, 13, 13, 13, 14, 14, 14, 14, 15, 15, 15, 15, 16, 16, 16, 16, 17, 17, 17, 17, 18, 18, 18, 18,
    18, 18, 18, 18, 19, 19, 19, 19, 19, 19, 19, 19, 19,
];
/// The band from which on no more is made of low sounds that are alone, and in which the ear's lowest bands end.
const LOW_END: usize = 22;
/// How many bands the channel for low sounds has: its last has none after it to look at.
const LOW_BANDS: usize = 7;

/// How much of a sound its neighbours hide: the same for all channels of a block.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Model {
    slow_decay: i32,
    fast_decay: i32,
    slow_gain: i32,
    knee: i32,
    floor: i32,
}

impl Model {
    /// From the codes, of which there are 4 of each, and 8 of the last.
    pub(crate) fn new([slow, fast, gain, knee, floor]: [usize; 5]) -> Self {
        let of = |all: &[i32], at: usize| all.get(at).copied().unwrap_or(0);
        Self {
            slow_decay: of(&SLOW_DECAYS, slow),
            fast_decay: of(&FAST_DECAYS, fast),
            slow_gain: of(&SLOW_GAINS, gain),
            knee: of(&KNEES, knee),
            floor: of(&FLOORS, floor),
        }
    }
}

/// Bands in which more or fewer bits were taken than are found here: how many are left out before them, how many they are, and the code.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Change {
    pub(crate) skip: usize,
    pub(crate) bands: usize,
    pub(crate) code: u8,
}

/// One channel's numbers.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Own<'a> {
    pub(crate) exponents: &'a [u8; 256],
    pub(crate) from: usize,
    pub(crate) to: usize,
    /// The code of the rate, and whether it is half of that.
    pub(crate) rate: (usize, bool),
    pub(crate) fast_gain: u8,
    /// 32 of them are 6 dB: how much more is stored than has to be.
    pub(crate) offset: i32,
    /// What comes from below the first band: of the channel that others share.
    pub(crate) leaks: Option<(i32, i32)>,
    pub(crate) changes: &'a [Change],
}

/// The band that a bin is in.
fn band_of(bin: usize) -> usize {
    EDGES.iter().take_while(|own| **own <= bin).map(|_| 1usize).sum::<usize>().saturating_sub(1)
}

fn at(all: &[i32; BANDS], band: usize) -> i32 {
    all.get(band).copied().unwrap_or(0)
}

/// How loud a bin is, of 3,072.
fn level(exponent: u8) -> i32 {
    3072i32.wrapping_sub(i32::from(exponent).wrapping_mul(128))
}

/// How loud two sounds are together.
fn together(one: i32, other: i32) -> i32 {
    let apart =
        usize::try_from(one.wrapping_sub(other).unsigned_abs().wrapping_shr(1)).unwrap_or(0);
    let more = TOGETHER.get(apart).copied().unwrap_or(0);
    one.max(other).wrapping_add(more.into())
}

/// Finds the kind of each number from `own.from` to `own.to`, of `kinds`.
pub(crate) fn allocate(model: &Model, own: &Own<'_>, kinds: &[u8; 64], to: &mut [u8; 256]) {
    let first = band_of(own.from);
    let last = band_of(own.to.saturating_sub(1)).wrapping_add(1);
    let mut loud = [0; BANDS];
    let bands = || EDGES.iter().zip(EDGES.iter().skip(1)).enumerate();
    let within = |from: usize, end: usize| (from.max(own.from), end.min(own.to));
    for ((_, (from, end)), loud) in bands().zip(&mut loud) {
        let (from, end) = within(*from, *end);
        let mut all =
            own.exponents.get(from..end).unwrap_or_default().iter().map(|own| level(*own));
        *loud = all.next().map_or(0, |one| all.fold(one, together));
    }
    let mut mask = hidden(model, own, &loud, first, last);
    let heard = HEARD.get(own.rate.0).unwrap_or(&[0; BANDS]);
    for ((band, mask), loud) in mask.iter_mut().enumerate().zip(&loud) {
        if *loud < model.knee {
            *mask = mask.wrapping_add(model.knee.wrapping_sub(*loud).wrapping_shr(2));
        }
        *mask = (*mask).max(at(heard, band.wrapping_shr(u32::from(own.rate.1))));
    }
    change(own.changes, &mut mask);
    for ((_, (from, end)), mask) in bands().zip(&mask) {
        let mask = mask.wrapping_sub(own.offset).wrapping_sub(model.floor).max(0) & 0x1FE0;
        let mask = mask.wrapping_add(model.floor);
        let (from, end) = within(*from, *end);
        let exponents = own.exponents.get(from..end).unwrap_or_default();
        for (to, exponent) in to.get_mut(from..end).unwrap_or_default().iter_mut().zip(exponents) {
            let above = level(*exponent).wrapping_sub(mask).wrapping_shr(5).clamp(0, 63);
            *to = usize::try_from(above).ok().and_then(|at| kinds.get(at)).copied().unwrap_or(0);
        }
    }
}

/// How loud each band's neighbours are in it, together with itself (6.2.2.4).
fn hidden(
    model: &Model,
    own: &Own<'_>,
    loud: &[i32; BANDS],
    first: usize,
    last: usize,
) -> [i32; BANDS] {
    let fast_gain = i32::from(own.fast_gain).wrapping_add(1).wrapping_mul(128);
    let fast_of = |band: usize| at(loud, band).wrapping_sub(fast_gain);
    let slow_of = |band: usize| at(loud, band).wrapping_sub(model.slow_gain);
    let mut all = [0; BANDS];
    let mut set = |band: usize, own: i32| {
        if let Some(to) = all.get_mut(band) {
            *to = own;
        }
    };
    let mut low = 0;
    let mut begin = first;
    let (mut fast, mut slow) = own.leaks.unwrap_or((0, 0));
    // (The last band of the channel for low sounds has none after it.)
    let has_next = |band: usize| last != LOW_BANDS || band != LOW_BANDS.wrapping_sub(1);
    let lower =
        |low: i32, band: usize| alone(low, at(loud, band), at(loud, band.wrapping_add(1)), band);
    if own.leaks.is_none() {
        for band in 0..2 {
            low = lower(low, band);
            set(band, fast_of(band).wrapping_sub(low));
        }
        begin = LOW_BANDS;
        for band in 2..LOW_BANDS {
            if has_next(band) {
                low = lower(low, band);
            }
            (fast, slow) = (fast_of(band), slow_of(band));
            set(band, fast.wrapping_sub(low));
            // (Up to the first band after which it is not less loud nothing comes from below.)
            if has_next(band) && at(loud, band) <= at(loud, band.wrapping_add(1)) {
                begin = band.wrapping_add(1);
                break;
            }
        }
    }
    for band in begin..last {
        let is_low = band < LOW_END && own.leaks.is_none();
        if is_low && has_next(band) {
            low = lower(low, band);
        }
        fast = fast.wrapping_sub(model.fast_decay).max(fast_of(band));
        slow = slow.wrapping_sub(model.slow_decay).max(slow_of(band));
        set(band, fast.wrapping_sub(if is_low { low } else { 0 }).max(slow));
    }
    all
}

/// How much more is heard of a low band because the one after it is far louder, or was a little lower down.
fn alone(low: i32, loud: i32, next: i32, band: usize) -> i32 {
    let (much, less) = match band {
        0..7 => (384, 64),
        7..20 => (320, 64),
        _ => return low.wrapping_sub(128).max(0),
    };
    if loud.wrapping_add(256) == next {
        much
    } else if loud > next {
        low.wrapping_sub(less).max(0)
    } else {
        low
    }
}

/// Bands that the one who made the stream wanted otherwise (6.2.2.6).
fn change(changes: &[Change], mask: &mut [i32; BANDS]) {
    let mut band = 0usize;
    for own in changes {
        band = band.saturating_add(own.skip);
        let code = i32::from(own.code);
        // (6 dB for each: from 4 less to 1 less, and from 1 more to 4 more.)
        let steps = if code >= 4 { code.wrapping_sub(3) } else { code.wrapping_sub(4) };
        for mask in mask.iter_mut().skip(band).take(own.bands) {
            *mask = mask.wrapping_add(steps.wrapping_mul(128));
        }
        band = band.saturating_add(own.bands);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bands are counted from the first of all, for the channel that others share too: `FFmpeg` counts that one's from its own first.
    #[test]
    fn changes_are_of_bands_of_any_channel() {
        let model = Model::new([2, 1, 1, 2, 7]);
        let skip = EDGES.iter().position(|own| *own == 61).unwrap_or(0);
        let change = Change { skip, bands: 1, code: 7 };
        let of = |changes: &[Change]| {
            let own = Own {
                exponents: &[5; 256],
                from: 37,
                to: 109,
                rate: (0, false),
                fast_gain: 4,
                offset: 0,
                leaks: Some((768, 768)),
                changes,
            };
            let mut kinds = [0; 256];
            allocate(&model, &own, &PLAIN, &mut kinds);
            kinds
        };
        let (plain, changed) = (of(&[]), of(&[change]));
        let end = EDGES.get(skip + 1).copied().unwrap_or(0);
        for (bin, (one, other)) in plain.iter().zip(&changed).enumerate() {
            assert_eq!(one != other, (61..end).contains(&bin), "{bin}");
        }
    }
}
