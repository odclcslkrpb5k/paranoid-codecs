//! From light and two colours to red, green and blue: as they are stored, or as light.

use crate::{Error, Layer, Picture, many};
use paranoid_pixels::{Primaries, to_light};

/// What the numbers of a picture mean (ITU-T H.273).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colours {
    /// Which red, green, blue and white: 1 is sRGB's, 9 BT.2020's, 12 Display P3's; 2 is that nothing is said.
    pub primaries: u8,
    /// How light is stored: 13 is sRGB's way, 16 is PQ, 18 is HLG.
    pub transfer: u8,
    /// How light and two colours are made of red, green and blue.
    pub matrix: u8,
    /// Whether black is 0 and white the most there is.
    pub full: bool,
}

/// The white of a page, in candelas a square metre: what is 1 in a picture as light (ITU-R BT.2408).
const PAPER: f32 = 203.0;
/// The brightest PQ has, and how bright white is where HLG is shown.
const PQ_MOST: f32 = 10_000.0;
const HLG_MOST: f32 = 1000.0;
/// White, in what bytes are made of: 255 with 20 bits after the point.
pub(crate) const BITS: u32 = 20;
pub(crate) const ONE: i32 = 255 << BITS;
const WHITE: f32 = 267_386_880.0;
/// Colours are sums of 16 parts, of the four samples nearest.
const PARTS: f32 = 16.0;
/// Steps of light from none to white: more than there are of 12 bits.
const STEPS: u16 = 8192;

impl Colours {
    pub(crate) fn primaries(self) -> Primaries {
        /// White as daylight is.
        const D65: [f32; 2] = [0.3127, 0.329];
        /// White of old televisions.
        const C: [f32; 2] = [0.31, 0.316];
        Primaries(match self.primaries {
            4 => [[0.67, 0.33], [0.21, 0.71], [0.14, 0.08], C],
            5 => [[0.64, 0.33], [0.29, 0.6], [0.15, 0.06], D65],
            6 | 7 => [[0.63, 0.34], [0.31, 0.595], [0.155, 0.07], D65],
            8 => [[0.681, 0.319], [0.243, 0.692], [0.145, 0.049], C],
            9 => [[0.708, 0.292], [0.17, 0.797], [0.131, 0.046], D65],
            10 => [[1.0, 0.0], [0.0, 1.0], [0.0, 0.0], [1.0 / 3.0, 1.0 / 3.0]],
            11 => [[0.68, 0.32], [0.265, 0.69], [0.15, 0.06], [0.314, 0.351]],
            12 => [[0.68, 0.32], [0.265, 0.69], [0.15, 0.06], D65],
            22 => [[0.63, 0.34], [0.295, 0.605], [0.155, 0.077], D65],
            _ => return Primaries::SRGB,
        })
    }

    /// Whether there may be light brighter than white.
    pub(crate) fn is_bright(self) -> bool {
        matches!(self.transfer, 16 | 18)
    }

    /// Whether what is stored is as sRGB has it. (Films' ways of storing light are taken for sRGB's, as others do.)
    pub(crate) fn is_srgb(self) -> bool {
        matches!(self.transfer, 0..=3 | 6 | 7 | 11..=15) && self.primaries() == Primaries::SRGB
    }

    /// How much of red and of blue there is in light.
    fn shares(self) -> (f32, f32) {
        match self.matrix {
            1 => (0.2126, 0.0722),
            4 => (0.3, 0.11),
            7 => (0.212, 0.087),
            9 | 10 => (0.2627, 0.0593),
            12 | 13 => {
                let [red, _, blue] = self.primaries().luma();
                (red, blue)
            }
            _ => (0.299, 0.114),
        }
    }

    /// Light, from as it is stored.
    fn light(self, v: f32) -> f32 {
        match self.transfer {
            4 => v.powf(2.2),
            5 => v.powf(2.8),
            8 => v,
            9 if v > 0.0 => 10f32.powf((v - 1.0) * 2.0),
            10 if v > 0.0 => 10f32.powf((v - 1.0) * 2.5),
            9 | 10 => 0.0,
            16 => {
                // SMPTE ST 2084.
                let root = v.powf(32.0 / 2523.0);
                let part = (root - 0.835_937_5).max(0.0) / (18.851_563 - 18.6875 * root);
                part.powf(8192.0 / 1305.0) * (PQ_MOST / PAPER)
            }
            17 => v.powf(2.6) * (52.37 / 48.0),
            // ARIB STD-B67, before it is made what is shown.
            18 if v <= 0.5 => v * v / 3.0,
            18 => (((v - 0.559_910_7) / 0.178_832_77).exp() + 0.284_668_92) / 12.0,
            _ => to_light(v),
        }
    }
}

