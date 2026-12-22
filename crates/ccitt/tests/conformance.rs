//! Conformance with libtiff (docs/plan.md §4.1e), and with the pages our own encoder was given:
//! every pixel equal, in every variant, at every run length.
//!
//! The reference runs in the build container, compiled from tools/reference/fax.c, on data this
//! test makes: never on untrusted data.
#![expect(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a test: synthetic pages and their comparison, where a failure is a test failure"
)]

mod common;

use common::{Page, encode, libtiff, packed, page, styles};
use paranoid_ccitt::{Coding, Image, Limits, Params, decode};

/// Widths: a pixel, whole and part bytes, a fax page's 1728, and past the longest run codes.
const WIDTHS: [usize; 9] = [1, 7, 8, 9, 31, 64, 1728, 2561, 5200];

/// TIFF's variants: compression, options, fill order.
const VARIANTS: [(u32, u32, u32); 12] = [
    (2, 0, 1),
    (2, 0, 2),
    (3, 0, 1),
    (3, 0, 2),
    (3, 1, 1),
    (3, 1, 2),
    (3, 4, 1),
    (3, 4, 2),
    (3, 5, 1),
    (3, 5, 2),
    (4, 0, 1),
    (4, 0, 2),
];

fn whole(name: &str, data: &[u8], params: Params, page: &Page) -> Image {
    let image = decode(data, params, Limits::default()).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert!(image.complete, "{name}: incomplete");
    assert_eq!(usize::try_from(image.height), Ok(page.len()), "{name}: height");
    assert_eq!(image.rows, image.height, "{name}: rows");
    assert!(image.data == packed(page), "{name}: pixels differ");
    image
}

#[test]
fn what_libtiff_writes_decodes_to_the_page_it_was_given() {
    let mut seed = 0;
    for &width in &WIDTHS {
        for kind in 0..6 {
            seed += 1;
            let page = page(kind, width, 24, seed);
            for variant in VARIANTS {
                let (compression, options, order) = variant;
                let name = format!("{variant:?} kind {kind} width {width}");
                let data = libtiff("encode", variant, (width, 24), &packed(&page)).unwrap();
                let params = Params {
                    coding: match (compression, options & 1) {
                        (4, _) => Coding::Group4,
                        (_, 1) => Coding::Group3TwoD,
                        _ => Coding::Group3,
                    },
                    columns: width.try_into().unwrap(),
                    rows: Some(24),
                    byte_align: compression == 2,
                    lsb_first: order == 2,
                };
                let image = whole(&name, &data, params, &page);
                assert!(image.consumed <= data.len(), "{name}");
                // Group 4 says where it ends; Group 3 in TIFF does not, but its data does.
                let open = Params { rows: None, ..params };
                let image = whole(&format!("{name}, height unknown"), &data, open, &page);
                assert_eq!(image.consumed, data.len(), "{name}");
            }
        }
    }
}

/// Every run length to past the longest code, in both colours, as libtiff reads them: our tables are
/// T.4's.
#[test]
fn every_run_length_is_what_libtiff_takes_it_for() {
    let style = *styles().iter().find(|s| s.coding == Coding::Group3 && s.end_of_line).unwrap();
    for first in [false, true] {
        // Row n: a run of n, then of the rest, starting white or black.
        let page: Page =
            (0..=2700usize).map(|n| (0..2700).map(|x| (x < n) == first).collect()).collect();
        let (data, _) = encode(&page, style);
        whole("ours", &data, style.params(2700, Some(2701)), &page);
        let theirs = libtiff("decode", (3, 0, 1), (2700, 2701), &data).unwrap();
        assert!(theirs == packed(&page), "libtiff reads our encoder's codes otherwise");
    }
}

/// Every style of `coding`, at every width, on every kind of page.
fn every_style(coding: Coding) {
    let mut read_by_libtiff = 0;
    for (n, style) in styles().into_iter().filter(|s| s.coding == coding).enumerate() {
        for &width in &WIDTHS {
            for kind in 0..6 {
                let page = page(kind, width, 17, u32::try_from(n * 100 + width).unwrap());
                let name = format!("{style:?} kind {kind} width {width}");
                let (data, _) = encode(&page, style);
                let known = style.params(width, Some(17));
                assert_eq!(whole(&name, &data, known, &page).consumed, data.len(), "{name}");
                whole(&name, &data, style.params(width, None), &page);
                // What TIFF can hold, libtiff reads the same.
                if style.end_of_line || (style.coding == Coding::Group4 && !style.byte_align) {
                    let compression = if style.coding == Coding::Group4 { 4 } else { 3 };
                    let two_d = u32::from(style.coding == Coding::Group3TwoD);
                    let variant = (compression, two_d, 1 + u32::from(style.lsb_first));
                    if let Some(theirs) = libtiff("decode", variant, (width, 17), &data) {
                        assert!(theirs == packed(&page), "{name}: libtiff's pixels differ");
                        read_by_libtiff += 1;
                    }
                }
            }
        }
    }
    assert!(read_by_libtiff > 150, "libtiff read only {read_by_libtiff}");
}

#[test]
fn every_style_of_group_3_decodes_to_the_page_it_was_given() {
    every_style(Coding::Group3);
}

#[test]
fn every_style_of_two_dimensional_group_3_decodes_to_the_page_it_was_given() {
    every_style(Coding::Group3TwoD);
}

#[test]
fn every_style_of_group_4_decodes_to_the_page_it_was_given() {
    every_style(Coding::Group4);
}
