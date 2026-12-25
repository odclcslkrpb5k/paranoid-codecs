//! GIMP's files made here: every version and packing, what else a file says, damage and limits.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "a test: small files made here, where a failure is a test failure"
)]

mod common;

use common::{File, Layer, PLAIN, layer, noise};
use paranoid_xcf::{Error, Image, Limits, Missing, decode, decode_metered, probe};

fn read(file: &File) -> Image {
    decode(&file.bytes(), Limits::default()).unwrap()
}

fn samples(file: &File) -> Vec<u8> {
    let image = read(file);
    assert!(image.missing.is_nothing());
    image.raster.samples().to_vec()
}

fn long(v: u32) -> Vec<u8> {
    v.to_be_bytes().to_vec()
}

/// A colour on all of a small picture.
fn flat(colour: [u8; 4]) -> Layer {
    layer((2, 2), 1, colour.repeat(4))
}

fn of(layers: Vec<Layer>) -> File {
    File { size: (2, 2), layers, ..PLAIN }
}

#[test]
fn every_version_and_packing_is_the_same_picture() {
    // More than one tile each way, with places where all is the same.
    let mut pixels = noise(100 * 70 * 4, 1);
    pixels[4 * 1500..4 * 5000].fill(200);
    pixels.chunks_mut(4).for_each(|pixel| pixel[3] = 255);
    for version in [0, 1, 3, 4, 6, 7, 10, 11, 12, 23] {
        for packing in 0..3 {
            let precision = if version == 4 { 0 } else { 150 };
            let layers = vec![layer((100, 70), 1, pixels.clone())];
            let file = File { version, packing, precision, size: (100, 70), layers, ..PLAIN };
            assert_eq!(samples(&file), pixels, "{version} {packing}");
        }
    }
}

#[test]
fn numbers_of_every_kind_and_order() {
    // Half of all there is, as stored in sRGB (188 when it is light).
    let words = [0x80u8, 0x00];
    let float = 0.5f32.to_be_bytes();
    for (version, precision, bytes, expected) in [
        (4, 1, &words[..], 128),
        (4, 2, &[0x80, 0, 0, 0], 188),
        (4, 3, &[0x38, 0], 188),
        (4, 4, &float, 188),
        (5, 200, &words, 188),
        (6, 450, &[0x38, 0], 128),
        (6, 550, &float, 128),
        (7, 550, &[0x38, 0], 128),
        (12, 600, &float, 188),
        (12, 675, &float, 128),
        (12, 750, &0.5f64.to_be_bytes(), 128),
    ] {
        let mut own = bytes.to_vec();
        if version < 12 {
            own.reverse();
        }
        let layers = vec![layer((1, 1), 2, own)];
        let file = File { version, precision, base: 1, size: (1, 1), layers, ..PLAIN };
        assert_eq!(samples(&file), [expected, expected, expected, 255], "{version} {precision}");
    }
    // What is no number is nothing, and what is more than white is white.
    let odd = [f32::NAN, f32::INFINITY, 7.0, -3.0, 1e38, f32::MIN_POSITIVE].map(f32::to_be_bytes);
    let layers = vec![layer((6, 1), 2, odd.concat())];
    let file = File { version: 12, precision: 600, base: 1, size: (6, 1), layers, ..PLAIN };
    let red: Vec<u8> = samples(&file).iter().step_by(4).copied().collect();
    assert_eq!(red, [0, 0, 255, 0, 255, 0]);
    // Halves: the least there is, the largest, less than nothing, endless.
    let halves = [0x0001u16, 0x7BFF, 0xBC00, 0x7C00, 0x3C00].map(u16::to_be_bytes);
    let layers = vec![layer((5, 1), 2, halves.concat())];
    let file = File { version: 12, precision: 500, base: 1, size: (5, 1), layers, ..PLAIN };
    let red: Vec<u8> = samples(&file).iter().step_by(4).copied().collect();
    assert_eq!(red, [0, 255, 0, 0, 255]);
    for (version, precision) in [(4, 5), (6, 700), (7, 400), (11, 160), (11, 0)] {
        let file = File { version, precision, ..of(vec![]) };
        let found = decode(&file.bytes(), Limits::default());
        assert!(matches!(found, Err(Error::Unsupported(_))), "{version} {precision}");
    }
}

