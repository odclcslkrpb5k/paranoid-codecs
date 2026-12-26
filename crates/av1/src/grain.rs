//! Film grain, which is not stored but made again (§7.18.3).
#![expect(
    clippy::similar_names,
    clippy::large_stack_arrays,
    reason = "the least and the last; and 24 KB, once for each plane"
)]

use crate::frame::Grain;
use crate::predict::Plane;
use crate::tables::GAUSSIAN_SEQUENCE;
use crate::tile::at;
use crate::{Error, many};

/// A piece of grain, from which squares are taken: columns and rows.
const WIDE: usize = 82;
const HIGH: usize = 73;
/// How many rows are done at once, and how many more there are of each strip, to go over to the next.
const STRIP: usize = 32;
const MORE: usize = 2;

type Piece = [[i32; WIDE]; HIGH];

/// §7.18.3.2.
struct Chance(u32);

impl Chance {
    fn next(&mut self, bits: u32) -> usize {
        let r = self.0;
        let bit = (r ^ r.wrapping_shr(1) ^ r.wrapping_shr(3) ^ r.wrapping_shr(12)) & 1;
        self.0 = r.wrapping_shr(1) | bit.wrapping_shl(15);
        let v =
            self.0.wrapping_shr(16u32.wrapping_sub(bits)) & 1u32.wrapping_shl(bits).wrapping_sub(1);
        usize::try_from(v).unwrap_or(0)
    }
}

fn rounded(v: i32, bits: u32) -> i32 {
    v.wrapping_add(1i32.wrapping_shl(bits) / 2).wrapping_shr(bits)
}

/// What the picture is.
#[derive(Clone, Copy)]
pub(crate) struct Grained {
    pub(crate) size: (usize, usize),
    pub(crate) halved: (bool, bool),
    pub(crate) depth: u8,
    /// Its colours are red, green and blue.
    pub(crate) plain: bool,
}

/// §7.18.3.3: chance, and then of each number some of those before it, and of light where a colour is.
fn piece(grain: &Grain, number: usize, light: Option<&Piece>, picture: Grained) -> Piece {
    let mut out = [[0; WIDE]; HIGH];
    let (halved_x, halved_y) = if number > 0 { picture.halved } else { (false, false) };
    let (wide, high) = (if halved_x { 44 } else { WIDE }, if halved_y { 38 } else { HIGH });
    let seed = u32::from(grain.seed)
        ^ match number {
            0 => 0,
            1 => 0xB524,
            _ => 0x49D8,
        };
    let mut chance = Chance(seed);
    let shift = 12u32.wrapping_sub(picture.depth.into()).wrapping_add(grain.shift.into());
    for row in out.iter_mut().take(high) {
        for slot in row.iter_mut().take(wide) {
            *slot = rounded(at::<i16>(&GAUSSIAN_SEQUENCE, chance.next(11)).into(), shift);
        }
    }
    let middle = 128i32.wrapping_shl(u32::from(picture.depth).wrapping_sub(8));
    let from = grain.from.get(number).map_or(&[][..], |own| &own[..]);
    let lag = usize::from(grain.lag);
    let side = lag.wrapping_mul(2).wrapping_add(1);
    let (x_shift, y_shift) = (u32::from(halved_x), u32::from(halved_y));
    for y in 3..high {
        for x in 3..wide.wrapping_sub(3) {
            let mut sum = 0i32;
            for (i, &much) in from.iter().enumerate() {
                let (down, over) =
                    (i.checked_div(side).unwrap_or(0), i.checked_rem(side).unwrap_or(0));
                let v = if down == lag && over == lag {
                    // The last is of light.
                    let first = |place: usize, shift: u32| {
                        place.wrapping_sub(3).wrapping_shl(shift).wrapping_add(3)
                    };
                    let (light_x, light_y) = (first(x, x_shift), first(y, y_shift));
                    let mut v = 0i32;
                    for row in light
                        .map_or(&[][..], |own| &own[..])
                        .iter()
                        .skip(light_y)
                        .take(1usize.wrapping_shl(y_shift))
                    {
                        for own in row.iter().skip(light_x).take(1usize.wrapping_shl(x_shift)) {
                            v = v.wrapping_add(*own);
                        }
                    }
                    rounded(v, x_shift.wrapping_add(y_shift))
                } else {
                    let row = out.get(y.wrapping_add(down).wrapping_sub(lag));
                    row.map_or(0, |row| at(row, x.wrapping_add(over).wrapping_sub(lag)))
                };
                sum = sum.wrapping_add(v.wrapping_mul(much.into()));
            }
            if let Some(slot) = out.get_mut(y).and_then(|row| row.get_mut(x)) {
                let v = slot.wrapping_add(rounded(sum, grain.from_shift.into()));
                *slot = v.max(middle.wrapping_neg()).min(middle.wrapping_sub(1));
            }
        }
    }
    out
}

