//! Pixels as they are stored to pixels as they are wanted.

use crate::blocks::{self, Square};
use crate::kinds::Kind;
use paranoid_pixels::from_half;

/// A picture's bytes, and what else is to be known.
pub(crate) struct Sheet<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) palette: &'a [u8],
    pub(crate) width: usize,
    pub(crate) alpha: bool,
    /// Colours are as much as is seen of them.
    pub(crate) mixed: bool,
}

/// Bits of a number to the nearest of 255.
struct Mask {
    shift: u32,
    most: u32,
    /// What 255 is multiplied by, to divide after by two to the power of 32 and not by `most`.
    by: u64,
}

impl Mask {
    fn new(mask: u32) -> Self {
        let shift = if mask == 0 { 0 } else { mask.trailing_zeros() };
        let most = mask.wrapping_shr(shift);
        let by = (255u64 << 32).checked_div(most.into()).map_or(0, |by| by.saturating_add(1));
        Self { shift, most, by }
    }

    fn of(&self, v: u32) -> u8 {
        let v = u64::from(v.wrapping_shr(self.shift) & self.most).wrapping_mul(self.by);
        u8::try_from(v.wrapping_add(1 << 31).wrapping_shr(32)).unwrap_or(u8::MAX)
    }
}

/// 16 bits to the nearest of 8.
fn from_word(v: u16) -> u8 {
    let v = u32::from(v).wrapping_mul(255).wrapping_add(32_767);
    u8::try_from(v / 65_535).unwrap_or(u8::MAX)
}

/// Numbers with a sign: none is in the middle of what is shown.
fn from_signed(v: i32, most: i32) -> u8 {
    let v = v.max(most.wrapping_neg()).wrapping_add(most);
    let v = v.wrapping_mul(255).wrapping_add(most).checked_div(most.wrapping_mul(2));
    u8::try_from(v.unwrap_or(0)).unwrap_or(0)
}

/// So many of a pixel's numbers: one is grey, two are red and green.
fn four<T: Copy>(own: &[T], none: T, full: T) -> [T; 4] {
    match *own {
        [v] => [v, v, v, full],
        [r, g] => [r, g, none, full],
        [r, g, b] => [r, g, b, full],
        [r, g, b, a, ..] => [r, g, b, a],
        [] => [none, none, none, full],
    }
}

/// A float of so many bits after its exponent of 5, and no sign.
fn small(v: u32, bits: u32) -> f32 {
    let v = v.wrapping_shl(10u32.wrapping_sub(bits));
    let v = from_half(u16::try_from(v & 0x7FFF).unwrap_or(0));
    if v.is_finite() { v } else { 0.0 }
}

fn number(own: &[u8]) -> u32 {
    let mut all = [0; 4];
    all.iter_mut().zip(own).for_each(|(slot, &v)| *slot = v);
    u32::from_le_bytes(all)
}