#[test]
fn a_palette_gives_colours() {
    let palette = [long(2), vec![10, 20, 30, 40, 50, 60]].concat();
    let own = vec![layer((3, 1), 5, vec![1, 255, 0, 127, 7, 128])];
    let properties = vec![(1, palette)];
    let file = File { base: 2, size: (3, 1), properties, layers: own, ..PLAIN };
    // (Half clear is clear; a colour that is not there is black.)
    assert_eq!(samples(&file), [40, 50, 60, 255, 0, 0, 0, 0, 0, 0, 0, 255]);
}

#[test]
fn a_palette_gives_colours_to_each_of_some_layers() {
    let colours = [[10u8, 20, 30], [40, 50, 60], [200, 100, 0]];
    let palette = [long(3), colours.concat()].concat();
    // Numbers with how much is seen: all, nothing, and what is as good as nothing (127) or all (128).
    let (upper, lower) = ([[1u8, 255], [1, 0], [1, 127], [1, 128]], [2u8, 2, 0, 2]);
    let size = (4, 1);
    let layers = vec![layer(size, 5, upper.concat()), layer(size, 4, lower.to_vec())];
    let properties = vec![(1, palette)];
    let file = File { base: 2, size, properties, layers, ..PLAIN };
    let wanted = [colours[1], colours[2], colours[0], colours[1]].map(|[r, g, b]| [r, g, b, 255]);
    assert_eq!(samples(&file), wanted.concat());
}

#[test]
fn what_else_a_layer_says_is_done() {
    let (red, green) = (flat([255, 0, 0, 255]), flat([0, 255, 0, 255]));
    let with = |properties: Vec<(u32, Vec<u8>)>| Layer { properties, ..green.clone() };
    let first = |file: &File| samples(file)[..4].to_vec();
    assert_eq!(first(&of(vec![with(vec![]), red.clone()])), [0, 255, 0, 255]);
    // Hidden.
    assert_eq!(first(&of(vec![with(vec![(8, long(0))]), red.clone()])), [255, 0, 0, 255]);
    // As much as 51 of 255, and said once more, exactly.
    let faint = |more: Vec<(u32, Vec<u8>)>| {
        let own = [vec![(7, long(0)), (6, long(51))], more].concat();
        first(&of(vec![with(own), red.clone()]))
    };
    assert_eq!(faint(vec![]), [204, 51, 0, 255]);
    let exact = (33, 0.4f32.to_be_bytes().to_vec());
    assert_eq!(faint(vec![exact.clone()]), [153, 102, 0, 255]);
    assert_eq!(faint(vec![exact, (6, long(9))]), [153, 102, 0, 255]);
    // Somewhere else.
    let moved = with(vec![(15, [long(1), long(u32::MAX)].concat())]);
    let found = samples(&of(vec![moved, red.clone()]));
    let greens: Vec<bool> = found.chunks(4).map(|pixel| pixel[1] == 255).collect();
    assert_eq!(greens, [false, true, false, false]);
    // A mask, used or not; one that is to be used, and is not there; and one that is not as it is to be.
    assert_eq!(first(&of(vec![with(vec![(11, long(1))]), red.clone()])), [0, 255, 0, 255]);
    let odd = Layer { mask: Some(vec![0; 16]), ..with(vec![(11, long(1))]) };
    assert!(!read(&of(vec![odd, red.clone()])).missing.is_nothing());
    for (used, expected) in [(1, 255), (0, 0)] {
        let own = Layer { mask: Some(vec![0; 4]), ..with(vec![(11, long(used))]) };
        assert_eq!(first(&of(vec![own, red.clone()]))[0], expected);
    }
}

