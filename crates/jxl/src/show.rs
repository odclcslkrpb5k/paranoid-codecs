//! Samples to pixels, turned as the file says.

#![expect(clippy::many_single_char_names, reason = "places, and red, green, blue and alpha")]

use crate::draw::Layers;
use crate::header::Image as Header;
use crate::num::long;
use crate::{Error, Work, many};
use paranoid_pixels::{Channels, Size};

/// Samples of a picture as they are given.
pub(crate) struct Pixels<T> {
    pub(crate) size: Size,
    pub(crate) channels: Channels,
    pub(crate) samples: Vec<T>,
}

/// How large a picture is once it is turned.
pub(crate) fn turned(image: &Header, (w, h): (u32, u32)) -> (u32, u32) {
    if image.orientation > 4 { (h, w) } else { (w, h) }
}

pub(crate) fn channels(image: &Header) -> Result<Channels, Error> {
    let alpha = image.alpha().is_some();
    let colours = if image.is_grey() { 1u8 } else { 3 };
    Channels::new(colours.saturating_add(alpha.into()), alpha).ok_or(Error::Corrupt("no colours"))
}

/// Each pixel's samples, as `give` makes them of its colours and its alpha.
pub(crate) fn pixels<T: Copy + Default>(
    layers: &Layers,
    image: &Header,
    work: &mut Work,
    each_work: u64,
    give: impl Fn([f32; 3], f32) -> ([T; 3], T),
) -> Result<Pixels<T>, Error> {
    let (w, h) = layers.size();
    let count = w.checked_mul(h).ok_or(Error::OutOfMemory)?;
    work.spend(long(count).saturating_mul(each_work))?;
    let channels = channels(image)?;
    let each = channels.count();
    let mut samples = many(count.checked_mul(each).ok_or(Error::OutOfMemory)?, T::default())?;
    let short = |v: usize| u32::try_from(v).map_err(|_e| Error::OutOfMemory);
    let (wide, high) = turned(image, (short(w)?, short(h)?));
    let size = Size::new(wide, high).ok_or(Error::Corrupt("a picture of no pixels"))?;
    let alpha = image.alpha();
    let black = image.black();
    let [red, green, blue] = &layers.colours;
    for y in 0..h {
        let colours = red.row(y).iter().zip(green.row(y)).zip(blue.row(y));
        let row = |which: Option<usize>| {
            which.and_then(|i| layers.extras.get(i)).map(|p| p.row(y)).unwrap_or_default()
        };
        let (alphas, blacks) = (row(alpha.map(|a| a.0)), row(black));
        if image.orientation <= 1 && each == 3 && blacks.is_empty() {
            // (Most pictures: nothing to look up, so that it is done many at a time.)
            let start = y.wrapping_mul(w).wrapping_mul(3);
            let (out, _) = samples.get_mut(start..).unwrap_or_default().as_chunks_mut::<3>();
            for (slot, ((&r, &g), &b)) in out.iter_mut().zip(colours) {
                *slot = give([r, g, b], 1.0).0;
            }
            continue;
        }
        let mixed = alpha.is_some_and(|a| a.1);
        let (first, step) = place(image.orientation, (w, h), y);
        let mut slot = first;
        for (x, ((&r, &g), &b)) in crate::num::numbered(colours) {
            let mut own = [r, g, b];
            let much = alphas.get(x).copied().unwrap_or(1.0);
            if mixed && much > 0.0 {
                // (Rounded, a colour may be more than its alpha: it is no brighter for that than white.)
                own = own.map(|v| (v / much).min(v.max(1.0)));
            }
            if let Some(&black) = blacks.get(x) {
                // (1 is no ink, of all four.)
                own = own.map(|v| v * black);
            }
            let ([r, g, b], a) = give(own, much);
            let start = slot.wrapping_mul(each);
            let out = samples.get_mut(start..start.wrapping_add(each));
            match out.unwrap_or_default() {
                [grey] => *grey = g,
                [grey, last] => (*grey, *last) = (g, a),
                [red, green, blue] => (*red, *green, *blue) = (r, g, b),
                [red, green, blue, last] => (*red, *green, *blue, *last) = (r, g, b, a),
                _ => {}
            }
            slot = slot.wrapping_add_signed(step);
        }
    }
    Ok(Pixels { size, channels, samples })
}

/// Where the first pixel of row `y` goes, and how far it is from there to the next. (Orientations as Exif has them.)
fn place(orientation: u8, (w, h): (usize, usize), y: usize) -> (usize, isize) {
    let (last_x, up) = (w.saturating_sub(1), h.saturating_sub(1).saturating_sub(y));
    // Upright, a row has `w` pixels; turned, `h`.
    let next = |far: usize| isize::try_from(far).unwrap_or(0);
    let row = |y: usize| y.wrapping_mul(w);
    let foot = last_x.wrapping_mul(h);
    match orientation {
        2 => (row(y).wrapping_add(last_x), -1),
        3 => (row(up).wrapping_add(last_x), -1),
        4 => (row(up), 1),
        5 => (y, next(h)),
        6 => (up, next(h)),
        7 => (foot.wrapping_add(up), next(h).wrapping_neg()),
        8 => (foot.wrapping_add(y), next(h).wrapping_neg()),
        _ => (row(y), 1),
    }
}

/// 0 to 1 as a byte.
pub(crate) fn byte(v: f32) -> u8 {
    paranoid_pixels::Shade::alpha(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where Exif's eight ways put a picture three wide and two high.
    #[test]
    fn eight_ways() {
        let ways: [[u8; 6]; 8] = [
            [1, 2, 3, 4, 5, 6],
            [3, 2, 1, 6, 5, 4],
            [6, 5, 4, 3, 2, 1],
            [4, 5, 6, 1, 2, 3],
            [1, 4, 2, 5, 3, 6],
            [4, 1, 5, 2, 6, 3],
            [6, 3, 5, 2, 4, 1],
            [3, 6, 2, 5, 1, 4],
        ];
        for (orientation, way) in (1u8..u8::MAX).zip(ways) {
            let mut out = [0u8; 6];
            let mut v = 0;
            for y in 0..2 {
                let (first, step) = place(orientation, (3, 2), y);
                let mut slot = first;
                for _ in 0..3 {
                    v += 1;
                    out[slot] = v;
                    slot = slot.wrapping_add_signed(step);
                }
            }
            assert_eq!(out, way, "{orientation}");
        }
    }
}
