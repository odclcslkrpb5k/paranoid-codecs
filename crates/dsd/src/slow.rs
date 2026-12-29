//! Bits made into samples such as others have them: eight times as slow, with as many bits as are needed. How that is done is nowhere told, and is our
//! own.

/// Bytes of the past that a sample is made of, with its own.
const PAST: usize = 8;
/// Eight bits that are as good as nothing: half of them are ones.
pub(crate) const NOTHING: u8 = 0x55;

/// The most that 24 bits can be, above 0 and below.
const LOUDEST: i32 = (1 << 23) - 1;

/// The first half of a filter that lets through what can be heard and nothing that would be heard by mistake; the other is the same the other way round.
///
/// That is a sinc of 110 kHz by a Kaiser window of beta 10.5, for bits of 2.8224 MHz: 0.1 dB is lost at 20 kHz, and what comes to be heard from
/// 331 kHz on is less by 104 dB at least (a test measures both). All of it is 2^23 - 1 in sixteenths: as much as 24 bits can be, if all are ones.
#[rustfmt::skip]
const HALF: [i32; 32] = [
    615, 1_632, 3_128, 4_774, 5_726, 4_456, -1_331, -14_614,
    -38_738, -76_819, -130_863, -200_657, -282_569, -368_424, -444_706, -492_321,
    -487_130, -401_390, -206_113, 125_786, 615_840, 1_276_283, 2_106_737, 3_091_818,
    4_200_148, 5_385_081, 6_587_266, 7_738_907, 8_769_367, 9_611_511, 10_208_088, 10_517_368,
];

/// What each byte adds to a sample, by how long ago it was: the first is the longest ago.
static ADDS: [[i32; 256]; PAST] = adds();

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "made while it is built"
)]
const fn adds() -> [[i32; 256]; PAST] {
    let mut all = [[0; 256]; PAST];
    let mut at = 0;
    while at < 2 * HALF.len() {
        let by = if at < HALF.len() { HALF[at] } else { HALF[2 * HALF.len() - 1 - at] };
        let mut own = 0;
        while own < 256 {
            all[at / 8][own] += if own & (0x80 >> (at % 8)) > 0 { by } else { -by };
            own += 1;
        }
        at += 1;
    }
    all
}

/// What was heard last of a channel.
#[derive(Clone, Copy, Debug)]
pub struct Past(u64);

impl Default for Past {
    fn default() -> Self {
        Self(u64::from_be_bytes([NOTHING; PAST]))
    }
}

impl Past {
    /// Eight bits more, the first of them highest: a sample of 24 bits.
    #[inline]
    pub fn sample(&mut self, own: u8) -> i32 {
        // (The longest ago is highest.)
        self.0 = self.0.wrapping_shl(8) | u64::from(own);
        let mut sum = 0i32;
        for (adds, own) in ADDS.iter().zip(self.0.to_be_bytes()) {
            sum = sum.wrapping_add(adds.get(usize::from(own)).copied().unwrap_or(0));
        }
        // (Bits that lie just as the filter does come to half as much again.)
        sum.wrapping_add(8).wrapping_shr(4).clamp(-LOUDEST, LOUDEST)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How much is left of a wave of so many Hz, of bits of 2.8224 MHz.
    fn left(rate: f64) -> f64 {
        let turn = 2.0 * std::f64::consts::PI * rate / 2_822_400.0;
        let far = (0..32)
            .rev()
            .zip(HALF)
            .map(|(at, by)| 2.0 * f64::from(by) * (turn * (f64::from(at) + 0.5)).cos());
        far.sum::<f64>().abs() / f64::from(((1 << 23) - 1) * 16)
    }

    #[test]
    fn what_is_heard_is_kept_and_nothing_else_becomes_it() {
        assert!((left(0.0) - 1.0).abs() < 1e-12);
        assert!((0..=20).all(|own| left(f64::from(own) * 1000.0) > 0.988));
        // (0.0000063 is -104 dB.)
        assert!((331..=1411).all(|own| left(f64::from(own) * 1000.0) < 0.000_006_3));
    }

    #[test]
    fn as_loud_as_it_can_be() {
        for (own, wanted) in [(0xFF, 0x7F_FFFF), (0, -0x7F_FFFF), (NOTHING, 0)] {
            let mut past = Past::default();
            let last = [0; 8].map(|_: u8| past.sample(own))[7];
            assert!((last - wanted).abs() <= 1, "{own}: {last}");
        }
    }

    /// Bits that lie as the filter does would come to more than 24 bits have.
    #[test]
    fn no_louder_than_there_is_room_for() {
        let like = HALF.map(|own| own > 0);
        let all: Vec<bool> = like.iter().chain(like.iter().rev()).copied().collect();
        let bytes = all
            .as_chunks::<8>()
            .0
            .iter()
            .map(|own| own.iter().fold(0u8, |sum, own| sum << 1 | u8::from(*own)));
        let (mut one, mut other) = (Past::default(), Past::default());
        let last = bytes.map(|own| [one.sample(own), other.sample(!own)]).last();
        assert_eq!(last, Some([0x7F_FFFF, -0x7F_FFFF]));
    }

    /// The first of eight bits is the highest: half a filter later, those count most that came last before the middle, which it is.
    #[test]
    fn the_highest_bit_is_the_first() {
        let [first, last] = [0xF0, 0x0F].map(|own| {
            let mut past = Past(0);
            [own, 0, 0, 0].map(|own| past.sample(own))[3]
        });
        assert!(first - last > 100_000, "{first} {last}");
    }
}