#[test]
fn what_is_not_done_is_said() {
    let nothing = Missing::default();
    let left_out = Missing { left_out: true, ..nothing };
    let damaged = Missing { damaged: true, ..nothing };
    let own = flat([1, 2, 3, 255]);
    let effect = Layer { effect: true, ..own.clone() };
    let version = 20;
    let image = read(&File { version, ..of(vec![effect.clone()]) });
    assert_eq!((image.missing, &image.raster.samples()[..3]), (left_out, &[1, 2, 3][..]));
    // (One that is hidden changes nothing.)
    let hidden = Layer { properties: vec![(8, long(0))], ..effect };
    assert!(read(&File { version, ..of(vec![hidden, own.clone()]) }).missing.is_nothing());
    // A mode there is none of is as if it were none.
    let odd = Layer { properties: vec![(7, long(99))], ..own.clone() };
    let image = read(&of(vec![odd, flat([9, 9, 9, 255])]));
    assert_eq!((image.missing, &image.raster.samples()[..3]), (left_out, &[1, 2, 3][..]));
    // A layer of a kind there is none of is left out, and so is one whose pixels are not what it says.
    for kind in [6, 0] {
        let image = read(&of(vec![Layer { kind, ..own.clone() }, flat([9, 9, 9, 255])]));
        assert_eq!(
            (image.missing, &image.raster.samples()[..3]),
            (damaged, &[9, 9, 9][..]),
            "{kind}"
        );
    }
    // Both, each by itself.
    let layers = vec![Layer { effect: true, ..own.clone() }, Layer { kind: 6, ..own }];
    let both = read(&File { version, ..of(layers) }).missing;
    assert_eq!(both, Missing { damaged: true, left_out: true, ..nothing });
}

#[test]
fn groups_in_groups_have_an_end() {
    // Each in the one before: more than there may be, and the innermost is left out.
    let group = |level: usize| {
        let path = long(0).repeat(level + 1);
        Layer { properties: vec![(29, vec![]), (30, path)], ..flat([0; 4]) }
    };
    // (Of a wide picture fewer: what they are worked on in is large.)
    for (width, depth, there) in
        [(2, 60, true), (2, 100, false), (2, 3000, false), (65_000, 3, true), (65_000, 9, false)]
    {
        let mut layers: Vec<Layer> = (0..depth).map(group).collect();
        let path = long(0).repeat(depth + 1);
        layers.push(Layer { properties: vec![(30, path)], ..flat([7, 8, 9, 255]) });
        layers.push(flat([1, 2, 3, 255]));
        let image = read(&File { size: (width, 64), ..of(layers) });
        assert_eq!(image.missing, Missing { limited: !there, ..Missing::default() }, "{depth}");
        assert_eq!(image.raster.samples()[0], if there { 7 } else { 1 }, "{depth}");
    }
}

#[test]
fn a_damaged_file_is_shown_as_far_as_it_goes() {
    let layers =
        vec![layer((100, 150), 0, noise(45_000, 3)), layer((100, 150), 0, vec![9; 45_000])];
    for packing in 0..3 {
        let file = File { packing, size: (100, 150), layers: layers.clone(), ..PLAIN }.bytes();
        let whole = decode(&file, Limits::default()).unwrap();
        for len in (0..file.len()).step_by(997).chain(0..140) {
            match decode(&file[..len], Limits::default()) {
                Ok(image) => assert!(image.missing.damaged, "{packing} {len}"),
                Err(why) => assert!(len < 80 && matches!(why, Error::Truncated), "{len} {why}"),
            }
        }
        // One tile's place is lost: that tile is, and nothing else.
        let level = [long(100), long(150)].concat();
        let at = (0..file.len()).filter(|&at| file[at..].starts_with(&level)).nth(1).unwrap();
        let mut bad = file.clone();
        bad[at + 16..at + 24].fill(0);
        let image = decode(&bad, Limits::default()).unwrap();
        assert!(!image.missing.is_nothing());
        let pairs = image.raster.samples().chunks(4).zip(whole.raster.samples().chunks(4));
        for (i, (a, b)) in pairs.enumerate() {
            let lost = i % 100 >= 64 && i / 100 < 64;
            assert_eq!(a == b, !lost || a == b, "{i}");
        }
        assert_ne!(image.raster, whole.raster);
        // Without any, nobody drew on it.
        bad[at + 8..at + 8 + 7 * 8].fill(0);
        assert!(decode(&bad, Limits::default()).unwrap().missing.is_nothing());
    }
    for bad in [&b"gimp xcf vabc\0"[..], b"gimp xcf w011\0", b"\x89PNG\r\n\x1a\n000000000"] {
        assert!(matches!(decode(bad, Limits::default()), Err(Error::Corrupt(_))));
    }
}

