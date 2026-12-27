//! The samples of the bands, as layers I and II have them (ISO/IEC 11172-3, 2.4.1.5, 2.4.1.6 and 2.4.3).

use crate::bits::Bits;
use crate::filter::BANDS;
use crate::header::{HEADER, Header, Layer};

/// The most times that a frame has samples of all bands.
pub(crate) const TIMES: usize = 36;

/// How samples are stored for each code (Tables 3-B.2 and 3-B.4; ISO/IEC 13818-3, Table B.1): 0 for none, 2 to 16 for so many bits, and
/// from 17 on three in one number, each of 3, 5 or 9 steps. (As `minimp3` has them, which is CC0: see `window.rs`.)
const HIGH: [u8; 16] = [0, 17, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
const MIDDLE: [u8; 16] = [0, 17, 18, 3, 19, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 16];
const SMALL: [u8; 16] = [0, 17, 18, 3, 19, 4, 5, 16, 0, 0, 0, 0, 0, 0, 0, 0];
const LEAST: [u8; 16] = [0, 17, 18, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const SLOW: [u8; 16] = [0, 17, 18, 19, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
const LOW: [u8; 16] = [0, 17, 18, 3, 19, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14];
/// Of layer I. (The last code is not allowed.)
const FIRST: [u8; 16] = [0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 0];

/// The same for so many bands, whose codes have so many bits.
type Rows = &'static [(usize, u8, &'static [u8; 16])];
/// Of all 32 bands of layer I (2.4.2.5).
const FIRST_ROWS: Rows = &[(32, 4, &FIRST)];
/// Of layer II, at 56 kbit/s and more for a channel (Tables B.2a and B.2b).
const HIGH_ROWS: Rows = &[(3, 4, &HIGH), (8, 4, &MIDDLE), (12, 3, &SMALL), (7, 2, &LEAST)];
/// Of layer II, for less (Tables B.2c and B.2d).
const SLOW_ROWS: Rows = &[(2, 4, &SLOW), (10, 3, &SLOW)];
/// Of layer II, at half the rates of samples (ISO/IEC 13818-3, Table B.1).
const LOW_ROWS: Rows = &[(4, 4, &LOW), (7, 3, &SLOW), (19, 2, &SLOW)];

/// The polynomial of the sum: x^16 + x^15 + x^2 + 1 (2.4.3.1). It begins as all ones.
const SUM: u16 = 0x8005;

/// A band of a channel: how its samples are stored, and what they are times, in each third of the frame.
#[derive(Clone, Copy, Debug, Default)]
struct Band {
    how: u8,
    /// Which of the three are stored (Table 3-B.2, `scfsi`).
    which: u16,
    scales: [f32; 3],
}

/// The samples of a frame: for each channel, each time and each band.
pub(crate) type Samples = [[[f32; BANDS]; TIMES]; 2];

/// What is known of a frame that was read.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Read {
    pub(crate) times: usize,
    /// All that was read makes sense.
    pub(crate) is_right: bool,
    /// Whether the sum is right, if there is one.
    pub(crate) sum: Option<bool>,
}

/// How bands are stored, and how many there are (Table 3-B.2).
fn rows(header: &Header) -> (Rows, usize) {
    let kind = header.kind;
    if kind.layer == Layer::First {
        return (FIRST_ROWS, 32);
    }
    if !kind.is_one {
        return (LOW_ROWS, 30);
    }
    let speed = if kind.channels == 1 { header.speed } else { header.speed.wrapping_shr(1) };
    match (speed, kind.rate) {
        (..56, 32_000) => (SLOW_ROWS, 12),
        (..56, _) => (SLOW_ROWS, 8),
        (96.., 32_000 | 44_100) => (HIGH_ROWS, 30),
        _ => (HIGH_ROWS, 27),
    }
}

/// What samples are times: a third of a doubling less for each.
fn scale(code: u16) -> f32 {
    let third = match code.checked_rem(3) {
        Some(0) => 2.0,
        Some(1) => 1.587_401,
        _ => 1.259_921,
    };
    let halves = code.checked_div(3).unwrap_or(0);
    third
        / f32::from(1u16.checked_shl(halves.min(15).into()).unwrap_or(1))
        / f32::from(1u16.checked_shl(halves.saturating_sub(15).into()).unwrap_or(1))
}

