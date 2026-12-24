//! From a file's channels to grey or red, green and blue.

use crate::parts::Parts;
use crate::{Channels, Error, Mode};

/// 16 bits to 8, to the nearest.
pub(crate) fn from_word(v: u16) -> u8 {
    let v = u32::from(v).wrapping_mul(255).wrapping_add(32_767);
    u8::try_from(v / 65_535).unwrap_or(u8::MAX)
}

fn to_byte(v: f32) -> u8 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "`as` takes what is too large, less than 0 or no number for the nearest there is"
    )]
    let byte = (v * 255.0 + 0.5) as u8;
    byte
}

/// Light as it is stored in sRGB, both from 0 to 1.
fn curve(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// 32 bits to 8: light if it is a colour, which may be brighter than white, and is then white.
pub(crate) fn from_float(v: f32, colour: bool) -> u8 {
    let v = v.clamp(0.0, 1.0);
    to_byte(if colour { curve(v) } else { v })
}

/// `a` of `b`, both of 255.
fn part(a: u8, b: u8) -> u8 {
    let product = u32::from(a).wrapping_mul(u32::from(b)).wrapping_add(127);
    u8::try_from(product / 255).unwrap_or(u8::MAX)
}

/// A colour without the white that Photoshop mixes it with where it may be seen through.
fn unmixed(v: u8, alpha: u8) -> u8 {
    if alpha == 0 {
        return v;
    }
    let (v, alpha) = (u32::from(v), u32::from(alpha));
    let own = v.saturating_add(alpha).saturating_sub(255).wrapping_mul(255).wrapping_add(alpha / 2);
    u8::try_from(own.checked_div(alpha).unwrap_or(0)).unwrap_or(u8::MAX)
}

/// Lab as Photoshop has it, seen by a light of 5000 K, to sRGB.
fn from_lab([light, green_red, blue_yellow]: [u8; 3]) -> [u8; 3] {
    let middle = (f32::from(light) * 100.0 / 255.0 + 16.0) / 116.0;
    let first = middle + (f32::from(green_red) - 128.0) / 500.0;
    let last = middle - (f32::from(blue_yellow) - 128.0) / 200.0;
    let back = |v: f32| if v > 6.0 / 29.0 { v * v * v } else { (v - 4.0 / 29.0) * 108.0 / 841.0 };
    let (x, y, z) = (back(first) * 0.9642, back(middle), back(last) * 0.8252);
    // To red, green and blue in light of 6500 K (Bradford's way from one to the other, taken in).
    let light = [
        3.1339 * x - 1.6169 * y - 0.4906 * z,
        -0.9788 * x + 1.9161 * y + 0.0335 * z,
        0.0719 * x - 0.2290 * y + 1.4052 * z,
    ];
    light.map(|v| to_byte(curve(v.clamp(0.0, 1.0))))
}

/// The picture of these channels, `count` in each pixel.
pub(crate) fn picture(
    parts: &Parts<'_>,
    mut samples: Vec<u8>,
    count: usize,
) -> Result<(Channels, Vec<u8>), Error> {
    let alpha = parts.sees_through();
    let colours = parts.colours();
    if alpha && parts.mode != Mode::Indexed {
        for pixel in samples.chunks_exact_mut(count.max(1)) {
            if let Some((&mut alpha, colours)) = pixel.split_last_mut() {
                for v in colours {
                    *v = unmixed(*v, alpha);
                }
            }
        }
    }
    let grey_alpha = Channels::new(2, true).unwrap_or(Channels::RGBA);
    let direct = match (parts.mode, colours, alpha) {
        (Mode::Indexed | Mode::Lab | Mode::Cmyk, ..) => None,
        (_, 1, false) => Some(Channels::GREY),
        (_, 1, true) => Some(grey_alpha),
        (_, 3, false) => Some(Channels::RGB),
        (_, 3, true) => Some(Channels::RGBA),
        _ => None,
    };
    if let Some(channels) = direct {
        return Ok((channels, samples));
    }
    let channels = if alpha { Channels::RGBA } else { Channels::RGB };
    let each = channels.count();
    let pixels = samples.len().checked_div(count).unwrap_or(0);
    let len = pixels.saturating_mul(each);
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    out.resize(len, 0u8);
    // (Reds, then greens, then blues; a palette that is not there is grey.)
    let palette = |n: u8| {
        let at =
            |by: usize| parts.palette.get(usize::from(n).saturating_add(by)).copied().unwrap_or(n);
        [at(0), at(256), at(512)]
    };
    for (slot, pixel) in out.chunks_exact_mut(each).zip(samples.chunks_exact(count.max(1))) {
        let (rgb, see) = match (parts.mode, pixel) {
            (Mode::Indexed, &[n, ..]) => {
                (palette(n), if parts.clear == Some(n.into()) { 0 } else { 255 })
            }
            (Mode::Lab, &[l, a, b]) => (from_lab([l, a, b]), 255),
            (Mode::Lab, &[l, a, b, see]) => (from_lab([l, a, b]), see),
            // Inks are stored as how much of each is not there.
            (_, &[c, m, y, k]) => ([c, m, y].map(|v| part(v, k)), 255),
            (_, &[c, m, y, k, see]) => ([c, m, y].map(|v| part(v, k)), see),
            _ => ([0; 3], 0),
        };
        let [r, g, b] = rgb;
        for (slot, v) in slot.iter_mut().zip([r, g, b, see]) {
            *slot = v;
        }
    }
    Ok((channels, out))
}