/// §7.18.3.4: how much of it there is at each level, evenly between those that are said.
fn levels(points: &[(u8, u8)]) -> [i32; 257] {
    let mut out = [0; 257];
    let Some((&first, &last)) = points.first().zip(points.last()) else { return out };
    for (x, slot) in (0i32..i32::MAX).zip(&mut out) {
        let level = |v: u8| i32::from(v);
        *slot = if x < level(first.0) {
            first.1.into()
        } else if x >= level(last.0) {
            last.1.into()
        } else {
            let two = points.windows(2).find_map(|two| match two {
                [a, b] if x < level(b.0) => Some((*a, *b)),
                _ => None,
            });
            two.map_or(0, |(a, b)| {
                let wide = level(b.0).wrapping_sub(a.0.into());
                let step = 65_536i32.wrapping_add(wide / 2).checked_div(wide).unwrap_or(0);
                let step = level(b.1).wrapping_sub(a.1.into()).wrapping_mul(step);
                let far = x
                    .wrapping_sub(a.0.into())
                    .wrapping_mul(step)
                    .wrapping_add(32_768)
                    .wrapping_shr(16);
                level(a.1).wrapping_add(far)
            })
        };
    }
    out
}

/// How much there is at a level of so many bits.
fn look(levels: &[i32; 257], v: i32, depth: u8) -> i32 {
    let shift = u32::from(depth).wrapping_sub(8);
    let whole = usize::try_from(v.wrapping_shr(shift)).unwrap_or(0);
    let start: i32 = at(levels, whole);
    if shift == 0 {
        return start;
    }
    let part = v & 1i32.wrapping_shl(shift).wrapping_sub(1);
    let far = at::<i32>(levels, whole.wrapping_add(1)).wrapping_sub(start).wrapping_mul(part);
    start.wrapping_add(rounded(far, shift))
}

/// One plane's grain: the piece it is from, two strips of it, and how much there is.
struct Layer {
    number: usize,
    piece: Piece,
    strips: [Vec<i32>; 2],
    /// Columns of a strip, and how it is halved.
    stride: usize,
    halved: (u32, u32),
    levels: [i32; 257],
}

impl Layer {
    /// Squares of the piece, one next to the other; where they meet both are mixed.
    fn strip(&mut self, chance: &mut Chance, across: usize, (overlap, middle): (bool, i32)) {
        self.strips.swap(0, 1);
        let (x_shift, y_shift) = self.halved;
        let side = STRIP.wrapping_add(MORE);
        let (wide, high) = (side.wrapping_shr(x_shift), side.wrapping_shr(y_shift));
        let step = STRIP.wrapping_shr(x_shift);
        let [strip, _] = &mut self.strips;
        for which in 0..across {
            let v = chance.next(8);
            let place = |v: usize, shift: u32| {
                if shift > 0 { v.wrapping_add(6) } else { v.wrapping_mul(2).wrapping_add(9) }
            };
            let (from_x, from_y) = (place(v.wrapping_shr(4), x_shift), place(v & 15, y_shift));
            let rows =
                strip.chunks_exact_mut(self.stride.max(1)).zip(self.piece.iter().skip(from_y));
            for (row, own) in rows.take(high) {
                let row = row.get_mut(which.wrapping_mul(step)..).unwrap_or_default();
                for (j, (slot, &v)) in (0..wide).zip(row.iter_mut().zip(own.iter().skip(from_x))) {
                    *slot =
                        if overlap && which > 0 { mixed(*slot, v, j, x_shift, middle) } else { v };
                }
            }
        }
    }
}

