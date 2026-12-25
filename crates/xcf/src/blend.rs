//! What a layer does to what is under it, as GIMP has it, each formula found by comparing with GIMP 3.2's own
//! pictures. Colours are light (sRGB's, as single numbers) and not mixed with alpha.

use crate::curve::Curves;
use crate::file::{Keep, Space};
use crate::tiles::Pixel;

type Rgb = [f32; 3];

/// Less than this is nothing where something is divided.
const LITTLE: f32 = 1e-6;
/// How much each colour has to do with how light it is, with white as a light of 5000 K has it.
const LUMA: Rgb = [0.222_488_4, 0.716_903_7, 0.060_607_91];

/// How a layer goes on what is under it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct How {
    pub(crate) mode: u32,
    pub(crate) blend: Space,
    pub(crate) composite: Space,
    pub(crate) keep: Keep,
    pub(crate) opacity: f32,
}

fn two(a: Rgb, b: Rgb, f: impl Fn(f32, f32) -> f32) -> Rgb {
    let ([a0, a1, a2], [b0, b1, b2]) = (a, b);
    [f(a0, b0), f(a1, b1), f(a2, b2)]
}

fn most([r, g, b]: Rgb) -> f32 {
    r.max(g).max(b)
}

fn least([r, g, b]: Rgb) -> f32 {
    r.min(g).min(b)
}

fn luma(v: Rgb) -> f32 {
    let [r, g, b] = two(v, LUMA, |v, much| v * much);
    r + g + b
}

/// One by another, which may be nothing: that is then as much as there can be.
fn ratio(a: f32, b: f32) -> f32 {
    if a.abs() <= LITTLE {
        return 0.0;
    }
    let v = a / b;
    if v.is_nan() { 0.0 } else { v.clamp(-1.0 / LITTLE, 1.0 / LITTLE) }
}

/// The layer's hue.
fn hue(under: Rgb, layer: Rgb) -> Rgb {
    let (high, wide) = (most(layer), most(layer) - least(layer));
    if wide <= LITTLE {
        return under;
    }
    let own = most(under);
    let by = if own == 0.0 { 0.0 } else { (own - least(under)) / wide };
    layer.map(|v| v * by + (own - high * by))
}

/// The layer's saturation.
fn saturation(under: Rgb, layer: Rgb) -> Rgb {
    let (high, wide) = (most(under), most(under) - least(under));
    if wide <= LITTLE {
        return [high; 3];
    }
    let own = most(layer);
    let by = if own == 0.0 { 0.0 } else { (own - least(layer)) / own * high / wide };
    under.map(|v| v * by + high * (1.0 - by))
}

/// A grey with the layer's saturation: its hue is taken for red, as was once done.
fn reddened(grey: f32, layer: Rgb) -> Rgb {
    let own = most(layer);
    let much = if own == 0.0 { 0.0 } else { (own - least(layer)) / own };
    [grey, grey * (1.0 - much), grey * (1.0 - much)]
}

/// How bright the layer's brightest is.
fn value(under: Rgb, layer: Rgb) -> Rgb {
    let (own, high) = (most(under), most(layer));
    if own.abs() <= LITTLE { [high; 3] } else { under.map(|v| v * (high / own)) }
}

/// The layer's hue and saturation, as light as what is under it.
fn colour(under: Rgb, layer: Rgb) -> Rgb {
    let mid = |v: Rgb| f32::midpoint(least(v), most(v));
    let (light, own) = (mid(under), mid(layer));
    if own.abs() <= LITTLE || (1.0 - own).abs() <= LITTLE {
        return [light; 3];
    }
    let by = light.min(1.0 - light) / own.min(1.0 - own);
    let mut more = if light > 0.5 { 2.0 * light - 1.0 } else { 0.0 };
    if own > 0.5 {
        more -= (2.0 * own - 1.0) * by;
    }
    layer.map(|v| v * by + more)
}

/// Where white is in XYZ, by a light of 5000 K; and sRGB's colours there, a row for each of X, Y and Z.
const WHITE: Rgb = [0.964_202_9, 1.0, 0.824_905_4];
const TO_XYZ: [Rgb; 3] =
    [[0.436_035_16, 0.385_116_58, 0.143_051_15], LUMA, [0.013_916_02, 0.097_061_16, 0.713_928_2]];
/// The same back.
const FROM_XYZ: [Rgb; 3] = [
    [3.134_274_8, -1.617_275_7, -0.490_724_3],
    [-0.978_795_6, 1.916_161_7, 0.033_453_3],
    [0.071_977_0, -0.228_985, 1.405_718_2],
];

fn turn(by: [Rgb; 3], v: Rgb) -> Rgb {
    by.map(|row| {
        let [a, b, c] = two(row, v, |a, b| a * b);
        a + b + c
    })
}

