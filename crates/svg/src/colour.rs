//! Colours (CSS Color 3 and 4, as far as SVG files have them).

use crate::values::Values;

/// Red, green, blue and alpha, straight, each 0 to 255.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Colour {
    pub(crate) rgb: [u8; 3],
    pub(crate) alpha: u8,
}

impl Colour {
    /// What is painted with when nothing says otherwise.
    pub(crate) const BLACK: Self = Self { rgb: [0; 3], alpha: 255 };
    /// `transparent`.
    const NONE: Self = Self { rgb: [0; 3], alpha: 0 };
}

/// `v` of 1 as a byte.
pub(crate) fn byte(v: f64) -> u8 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "held to 0 to 255; what is no number becomes 0"
    )]
    let byte = (v * 255.0).round().clamp(0.0, 255.0) as u8;
    byte
}

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`, without its `#`.
fn hex(digits: &str) -> Option<Colour> {
    let digit = |i: usize| {
        let c = char::from(*digits.as_bytes().get(i)?);
        u8::try_from(c.to_digit(16)?).ok()
    };
    let pair = |i: usize| Some(digit(i)?.wrapping_mul(16) | digit(i.wrapping_add(1))?);
    let twice = |i: usize| Some(digit(i)?.wrapping_mul(17));
    let (rgb, alpha) = match digits.len() {
        3 => ([twice(0)?, twice(1)?, twice(2)?], 255),
        4 => ([twice(0)?, twice(1)?, twice(2)?], twice(3)?),
        6 => ([pair(0)?, pair(2)?, pair(4)?], 255),
        8 => ([pair(0)?, pair(2)?, pair(4)?], pair(6)?),
        _ => return None,
    };
    Some(Colour { rgb, alpha })
}

fn hsl(hue: f64, saturation: f64, light: f64) -> [u8; 3] {
    let (hue, s, l) =
        (hue.rem_euclid(360.0) / 30.0, saturation.clamp(0.0, 1.0), light.clamp(0.0, 1.0));
    let most = s * l.min(1.0 - l);
    [0.0, 8.0, 4.0].map(|n: f64| {
        let k = (n + hue) % 12.0;
        byte(l - most * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0))
    })
}

/// A colour at the beginning of `values`. (`currentColor` is the caller's to know.)
pub(crate) fn colour(values: &mut Values<'_>) -> Option<Colour> {
    values.space();
    if values.take("#") {
        let digits = values.while_(|b| b.is_ascii_alphanumeric());
        return hex(digits);
    }
    let name = values.word();
    if !values.take("(") {
        if name.eq_ignore_ascii_case("transparent") {
            return Some(Colour::NONE);
        }
        // (No name is longer than 20 letters.)
        let mut lower = [0u8; 24];
        let lower = lower.get_mut(..name.len())?;
        for (to, from) in lower.iter_mut().zip(name.bytes()) {
            *to = from.to_ascii_lowercase();
        }
        let i = NAMES.binary_search_by(|known| known.0.as_bytes().cmp(lower)).ok()?;
        let [_, r, g, b] = NAMES.get(i)?.1.to_be_bytes();
        return Some(Colour { rgb: [r, g, b], alpha: 255 });
    }
    // Numbers or percentages, by commas or spaces, and alpha perhaps after a slash.
    let is = |known: &str| name.eq_ignore_ascii_case(known);
    let (rgb, hue) = (is("rgb") || is("rgba"), is("hsl") || is("hsla"));
    if !(rgb || hue) {
        return None;
    }
    let mut parts = [0.0; 4];
    let mut count = 0usize;
    let mut percents = 0usize;
    for (i, part) in parts.iter_mut().enumerate() {
        values.space();
        let Some(v) = values.number() else { break };
        let percent = values.take("%");
        if hue && i == 0 {
            let _unit = values.word();
        }
        percents = percents.wrapping_add(usize::from(percent && i < 3));
        *part = match (percent, i) {
            (false, 3) => v,
            (false, _) if rgb => v / 255.0,
            (false, 0) => v,
            // (Those of `hsl` may be without their sign.)
            _ => v / 100.0,
        };
        count = count.wrapping_add(1);
        values.comma();
        if values.take("/") {
            values.space();
        }
    }
    values.space();
    // (Red, green and blue are all numbers or all percentages.)
    if count < 3 || !values.take(")") || (rgb && !matches!(percents, 0 | 3)) {
        return None;
    }
    let [a, b, c, alpha] = parts;
    let rgb = if rgb { [byte(a), byte(b), byte(c)] } else { hsl(a, b, c) };
    Some(Colour { rgb, alpha: if count == 4 { byte(alpha) } else { 255 } })
}