/// What two squares or strips are together, `j` samples after the second begins.
fn mixed(old: i32, new: i32, j: usize, halved: u32, middle: i32) -> i32 {
    let (a, b) = match (halved, j) {
        (0, 0) => (27, 17),
        (0, 1) => (17, 27),
        (1, 0) => (23, 22),
        _ => return new,
    };
    let v = rounded(old.wrapping_mul(a).wrapping_add(new.wrapping_mul(b)), 5);
    v.max(middle.wrapping_neg()).min(middle.wrapping_sub(1))
}

/// Puts grain on a frame.
pub(crate) fn add(grain: &Grain, planes: &mut [Plane; 3], picture: Grained) -> Result<(), Error> {
    let (wide, high) = picture.size;
    let shift = u32::from(picture.depth).wrapping_sub(8);
    let middle = 128i32.wrapping_shl(shift);
    let light = piece(grain, 0, None, picture);
    let mut layers = Vec::new();
    layers.try_reserve_exact(3).map_err(|_e| Error::OutOfMemory)?;
    for number in 0..3usize {
        let points = grain
            .points
            .get(if grain.as_light { 0 } else { number })
            .map_or(&[][..], |own| &own[..]);
        if points.is_empty() || planes.get(number).is_none_or(|plane| plane.samples.is_empty()) {
            continue;
        }
        let halved =
            if number > 0 { (picture.halved.0.into(), picture.halved.1.into()) } else { (0u32, 0) };
        let count = wide.saturating_mul(STRIP.saturating_add(MORE));
        layers.push(Layer {
            number,
            piece: if number > 0 { piece(grain, number, Some(&light), picture) } else { light },
            strips: [many(count, 0)?, many(count, 0)?],
            stride: wide,
            halved,
            levels: levels(points),
        });
    }
    // Squares are chosen once for all planes.
    let across = wide.div_ceil(2).div_ceil(16);
    for (strip, top) in (0u32..u32::MAX).zip((0..high).step_by(STRIP)) {
        let seed = u32::from(grain.seed)
            ^ (strip.wrapping_mul(37).wrapping_add(178) & 255).wrapping_shl(8)
            ^ (strip.wrapping_mul(173).wrapping_add(105) & 255);
        // Colours first, as light is looked at for them as it was.
        for layer in layers.iter_mut().rev() {
            layer.strip(&mut Chance(seed), across, (grain.overlap, middle));
            put(grain, layer, planes, (top, strip > 0 && grain.overlap), picture);
        }
    }
    Ok(())
}