fn to_lab(v: Rgb) -> Rgb {
    let [x, y, z] = two(turn(TO_XYZ, v), WHITE, |v, white| {
        let v = v / white;
        if v > 216.0 / 24_389.0 { v.cbrt() } else { (24_389.0 / 27.0 * v + 16.0) / 116.0 }
    });
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

fn from_lab([light, a, b]: Rgb) -> Rgb {
    let mid = (light + 16.0) / 116.0;
    let xyz = two([mid + a / 500.0, mid, mid - b / 200.0], WHITE, |v, white| {
        let cube = v * v * v;
        let v = if cube > 216.0 / 24_389.0 { cube } else { (116.0 * v - 16.0) * 27.0 / 24_389.0 };
        v * white
    });
    turn(FROM_XYZ, xyz)
}

/// What a mode in Lab makes of two colours there.
fn lab(mode: u32, under: Rgb, layer: Rgb) -> Rgb {
    let ([l, a, b], [l2, a2, b2]) = (under, layer);
    let (own, other) = (a.hypot(b), a2.hypot(b2));
    match mode {
        // Hue, how much colour, both, how light.
        24 if other > 0.1 => [l, a2 * (own / other), b2 * (own / other)],
        25 if own > 0.1 => [l, a * (other / own), b * (other / own)],
        26 => [l, a2, b2],
        27 => [l2, a, b],
        _ => under,
    }
}

/// What a mode makes of a colour and that of a layer on it, where neither may be seen through.
fn mix(mode: u32, under: Rgb, layer: Rgb) -> Rgb {
    let each = |f: fn(f32, f32) -> f32| two(under, layer, f);
    match mode {
        23 => each(|a, b| if a < 0.5 { 2.0 * a * b } else { 1.0 - 2.0 * (1.0 - b) * (1.0 - a) }),
        30 => each(|a, b| a * b),
        31 => each(|a, b| 1.0 - (1.0 - a) * (1.0 - b)),
        32 => each(|a, b| (a - b).abs()),
        33 => each(|a, b| a + b),
        34 => each(|a, b| a - b),
        35 => each(f32::min),
        36 => each(f32::max),
        37 => hue(under, layer),
        38 => saturation(under, layer),
        39 => colour(under, layer),
        40 => value(under, layer),
        41 => each(ratio),
        // Dodge and burn.
        42 => each(|a, b| ratio(a, 1.0 - b)),
        43 => each(|a, b| 1.0 - ratio(1.0 - a, b)),
        // Hard and soft light.
        44 => each(|a, b| {
            let v = if b > 0.5 { 1.0 - (1.0 - a) * (2.0 - 2.0 * b) } else { 2.0 * a * b };
            v.min(1.0)
        }),
        45 => each(|a, b| (1.0 - a) * (a * b) + a * (1.0 - (1.0 - a) * (1.0 - b))),
        // Grain taken out, and put in.
        46 => each(|a, b| a - b + 0.5),
        47 => each(|a, b| a + b - 0.5),
        // Vivid, pin and linear light; hard mix, exclusion, linear burn.
        48 => each(|a, b| {
            if b <= 0.5 {
                (1.0 - ratio(1.0 - a, 2.0 * b)).max(0.0)
            } else {
                ratio(a, 2.0 * (1.0 - b)).min(1.0)
            }
        }),
        49 => each(|a, b| if b > 0.5 { a.max(2.0 * (b - 0.5)) } else { a.min(2.0 * b) }),
        50 => each(|a, b| a + 2.0 * b - 1.0),
        51 => each(|a, b| if a + b < 1.0 - LITTLE { 0.0 } else { 1.0 }),
        52 => each(|a, b| 0.5 - 2.0 * (a - 0.5) * (b - 0.5)),
        53 => each(|a, b| a + b - 1.0),
        54 => {
            if luma(under) <= luma(layer) {
                under
            } else {
                layer
            }
        }
        55 => {
            if luma(under) >= luma(layer) {
                under
            } else {
                layer
            }
        }
        56 => under.map(|v| v * ratio(luma(layer), luma(under))),
        _ => layer,
    }
}

/// A colour less another: what is left, and how much of it.
fn without(under: Rgb, layer: Rgb) -> (Rgb, f32) {
    let much = most(two(under, layer, |a, b| {
        let more = a - b;
        if more > LITTLE {
            more / (1.0 - b)
        } else if more < -LITTLE {
            -more / b
        } else {
            0.0
        }
    }));
    if much > LITTLE { (two(under, layer, |a, b| (a - b) / much + b), much) } else { (under, 0.0) }
}

fn is_old(mode: u32) -> bool {
    matches!(mode, 3..=21)
}

/// Whether a mode is one of those that are worked out here.
pub(crate) fn is_known(mode: u32) -> bool {
    matches!(mode, 0..=28 | 30..=61)
}

/// A mode from before GIMP 2.10, all in colours as they are stored: which of today's it is.
fn today(mode: u32) -> u32 {
    match mode {
        3 => 30,
        4 => 31,
        // (Overlay was soft light.)
        5 | 19 => 45,
        _ => mode.wrapping_add(26),
    }
}

/// Between two, by how much of the second.
fn between(a: Rgb, b: Rgb, much: f32) -> Rgb {
    two(a, b, |a, b| a + (b - a) * much)
}

fn or_nothing(a: f32, b: f32) -> f32 {
    if b > 0.0 { a / b } else { 0.0 }
}

fn old(how: How, curves: &Curves, [r, g, b, alpha]: Pixel, [r2, g2, b2, much]: Pixel) -> Pixel {
    let to_seen = |v| curves.to_seen(v);
    let (under, layer) = ([r, g, b].map(to_seen), [r2, g2, b2].map(to_seen));
    let made = match how.mode {
        12 if most(under) - least(under) <= LITTLE => reddened(most(under), layer),
        _ => mix(today(how.mode), under, layer),
    };
    let made = made.map(|v| v.clamp(0.0, 1.0));
    let much = alpha.min(much) * how.opacity;
    let much = or_nothing(much, alpha + (1.0 - alpha) * much);
    let [r, g, b] = between(under, made, much).map(|v| curves.to_light(v));
    [r, g, b, alpha]
}

fn new(how: How, curves: &Curves, under: Pixel, over: Pixel) -> Pixel {
    let (to_seen, to_light) = (|v| curves.to_seen(v), |v| curves.to_light(v));
    let ([r, g, b, alpha], [r2, g2, b2, much]) = (under, over);
    let (under, layer, much) = ([r, g, b], [r2, g2, b2], much * how.opacity);
    let with = |[r, g, b]: Rgb, alpha: f32| [r, g, b, alpha];
    match how.mode {
        22 | 57 => {
            let (left, part) = without(under, layer);
            let part = part * much;
            let all = 1.0 - much + part;
            let part = if alpha > 0.0 { or_nothing(part, all) } else { 0.0 };
            return with(between(under, left, part), all * alpha);
        }
        58 => return with(under, alpha * (1.0 - much)),
        59 => {
            let all = (alpha + much).min(1.0);
            return with(between(under, layer, or_nothing(much, all)), all);
        }
        60 => return with(under, (alpha - much).max(0.0)),
        _ => {}
    }
    let both = alpha > 0.0 && much > 0.0;
    let made = if !both || matches!(how.mode, 0..=2 | 28) {
        layer
    } else {
        match how.blend {
            Space::Linear => mix(how.mode, under, layer),
            Space::Seen => mix(how.mode, under.map(to_seen), layer.map(to_seen)).map(to_light),
            Space::Lab => from_lab(lab(how.mode, to_lab(under), to_lab(layer))),
        }
    };
    let seen = both && how.composite == Space::Seen;
    let to = |v: Rgb| if seen { v.map(to_seen) } else { v };
    let (under, layer, made) = (to(under), to(layer), to(made));
    let (out, all) = match how.keep {
        Keep::Both => {
            let all = much + (1.0 - much) * alpha;
            let whole = between(layer, made, alpha);
            (if alpha > 0.0 { between(under, whole, or_nothing(much, all)) } else { layer }, all)
        }
        Keep::Under => (if both { between(under, made, much) } else { under }, alpha),
        Keep::Layer => (if both { between(layer, made, alpha) } else { layer }, much),
        Keep::Common => (made, alpha * much),
    };
    with(if seen { out.map(to_light) } else { out }, all)
}

/// Puts a layer's pixels on those under them.
pub(crate) fn put(how: How, curves: &Curves, under: &mut [Pixel], layer: &[Pixel]) {
    let plain = matches!(how.mode, 0 | 28) && how.keep == Keep::Both;
    if plain && how.composite == Space::Linear {
        return cover(how.opacity, under, layer);
    }
    let clear_does_nothing = matches!(how.keep, Keep::Both | Keep::Under);
    for (under, &over) in under.iter_mut().zip(layer) {
        let alpha = over[3];
        if alpha <= 0.0 && clear_does_nothing {
            continue;
        }
        *under = if plain && alpha * how.opacity >= 1.0 {
            over
        } else if is_old(how.mode) {
            old(how, curves, *under, over)
        } else {
            new(how, curves, *under, over)
        };
    }
}

/// What [`new`] does for a layer that hides what is under it, as most do.
fn cover(opacity: f32, under: &mut [Pixel], layer: &[Pixel]) {
    for (under, &[r2, g2, b2, alpha]) in under.iter_mut().zip(layer) {
        let much = alpha * opacity;
        if much >= 1.0 {
            *under = [r2, g2, b2, alpha];
        } else if alpha > 0.0 {
            let [r, g, b, below] = *under;
            let all = much + (1.0 - much) * below;
            let part = if below > 0.0 { or_nothing(much, all) } else { 1.0 };
            let [r, g, b] = between([r, g, b], [r2, g2, b2], part);
            *under = [r, g, b, all];
        }
    }
}

/// Goes from `from` to what a group that lets through made of it, by how much of the group there is.
pub(crate) fn part_way(from: &mut [Pixel], made: &[Pixel], much: impl Iterator<Item = f32>) {
    for ((from, made), much) in from.iter_mut().zip(made).zip(much) {
        let ([r, g, b, alpha], [r2, g2, b2, alpha2]) = (*from, *made);
        let all = alpha + (alpha2 - alpha) * much;
        let [r, g, b] = between([r, g, b], [r2, g2, b2], or_nothing(alpha2 * much, all));
        *from = [r, g, b, all];
    }
}

/// How many numbers the maker of noise has, and how many rows there are before the noise is the same again.
const STATE: usize = 624;
const ROWS: usize = 4096;
/// What GIMP begins its noise with.
const SEED: u32 = 314_159_265;

/// The Mersenne Twister (MT19937), which GIMP's noise is from.
struct Twister {
    state: [u32; STATE],
    at: usize,
}

impl Twister {
    fn new(seed: u32) -> Self {
        let mut state = [seed; STATE];
        let mut last = seed;
        for (slot, i) in state.iter_mut().skip(1).zip(1..u32::MAX) {
            last = (last ^ last.wrapping_shr(30)).wrapping_mul(1_812_433_253).wrapping_add(i);
            *slot = last;
        }
        Self { state, at: STATE }
    }

    fn next(&mut self) -> u32 {
        if self.at >= STATE {
            self.at = 0;
            for i in 0..STATE {
                let get = |more: usize| {
                    self.state.get(i.wrapping_add(more) % STATE).copied().unwrap_or(0)
                };
                let joined = (get(0) & 0x8000_0000) | (get(1) & 0x7FFF_FFFF);
                let odd = if joined & 1 == 0 { 0 } else { 0x9908_B0DF };
                let v = get(397) ^ joined.wrapping_shr(1) ^ odd;
                if let Some(slot) = self.state.get_mut(i) {
                    *slot = v;
                }
            }
        }
        let mut v = self.state.get(self.at).copied().unwrap_or(0);
        self.at = self.at.saturating_add(1);
        v ^= v.wrapping_shr(11);
        v ^= v.wrapping_shl(7) & 0x9D2C_5680;
        v ^= v.wrapping_shl(15) & 0xEFC6_0000;
        v ^ v.wrapping_shr(18)
    }

    /// From 0 to 254, each as likely.
    fn below_255(&mut self) -> f32 {
        // (Those that would make some likelier are passed over: one in 16 million.)
        let v = loop {
            let v = self.next();
            if v <= u32::MAX.wrapping_sub(1) {
                break v;
            }
        };
        f32::from(u8::try_from(v % 255).unwrap_or(0))
    }
}

/// What each row's noise begins with.
pub(crate) struct Noise(Vec<u32>);

impl Noise {
    pub(crate) fn new() -> Result<Self, crate::Error> {
        let mut maker = Twister::new(SEED);
        let mut rows = crate::many(ROWS, 0)?;
        rows.fill_with(|| maker.next());
        Ok(Self(rows))
    }

    /// A row of a layer that is dissolved: each pixel is there or not, by its alpha; `y` and the first of
    /// `row` are as the picture has them.
    pub(crate) fn dissolve(&self, y: usize, row: &mut [Pixel], opacity: f32) {
        let mut maker = Twister::new(self.0.get(y % ROWS).copied().unwrap_or(0));
        for pixel in row {
            let there = maker.below_255() < pixel[3] * opacity * 255.0;
            pixel[3] = if there { 1.0 } else { 0.0 };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LITTLE, ratio, today};

    #[test]
    fn a_ratio_has_bounds() {
        for (a, b, wanted) in [
            (1.0, 4.0, 0.25),
            (1.0, 0.0, 1.0 / LITTLE),
            (-1.0, 0.0, -1.0 / LITTLE),
            (1.0, LITTLE / 8.0, 1.0 / LITTLE),
            (0.0, 0.0, 0.0),
        ] {
            assert!((ratio(a, b) - wanted).abs() <= wanted.abs() * 1e-6, "{a} by {b}");
        }
    }

    #[test]
    fn old_modes_are_today_s() {
        // (By their names. Overlay was soft light, as it is said above.)
        for (old, new) in
            [(3, 30), (4, 31), (5, 45), (6, 32), (7, 33), (8, 34), (15, 41), (19, 45), (21, 47)]
        {
            assert_eq!(today(old), new, "{old}");
        }
    }
}