#[test]
fn probe_says_what_the_file_says() {
    let named = |name: &[u8], inside: &[u8]| {
        let len = |v: &[u8]| long(u32::try_from(v.len()).unwrap());
        [len(name), name.to_vec(), long(1), len(inside), inside.to_vec()].concat()
    };
    let both = [named(b"gimp-comment\0", b"hi\0"), named(b"icc-profile\0", b"abc")].concat();
    let own = File { properties: vec![(21, both)], ..of(vec![flat([0; 4]); 3]) };
    let info = probe(&own.bytes(), Limits::default()).unwrap();
    assert_eq!((info.width, info.height, info.layers, info.depth), (2, 2, 3, 8));
    assert_eq!(info.icc.as_deref(), Some(&b"abc"[..]));
}

#[test]
fn limits_are_kept() {
    let file = of(vec![flat([1; 4])]).bytes();
    let limits = |max_side, max_pixels| Limits { max_side, max_pixels, ..Limits::default() };
    assert!(decode(&file, limits(2, 4)).is_ok());
    for limits in [limits(1, 4), limits(2, 3)] {
        assert_eq!(decode(&file, limits), Err(Error::TooLarge { width: 2, height: 2 }));
        assert_eq!(probe(&file, limits), Err(Error::TooLarge { width: 2, height: 2 }));
    }
    assert!(matches!(
        decode(&File { size: (0, 2), ..of(vec![]) }.bytes(), limits(9, 9)),
        Err(Error::Corrupt(_))
    ));
    // As much as it takes is enough, and any less is not (this has only one band).
    let mut work = 0;
    decode_metered(&file, Limits::default(), &mut work).unwrap();
    assert!(work > 4 * 20);
    let with = |max_work| Limits { max_work, ..Limits::default() };
    assert!(decode(&file, with(work)).is_ok());
    for less in 1..=work {
        assert_eq!(decode(&file, with(work - less)), Err(Error::WorkLimit), "{less}");
    }
    // Of a larger one the bands that are done are shown.
    let tall =
        File { size: (64, 640), layers: vec![layer((64, 640), 0, vec![5; 122_880])], ..PLAIN };
    let mut work = 0;
    decode_metered(&tall.bytes(), Limits::default(), &mut work).unwrap();
    let image = decode(&tall.bytes(), with(work - 1)).unwrap();
    assert!(image.missing.limited && !image.missing.damaged && image.raster.samples()[0] == 5);
}

/// A profile of nothing but its list and what that says: marks, and what is there.
fn icc(parts: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut out = vec![0u8; 128];
    out[84..100].fill(7);
    out.extend(long(u32::try_from(parts.len()).unwrap()));
    let mut at = 132 + 12 * parts.len();
    for (mark, inside) in parts {
        let place = [at, inside.len()].map(|v| long(u32::try_from(v).unwrap()));
        out.extend([&mark[..], &place.concat()].concat());
        at += inside.len();
    }
    for (_, inside) in parts {
        out.extend(*inside);
    }
    let len = long(u32::try_from(out.len()).unwrap());
    out.splice(..4, len);
    out
}

/// What a curve of numbers makes of one from 0 to 1, by a line from one to the next.
fn seen_as(curve: &[f64], v: f64) -> f64 {
    let last = u32::try_from(curve.len() - 1).unwrap();
    let place = v.clamp(0.0, 1.0) * f64::from(last);
    let before = (0..last).rev().find(|&i| f64::from(i) <= place).unwrap();
    let at = usize::try_from(before).unwrap();
    curve[at] + (curve[at + 1] - curve[at]) * (place - f64::from(before))
}

/// What a file with a profile is said to have.
fn said(precision: u32, profile: &[u8]) -> Vec<u8> {
    let name = b"icc-profile\0";
    let lens = [name.len(), profile.len()].map(|v| long(u32::try_from(v).unwrap()));
    let inside = [&lens[0], &name[..], &long(1), &lens[1], profile].concat();
    let file = File { version: 12, precision, properties: vec![(21, inside)], ..of(vec![]) };
    probe(&file.bytes(), Limits::default()).unwrap().icc.unwrap()
}

