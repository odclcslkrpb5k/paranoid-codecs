//! Lines of the spectrum to samples of 32 bands, as layer III has them (ISO/IEC 11172-3, 2.4.3.4).

use crate::filter::BANDS;
use std::f64::consts::PI;

/// Lines of a band, and samples that come of them.
pub(crate) const EACH: usize = 18;
/// Lines of all bands.
pub(crate) const LINES: usize = BANDS * EACH;
/// Lines of one of the three short blocks of a band.
const SHORT: usize = 6;

/// By how much the sound of a band beside another is found in that (Table 3-B.9), from the border on.
const LEAKS: [f64; 8] = [-0.6, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037];

/// The shape of a block: as long as it can be, the last or the first long one beside short ones, or three short ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Shape {
    #[default]
    Long,
    Start,
    Short,
    Stop,
}

/// The numbers that this needs.
#[derive(Clone, Debug)]
pub(crate) struct Waves {
    /// Of a line of a long block its height at each time, under the window of each shape that is long: first those of the block's own
    /// time, and then those that are added to the next one's.
    long: [[[f32; 2 * EACH]; EACH]; 3],
    short: [[f32; 2 * SHORT]; SHORT],
    /// By how much both sides of a border are taken, and by how much they are found at the other.
    leaks: [(f32, f32); 8],
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "sines and their like, of which 24 bits are kept"
)]
fn single(own: f64) -> f32 {
    own as f32
}

fn real(own: usize) -> f64 {
    f64::from(u32::try_from(own).unwrap_or(0))
}

/// The height of a line at a time, in blocks of so many lines.
fn wave(line: usize, time: usize, lines: usize) -> f64 {
    let half = real(lines) / 2.0;
    (PI / real(lines) * (real(time) + 0.5 + half) * (real(line) + 0.5)).cos()
}

/// The window of a long block at a time.
fn window(shape: Shape, time: usize) -> f64 {
    let sine = |at: f64, count: usize| (PI / 2.0 / real(count) * (at + 0.5)).sin();
    let at = real(time);
    match (shape, time) {
        (Shape::Stop, _) => window(Shape::Start, 35usize.saturating_sub(time)),
        (Shape::Start, 18..24) => 1.0,
        (Shape::Start, 24..30) => sine(at - 18.0, SHORT),
        (Shape::Start, 30..) => 0.0,
        _ => sine(at, EACH),
    }
}

impl Waves {
    pub(crate) fn new() -> Self {
        let long = [Shape::Long, Shape::Start, Shape::Stop].map(|shape| {
            std::array::from_fn(|line| {
                std::array::from_fn(|time| single(window(shape, time) * wave(line, time, EACH)))
            })
        });
        let short = std::array::from_fn(|line| {
            std::array::from_fn(|time| {
                let window = (PI / 12.0 * (real(time) + 0.5)).sin();
                single(window * wave(line, time, SHORT))
            })
        });
        let leaks = LEAKS.map(|own| {
            let all = 1.0 / (1.0 + own * own).sqrt();
            (single(all), single(own * all))
        });
        Self { long, short, leaks }
    }

    /// Takes out what bands have of those beside them, at the first so many borders.
    pub(crate) fn unmix(&self, lines: &mut [f32; LINES], borders: usize) {
        for border in (1..BANDS).take(borders) {
            let place = border.saturating_mul(EACH);
            let Some((low, high)) = lines.split_at_mut_checked(place) else { return };
            for ((low, high), (own, other)) in low.iter_mut().rev().zip(high).zip(&self.leaks) {
                (*low, *high) = (*low * own - *high * other, *high * own + *low * other);
            }
        }
    }

    /// Makes the samples of a band from its lines, and keeps what of them is of the time after.
    pub(crate) fn sound(&self, lines: &[f32], shape: Shape, rest: &mut [f32; EACH]) -> [f32; EACH] {
        let mut both = [0.0f32; 2 * EACH];
        let [long, start, stop] = &self.long;
        let waves = match shape {
            Shape::Long => long,
            Shape::Start => start,
            Shape::Stop => stop,
            Shape::Short => {
                for block in 0..3usize {
                    let own = lines.iter().skip(block).step_by(3);
                    let from = block.saturating_add(1).saturating_mul(SHORT);
                    for (line, wave) in own.zip(&self.short).filter(|own| *own.0 != 0.0) {
                        for (to, wave) in both.iter_mut().skip(from).zip(wave) {
                            *to += line * wave;
                        }
                    }
                }
                return add(&both, rest);
            }
        };
        for (line, wave) in lines.iter().zip(waves).filter(|own| *own.0 != 0.0) {
            for (to, wave) in both.iter_mut().zip(wave) {
                *to += line * wave;
            }
        }
        add(&both, rest)
    }
}

fn add(both: &[f32; 2 * EACH], rest: &mut [f32; EACH]) -> [f32; EACH] {
    let (now, later) = both.split_at_checked(EACH).unwrap_or((both, &[]));
    let mut own = *rest;
    for (to, now) in own.iter_mut().zip(now) {
        *to += now;
    }
    for (to, later) in rest.iter_mut().zip(later) {
        *to = *later;
    }
    own
}
