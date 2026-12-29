//! What sound is made with: chance, lines and the filters that they are, and the two halves of a band. All follow libspeex step by step (see
//! docs/provenance.md), with its numbers of 32 bits, so that both hear the same.

use std::f64::consts::{FRAC_PI_2, PI};

/// To 32 bits.
#[expect(clippy::cast_possible_truncation, clippy::as_conversions, reason = "rounded, as is meant")]
pub(crate) fn single(own: f64) -> f32 {
    own as f32
}

/// Of a small number.
pub(crate) fn real(own: usize) -> f32 {
    u16::try_from(own).map_or(0.0, f32::from)
}

/// Multiplied with all 64 bits. (Libspeex does so here and there, and so both round to the same number.)
pub(crate) fn scaled(by: f64, own: f32) -> f32 {
    single(by * f64::from(own))
}

/// Next to nothing, where nothing would be divided by, or make a filter's sound so small that computers become slow.
pub(crate) const TINY: f32 = 1e-15;

/// Numbers by chance, always the same.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Chance(u32);

impl Chance {
    /// As all decoders begin.
    pub(crate) const NEW: Self = Self(1000);

    /// One, of those that are as loud as this together.
    pub(crate) fn next(&mut self, loud: f32) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        // (From 1 to 2, by the bits of a number.)
        let own = f32::from_bits(0x3F80_0000 | self.0 & 0x007F_FFFF) - 1.5;
        single(3.4642 * f64::from(loud) * f64::from(own))
    }
}

/// How loud samples are together.
pub(crate) fn loud(own: &[f32]) -> f32 {
    let sum = own.iter().fold(0.0, |sum, own| sum + own * own);
    single((0.1 + f64::from(sum / real(own.len()))).sqrt())
}

/// The lines of a quarter of a frame, between those of the last frame and its own; and no two nearer than this.
pub(crate) fn between<const N: usize>(
    last: &[f32; N],
    own: &[f32; N],
    quarter: usize,
    near: f32,
) -> [f32; N] {
    let part = (1.0 + real(quarter)) / 4.0;
    let mut to = [0.0; N];
    for (to, (last, own)) in to.iter_mut().zip(last.iter().zip(own)) {
        *to = (1.0 - part) * last + part * own;
    }
    if let Some(first) = to.first_mut() {
        *first = first.max(near);
    }
    if let Some(last) = to.last_mut() {
        *last = single(f64::from(*last).min(PI - f64::from(near)));
    }
    let after = to;
    let mut before = to.first().copied().unwrap_or(0.0);
    for (to, after) in to.iter_mut().skip(1).zip(after.iter().skip(2)) {
        *to = to.max(before + near);
        if *to > after - near {
            *to = 0.5 * (*to + after - near);
        }
        before = *to;
    }
    to
}

/// The cosine of up to half a turn, as libspeex has it: to about one part in 100,000. (Encoders hear their own sound with it, and lines are
/// near each other: so the exact one is not better, but another sound, 60 dB below.)
fn cosine(own: f32) -> f32 {
    let near = |own: f32| {
        let own = own * own;
        0.999_993_3 + own * (-0.499_912_44 + own * (0.041_487_747 + -0.001_271_209_5 * own))
    };
    if f64::from(own) < FRAC_PI_2 { near(own) } else { -near(single(PI - f64::from(own))) }
}

/// The filter that lines are, of which there are at most ten.
pub(crate) fn filter<const N: usize>(lines: &[f32; N]) -> [f32; N] {
    let mut turns = [(0.0f32, 0.0f32); 5];
    for (to, [one, two]) in turns.iter_mut().zip(lines.as_chunks::<2>().0) {
        *to = (2.0 * cosine(*one), 2.0 * cosine(*two));
    }
    let mut cells = [[0.0f32; 4]; 5];
    let mut ends = (0.0f32, 0.0f32);
    let (mut one, mut two) = (1.0, 1.0);
    let mut to = [0.0; N];
    // (What comes out first is always 1.)
    let mut first = 0.0;
    for to in std::iter::once(&mut first).chain(&mut to) {
        for (cell, turn) in cells.iter_mut().zip(turns).take(N / 2) {
            let [a, b, c, d] = *cell;
            *cell = [one, a, two, c];
            one = one - turn.0 * a + b;
            two = two - turn.1 * c + d;
        }
        *to = (one + ends.0 + (two - ends.1)) * 0.5;
        ends = (one, two);
        (one, two) = (0.0, 0.0);
    }
    to
}