/// What red, green and blue are made with: numbers with [`BITS`] after the point, that bytes are made of.
struct Weights {
    /// What is taken from light, and from colours, before.
    black: i32,
    middle: i32,
    light: i32,
    /// For each of red, green and blue. None if the planes are green, blue and red themselves.
    colours: Option<([i32; 3], [i32; 3])>,
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "`as` takes the nearest there is"
)]
fn whole(v: f32) -> i32 {
    v.round() as i32
}

impl Weights {
    fn new(colours: Colours, depth: u32) -> Self {
        let level = |v: u16| f32::from(v.wrapping_shl(depth.saturating_sub(8)));
        let white = f32::from(u16::MAX.wrapping_shr(16u32.saturating_sub(depth)));
        let (black, light, far) =
            if colours.full { (0.0, white, white) } else { (level(16), level(219), level(224)) };
        let one = WHITE / far / PARTS;
        let made = |v: [f32; 3]| v.map(|v| whole(v * one));
        let two = match colours.matrix {
            0 => None,
            // YCgCo.
            8 => Some(([-1.0, 1.0, -1.0], [1.0, 0.0, -1.0])),
            _ => {
                let (red, blue) = colours.shares();
                let green = 1.0 - red - blue;
                let (by_red, by_blue) = (2.0 * (1.0 - red), 2.0 * (1.0 - blue));
                let first = [0.0, -by_blue * blue / green, by_blue];
                Some((first, [by_red, -by_red * red / green, 0.0]))
            }
        };
        Self {
            black: whole(black),
            middle: whole(level(128) * PARTS),
            light: whole(WHITE / light),
            colours: two.map(|(first, second)| (made(first), made(second))),
        }
    }
}

/// A picture with what is needed to give its rows.
pub(crate) struct Rows<'p> {
    light: &'p Layer,
    two: Option<(&'p Layer, &'p Layer)>,
    halved: (bool, bool),
    weights: Weights,
    /// A row of light, and one of each of the two colours, one for each pixel.
    lines: [Vec<i32>; 3],
    /// Two rows of a colour in one, with room for one more before the first and after the last.
    both: Vec<i32>,
    /// A row of red, one of green and one of blue, or three of grey: white is [`WHITE`], and there may be more, or less than
    /// none.
    made: [Vec<i32>; 3],
}

impl<'p> Rows<'p> {
    pub(crate) fn new(picture: &'p Picture, colours: Colours) -> Result<Self, Error> {
        let mut planes = picture.planes.iter();
        let light = planes.next().ok_or(Error::Corrupt("a frame of nothing"))?;
        let two = planes.next().zip(planes.next());
        let halved = picture.format.halved;
        let mut colours = colours;
        if halved != (false, false) && colours.matrix == 0 {
            // (Green, blue and red are never fewer than pixels.)
            colours.matrix = 6;
        }
        let count = if two.is_some() { light.width } else { 0 };
        Ok(Self {
            light,
            two,
            halved,
            weights: Weights::new(colours, picture.format.depth.into()),
            lines: [many(count, 0)?, many(count, 0)?, many(count, 0)?],
            both: many(two.map_or(0, |(one, _)| one.width).saturating_add(2), 0)?,
            made: [many(light.width, 0)?, many(light.width, 0)?, many(light.width, 0)?],
        })
    }

    pub(crate) fn size(&self) -> (usize, usize) {
        (self.light.width, self.light.height)
    }

