//! 256 waves to 512 samples, half of which overlap with those before them (ETSI TS 102 366, 6.9).

use std::f64::consts::PI;

/// How many samples a block gives, and how many waves it has.
pub(crate) const BLOCK: usize = 256;
/// How steep the window is: that of a Kaiser-Bessel window for AC-3.
const ALPHA: f64 = 5.0;

/// A number of two parts.
type Pair = (f32, f32);

/// The numbers that it needs.
#[derive(Clone, Debug)]
pub(crate) struct Table {
    window: [f32; BLOCK],
    /// By how much waves are turned before and after, of one long block and of two short ones.
    long: [Pair; 128],
    short: [Pair; 64],
    /// Turns of each of the seven steps of the fast transform.
    turns: [[Pair; 64]; 7],
}

fn real(own: usize) -> f64 {
    u32::try_from(own).map_or(0.0, f64::from)
}

/// To 32 bits.
#[expect(clippy::cast_possible_truncation, clippy::as_conversions, reason = "rounded, as is meant")]
fn single(own: f64) -> f32 {
    own as f32
}

/// The Bessel function of the first kind and order 0 of `2 * sqrt(own)`, which is a sum: further terms are too small to count.
fn bessel(own: f64) -> f64 {
    let mut term = 1.0;
    let mut sum = 1.0;
    for at in 1..64u32 {
        term *= own / f64::from(at) / f64::from(at);
        sum += term;
    }
    sum
}

impl Table {
    pub(crate) fn new() -> Self {
        // (The table of the standard has five places of it. It is the root of a sum of 257 of them.)
        let kaiser = |at: usize| {
            let along = real(at) / 128.0 - 1.0;
            let own = PI * ALPHA / 2.0;
            bessel(own * own * (1.0 - along * along))
        };
        let all: f64 = (0..=BLOCK).map(kaiser).sum();
        let mut sum = 0.0;
        let window = std::array::from_fn(|at| {
            sum += kaiser(at);
            single((sum / all).sqrt())
        });
        let turn = |part: f64| {
            let (sine, cosine) = (2.0 * PI * part).sin_cos();
            (single(cosine), single(sine))
        };
        let before = |at: usize, all: f64| {
            let (cosine, sine) = turn((8.0 * real(at) + 1.0) / all);
            (-cosine, -sine)
        };
        let turns = std::array::from_fn(|step| {
            let span = real(2usize.wrapping_shl(u32::try_from(step).unwrap_or(0)));
            std::array::from_fn(|at| turn(real(at) / span))
        });
        Self {
            window,
            long: std::array::from_fn(|at| before(at, 4096.0)),
            short: std::array::from_fn(|at| before(at, 2048.0)),
            turns,
        }
    }

    /// Makes sound of waves, `rest` being what is left of those before them, and then of these.
    pub(crate) fn sound(
        &self,
        waves: &[f32; BLOCK],
        is_short: bool,
        rest: &mut [f32; BLOCK],
    ) -> [f32; BLOCK] {
        let mut raw = [0.0; 512];
        if is_short {
            self.short(waves, &mut raw);
        } else {
            self.long(waves, &mut raw);
        }
        let (first, second) = raw.split_at_checked(BLOCK).unwrap_or((&raw, &[]));
        let mut sound = [0.0; BLOCK];
        let own = first.iter().zip(&self.window).zip(rest.iter());
        for (to, ((own, by), rest)) in sound.iter_mut().zip(own) {
            *to = 2.0 * (own * by + rest);
        }
        for ((to, own), by) in rest.iter_mut().zip(second).zip(self.window.iter().rev()) {
            *to = own * by;
        }
        sound
    }