/// Every name, in order.
static NAMES: [(&str, u32); 148] = [
    ("aliceblue", 0x00F0_F8FF),
    ("antiquewhite", 0x00FA_EBD7),
    ("aqua", 0x0000_FFFF),
    ("aquamarine", 0x007F_FFD4),
    ("azure", 0x00F0_FFFF),
    ("beige", 0x00F5_F5DC),
    ("bisque", 0x00FF_E4C4),
    ("black", 0x0000_0000),
    ("blanchedalmond", 0x00FF_EBCD),
    ("blue", 0x0000_00FF),
    ("blueviolet", 0x008A_2BE2),
    ("brown", 0x00A5_2A2A),
    ("burlywood", 0x00DE_B887),
    ("cadetblue", 0x005F_9EA0),
    ("chartreuse", 0x007F_FF00),
    ("chocolate", 0x00D2_691E),
    ("coral", 0x00FF_7F50),
    ("cornflowerblue", 0x0064_95ED),
    ("cornsilk", 0x00FF_F8DC),
    ("crimson", 0x00DC_143C),
    ("cyan", 0x0000_FFFF),
    ("darkblue", 0x0000_008B),
    ("darkcyan", 0x0000_8B8B),
    ("darkgoldenrod", 0x00B8_860B),
    ("darkgray", 0x00A9_A9A9),
    ("darkgreen", 0x0000_6400),
    ("darkgrey", 0x00A9_A9A9),
    ("darkkhaki", 0x00BD_B76B),
    ("darkmagenta", 0x008B_008B),
    ("darkolivegreen", 0x0055_6B2F),
    ("darkorange", 0x00FF_8C00),
    ("darkorchid", 0x0099_32CC),
    ("darkred", 0x008B_0000),
    ("darksalmon", 0x00E9_967A),
    ("darkseagreen", 0x008F_BC8F),
    ("darkslateblue", 0x0048_3D8B),
    ("darkslategray", 0x002F_4F4F),
    ("darkslategrey", 0x002F_4F4F),
    ("darkturquoise", 0x0000_CED1),
    ("darkviolet", 0x0094_00D3),
    ("deeppink", 0x00FF_1493),
    ("deepskyblue", 0x0000_BFFF),
    ("dimgray", 0x0069_6969),
    ("dimgrey", 0x0069_6969),
    ("dodgerblue", 0x001E_90FF),
    ("firebrick", 0x00B2_2222),
    ("floralwhite", 0x00FF_FAF0),
    ("forestgreen", 0x0022_8B22),
    ("fuchsia", 0x00FF_00FF),
    ("gainsboro", 0x00DC_DCDC),
    ("ghostwhite", 0x00F8_F8FF),
    ("gold", 0x00FF_D700),
    ("goldenrod", 0x00DA_A520),
    ("gray", 0x0080_8080),
    ("green", 0x0000_8000),
    ("greenyellow", 0x00AD_FF2F),
    ("grey", 0x0080_8080),
    ("honeydew", 0x00F0_FFF0),
    ("hotpink", 0x00FF_69B4),
    ("indianred", 0x00CD_5C5C),
    ("indigo", 0x004B_0082),
    ("ivory", 0x00FF_FFF0),
    ("khaki", 0x00F0_E68C),
    ("lavender", 0x00E6_E6FA),
    ("lavenderblush", 0x00FF_F0F5),
    ("lawngreen", 0x007C_FC00),
    ("lemonchiffon", 0x00FF_FACD),
    ("lightblue", 0x00AD_D8E6),
    ("lightcoral", 0x00F0_8080),
    ("lightcyan", 0x00E0_FFFF),
    ("lightgoldenrodyellow", 0x00FA_FAD2),
    ("lightgray", 0x00D3_D3D3),
    ("lightgreen", 0x0090_EE90),
    ("lightgrey", 0x00D3_D3D3),
    ("lightpink", 0x00FF_B6C1),
    ("lightsalmon", 0x00FF_A07A),
    ("lightseagreen", 0x0020_B2AA),
    ("lightskyblue", 0x0087_CEFA),
    ("lightslategray", 0x0077_8899),
    ("lightslategrey", 0x0077_8899),
    ("lightsteelblue", 0x00B0_C4DE),
    ("lightyellow", 0x00FF_FFE0),
    ("lime", 0x0000_FF00),
    ("limegreen", 0x0032_CD32),
    ("linen", 0x00FA_F0E6),
    ("magenta", 0x00FF_00FF),
    ("maroon", 0x0080_0000),
    ("mediumaquamarine", 0x0066_CDAA),
    ("mediumblue", 0x0000_00CD),
    ("mediumorchid", 0x00BA_55D3),
    ("mediumpurple", 0x0093_70DB),
    ("mediumseagreen", 0x003C_B371),
    ("mediumslateblue", 0x007B_68EE),
    ("mediumspringgreen", 0x0000_FA9A),
    ("mediumturquoise", 0x0048_D1CC),
    ("mediumvioletred", 0x00C7_1585),
    ("midnightblue", 0x0019_1970),
    ("mintcream", 0x00F5_FFFA),
    ("mistyrose", 0x00FF_E4E1),
    ("moccasin", 0x00FF_E4B5),
    ("navajowhite", 0x00FF_DEAD),
    ("navy", 0x0000_0080),
    ("oldlace", 0x00FD_F5E6),
    ("olive", 0x0080_8000),
    ("olivedrab", 0x006B_8E23),
    ("orange", 0x00FF_A500),
    ("orangered", 0x00FF_4500),
    ("orchid", 0x00DA_70D6),
    ("palegoldenrod", 0x00EE_E8AA),
    ("palegreen", 0x0098_FB98),
    ("paleturquoise", 0x00AF_EEEE),
    ("palevioletred", 0x00DB_7093),
    ("papayawhip", 0x00FF_EFD5),
    ("peachpuff", 0x00FF_DAB9),
    ("peru", 0x00CD_853F),
    ("pink", 0x00FF_C0CB),
    ("plum", 0x00DD_A0DD),
    ("powderblue", 0x00B0_E0E6),
    ("purple", 0x0080_0080),
    ("rebeccapurple", 0x0066_3399),
    ("red", 0x00FF_0000),
    ("rosybrown", 0x00BC_8F8F),
    ("royalblue", 0x0041_69E1),
    ("saddlebrown", 0x008B_4513),
    ("salmon", 0x00FA_8072),
    ("sandybrown", 0x00F4_A460),
    ("seagreen", 0x002E_8B57),
    ("seashell", 0x00FF_F5EE),
    ("sienna", 0x00A0_522D),
    ("silver", 0x00C0_C0C0),
    ("skyblue", 0x0087_CEEB),
    ("slateblue", 0x006A_5ACD),
    ("slategray", 0x0070_8090),
    ("slategrey", 0x0070_8090),
    ("snow", 0x00FF_FAFA),
    ("springgreen", 0x0000_FF7F),
    ("steelblue", 0x0046_82B4),
    ("tan", 0x00D2_B48C),
    ("teal", 0x0000_8080),
    ("thistle", 0x00D8_BFD8),
    ("tomato", 0x00FF_6347),
    ("turquoise", 0x0040_E0D0),
    ("violet", 0x00EE_82EE),
    ("wheat", 0x00F5_DEB3),
    ("white", 0x00FF_FFFF),
    ("whitesmoke", 0x00F5_F5F5),
    ("yellow", 0x00FF_FF00),
    ("yellowgreen", 0x009A_CD32),
];