    pub(crate) fn row(&mut self, y: usize) -> &mut [Vec<i32>; 3] {
        let Weights { black, middle, light, colours } = self.weights;
        let as_light = |out: &mut [i32], plane: &Layer| {
            for (slot, &v) in out.iter_mut().zip(line(plane, y)) {
                *slot = i32::from(v).wrapping_sub(black).wrapping_mul(light);
            }
        };
        let [red, green, blue] = &mut self.made;
        match (self.two, colours) {
            (None, _) => {
                as_light(red, self.light);
                green.iter_mut().zip(&*red).for_each(|(slot, &v)| *slot = v);
                blue.iter_mut().zip(&*red).for_each(|(slot, &v)| *slot = v);
            }
            (Some(two), None) => {
                as_light(green, self.light);
                as_light(blue, two.0);
                as_light(red, two.1);
            }
            (Some((one, two)), Some((first, second))) => {
                let [lights, ones, twos] = &mut self.lines;
                as_light(lights, self.light);
                spread(one, y, self.halved, (&mut self.both, ones));
                spread(two, y, self.halved, (&mut self.both, twos));
                // (A loop for each of the three, with nothing in it but sums: a compiler makes vectors of that.)
                for ((out, first), second) in [red, green, blue].into_iter().zip(first).zip(second)
                {
                    let own = lights.iter().zip(ones.iter().zip(&*twos));
                    for (slot, (&v, (&a, &b))) in out.iter_mut().zip(own) {
                        *slot = v
                            .wrapping_add(a.wrapping_sub(middle).wrapping_mul(first))
                            .wrapping_add(b.wrapping_sub(middle).wrapping_mul(second));
                    }
                }
            }
        }
        &mut self.made
    }
}

/// A row of a plane; the last, if there are not so many.
fn line(plane: &Layer, y: usize) -> &[u16] {
    let y = y.min(plane.height.saturating_sub(1));
    let from = plane.samples.get(y.wrapping_mul(plane.width)..).unwrap_or_default();
    from.get(..plane.width).unwrap_or(from)
}

/// A row of a colour, 16 times what it is, one for each pixel: what is between samples is of the nearest, three
/// parts, and of the next, one.
fn spread(
    plane: &Layer,
    y: usize,
    (across, down): (bool, bool),
    (both, out): (&mut [i32], &mut [i32]),
) {
    let (near, next) = match (down, y / 2) {
        (false, _) => (y, y),
        (true, half) if y & 1 == 1 => (half, half.wrapping_add(1)),
        (true, half) => (half, half.saturating_sub(1)),
    };
    let two = line(plane, near).iter().zip(line(plane, next));
    let sum = |(&a, &b): (&u16, &u16)| i32::from(a).wrapping_mul(3).wrapping_add(b.into());
    if !across {
        out.iter_mut().zip(two).for_each(|(slot, own)| *slot = sum(own).wrapping_mul(4));
        return;
    }
    // Beyond the first and the last there are the same again.
    let first = two.clone().next().map_or(0, sum);
    let last = two.clone().next_back().map_or(0, sum);
    let [before, own @ .., after] = both else { return };
    (*before, *after) = (first, last);
    own.iter_mut().zip(two).for_each(|(slot, own)| *slot = sum(own));
    let (pairs, odd) = out.as_chunks_mut::<2>();
    let mut own = both.array_windows::<3>();
    for (pair, [before, own, after]) in pairs.iter_mut().zip(&mut own) {
        let thrice = own.wrapping_mul(3);
        *pair = [thrice.wrapping_add(*before), thrice.wrapping_add(*after)];
    }
    if let ([slot], Some([before, own, _])) = (odd, own.next()) {
        *slot = own.wrapping_mul(3).wrapping_add(*before);
    }
}

/// How stored colours are made light, as sRGB's red, green and blue.
pub(crate) struct Lamp {
    /// Light for each step from none to all.
    table: Vec<f32>,
    /// From these colours to sRGB's, if they are others.
    to_srgb: Option<[[f32; 3]; 3]>,
    /// The share of each in light, for HLG: how bright a colour is shown depends on how bright it is.
    shares: Option<[f32; 3]>,
}

impl Lamp {
    pub(crate) fn new(colours: Colours) -> Result<Self, Error> {
        let mut table = many(usize::from(STEPS).saturating_add(1), 0f32)?;
        for (v, slot) in (0..=STEPS).zip(&mut table) {
            *slot = colours.light(f32::from(v) / f32::from(STEPS));
        }
        Ok(Self {
            table,
            to_srgb: colours.primaries().to_srgb(),
            shares: (colours.transfer == 18).then(|| colours.primaries().luma()),
        })
    }

