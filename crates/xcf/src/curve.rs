//! sRGB's curve and its inverse, from tables: a power of a number costs ten times as much as looking it up.

use crate::{Error, many};

/// Bits of a number that say where it is between two steps: there are 512 steps from any number to twice that, and
/// a straight line from one to the next is off by two parts in a million at most.
const SHIFT: u32 = 14;
/// How many steps a number is after another of half its size.
const OCTAVE: usize = 1 << (23 - SHIFT);
/// Tables begin at a power of two below where each curve stops being a line, and end with 1.
const SEEN_FROM: f32 = 1.0 / 512.0;
const LIGHT_FROM: f32 = 1.0 / 32.0;
/// How many times the number doubles from there to 1.
const SEEN_OCTAVES: usize = 9;
const LIGHT_OCTAVES: usize = 5;
/// Up to here each curve is a line.
const SEEN_LINE: f32 = 0.003_130_8;
const LIGHT_LINE: f32 = 0.040_45;

/// The curves' own formulas, above their lines.
fn seen(v: f32) -> f32 {
    1.055 * v.powf(1.0 / 2.4) - 0.055
}

fn light(v: f32) -> f32 {
    ((v + 0.055) / 1.055).powf(2.4)
}

/// Light, from as it is stored in sRGB.
pub(crate) fn to_light(v: f32) -> f32 {
    if v <= LIGHT_LINE { v / 12.92 } else { light(v) }
}

/// (Without its tables, as [`Default`] has them, a curve is its formula.)
#[derive(Default)]
pub(crate) struct Curves {
    seen: Vec<f32>,
    light: Vec<f32>,
}

fn table(from: f32, octaves: usize, of: fn(f32) -> f32) -> Result<Vec<f32>, Error> {
    let mut all = many(octaves.saturating_mul(OCTAVE).saturating_add(1), 0.0)?;
    for (slot, bits) in all.iter_mut().zip((from.to_bits()..=u32::MAX).step_by(1 << SHIFT)) {
        *slot = of(f32::from_bits(bits));
    }
    Ok(all)
}

/// What a curve makes of a number, if its table has it.
fn find(all: &[f32], from: f32, v: f32) -> Option<f32> {
    let bits = v.to_bits().wrapping_sub(from.to_bits());
    let step = usize::try_from(bits.wrapping_shr(SHIFT)).ok()?;
    let &[a, b] = all.get(step..)?.first_chunk::<2>()?;
    let part = u16::try_from(bits & ((1 << SHIFT) - 1)).map_or(0.0, f32::from);
    Some(a + (b - a) * (part * (1.0 / 16_384.0)))
}

impl Curves {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            seen: table(SEEN_FROM, SEEN_OCTAVES, seen)?,
            light: table(LIGHT_FROM, LIGHT_OCTAVES, light)?,
        })
    }

    /// As it is stored in sRGB, from light.
    pub(crate) fn to_seen(&self, v: f32) -> f32 {
        if v <= SEEN_LINE {
            v * 12.92
        } else {
            find(&self.seen, SEEN_FROM, v).unwrap_or_else(|| seen(v))
        }
    }

    /// Light, from as it is stored in sRGB.
    pub(crate) fn to_light(&self, v: f32) -> f32 {
        if v <= LIGHT_LINE {
            v / 12.92
        } else {
            find(&self.light, LIGHT_FROM, v).unwrap_or_else(|| light(v))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_are_the_curves() {
        let curves = Curves::new().unwrap();
        // Every 997th number there is from 0 to 4, those that a table does not have among them.
        let slow = Curves::default();
        for bits in (0..4.0f32.to_bits()).step_by(997) {
            let v = f32::from_bits(bits);
            let (one, two) = (curves.to_seen(v), curves.to_light(v));
            let own = if v <= SEEN_LINE { v * 12.92 } else { seen(v) };
            assert!((one - own).abs() <= own * 1e-6, "{v}: {one} for {own}");
            assert!((two - to_light(v)).abs() <= to_light(v) * 3e-6, "{v}: {two}");
            assert_eq!((slow.to_seen(v), slow.to_light(v)), (own, to_light(v)));
        }
        assert!(curves.to_seen(f32::NAN).is_nan() && curves.to_light(f32::NAN).is_nan());
        assert_eq!((curves.to_seen(-1.0), curves.to_light(-12.92)), (-12.92, -1.0));
    }
}