#[test]
fn a_profile_has_the_curve_the_picture_has() {
    let line = b"curv\0\0\0\0\0\0\0\0";
    let own = icc(&[(b"rXYZ", b"red."), (b"rTRC", line), (b"gTRC", line), (b"bTRC", line)]);
    // As it is where colours are stored as they are seen.
    assert_eq!(said(250, &own), own);
    let made = said(200, &own);
    let number = |at: usize| {
        usize::try_from(u32::from_be_bytes(*made[at..].first_chunk().unwrap())).unwrap()
    };
    assert_eq!((number(0), made.len() % 4, &made[84..100]), (made.len(), 0, &[0; 16][..]));
    assert_eq!(made[132..144], own[132..144], "its red is where it was");
    assert_eq!(made[180..own.len()], own[180..]);
    // Light of any strength, stored, is by the profile what the picture's byte is.
    for line in [144, 156, 168] {
        let (at, len) = (number(line + 4), number(line + 8));
        let curve = &made[at..at + len];
        assert_eq!((&curve[..8], number(at + 8)), (&b"curv\0\0\0\0"[..], (len - 12) / 2));
        let curve: Vec<f64> = curve[12..]
            .chunks(2)
            .map(|v| f64::from(u16::from_be_bytes([v[0], v[1]])) / 65_535.0)
            .collect();
        for light in (0..=65_535u16).step_by(257) {
            let pixel = [light; 3].map(u16::to_be_bytes).concat();
            let layers = vec![layer((1, 1), 0, pixel)];
            let file = File { version: 12, precision: 200, size: (1, 1), layers, ..PLAIN };
            let byte = samples(&file)[0];
            // Light of half a byte less, and of half a byte more.
            let least = seen_as(&curve, (f64::from(byte) - 0.5) / 255.0);
            let most = seen_as(&curve, (f64::from(byte) + 0.5) / 255.0);
            let wanted = f64::from(light) / 65_535.0;
            assert!((least - 1e-5..=most + 1e-5).contains(&wanted), "{light}: {least} to {most}");
        }
    }
}

#[test]
fn a_profile_without_curves_or_no_profile_at_all_is_left_as_it_is() {
    let line = b"curv\0\0\0\0\0\0\0\0";
    let tables = icc(&[(b"rTRC", line), (b"A2B0", b"mft2")]);
    let none = icc(&[(b"wtpt", b"white")]);
    let many = [&vec![0; 128][..], &[0xFF; 4]].concat();
    for own in [&tables[..], &none, &many, b"abc", &tables[..150]] {
        assert_eq!(said(600, own), own);
    }
}