    fn long(&self, waves: &[f32; BLOCK], raw: &mut [f32; 512]) {
        let own = self.turned(&self.long, |at| waves.get(at).copied().unwrap_or(0.0));
        let of = |at: usize| own.get(at).copied().unwrap_or((0.0, 0.0));
        let (quarters, _) = raw.as_chunks_mut::<128>();
        for (quarter, own) in quarters.iter_mut().enumerate() {
            for (at, to) in own.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let (up, down) = (at.wrapping_add(64), 63usize.wrapping_sub(at));
                *to = match quarter {
                    0 => [-of(up).1, of(down).0],
                    1 => [-of(at).0, of(127usize.wrapping_sub(at)).1],
                    2 => [-of(up).0, of(down).1],
                    _ => [of(at).1, -of(127usize.wrapping_sub(at)).0],
                };
            }
        }
    }

    /// Two of half the length, whose waves take turns.
    fn short(&self, waves: &[f32; BLOCK], raw: &mut [f32; 512]) {
        let (halves, _) = raw.as_chunks_mut::<BLOCK>();
        for (half, raw) in halves.iter_mut().enumerate() {
            let own = self.turned(&self.short, |at| {
                waves.get(at.wrapping_mul(2).wrapping_add(half)).copied().unwrap_or(0.0)
            });
            let of = |at: usize| own.get(at).copied().unwrap_or((0.0, 0.0));
            let (pairs, _) = raw.as_chunks_mut::<2>();
            for (place, to) in pairs.iter_mut().enumerate() {
                let at = place & 63;
                let down = 63usize.wrapping_sub(at);
                *to = match (half, place < 64) {
                    (0, true) => [-of(at).1, of(down).0],
                    (0, false) | (_, true) => [-of(at).0, of(down).1],
                    (_, false) => [of(at).1, -of(down).0],
                };
            }
        }
    }

    /// Turns waves, makes their sum for each place, and turns those.
    fn turned<const N: usize>(&self, turns: &[Pair; N], of: impl Fn(usize) -> f32) -> [Pair; N] {
        let last = N.wrapping_mul(2).wrapping_sub(1);
        let mut data = [(0.0, 0.0); N];
        let shift = usize::BITS.wrapping_sub(N.trailing_zeros());
        for (at, turn) in turns.iter().enumerate() {
            let twice = at.wrapping_mul(2);
            let own = times((of(last.wrapping_sub(twice)), of(twice)), *turn);
            if let Some(to) = data.get_mut(at.reverse_bits().wrapping_shr(shift)) {
                *to = own;
            }
        }
        // (Of 64 there are no 128.)
        let [one, two, three, four, five, six, seven] = &self.turns;
        step::<2>(&mut data, one);
        step::<4>(&mut data, two);
        step::<8>(&mut data, three);
        step::<16>(&mut data, four);
        step::<32>(&mut data, five);
        step::<64>(&mut data, six);
        step::<128>(&mut data, seven);
        for (own, turn) in data.iter_mut().zip(turns) {
            *own = times(*own, *turn);
        }
        data
    }
}

fn times(one: Pair, other: Pair) -> Pair {
    (one.0 * other.0 - one.1 * other.1, one.1 * other.0 + one.0 * other.1)
}

/// One step of the fast transform: of each two halves of `SPAN` one.
fn step<const SPAN: usize>(data: &mut [Pair], turns: &[Pair; 64]) {
    for own in data.as_chunks_mut::<SPAN>().0 {
        let Some((low, high)) = own.split_at_mut_checked(SPAN.wrapping_shr(1)) else { return };
        for ((low, high), turn) in low.iter_mut().zip(high).zip(turns) {
            let other = times(*high, *turn);
            (*low, *high) =
                ((low.0 + other.0, low.1 + other.1), (low.0 - other.0, low.1 - other.1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// By the sum that the standard has the fast transform for (6.9.4: a block of 512, or two of 256 whose middles are elsewhere).
    fn slow(waves: &[f32], shift: f64) -> Vec<f64> {
        let count = waves.len().wrapping_mul(2);
        (0..count)
            .map(|at| {
                let along = PI / (2.0 * real(count)) * (2.0 * real(at) + 1.0 + shift);
                let wave = |(k, own): (usize, &f32)| {
                    f64::from(*own) * (along * (2.0 * real(k) + 1.0)).cos()
                };
                -waves.iter().enumerate().map(wave).sum::<f64>()
            })
            .collect()
    }

    #[test]
    fn waves_are_what_their_sum_is() {
        let table = Table::new();
        let waves: [f32; BLOCK] =
            std::array::from_fn(|at| single((real(at) * 1.7).sin() / (1.0 + real(at) / 9.0)));
        let mut raw = [0.0; 512];
        table.long(&waves, &mut raw);
        for (own, exact) in raw.iter().zip(slow(&waves, 256.0)) {
            assert!((f64::from(*own) - exact).abs() < 1e-5, "{own} {exact}");
        }
        table.short(&waves, &mut raw);
        for (half, shift) in [(0, 0.0), (1, 256.0)] {
            let own: Vec<f32> = waves.iter().skip(half).step_by(2).copied().collect();
            for (own, exact) in raw.iter().skip(half * 256).zip(slow(&own, shift)) {
                assert!((f64::from(*own) - exact).abs() < 1e-5, "{half} {own} {exact}");
            }
        }
    }

    /// Some of the standard's table (6.33), which has five places.
    #[test]
    fn the_window_is_that_of_the_standard() {
        let table = Table::new();
        let some = [
            (0, 0.000_14),
            (1, 0.000_24),
            (9, 0.001_87),
            (50, 0.072_61),
            (100, 0.440_30),
            (127, 0.702_69),
            (128, 0.711_50),
            (150, 0.871_60),
            (200, 0.995_58),
            (240, 0.999_99),
            (255, 1.0),
        ];
        for (at, own) in some {
            let ours = table.window.get(at).copied().unwrap_or(0.0);
            assert!((ours - own).abs() < 6e-6, "{at}: {ours} {own}");
        }
    }
}