impl Sheet<'_> {
    /// All pixels, made what is wanted by `seen` when they are stored to be seen, and `light` when they are that.
    pub(crate) fn paint<T: Copy + Default>(
        &self,
        kind: Kind,
        out: &mut [T],
        (seen, light): (impl Fn([u8; 4]) -> [T; 4], impl Fn([f32; 4]) -> [T; 4]),
    ) {
        let mixed = self.mixed && self.alpha;
        let seen = |pixel: [u8; 4]| seen(if mixed { unmixed(pixel) } else { pixel });
        let light = |pixel: [f32; 4]| {
            let [r, g, b, a] = pixel.map(|v| if v.is_nan() { 0.0 } else { v });
            let by = if mixed && a > 0.0 && a < 1.0 { 1.0 / a } else { 1.0 };
            light([r * by, g * by, b * by, a])
        };
        let count = usize::from(self.alpha).saturating_add(3);
        if kind.square().is_some() {
            return self.squares(kind, (out, count), seen, light);
        }
        let own = self.data.chunks_exact(kind.pixel().max(1));
        let pairs = out.chunks_exact_mut(count.max(1)).zip(own);
        match kind {
            Kind::Masks { masks, .. } => {
                let [red, green, blue, alpha] = masks.map(Mask::new);
                let grey = red.most > 0 && green.most == 0 && blue.most == 0;
                for (slot, own) in pairs {
                    let v = number(own);
                    let r = red.of(v);
                    let (g, b) = if grey { (r, r) } else { (green.of(v), blue.of(v)) };
                    put(slot, seen([r, g, b, if self.alpha { alpha.of(v) } else { 255 }]));
                }
            }
            Kind::Palette => {
                for (slot, own) in pairs {
                    let at = usize::try_from(number(own)).unwrap_or(0).saturating_mul(4);
                    let colour = self.palette.get(at..).and_then(|rest| rest.first_chunk::<4>());
                    let [r, g, b, a] = colour.copied().unwrap_or_default();
                    put(slot, seen([r, g, b, if self.alpha { a } else { 255 }]));
                }
            }
            Kind::Signed(count) => {
                for (slot, own) in pairs {
                    let mut all = [0u8; 4];
                    for (slot, &v) in all.iter_mut().zip(own) {
                        *slot = from_signed(v.cast_signed().into(), 127);
                    }
                    put(slot, seen(four(all.get(..count).unwrap_or(&all), 0, 255)));
                }
            }
            Kind::Words(count) | Kind::SignedWords(count) => {
                for (slot, own) in pairs {
                    let mut all = [0u8; 4];
                    for (slot, &two) in all.iter_mut().zip(own.as_chunks::<2>().0) {
                        *slot = if matches!(kind, Kind::Words(_)) {
                            from_word(u16::from_le_bytes(two))
                        } else {
                            from_signed(i16::from_le_bytes(two).into(), 32_767)
                        };
                    }
                    put(slot, seen(four(all.get(..count).unwrap_or(&all), 0, 255)));
                }
            }
            Kind::Halves(count) => {
                for (slot, own) in pairs {
                    let mut all = [0.0f32; 4];
                    for (slot, &two) in all.iter_mut().zip(own.as_chunks::<2>().0) {
                        *slot = from_half(u16::from_le_bytes(two));
                    }
                    put(slot, light(four(all.get(..count).unwrap_or(&all), 0.0, 1.0)));
                }
            }
            Kind::Floats(count) => {
                for (slot, own) in pairs {
                    let mut all = [0.0f32; 4];
                    for (slot, &bytes) in all.iter_mut().zip(own.as_chunks::<4>().0) {
                        *slot = f32::from_le_bytes(bytes);
                    }
                    put(slot, light(four(all.get(..count).unwrap_or(&all), 0.0, 1.0)));
                }
            }
            Kind::Small => {
                for (slot, own) in pairs {
                    let v = number(own);
                    let (r, g) = (small(v & 0x7FF, 6), small(v.wrapping_shr(11) & 0x7FF, 6));
                    put(slot, light([r, g, small(v.wrapping_shr(22), 5), 1.0]));
                }
            }
            Kind::Shared => {
                for (slot, own) in pairs {
                    let v = number(own);
                    // (Of 9 bits each, by two to the power of what the last 5 are more than 24.)
                    let by = f32::from_bits(v.wrapping_shr(27).wrapping_add(103).wrapping_shl(23));
                    let part = |shift: u32| {
                        f32::from(u16::try_from(v.wrapping_shr(shift) & 511).unwrap_or(0)) * by
                    };
                    put(slot, light([part(0), part(9), part(18), 1.0]));
                }
            }
            // (Done above.)
            Kind::Bc1
            | Kind::Bc2
            | Kind::Bc3
            | Kind::Bc4 { .. }
            | Kind::Bc5 { .. }
            | Kind::Bc6 { .. }
            | Kind::Bc7 => {}
        }
    }

    fn squares<T: Copy + Default>(
        &self,
        kind: Kind,
        (out, count): (&mut [T], usize),
        seen: impl Fn([u8; 4]) -> [T; 4],
        light: impl Fn([f32; 4]) -> [T; 4],
    ) {
        let each = kind.square().unwrap_or(1);
        let line = self.width.saturating_mul(count).max(1);
        let across = self.width.div_ceil(4).saturating_mul(each).max(1);
        for (rows, squares) in out.chunks_mut(line.saturating_mul(4)).zip(self.data.chunks(across))
        {
            for (x, own) in (0..self.width).step_by(4).zip(squares.chunks_exact(each)) {
                let made = if let Kind::Bc6 { signed } = kind {
                    let own = own.first_chunk().copied().unwrap_or_default();
                    blocks::light(own, signed).map(|own| {
                        let [r, g, b] = own.map(from_half);
                        light([r, g, b, 1.0])
                    })
                } else {
                    square(kind, own).map(&seen)
                };
                let start = x.saturating_mul(count);
                for (row, own) in rows.chunks_exact_mut(line).zip(made.as_chunks::<4>().0) {
                    let slots = row.get_mut(start..).unwrap_or_default();
                    for (slot, &pixel) in slots.chunks_exact_mut(count.max(1)).zip(own) {
                        put(slot, pixel);
                    }
                }
            }
        }
    }
}

fn put<T: Copy>(slot: &mut [T], pixel: [T; 4]) {
    slot.iter_mut().zip(pixel).for_each(|(slot, v)| *slot = v);
}

/// One square, of those whose pixels are stored to be seen.
#[expect(clippy::wildcard_enum_match_arm, reason = "only squares come here")]
fn square(kind: Kind, own: &[u8]) -> Square {
    let first = own.first_chunk::<8>().copied().unwrap_or_default();
    let second = own.get(8..).and_then(|own| own.first_chunk::<8>()).copied().unwrap_or_default();
    let with = |alpha: [u8; 16]| {
        let mut all = blocks::colours(second, true);
        all.iter_mut().zip(alpha).for_each(|(pixel, alpha)| pixel[3] = alpha);
        all
    };
    match kind {
        Kind::Bc1 => blocks::colours(first, false),
        Kind::Bc2 => with(blocks::steps(first)),
        Kind::Bc3 => with(blocks::levels(first, false)),
        Kind::Bc4 { signed } => blocks::levels(first, signed).map(|v| [v, v, v, 255]),
        Kind::Bc5 { signed } => {
            let mut all = [[0, 0, 0, 255]; 16];
            let (red, green) = (blocks::levels(first, signed), blocks::levels(second, signed));
            for ((pixel, r), g) in all.iter_mut().zip(red).zip(green) {
                [pixel[0], pixel[1]] = [r, g];
            }
            all
        }
        _ => blocks::seven(own.first_chunk().copied().unwrap_or_default()),
    }
}

/// A colour that is as much as is seen of it, whole again.
fn unmixed(pixel: [u8; 4]) -> [u8; 4] {
    let [r, g, b, alpha] = pixel;
    let whole = |v: u8| {
        let v = u32::from(v).wrapping_mul(255).wrapping_add(u32::from(alpha) / 2);
        v.checked_div(alpha.into()).map_or(0, |v| u8::try_from(v).unwrap_or(u8::MAX))
    };
    [whole(r), whole(g), whole(b), alpha]
}
