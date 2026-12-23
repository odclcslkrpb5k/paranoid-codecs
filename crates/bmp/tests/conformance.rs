//! Conformance with BMP Suite (Jason Summers): every file it has that this decoder reads, against the picture
//! it says is right; and with `stb_image` on those it reads.
#![expect(
    clippy::unwrap_used,
    clippy::disallowed_methods,
    reason = "a test: known files and their comparison, where a failure is a test failure"
)]

use paranoid_bmp::{Error, Limits, decode, probe};

fn suite(name: &str) -> Vec<u8> {
    std::fs::read(format!("/opt/bmpsuite/{name}")).unwrap()
}

/// Which picture each file is. (Of those that may be taken in several ways the one we take: what runs pass
/// over is the first colour, and a fourth byte that nothing speaks of is nothing.)
const FILES: &str = "\
    g/pal1 pal1, g/pal1wb pal1, g/pal1bg pal1bg, q/pal1p1 pal1p1, q/pal2 pal2, q/pal2color pal2color, \
    g/pal4 pal4, g/pal4gs pal4gs, g/pal4rle pal4, q/pal4rletrns pal4rletrns-0, q/pal4rlecut pal4rlecut-0, \
    g/pal8 pal8, g/pal8-0 pal8, g/pal8gs pal8gs, g/pal8rle pal8, q/pal8rletrns pal8rletrns-0, \
    q/pal8rlecut pal8rlecut-0, g/pal8w126 pal8w126, g/pal8w125 pal8w125, g/pal8w124 pal8w124, \
    g/pal8topdown pal8, q/pal8offs pal8, q/pal8oversizepal pal8, \
    g/pal8os2 pal8, q/pal8os2-sz pal8, q/pal8os2-hs pal8, q/pal8os2sp pal8, q/pal8os2v2 pal8, \
    q/pal8os2v2-16 pal8, q/pal8os2v2-sz pal8, q/pal8os2v2-40sz pal8, q/rgb24rle24 pal8, g/pal8v4 pal8, \
    g/pal8v5 pal8, g/rgb16 rgb16, g/rgb16bfdef rgb16, g/rgb16-565 rgb16-565, g/rgb16-565pal rgb16-565, \
    q/rgb16faketrns rgb16, q/rgb32fakealpha rgb24, q/rgb16-231 rgb16-231, q/rgb16-3103 rgb16-3103, \
    q/rgba16-4444 rgba16-4444, q/rgba16-5551 rgba16-5551, q/rgba16-1924 rgba16-1924, g/rgb24 rgb24, \
    g/rgb24pal rgb24, q/rgb24largepal rgb24, q/rgb24prof rgb24, q/rgb24lprof rgb24, \
    g/rgb32 rgb24, g/rgb32bfdef rgb24, g/rgb32bf rgb24, q/rgb32h52 rgb24, q/rgb32-xbgr rgb24, \
    q/rgb32-111110 rgb24, q/rgb32-7187 rgb32-7187, q/rgba32-1 rgba32, q/rgba32-2 rgba32, \
    q/rgba32-1010102 rgba32-1010102, q/rgba32-81284 rgba32-81284, q/rgba32-61754 rgba32-61754, \
    q/rgba32abf rgba32, q/rgba32h56 rgba32, b/rgb16-880 rgb16-880";

#[test]
fn bmp_suites_files_are_its_pictures() {
    let mut wrong = Vec::new();
    let mut count = 0;
    for one in FILES.split(", ") {
        let (name, picture) = one.trim().split_once(' ').unwrap();
        count += 1;
        let image = match decode(&suite(&format!("{name}.bmp")), Limits::default()) {
            Ok(image) => image,
            Err(error) => {
                wrong.push(format!("{name}: {error}"));
                continue;
            }
        };
        // (Read by our own PNG decoder, which is held to libpng.)
        let limits = paranoid_png::Limits::default();
        let theirs = paranoid_png::decode(&suite(&format!("html/{picture}.png")), limits).unwrap();
        let four = |raster: &paranoid_pixels::Raster| -> Vec<[u8; 4]> {
            let each = raster.channels().count();
            let of = |pixel: &[u8]| match *pixel {
                [v] => [v, v, v, 255],
                [v, a] => [v, v, v, a],
                [r, g, b] => [r, g, b, 255],
                [r, g, b, a] => [r, g, b, a],
                _ => [0; 4],
            };
            raster.samples().chunks(each).map(of).collect()
        };
        let (ours, theirs) = (four(&image.raster), four(&theirs.raster));
        let far = ours.iter().zip(&theirs).map(|(a, b)| {
            // (What is clear has no colour.)
            let count = if a[3] == 0 && b[3] == 0 { 0 } else { 4 };
            a.iter().zip(b).take(count).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0)
        });
        let far = far.max().unwrap();
        // A level apart where either may round the other way.
        if ours.len() != theirs.len() || far > 1 || !image.complete {
            let sizes = (ours.len(), theirs.len());
            wrong.push(format!("{name}: {sizes:?} pixels, {far} apart, whole: {}", image.complete));
        }
    }
    assert_eq!(count, 65);
    // Pixels twice as high as wide are pixels, and colours of a profile are what they are before it is used.
    let size = decode(&suite("g/pal8nonsquare.bmp"), Limits::default()).unwrap().raster.size();
    assert_eq!((size.width(), size.height()), (127, 32));
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn what_is_not_read_says_so() {
    for (name, what) in [
        ("q/pal1huffmsb", "a picture packed as OS/2 packs fax"),
        ("q/rgb24jpeg", "a JPEG or a PNG inside"),
        ("q/rgb24png", "a JPEG or a PNG inside"),
        ("q/rgba64", "64 bits a pixel"),
    ] {
        let error = decode(&suite(&format!("{name}.bmp")), Limits::default()).unwrap_err();
        assert_eq!(error, Error::Unsupported(what), "{name}");
    }
}

#[test]
fn a_profile_in_a_file_is_given() {
    let profile = |name: &str| probe(&suite(name), Limits::default()).unwrap().icc;
    assert_eq!(profile("q/rgb24prof.bmp").unwrap(), suite("data/srgb.icc"));
    assert_eq!(profile("q/rgb24prof2.bmp").unwrap(), suite("data/swap-r-g.icc"));
    // (One that is another file's name is none.)
    assert_eq!((profile("q/rgb24lprof.bmp"), profile("g/pal8v5.bmp")), (None, None));
}

#[test]
fn bmp_suites_broken_files_do_no_harm() {
    let mut shown = Vec::new();
    for entry in std::fs::read_dir("/opt/bmpsuite/b").unwrap() {
        let path = entry.unwrap().path();
        let data = std::fs::read(&path).unwrap();
        let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
        if let Ok(image) = decode(&data, Limits::default()) {
            shown.push((name, image.complete));
        }
    }
    shown.sort();
    let shown: Vec<(&str, bool)> =
        shown.iter().map(|(name, whole)| (name.as_str(), *whole)).collect();
    // As far as there is anything to show.
    assert_eq!(
        shown,
        [
            ("badbitssize", true),
            ("baddens1", true),
            ("baddens2", true),
            ("badfilesize", true),
            ("badpalettesize", true),
            ("badplanes", true),
            ("badrle", true),
            ("badrle4", true),
            ("badrle4bis", true),
            ("badrle4ter", true),
            ("badrlebis", true),
            ("badrleter", true),
            ("pal8badindex", false),
            ("rgb16-880", true),
            ("rletopdown", true),
            ("shortfile", false),
        ]
    );
}
