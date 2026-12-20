//! Halving and the pyramid: the first four tests are Cartouche's (crates/pipeline/src/pyramid.rs
//! at 7f3fd79, docs/provenance.md), the rest cover what the copy generalised.
#![expect(clippy::unwrap_used, reason = "test helpers: a failure is a test failure")]

use paranoid_pixels::{Channels, Pyramid, Raster, Size, halve};
use proptest::prelude::*;

fn raster(w: u32, h: u32, channels: Channels, px: Vec<u8>) -> Raster {
    Raster::new(Size::new(w, h).unwrap(), channels, px).unwrap()
}

#[test]
fn halving_averages_each_two_by_two_block_rounded() {
    let r = raster(2, 2, Channels::RGB, vec![0, 10, 255, 1, 20, 255, 2, 30, 255, 3, 41, 0]);
    let h = halve(&r).unwrap();
    assert_eq!(h.size(), Size::new(1, 1).unwrap());
    // (0+1+2+3)/4 = 1.5 → 2; (10+20+30+41)/4 = 25.25 → 25; (255*3)/4 = 191.25 → 191.
    assert_eq!(h.samples(), [2, 25, 191]);
}

#[test]
fn an_odd_edge_is_averaged_with_itself_so_the_level_covers_the_base() {
    let r = raster(3, 1, Channels::RGB, vec![10, 0, 0, 20, 0, 0, 90, 0, 0]);
    let h = halve(&r).unwrap();
    assert_eq!(h.size(), Size::new(2, 1).unwrap());
    assert_eq!(h.samples(), [15, 0, 0, 90, 0, 0]);
    assert!(halve(&raster(1, 1, Channels::RGB, vec![1, 2, 3])).is_none());
}