/// Makes a filter's sound softer, the more so the longer it lasts.
pub(crate) fn fade(filter: &mut [f32], by: f32) {
    let mut part = by;
    for own in filter {
        *own *= part;
        part *= by;
    }
}

/// Sends samples through a filter, which remembers those before.
pub(crate) fn send<const N: usize>(own: &mut [f32], filter: &[f32; N], memory: &mut [f32; N]) {
    for own in own {
        let last = *memory;
        *own += last.first().copied().unwrap_or(0.0);
        let after = last.iter().skip(1).chain(&[0.0]);
        for (to, (after, by)) in memory.iter_mut().zip(after.zip(filter)) {
            *to = after - by * *own;
        }
    }
}

/// Takes the lowest sounds away, which nobody says.
pub(crate) fn lift(own: &mut [f32], is_wide: bool, memory: &mut [f32; 2]) {
    let (by, back) = if is_wide {
        ([0.98645, -1.97277, 0.98645], [-1.97226, 0.97332])
    } else {
        ([0.96446, -1.92879, 0.96446], [-1.92683, 0.93071])
    };
    for own in own {
        let to = by[0] * *own + memory[0];
        memory[0] = memory[1] + by[1] * *own - back[0] * to;
        memory[1] = by[2] * *own - back[1] * to;
        *own = to;
    }
}

/// How many samples of a half a sample of the whole is made of.
const TAPS: usize = 32;
/// The filter that puts both halves together: each second number of it. (The others are the same from the last on.)
const TAP: [f32; TAPS] = [
    0.000_035_961_89,
    -0.000_110_458_7,
    0.000_229_843_8,
    -0.000_382_363_1,
    0.000_530_853_9,
    -0.000_624_372_4,
    0.000_574_315_9,
    -0.000_258_476_7,
    -0.000_485_793_5,
    0.001_894_714,
    -0.004_313_674,
    0.008_287_56,
    -0.014_853_97,
    0.026_447,
    -0.050_954_87,
    0.138_236_3,
    0.460_098_1,
    -0.097_790_96,
    0.055_432_45,
    -0.037_649_73,
    0.027_160_55,
    -0.019_943_65,
    0.014_593_96,
    -0.010_506_89,
    0.007_367_171,
    -0.004_989_147,
    0.003_235_877,
    -0.001_986_177,
    0.001_138_26,
    -0.000_595_356_3,
    0.000_279_027_7,
    -0.000_112_351_5,
];

/// Puts a lower and an upper half of all sounds together.
#[derive(Clone, Debug)]
pub(crate) struct Join {
    /// The last samples of both, the last one last: the lower less the upper, and both together.
    last: [[f32; 2]; TAPS],
}

impl Join {
    /// Before the first sample: silence.
    pub(crate) const NEW: Self = Self { last: [[0.0; 2]; TAPS] };

    /// Two samples for each one of the halves.
    pub(crate) fn join(&mut self, low: &[f32], high: &[f32], to: &mut [f32]) {
        for ([even, odd], (low, high)) in
            to.as_chunks_mut::<2>().0.iter_mut().zip(low.iter().zip(high))
        {
            let [_, rest @ ..] = self.last;
            for (to, own) in
                self.last.iter_mut().zip(rest.iter().chain(&[[low - high, low + high]]))
            {
                *to = *own;
            }
            let sum = |sum: (f32, f32), (own, (one, two)): (&[f32; 2], (&f32, &f32))| {
                (sum.0 + one * own[0], sum.1 + two * own[1])
            };
            let taps = TAP.iter().zip(TAP.iter().rev());
            let own = self.last.iter().rev().zip(taps).fold((0.0, 0.0), sum);
            (*even, *odd) = (2.0 * own.0, 2.0 * own.1);
        }
    }
}
