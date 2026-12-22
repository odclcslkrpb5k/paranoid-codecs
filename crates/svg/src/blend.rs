//! Blend modes (W3C Compositing and Blending 1): how a layer's colours meet those under it.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
    PlusLighter,
}

impl Blend {
    pub(crate) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "normal" => Self::Normal,
            "multiply" => Self::Multiply,
            "screen" => Self::Screen,
            "overlay" => Self::Overlay,
            "darken" => Self::Darken,
            "lighten" => Self::Lighten,
            "color-dodge" => Self::ColorDodge,
            "color-burn" => Self::ColorBurn,
            "hard-light" => Self::HardLight,
            "soft-light" => Self::SoftLight,
            "difference" => Self::Difference,
            "exclusion" => Self::Exclusion,
            "hue" => Self::Hue,
            "saturation" => Self::Saturation,
            "color" => Self::Color,
            "luminosity" => Self::Luminosity,
            "plus-lighter" => Self::PlusLighter,
            _ => return None,
        })
    }
}

/// How light a colour looks.
fn light([r, g, b]: [f32; 3]) -> f32 {
    0.3 * r + 0.59 * g + 0.11 * b
}

fn least([r, g, b]: [f32; 3]) -> f32 {
    r.min(g).min(b)
}

fn most([r, g, b]: [f32; 3]) -> f32 {
    r.max(g).max(b)
}

/// `colour` made as light as `to`, and brought back among the colours there are.
fn with_light(colour: [f32; 3], to: f32) -> [f32; 3] {
    let by = to - light(colour);
    let moved = colour.map(|v| v + by);
    let (least, most) = (least(moved), most(moved));
    moved.map(|v| {
        let v = if least < 0.0 { to + (v - to) * to / (to - least) } else { v };
        if most > 1.0 { to + (v - to) * (1.0 - to) / (most - to) } else { v }
    })
}

/// `colour` made as strong as `to`.
fn with_strength(colour: [f32; 3], to: f32) -> [f32; 3] {
    let (least, most) = (least(colour), most(colour));
    colour.map(|v| if most > least { (v - least) * to / (most - least) } else { 0.0 })
}

/// Light by `s`: darker below a half, lighter above.
fn hard(s: f32, b: f32) -> f32 {
    if s <= 0.5 { 2.0 * s * b } else { 1.0 - 2.0 * (1.0 - s) * (1.0 - b) }
}

/// What becomes of `above` on `under`, straight colours of 0 to 1.
fn meet(blend: Blend, above: [f32; 3], under: [f32; 3]) -> [f32; 3] {
    let each = |meet: fn(f32, f32) -> f32| {
        let mut out = above;
        for (out, under) in out.iter_mut().zip(under) {
            *out = meet(*out, under);
        }
        out
    };
    let strength = |colour| most(colour) - least(colour);
    match blend {
        Blend::Normal | Blend::PlusLighter => above,
        Blend::Multiply => each(|s, b| s * b),
        Blend::Screen => each(|s, b| s + b - s * b),
        Blend::Overlay => each(|s, b| hard(b, s)),
        Blend::Darken => each(f32::min),
        Blend::Lighten => each(f32::max),
        Blend::ColorDodge => each(|s, b| {
            if b <= 0.0 {
                0.0
            } else if s >= 1.0 {
                1.0
            } else {
                (b / (1.0 - s)).min(1.0)
            }
        }),
        Blend::ColorBurn => each(|s, b| {
            if b >= 1.0 {
                1.0
            } else if s <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - b) / s).min(1.0)
            }
        }),
        Blend::HardLight => each(hard),
        Blend::SoftLight => each(|s, b| {
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
                b + (2.0 * s - 1.0) * (d - b)
            }
        }),
        Blend::Difference => each(|s, b| (s - b).abs()),
        Blend::Exclusion => each(|s, b| s + b - 2.0 * s * b),
        Blend::Hue => with_light(with_strength(above, strength(under)), light(under)),
        Blend::Saturation => with_light(with_strength(under, strength(above)), light(under)),
        Blend::Color => with_light(above, light(under)),
        Blend::Luminosity => with_light(under, light(above)),
    }
}

/// `above` blended with `under`, both multiplied by their alpha.
pub(crate) fn mix(blend: Blend, above: [u8; 4], under: [u8; 4]) -> [u8; 4] {
    if blend == Blend::PlusLighter {
        let mut out = above;
        for (out, under) in out.iter_mut().zip(under) {
            *out = out.saturating_add(under);
        }
        return out;
    }
    let part = |v: u8| f32::from(v) / 255.0;
    let ([sr, sg, sb, sa], [br, bg, bb, ba]) = (above.map(part), under.map(part));
    let straight = |v: f32, alpha: f32| if alpha > 0.0 { (v / alpha).min(1.0) } else { 0.0 };
    let met =
        meet(blend, [sr, sg, sb].map(|v| straight(v, sa)), [br, bg, bb].map(|v| straight(v, ba)));
    let mut out = [0u8; 4];
    let colours = [sr, sg, sb].into_iter().zip([br, bg, bb]).zip(met);
    for (out, ((s, b), met)) in out.iter_mut().zip(colours) {
        *out = whole(s * (1.0 - ba) + b * (1.0 - sa) + sa * ba * met);
    }
    out[3] = whole(sa + ba - sa * ba);
    out
}

fn whole(v: f32) -> u8 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "held to 0 to 255; what is no number becomes 0"
    )]
    let whole = (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    whole
}