#[test]
fn a_layer_alone_is_as_it_is_among_others() {
    // Under one that is clear it is put together with it, and alone it is not: the picture is the same.
    let size = (90, 80);
    let clear = Layer { properties: vec![(7, long(28))], ..layer(size, 1, vec![0; 90 * 80 * 4]) };
    for (version, precision, bytes) in [(11, 150, 1), (12, 250, 2), (12, 650, 4), (12, 100, 1)] {
        for (kind, each) in [(0, 3), (1, 4), (2, 1), (3, 2)] {
            for mode in [0, 1, 3, 28, 30, 58] {
                for keep in 1..=4 {
                    let said =
                        vec![(7, long(mode)), (35, long(keep)), (15, [long(9), long(5)].concat())];
                    let pixels = noise(90 * 80 * each * bytes, mode + 1);
                    let own = Layer { properties: said, ..layer(size, kind, pixels) };
                    let clear = Layer { pixels: vec![0; 90 * 80 * 4 * bytes], ..clear.clone() };
                    let file =
                        |layers| File { version, precision, size: (95, 82), layers, ..PLAIN };
                    let (alone, among) = (file(vec![own.clone()]), file(vec![clear, own]));
                    let far = samples(&alone)
                        .iter()
                        .zip(samples(&among))
                        .map(|(&a, b)| a.abs_diff(b))
                        .max();
                    // (Samples of 16 bits and more may be rounded the other way on their way through light.)
                    let near = u8::from(bytes > 1);
                    assert!(
                        far <= Some(near),
                        "{precision}, {kind}, mode {mode}, keeping {keep}: {far:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_layer_alone_is_not_shown_as_it_is_where_there_is_more_to_it() {
    let own = [100, 150, 200, 255];
    let masked = Layer {
        properties: vec![(7, long(28)), (35, long(1)), (11, long(1))],
        mask: Some(vec![0, 51, 255, 0]),
        ..flat(own)
    };
    let faint =
        Layer { properties: vec![(7, long(28)), (35, long(1)), (6, long(51))], ..flat(own) };
    for (name, layer, wanted) in [("masked", masked, [0, 51, 255, 0]), ("faint", faint, [51; 4])] {
        let alpha: Vec<u8> = samples(&of(vec![layer])).chunks(4).map(|own| own[3]).collect();
        assert_eq!(alpha, wanted, "{name}");
    }
}

#[test]
fn a_layer_may_take_away_what_is_beside_it() {
    // Two bands of 64 rows. A layer of two by two in the first is over one that fills both.
    let under = Layer {
        properties: vec![(7, long(28)), (35, long(1))],
        ..layer((4, 128), 1, [9, 9, 9, 255].repeat(4 * 128))
    };
    for (keep, left) in [(1, 4 * 128), (2, 4 * 128), (3, 4), (4, 4)] {
        let over = Layer {
            properties: vec![(7, long(28)), (35, long(keep))],
            ..flat([200, 200, 200, 255])
        };
        let file = File { size: (4, 128), layers: vec![over, under.clone()], ..PLAIN };
        let found = samples(&file);
        assert_eq!(found.chunks(4).filter(|own| own[3] > 0).count(), left, "keeping {keep}");
    }
}

#[test]
fn each_kind_of_layer_is_paid_for() {
    // Two layers as large as the picture: what another mode costs more than the plain one, for each pixel of the upper.
    let size = (100, 70);
    let pixels = 100 * 70;
    let of = |precision: u32, said: [(u32, u32); 2]| {
        let bytes = if precision == 150 { 1 } else { 2 };
        let layers = said.map(|(mode, space)| Layer {
            // (Always as many, as what a file says is paid for too. A space of 0 is that of the mode.)
            properties: vec![(7, long(mode)), (35, long(2)), (36, long(space))],
            ..layer(size, 1, noise(100 * 70 * 4 * bytes, 5))
        });
        let file = File { version: 12, precision, size, layers: layers.to_vec(), ..PLAIN };
        let mut work = 0;
        decode_metered(&file.bytes(), Limits::default(), &mut work).unwrap();
        work
    };
    let normal = (28, 0);
    let plain = of(150, [normal, normal]);
    for (upper, more) in [
        // In light, in colours as they are stored, in Lab; an old one; and put together as they are stored.
        ((30, 0), 4),
        ((31, 0), 28),
        ((24, 0), 20),
        ((3, 0), 28),
        ((30, 3), 20),
        ((28, 2), 28),
    ] {
        assert_eq!(of(150, [upper, normal]), plain + more * pixels, "{upper:?}");
        // The lowest is as it is, whatever its mode; only the plain one may be put together otherwise.
        let lowest = if upper.0 == 28 { more } else { 0 };
        assert_eq!(of(150, [normal, upper]), plain + lowest * pixels, "{upper:?}");
    }
    // Noise: what begins it, and of each layer the 70 rows of it and each pixel; the layer is made in a place of its own, and put
    // together as it is stored, as with (28, 2).
    let (begun, noise) = (1 << 14, 70 * 2048 + (4 + 1 + 28) * pixels);
    let some = (1, 0);
    assert_eq!(of(150, [some, normal]), plain + begun + noise);
    assert_eq!(of(150, [some, some]), plain + begun + 2 * noise);
    // Samples of 16 bits, stored as sRGB has them, are brought to light, those of both layers; those that are light are not.
    let (seen, light) = (of(250, [normal, normal]), of(200, [normal, normal]));
    assert_eq!(seen, light + 2 * 24 * pixels);
}
