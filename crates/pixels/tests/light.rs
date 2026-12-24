//! Light: to bytes as sRGB has them, brighter and softer, and colours that are not sRGB's.

use paranoid_pixels::{Channels, Light, Look, Primaries, Shade, Size, from_half};

/// What sRGB says, worked out as it is written.
fn written(light: f64) -> f64 {
    let v =
        if light <= 0.003_130_8 { light * 12.92 } else { 1.055 * light.powf(1.0 / 2.4) - 0.055 };
    v * 255.0
}

#[test]
fn every_light_is_the_nearest_byte() {
    let shade = Shade::new(Look::default());
    for i in 0..=1_000_000u32 {
        let light = f64::from(i) / 1e6;
        #[expect(clippy::cast_possible_truncation, clippy::as_conversions, reason = "the nearest")]
        let byte = shade.byte(light as f32);
        assert!((f64::from(byte) - written(light)).abs() <= 0.501, "{light} {byte}");
    }
    let odd =
        [f32::NAN, f32::INFINITY, -1.0, f32::NEG_INFINITY, 1e30, 1e-30].map(|v| shade.byte(v));
    assert_eq!(odd, [0, 255, 0, 0, 255, 0]);
}

#[test]
fn brighter_and_softer() {
    let shade = |exposure, soft| Shade::new(Look { exposure, soft });
    assert_eq!(
        shade(1.0, false).colour([0.25, 0.5, 3.0]),
        shade(0.0, false).colour([0.5, 1.0, 6.0])
    );
    assert_eq!(shade(f32::NAN, false).colour([0.5; 3]), shade(0.0, false).colour([0.5; 3]));
    let odd = shade(0.0, true).colour([f32::NAN, -1.0, 0.0]);
    assert_eq!(odd, [0; 3]);
    // As it is up to a half; from there on less and less, never white, and the brighter the lighter.
    let (soft, hard) = (shade(0.0, true), shade(0.0, false));
    assert_eq!(soft.colour([0.1, 0.3, 0.5]), hard.colour([0.1, 0.3, 0.5]));
    let greys = [0.5, 0.51, 0.7, 1.0, 2.0, 5.0, 20.0].map(|v| soft.colour([v; 3])[0]);
    assert!(greys.is_sorted() && greys[0].abs_diff(greys[1]) <= 1 && greys[6] < 255, "{greys:?}");
    assert_eq!(soft.colour([1.0; 3]), hard.colour([0.75; 3]));
    // A colour stays that colour.
    let [r, g, _] = soft.colour([8.0, 4.0, 0.0]);
    assert!(r > 245 && g.abs_diff(hard.colour([0.0, 0.484, 0.0])[1]) <= 1, "{r} {g}");
    for odd in [f32::INFINITY, f32::MAX] {
        assert_eq!(soft.colour([odd, 0.0, 0.0])[0], 255);
    }
}

#[test]
fn colours_that_are_not_srgbs() {
    assert_eq!(Primaries::SRGB.to_srgb(), None);
    // BT.2020 to sRGB (BT.2087 has the numbers the other way): white stays, its green is none of sRGB's.
    let wide = Primaries([[0.708, 0.292], [0.17, 0.797], [0.131, 0.046], [0.3127, 0.329]]);
    let known =
        [[1.6605, -0.5876, -0.0728], [-0.1246, 1.1329, -0.0083], [-0.0182, -0.1006, 1.1187]];
    let found = wide.to_srgb().unwrap_or_default();
    for (a, b) in found.iter().flatten().zip(known.iter().flatten()) {
        assert!((a - b).abs() < 2e-3, "{found:?}");
    }
    // White stays white with another white too (ACES).
    let aces = Primaries([[0.7347, 0.2653], [0.0, 1.0], [0.0001, -0.077], [0.32168, 0.33767]]);
    for row in aces.to_srgb().unwrap_or_default() {
        assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-4, "{row:?}");
    }
    // X, Y and Z are what they are: sRGB's white is not as much of each.
    let third = 1.0 / 3.0;
    let xyz = Primaries([[1.0, 0.0], [0.0, 1.0], [0.0, 0.0], [third, third]]).to_srgb();
    let known = [[3.2406, -1.5372, -0.4986], [-0.9689, 1.8758, 0.0415], [0.0557, -0.204, 1.057]];
    for (a, b) in xyz.unwrap_or_default().iter().flatten().zip(known.iter().flatten()) {
        assert!((a - b).abs() < 1e-3, "{xyz:?}");
    }
    for bad in [0.0, f32::NAN, 1e30, 0.3] {
        assert_eq!(Primaries([[bad; 2]; 4]).to_srgb(), None, "{bad}");
    }
}

#[test]
fn a_picture_of_light_is_one_to_show() {
    let of = |channels, samples: &[f32]| {
        let size = Size::new(2, 1)?;
        let light = Light::new(size, channels, samples.to_vec()).ok()?;
        assert_eq!((light.size(), light.channels(), light.samples()), (size, channels, samples));
        Some(light.raster(Look::default()).ok()?.samples().to_vec())
    };
    assert_eq!(of(Channels::GREY, &[0.5, 2.0]), Some(vec![188, 255]));
    let colours = [1.0, 0.0, 0.5, 0.0, 1.0, 9.0];
    assert_eq!(of(Channels::RGB, &colours), Some(vec![255, 0, 188, 0, 255, 255]));
    // (Alpha is as it is.)
    let clear = [1.0, 0.0, 0.5, 0.5, 0.0, 1.0, 9.0, 7.0];
    assert_eq!(of(Channels::RGBA, &clear), Some(vec![255, 0, 188, 128, 0, 255, 255, 255]));
    assert_eq!(of(Channels::RGB, &[1.0; 5]), None);
}

#[test]
fn halves_are_what_they_are_written_to_be() {
    for v in 0..=u16::MAX {
        let (exponent, part) = (i32::from(v >> 10 & 31), f32::from(v & 0x3FF));
        let size = match exponent {
            0 => part * 2f32.powi(-24),
            31 if part > 0.0 => f32::NAN,
            31 => f32::INFINITY,
            _ => (1024.0 + part) * 2f32.powi(exponent - 25),
        };
        let expected = if v & 0x8000 == 0 { size } else { -size };
        let found = from_half(v);
        assert!(
            found.to_bits() == expected.to_bits() || found.is_nan() && expected.is_nan(),
            "{v}"
        );
    }
}