#[test]
fn a_transparent_pixels_colour_never_bleeds() {
    // One opaque red pixel and three transparent "black" ones: the colour stays pure red, the
    // alpha a quarter.
    let px = vec![255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let h = halve(&raster(2, 2, Channels::RGBA, px)).unwrap();
    assert_eq!(h.samples(), [255, 0, 0, 64]);
    // Fully transparent: no colour at all, whatever the invisible pixels held.
    let clear = halve(&raster(2, 2, Channels::RGBA, [9, 9, 9, 0].repeat(4))).unwrap();
    assert_eq!(clear.samples(), [0, 0, 0, 0]);
}

#[test]
fn the_level_chosen_is_the_smallest_that_covers_and_never_smaller() {
    let base = raster(100, 60, Channels::RGB, vec![7; 100 * 60 * 3]);
    let mut p = Pyramid::new(base);
    assert_eq!(p.level_for(Size::new(30, 10).unwrap()).size(), Size::new(50, 30).unwrap());
    assert_eq!(p.level_for(Size::new(20, 15).unwrap()).size(), Size::new(25, 15).unwrap());
    assert_eq!(
        p.level_for(Size::new(26, 15).unwrap()).size(),
        Size::new(50, 30).unwrap(),
        "25 < 26"
    );
    assert_eq!(p.level_for(Size::new(100, 60).unwrap()).size(), Size::new(100, 60).unwrap());
    assert_eq!(
        p.level_for(Size::new(400, 60).unwrap()).size(),
        Size::new(100, 60).unwrap(),
        "an enlargement uses the base"
    );
    assert_eq!(p.base().size(), Size::new(100, 60).unwrap());
    assert_eq!(p.bytes(), (100 * 60 + 50 * 30 + 25 * 15) * 3);
}

#[test]
fn grey_and_four_component_rasters_average_every_component() {
    let grey = halve(&raster(2, 2, Channels::GREY, vec![0, 1, 2, 4])).unwrap();
    // 7/4 = 1.75 → 2.
    assert_eq!(grey.samples(), [2]);
    let cmyk = halve(&raster(2, 1, Channels::FOUR, vec![10, 20, 30, 40, 30, 40, 50, 61])).unwrap();
    // Each pair counted twice (the odd row is its own neighbour): (10+30)/2 = 20, ..., (40+61)/2
    // = 50.5 → 51.
    assert_eq!(cmyk.samples(), [20, 30, 40, 51]);
    let grey_alpha = Channels::new(2, true).unwrap();
    let ga = halve(&raster(2, 1, grey_alpha, vec![200, 255, 0, 0])).unwrap();
    assert_eq!(ga.samples(), [200, 128], "the transparent black does not darken the grey");
}

#[test]
fn rasters_hold_exactly_their_samples() {
    let size = Size::new(3, 2).unwrap();
    assert!(Raster::new(size, Channels::RGB, vec![0; 18]).is_ok());
    assert!(Raster::new(size, Channels::RGB, vec![0; 17]).is_err());
    assert!(Raster::new(size, Channels::RGB, vec![0; 19]).is_err());
    assert_eq!(Size::new(0, 5), None);
    assert_eq!(Size::new(5, 0), None);
    assert_eq!(Channels::new(0, false), None);
    assert_eq!(Channels::new(5, false), None);
    assert_eq!(Channels::new(1, true), None, "alpha alone");
    assert_eq!(Channels::new(4, true), Some(Channels::RGBA));
    let r = raster(3, 2, Channels::GREY, vec![1, 2, 3, 4, 5, 6]);
    assert_eq!(r.row(1), Some(&[4u8, 5, 6][..]));
    assert_eq!(r.row(2), None);
    assert_eq!(r.into_samples(), [1, 2, 3, 4, 5, 6]);
}

fn any_raster() -> impl Strategy<Value = Raster> {
    (1u32..20, 1u32..20, 1u8..=4, any::<bool>()).prop_flat_map(|(w, h, n, alpha)| {
        let channels = Channels::new(n, alpha && n > 1).unwrap();
        let len = usize::try_from(w * h).unwrap() * usize::from(n);
        proptest::collection::vec(any::<u8>(), len).prop_map(move |px| raster(w, h, channels, px))
    })
}

proptest! {
    #[test]
    fn halving_halves_rounding_up_and_stays_within_the_inputs(r in any_raster()) {
        let Some(h) = halve(&r) else {
            prop_assert_eq!(r.size(), Size::new(1, 1).unwrap());
            return Ok(());
        };
        prop_assert_eq!(h.size().width(), r.size().width().div_ceil(2));
        prop_assert_eq!(h.size().height(), r.size().height().div_ceil(2));
        prop_assert_eq!(h.channels(), r.channels());
        // Without alpha, an average lies within the component's range in the input.
        if !r.channels().alpha() {
            let n = r.channels().count();
            for c in 0..n {
                let input = r.samples().iter().skip(c).step_by(n);
                let (lo, hi) = (input.clone().min().unwrap(), input.max().unwrap());
                for v in h.samples().iter().skip(c).step_by(n) {
                    prop_assert!(lo <= v && v <= hi);
                }
            }
        }
    }

    #[test]
    fn a_pyramid_level_always_covers_its_target(r in any_raster(), tw in 1u32..40, th in 1u32..40) {
        let mut p = Pyramid::new(r);
        let target = Size::new(tw, th).unwrap();
        let base = p.base().size();
        let level = p.level_for(target).size();
        let covers = |s: Size| s.width() >= tw && s.height() >= th;
        prop_assert!(covers(level) || level == base);
    }
}

#[test]
fn errors_and_debug_output_say_what_they_hold() {
    let size = Size::new(3, 2).unwrap();
    let err = Raster::new(size, Channels::RGB, vec![0; 5]).unwrap_err();
    assert_eq!(err.to_string(), "a raster needs 18 sample bytes, not 5");
    assert_eq!(
        paranoid_pixels::Error::TooLarge.to_string(),
        "the raster is too large for this platform"
    );
    let r = raster(3, 2, Channels::RGB, vec![0; 18]);
    let debug = format!("{r:?}");
    assert!(debug.contains("18 bytes") && debug.contains("width: 3"), "{debug}");
}