fn put(
    grain: &Grain,
    layer: &Layer,
    planes: &mut [Plane; 3],
    (top, over): (usize, bool),
    picture: Grained,
) {
    let depth = u32::from(picture.depth).wrapping_sub(8);
    let middle = 128i32.wrapping_shl(depth);
    let white = 256i32.wrapping_shl(depth).wrapping_sub(1);
    let (least, most) = match (grain.within, layer.number > 0 && !picture.plain) {
        (false, _) => (0, white),
        (true, false) => (16i32.wrapping_shl(depth), 235i32.wrapping_shl(depth)),
        (true, true) => (16i32.wrapping_shl(depth), 240i32.wrapping_shl(depth)),
    };
    let (x_shift, y_shift) = layer.halved;
    let sides = |v: usize, shift: u32| v.wrapping_add(usize::from(shift > 0)).wrapping_shr(shift);
    let (wide, high) = (sides(picture.size.0, x_shift), sides(picture.size.1, y_shift));
    let first = top.wrapping_shr(y_shift);
    let mix = layer.number.checked_sub(1).and_then(|which| grain.mix.get(which)).copied();
    let [light, colours @ ..] = planes;
    let (light, own) = match layer.number.checked_sub(1).and_then(|which| colours.get_mut(which)) {
        Some(own) => (Some(&*light), own),
        None => (None, light),
    };
    let [strip, last] = &layer.strips;
    let row_of = |all: &[i32], i: usize| i.wrapping_mul(layer.stride).min(all.len());
    let rows = STRIP.wrapping_shr(y_shift).min(high.saturating_sub(first));
    for (i, row) in (0..rows).zip(own.rows(0, first, wide)) {
        let noise = strip.get(row_of(strip, i)..).unwrap_or_default();
        let old = last
            .get(row_of(last, i.wrapping_add(STRIP.wrapping_shr(y_shift)))..)
            .unwrap_or_default();
        let near = light.map(|light| {
            let y = first.wrapping_add(i).wrapping_shl(y_shift);
            light.samples.get(y.wrapping_mul(light.stride)..).unwrap_or_default()
        });
        for (x, slot) in (0..usize::MAX).zip(row) {
            let mut v: i32 = at(noise, x);
            if over {
                v = mixed(at(old, x), v, i, y_shift, middle);
            }
            let sample = i32::from(*slot);
            let level = near.map_or(sample, |near| {
                let place = x.wrapping_shl(x_shift);
                let mut lit = i32::from(at::<u16>(near, place));
                if x_shift > 0 {
                    let next = place.wrapping_add(1).min(picture.size.0.wrapping_sub(1));
                    lit = rounded(lit.wrapping_add(at::<u16>(near, next).into()), 1);
                }
                match mix {
                    Some((own, light, more)) if !grain.as_light => {
                        let much = |v: u8| i32::from(v).wrapping_sub(128);
                        let both = lit
                            .wrapping_mul(much(light))
                            .wrapping_add(sample.wrapping_mul(much(own)));
                        let more = i32::from(more).wrapping_sub(256).wrapping_shl(depth);
                        both.wrapping_shr(6).wrapping_add(more).max(0).min(white)
                    }
                    _ => lit,
                }
            });
            let much = look(&layer.levels, level, picture.depth).wrapping_mul(v);
            let v = sample.wrapping_add(rounded(much, grain.scale.into()));
            *slot = u16::try_from(v.max(least).min(most)).unwrap_or(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Grained, add, levels};
    use crate::frame::{Few, Grain};
    use crate::predict::Plane;

    fn plane(samples: [u16; 4]) -> Plane {
        Plane { samples: samples.to_vec(), stride: 2, before: 0, wide: 2, high: 2 }
    }

    /// Of no strength, so that only the bounds are seen (§7.18.3.5): 16 to 235, 240 for colours, and nothing for a plane
    /// without points.
    #[test]
    fn grain_keeps_within_bounds_where_there_is_any() {
        let some = || {
            let mut own = Few::default();
            own.push((0, 0));
            own
        };
        let old = [0, 16, 238, 255];
        let (light, colour) = ([16, 16, 235, 235], [16, 16, 238, 240]);
        for (points, within, plain, wanted) in [
            ([some(), some(), some()], true, false, [light, colour, colour]),
            ([some(), some(), some()], true, true, [light, light, light]),
            ([some(), some(), some()], false, false, [old, old, old]),
            ([Few::default(), some(), Few::default()], true, false, [old, colour, old]),
        ] {
            let grain = Grain { points, within, scale: 8, ..Grain::default() };
            let mut planes = [plane(old), plane(old), plane(old)];
            let picture = Grained { size: (2, 2), halved: (false, false), depth: 8, plain };
            assert_eq!(add(&grain, &mut planes, picture), Ok(()));
            assert_eq!(planes.map(|plane| plane.samples), wanted.map(Vec::from));
        }
    }

    /// "As light" is a short way to say the same points, and a mix of light alone: 64 of 64 (§7.18.3.5).
    #[test]
    fn colours_may_have_as_much_as_there_is_at_their_light() {
        let mut points = Few::default();
        points.push((0, 0));
        points.push((255, 255));
        let short =
            Grain { seed: 1, points: [points, Few::default(), Few::default()], ..Grain::default() };
        let short = Grain { as_light: true, scale: 8, ..short };
        let long = Grain { as_light: false, points: [points, points, points], ..short.clone() };
        let long = Grain { mix: [(128, 192, 256); 2], ..long };
        let picture = Grained { size: (2, 2), halved: (false, false), depth: 8, plain: false };
        let made = [short, long].map(|grain| {
            let mut planes = [plane([90, 120, 160, 200]), plane([128; 4]), plane([128; 4])];
            assert_eq!(add(&grain, &mut planes, picture), Ok(()));
            planes.map(|plane| plane.samples)
        });
        assert_eq!(made[0], made[1]);
        assert!(made[0].iter().skip(1).all(|own| *own != [128; 4]), "{made:?}");
    }

    #[test]
    fn levels_are_the_same_before_the_first_point_and_after_the_last() {
        let all = levels(&[(10, 40), (20, 60), (30, 0)]);
        assert_eq!([0, 10, 15, 20, 25, 30, 256].map(|x| all[x]), [40, 40, 50, 60, 30, 0, 0]);
    }
}