/// Reads a frame, which has all bytes that its header says.
pub(crate) fn read(header: &Header, frame: &[u8], samples: &mut Samples) -> Read {
    let mut bits = Bits::new(frame);
    bits.at = HEADER.saturating_mul(8);
    let stored = header.has_sum.then(|| bits.read(16));
    let from = bits.at;
    let (rows, count) = rows(header);
    let channels = header.kind.channels;
    let is_first = header.kind.layer == Layer::First;
    let mut bands = [[Band::default(); 2]; BANDS];
    let mut is_right = true;
    let all = rows.iter().flat_map(|own| std::iter::repeat_n((own.1, own.2), own.0));
    for ((band, (long, codes)), at) in bands.iter_mut().zip(all).zip(0..count) {
        // (Where both channels have the same samples, they are stored once.)
        let mut code = 0;
        for (channel, own) in band.iter_mut().take(channels).enumerate() {
            if channel == 0 || at < header.joint {
                code = bits.read(long);
            }
            own.how = codes.get(usize::from(code)).copied().unwrap_or(0);
            is_right &= !is_first || code != 15;
        }
    }
    let stored_bands = || 0..count;
    for (band, _) in bands.iter_mut().zip(stored_bands()) {
        for own in band.iter_mut().filter(|own| own.how > 0) {
            // (Of layer I one is stored.)
            own.which = if is_first { 2 } else { bits.read(2) };
        }
    }
    let sum = stored.map(|stored| stored == sum(frame, from, bits.at));
    for (band, _) in bands.iter_mut().zip(stored_bands()) {
        for own in band.iter_mut().filter(|own| own.how > 0) {
            let mut next = || scale(bits.read(6));
            let first = next();
            own.scales = match own.which {
                0 => [first, next(), next()],
                1 => [first, first, next()],
                2 => [first; 3],
                _ => {
                    let last = next();
                    [first, last, last]
                }
            };
        }
    }
    // Three times at once, but of layer I.
    let (times, at_once) = if is_first { (12, 1) } else { (TIMES, 3) };
    for own in samples.iter_mut().flat_map(|own| own.iter_mut().take(times)) {
        own.fill(0.0);
    }
    for time in (0..times).step_by(at_once) {
        let third = if is_first { 0 } else { time.wrapping_div(12) };
        for (at, band) in bands.iter().enumerate().take(count) {
            let mut three = [0.0; 3];
            for (channel, (own, samples)) in
                band.iter().zip(samples.iter_mut()).take(channels).enumerate()
            {
                if own.how == 0 {
                    continue;
                }
                if channel == 0 || at < header.joint {
                    three = take(&mut bits, own.how, at_once);
                }
                let scale = own.scales.get(third).copied().unwrap_or(0.0);
                let to = samples.iter_mut().skip(time).take(at_once);
                for (to, own) in to.filter_map(|own| own.get_mut(at)).zip(three) {
                    *to = own * scale;
                }
            }
        }
    }
    Read { times, is_right: is_right && !bits.is_over(), sum }
}

/// Samples of a band that follow each other, up to 3: from -1 to 1.
fn take(bits: &mut Bits<'_>, how: u8, count: usize) -> [f32; 3] {
    let mut three = [0.0; 3];
    let (long, steps) = match how {
        17 => (5, 3u16),
        18 => (7, 5),
        19 => (10, 9),
        _ => (how, 0),
    };
    if steps > 0 {
        let mut all = bits.read(long);
        for to in &mut three {
            let own = all.checked_rem(steps).unwrap_or(0);
            all = all.checked_div(steps).unwrap_or(0);
            let steps = f32::from(steps);
            *to = (f32::from(own) * 2.0 - (steps - 1.0)) / steps;
        }
        return three;
    }
    // As many steps as so many bits can tell, but one: the middle one is 0.
    let steps = f32::from(u16::MAX.checked_shr(16u32.saturating_sub(long.into())).unwrap_or(0));
    for to in three.iter_mut().take(count) {
        *to = (f32::from(bits.read(long)) * 2.0 - (steps - 1.0)) / steps;
    }
    three
}

/// The sum over the header's last two bytes and the bits from here to there.
pub(crate) fn sum(frame: &[u8], from: usize, to: usize) -> u16 {
    let mut sum = u16::MAX;
    let mut add = |mut bits: Bits<'_>, count: usize| {
        for _ in 0..count {
            let is_turned = (sum.wrapping_shr(15) ^ bits.read(1)) & 1 == 1;
            sum = sum.wrapping_shl(1) ^ if is_turned { SUM } else { 0 };
        }
    };
    let mut bits = Bits::new(frame);
    bits.at = 16;
    add(bits, 16);
    bits.at = from;
    add(bits, to.saturating_sub(from));
    sum
}