    pub(crate) fn light(&self, stored: [i32; 3]) -> [f32; 3] {
        let mut own = stored.map(|v| {
            // (Steps are of a power of two, and so few that this does not go round.)
            let step = i64::from(v).wrapping_mul(STEPS.into()).wrapping_add(i64::from(ONE / 2));
            let step = usize::try_from(step.checked_div(ONE.into()).unwrap_or(0)).unwrap_or(0);
            let last = self.table.last().copied().unwrap_or(0.0);
            self.table.get(step).copied().unwrap_or(last)
        });
        if let Some(shares) = self.shares {
            let much: f32 = own.iter().zip(shares).map(|(v, share)| v * share).sum();
            let by = much.max(0.0).powf(0.2) * (HLG_MOST / PAPER);
            own = own.map(|v| v * by);
        }
        if let Some(rows) = self.to_srgb {
            let [r, g, b] = own;
            own = rows.map(|[x, y, z]| r * x + g * y + b * z);
        }
        own
    }
}

#[cfg(test)]
mod tests {
    use super::Colours;
    use paranoid_pixels::Primaries;

    fn with(primaries: u8, transfer: u8) -> Colours {
        Colours { primaries, transfer, matrix: 6, full: true }
    }

    #[test]
    fn colours_are_those_of_the_standard() {
        // ITU-T H.273, table 2, in its order: green, blue, red, white.
        let (day, old) = ([0.3127, 0.329], [0.31, 0.316]);
        for (names, green, blue, red, white) in [
            (&[4][..], [0.21, 0.71], [0.14, 0.08], [0.67, 0.33], old),
            (&[5], [0.29, 0.6], [0.15, 0.06], [0.64, 0.33], day),
            (&[6, 7], [0.31, 0.595], [0.155, 0.07], [0.63, 0.34], day),
            (&[8], [0.243, 0.692], [0.145, 0.049], [0.681, 0.319], old),
            (&[9], [0.17, 0.797], [0.131, 0.046], [0.708, 0.292], day),
            (&[10], [0.0, 1.0], [0.0, 0.0], [1.0, 0.0], [0.333_333_34, 0.333_333_34]),
            (&[11], [0.265, 0.69], [0.15, 0.06], [0.68, 0.32], [0.314, 0.351]),
            (&[12], [0.265, 0.69], [0.15, 0.06], [0.68, 0.32], day),
            (&[22], [0.295, 0.605], [0.155, 0.077], [0.63, 0.34], day),
            // (sRGB's, and all that say nothing known.)
            (&[1, 0, 2, 3, 13, 21, 23, 255], [0.3, 0.6], [0.15, 0.06], [0.64, 0.33], day),
        ] {
            for &name in names {
                assert_eq!(
                    with(name, 13).primaries(),
                    Primaries([red, green, blue, white]),
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn light_is_that_of_the_standard() {
        // Worked out from the formulas of H.273, table 3, apart from this code. White of a page is 203 candelas for PQ, and
        // 48 of the 52.37 there are for 17.
        for (transfer, stored, light) in [
            (4, 0.5, 0.217_638),
            (5, 0.5, 0.143_587),
            (8, 0.5, 0.5),
            (9, 0.0, 0.0),
            (9, 0.5, 0.1),
            (10, 0.0, 0.0),
            (10, 0.5, 0.056_234),
            (13, 0.5, 0.214_041),
            (16, 0.0, 0.0),
            (16, 0.5, 0.454_412),
            (16, 1.0, 49.261_08),
            (17, 0.5, 0.179_954),
            (18, 0.25, 0.020_833),
            (18, 0.5, 0.083_333),
            (18, 0.75, 0.264_963),
            (18, 1.0, 1.0),
        ] {
            let found = with(9, transfer).light(stored);
            assert!(
                (found - light).abs() <= light * 1e-4,
                "{transfer}: {stored} is {found}, not {light}"
            );
        }
    }

    #[test]
    fn a_lamp_makes_light_of_all_three() {
        // White is white whatever it is made with. HLG's is 1000 candelas a square metre, where that of a page is 203, and
        // what is darker is made darker still (BT.2100: by the fifth root of how bright it is).
        for (own, stored, light) in [
            (with(9, 8), crate::ONE, 1.0),
            (with(1, 8), crate::ONE / 2, 0.5),
            (with(9, 18), crate::ONE, 4.926_108),
            (with(1, 18), crate::ONE / 2, 0.249_738),
        ] {
            for found in super::Lamp::new(own).unwrap().light([stored; 3]) {
                assert!((found - light).abs() < 2e-3 * light, "{own:?}: {found}, not {light}");
            }
        }
    }

    #[test]
    fn only_two_ways_have_light_brighter_than_white() {
        let bright: Vec<u8> = (0..=255).filter(|&own| with(9, own).is_bright()).collect();
        assert_eq!(bright, [16, 18]);
    }
}
