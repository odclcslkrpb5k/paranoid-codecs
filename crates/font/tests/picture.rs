//! Letters in colours: pictures found in every way there is to list them, and drawings written from
//! paints, held to the numbers the paints have.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::string_slice,
    clippy::disallowed_methods,
    clippy::panic,
    reason = "a test: small tables made here, where a failure is a test failure"
)]

mod made;

use made::{with, words};
use paranoid_font::{Error, Face, Fuel, Picture};

const OWN: [u8; 4] = [9, 8, 7, 255];

/// The first bytes of a PNG of these sides, and one more to know it by.
fn png(width: u32, height: u32, mark: u8) -> Vec<u8> {
    let sides = [width, height].map(u32::to_be_bytes).concat();
    [b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".as_slice(), &sides, &[8, 6, 0, 0, 0, mark]].concat()
}

/// A picture's last byte and where it stands.
fn image(font: &[u8], glyph: u16) -> Option<(u8, [f64; 4])> {
    match Face::parse(font, 0).unwrap().picture(glyph, OWN, &mut Fuel::new(4000)).unwrap()? {
        Picture::Image { data, frame } => Some((data[data.len() - 1], frame)),
        Picture::Document { .. } | Picture::Drawing { .. } => None,
    }
}

fn longs(all: &[usize]) -> Vec<u8> {
    all.iter().flat_map(|&v| (v as u32).to_be_bytes()).collect()
}

/// `sbix` of these sizes, each with the pictures of glyphs from 0 on.
fn sbix(strikes: &[(u16, Vec<Vec<u8>>)]) -> Vec<u8> {
    let mut offsets = Vec::new();
    let mut body = Vec::new();
    for (size, glyphs) in strikes {
        offsets.push(8 + 4 * strikes.len() + body.len());
        body.extend(words(&[*size, 72]));
        let mut at = 4 + 4 * (glyphs.len() + 1);
        let mut places = vec![at];
        for glyph in glyphs {
            at += glyph.len();
            places.push(at);
        }
        body.extend(longs(&places));
        body.extend(glyphs.concat());
    }
    [words(&[1, 1]), longs(&[strikes.len()]), longs(&offsets), body].concat()
}

#[test]
fn a_picture_is_the_largest_there_is_and_stands_where_it_says() {
    let one = |x: i16, y: i16, kind: &[u8; 4], data: Vec<u8>| {
        [&x.to_be_bytes()[..], &y.to_be_bytes(), kind, &data].concat()
    };
    let small = vec![vec![], one(0, 0, b"png ", png(10, 10, 1)), one(0, 0, b"png ", png(9, 9, 2))];
    let large = vec![vec![], one(-3, 5, b"png ", png(40, 20, 3)), one(0, 0, b"dupe", vec![0, 1])];
    let none = vec![vec![], one(1, 1, b"png ", png(5, 5, 4)), one(0, 0, b"dupe", vec![0, 2])];
    // The font's em is 1000 units: 25 to a pixel of the size 40.
    let frame = [-75.0, 125.0, 925.0, 625.0];
    for strikes in [
        vec![(10, small.clone()), (40, large.clone())],
        vec![(40, large.clone()), (10, small.clone())],
        vec![(0, small.clone()), (40, large.clone()), (40, small)],
    ] {
        let font = with(&[(b"sbix", sbix(&strikes))]);
        assert_eq!(image(&font, 1), Some((3, frame)));
        // One that is as another is; and one that is as itself is none.
        assert_eq!(image(&font, 2), Some((3, frame)));
        assert_eq!(image(&font, 0), None);
    }
    assert_eq!(image(&with(&[(b"sbix", sbix(&[(40, none)]))]), 2), None);
}

/// `CBLC` and `CBDT` of sizes, each with one part of a list: the first glyph and the last, the part from
/// its kind on, and where its pictures begin.
fn bitmaps(sizes: &[(u8, (u16, u16), Vec<u8>)], data: &[u8]) -> Vec<u8> {
    let mut index = [words(&[3, 0]), longs(&[sizes.len()])].concat();
    let mut lists = Vec::new();
    for (high, (first, last), part) in sizes {
        // (Another part goes before it, of glyphs that are not asked for.)
        let list =
            [words(&[60, 61]), longs(&[16]), words(&[*first, *last]), longs(&[16]), part.clone()];
        let at = 8 + 48 * sizes.len() + lists.len();
        let list = if *first > 0 {
            let mut list = list;
            list.swap(0, 2);
            list.swap(1, 3);
            list
        } else {
            list
        }
        .concat();
        index.extend(longs(&[at, list.len(), 2, 0]));
        index.extend([0; 24]);
        index.extend(words(&[0, 63]));
        index.extend([*high, *high, 32, 1]);
        lists.extend(list);
    }
    index.extend(lists);
    with(&[(b"CBLC", index), (b"CBDT", data.to_vec())])
}

#[test]
fn pictures_are_found_in_every_kind_of_list() {
    // Glyphs 5, 6 and 7, or some of them; pictures 20 high, 10 wide, 2 to the right, 16 up.
    let metrics = [20u8, 10, 2, 16, 12];
    let long_metrics = [20u8, 10, 2, 16, 12, 0, 0, 0];
    let framed = |before: &[u8], mark: u8| {
        let data = png(10, 20, mark);
        [before, &longs(&[data.len()]), &data].concat()
    };
    let each = framed(&metrics, 0).len();
    let data = |before: &[u8]| {
        [vec![0xEE; 4], framed(before, 1), framed(before, 2), framed(before, 3)].concat()
    };
    // The em is 1000, 50 to a pixel of the size 20.
    let frame = [100.0, -200.0, 600.0, 800.0];
    let head = |kind: u16, form: u16| [words(&[kind, form]), longs(&[4])].concat();
    let seen = |font: &[u8]| [4, 5, 6, 7, 8].map(|glyph| image(font, glyph));
    let marks = |marks: [u8; 5]| marks.map(|mark| (mark > 0).then_some((mark, frame)));
    // 1: an offset for each, of four bytes; 3: of two.
    let four = [head(1, 17), longs(&[0, each, 2 * each, 3 * each])].concat();
    assert_eq!(
        seen(&bitmaps(&[(20, (5, 7), four.clone())], &data(&metrics))),
        marks([0, 1, 2, 3, 0])
    );
    let two = words(&[0, each as u16, 2 * each as u16, 3 * each as u16]);
    let two = [head(3, 17), two].concat();
    assert_eq!(seen(&bitmaps(&[(20, (5, 7), two)], &data(&metrics))), marks([0, 1, 2, 3, 0]));
    // With metrics of eight bytes.
    let more = each + 3;
    let eight = [head(1, 18), longs(&[0, more, 2 * more, 3 * more])].concat();
    let font = bitmaps(&[(20, (5, 7), eight)], &data(&long_metrics));
    assert_eq!(seen(&font), marks([0, 1, 2, 3, 0]));
    // 2: all as long as each other, with one set of metrics.
    let bare = each - 5;
    let alike = [head(2, 19), longs(&[bare]), long_metrics.to_vec()].concat();
    assert_eq!(seen(&bitmaps(&[(20, (5, 7), alike)], &data(&[]))), marks([0, 1, 2, 3, 0]));
    // 4: some glyphs, each with an offset; 5: some, all as long.
    let some = words(&[5, 0, 7, each as u16, 9, 2 * each as u16]);
    let some = [head(4, 17), longs(&[2]), some].concat();
    assert_eq!(seen(&bitmaps(&[(20, (5, 7), some)], &data(&metrics))), marks([0, 1, 0, 2, 0]));
    let some = [head(5, 19), longs(&[bare]), long_metrics.to_vec(), longs(&[2]), words(&[5, 7])];
    let font = bitmaps(&[(20, (5, 7), some.concat())], &data(&[]));
    assert_eq!(seen(&font), marks([0, 1, 0, 2, 0]));
    // Of several sizes the largest that has it; none without a size.
    let last = [head(1, 17), longs(&[2 * each; 4])].concat();
    let sizes = [(10, (5, 7), last.clone()), (20, (5, 6), four.clone()), (0, (5, 7), last.clone())];
    let half = frame.map(|v| v * 2.0);
    let expected = [None, Some((1, frame)), Some((2, frame)), Some((3, half)), None];
    assert_eq!(seen(&bitmaps(&sizes, &data(&metrics))), expected);
    // Kinds there are not, and lists cut short, are no pictures and no harm.
    for (kind, form) in [(0, 17), (6, 17), (1, 1), (1, 20), (1, 19)] {
        let part = [head(kind, form), longs(&[0, each, 2 * each, 3 * each])].concat();
        assert_eq!(image(&bitmaps(&[(20, (5, 7), part)], &data(&metrics)), 5), None);
    }
    let whole = data(&metrics);
    for len in 0..whole.len() {
        image(&bitmaps(&[(20, (5, 7), four.clone())], &whole[..len]), 6);
    }
}

// Paints.

/// A paint: its bytes, and where in them three bytes say where another begins.
struct Paint(Vec<u8>, Vec<(usize, Paint)>);

impl Paint {
    fn bytes(&self) -> Vec<u8> {
        let mut out = self.0.clone();
        for (at, under) in &self.1 {
            let offset = (out.len() as u32).to_be_bytes();
            out[*at..at + 3].copy_from_slice(&offset[1..]);
            out.extend(under.bytes());
        }
        out
    }
}

/// `kind`, an offset to `under`, and these numbers.
fn around(kind: u8, numbers: &[i16], under: Paint) -> Paint {
    let numbers = numbers.iter().flat_map(|v| v.to_be_bytes());
    Paint([kind, 0, 0, 0].into_iter().chain(numbers).collect(), vec![(1, under)])
}

fn solid(entry: u16, alpha: f64) -> Paint {
    let alpha = (alpha * 16384.0) as u16;
    Paint([&[2][..], &words(&[entry, alpha])].concat(), Vec::new())
}

/// A letter of the font, through which `under` is seen.
fn through(under: Paint) -> Paint {
    around(10, &[3], under)
}

/// What glyph 1 is written as when this is its paint.
fn written(paint: &Paint) -> (String, bool) {
    let paint = paint.bytes();
    let list = [longs(&[1]), words(&[1]), longs(&[10]), paint].concat();
    let colr = [words(&[1, 0, 0, 0, 0, 0, 0]), longs(&[34, 0, 0, 0, 0]), list].concat();
    let colours = [[1, 2, 3, 255], [10, 20, 30, 128], [100, 110, 120, 255]].concat();
    let cpal = [words(&[0, 3, 1, 3, 0, 14, 0]), colours].concat();
    let font = with(&[(b"COLR", colr), (b"CPAL", cpal)]);
    let face = Face::parse(&font, 0).unwrap();
    match face.picture(1, OWN, &mut Fuel::new(1 << 16)).unwrap() {
        Some(Picture::Drawing { text, complete, .. }) => (text, complete),
        _ => panic!("no drawing"),
    }
}

/// The numbers of an attribute, the first of its name after `from`.
fn numbers(text: &str, name: &str) -> Vec<f64> {
    let at = text.find(&format!("{name}='")).unwrap_or_else(|| panic!("{name}: {text}"));
    let value = &text[at + name.len() + 2..];
    let value = &value[..value.find('\'').unwrap()];
    let parts = value.trim_start_matches("matrix(").trim_end_matches(')').split(' ');
    parts.map(|v| v.parse().unwrap()).collect()
}

fn near(ours: &[f64], expected: &[f64], what: &str) {
    let good = ours.len() == expected.len()
        && ours.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-3 * (1.0 + b.abs()));
    assert!(good, "{what}: {ours:?}, not {expected:?}");
}

#[test]
fn every_kind_of_move_is_the_transform_it_names() {
    let half = 8192i16;
    let slant = 0.125 * std::f64::consts::PI;
    let (sin, cos) = (std::f64::consts::FRAC_PI_4).sin_cos();
    let tan = slant.tan();
    let quarter = 4096i16;
    // (x' = a x + c y + e, y' = b x + d y + f, as SVG has it.)
    for (kind, given, expected) in [
        (14, vec![30, -40], [1.0, 0.0, 0.0, 1.0, 30.0, -40.0]),
        (16, vec![half, quarter], [0.5, 0.0, 0.0, 0.25, 0.0, 0.0]),
        (18, vec![half, quarter, 100, 200], [0.5, 0.0, 0.0, 0.25, 50.0, 150.0]),
        (20, vec![quarter], [0.25, 0.0, 0.0, 0.25, 0.0, 0.0]),
        (22, vec![quarter, 100, 200], [0.25, 0.0, 0.0, 0.25, 75.0, 150.0]),
        (24, vec![quarter], [cos, sin, -sin, cos, 0.0, 0.0]),
        (
            26,
            vec![quarter, 100, 200],
            [
                cos,
                sin,
                -sin,
                cos,
                100.0 - 100.0 * cos + 200.0 * sin,
                200.0 - 100.0 * sin - 200.0 * cos,
            ],
        ),
        (28, vec![2048, 0], [1.0, 0.0, -tan, 1.0, 0.0, 0.0]),
        (28, vec![0, 2048], [1.0, tan, 0.0, 1.0, 0.0, 0.0]),
        (30, vec![2048, 0, 100, 200], [1.0, 0.0, -tan, 1.0, 200.0 * tan, 0.0]),
    ] {
        // Each with variation too, whose number comes after.
        for kind in [kind, kind + 1] {
            let (text, whole) = written(&around(kind, &given, through(solid(0, 1.0))));
            assert!(whole);
            // Letters go up and drawings down.
            let mut expected = expected;
            for down in [1, 3, 5] {
                expected[down] *= -1.0;
            }
            near(&numbers(&text, " transform"), &expected, &format!("{kind}"));
        }
    }
    // A matrix, and one move within another: the inner first.
    let matrix = [2.0, 0.5, -0.25, 3.0, 40.0, 50.0].map(|v| ((v * 65536.0) as i32).to_be_bytes());
    let mut paint = around(12, &[0, 0], through(solid(0, 1.0)));
    paint.0.truncate(7);
    paint.1.push((4, Paint(matrix.concat(), Vec::new())));
    let (text, _) = written(&paint);
    near(&numbers(&text, " transform"), &[2.0, -0.5, -0.25, -3.0, 40.0, -50.0], "a matrix");
    let both = around(16, &[half, quarter], around(14, &[100, 200], through(solid(0, 1.0))));
    let (text, _) = written(&both);
    near(&numbers(&text, " transform"), &[0.5, 0.0, 0.0, -0.25, 50.0, -50.0], "one in the other");
}

/// Stops at places from 0 to 1, of entries of the palette.
fn stops(extend: u8, stops: &[(f64, u16, f64)]) -> Paint {
    let of = |v: f64| (v * 16384.0) as i16 as u16;
    let all = stops.iter().flat_map(|&(at, entry, alpha)| words(&[of(at), entry, of(alpha)]));
    let count = (stops.len() as u16).to_be_bytes();
    Paint([extend].into_iter().chain(count).chain(all).collect(), Vec::new())
}

#[test]
fn colours_and_gradients_have_the_paints_numbers() {
    let (text, _) = written(&through(solid(1, 0.5)));
    assert!(text.contains("fill='rgb(30,20,10)'"), "{text}");
    near(&numbers(&text, "fill-opacity"), &[128.0 / 255.0 * 0.5], "opacity");
    // The letters' own colour; and what no palette has is that too.
    for entry in [0xFFFF, 3, 100] {
        assert!(written(&through(solid(entry, 1.0))).0.contains("fill='rgb(9,8,7)'"));
    }

    // Along a line: the third point says which way the colours lie; here at right angles.
    let line = |points: &[i16], of: Paint| written(&through(around(4, points, of))).0;
    let two = || stops(0, &[(0.0, 0, 1.0), (1.0, 2, 0.5)]);
    let ends =
        |text: &str| ["x1", "y1", "x2", "y2"].map(|name| numbers(text, &format!(" {name}"))[0]);
    let text = line(&[100, 200, 500, 200, 100, 900], two());
    near(&ends(&text), &[100.0, 200.0, 500.0, 200.0], "a line");
    assert!(text.contains("spreadMethod='pad'") && text.contains("fill='url(#g1)'"));
    assert!(text.contains("<stop offset='0' stop-color='rgb(3,2,1)' stop-opacity='1'/>"), "{text}");
    assert!(text.contains("<stop offset='1' stop-color='rgb(120,110,100)' stop-opacity='0.5'/>"));
    near(&numbers(&text, "gradientTransform"), &[1.0, 0.0, 0.0, 1.0, 0.0, 0.0], "its space");
    // At a slant, only what is at right angles to the third point's way counts.
    let text = line(&[100, 200, 500, 600, 100, 900], two());
    near(&ends(&text), &[100.0, 200.0, 500.0, 200.0], "a slanted line");
    let text = line(&[0, 0, 100, 0, 100, 100], two());
    near(&ends(&text), &[0.0, 0.0, 50.0, -50.0], "a third point at a slant");
    // Stops in any order and place: the line is from the first of them to the last.
    let odd = stops(1, &[(0.75, 2, 1.0), (0.25, 0, 1.0), (0.5, 1, 1.0)]);
    let text = line(&[100, 200, 500, 200, 100, 900], odd);
    near(&ends(&text), &[200.0, 200.0, 400.0, 200.0], "stops within");
    assert!(text.contains("spreadMethod='repeat'"));
    let places: Vec<&str> = text.split("<stop offset='").skip(1).collect();
    let seen = places.iter().map(|stop| &stop[..stop.find('/').unwrap()]).collect::<Vec<_>>();
    assert_eq!(seen.len(), 3);
    for (stop, (at, colour)) in seen.iter().zip([("0'", "(3,"), ("0.5'", "(30,"), ("1'", "(120,")])
    {
        assert!(stop.starts_with(at) && stop.contains(&format!("rgb{colour}")), "{stop}");
    }
    // All in one place, in the order they come.
    let one = stops(2, &[(0.5, 2, 1.0), (0.5, 0, 1.0)]);
    let text = line(&[100, 200, 500, 200, 100, 900], one);
    near(&ends(&text), &[300.0, 200.0, 700.0, 200.0], "stops in one place");
    assert!(text.contains("spreadMethod='reflect'"));
    assert!(text.find("rgb(120,").unwrap() < text.find("rgb(3,").unwrap());
    // Nothing to go along, or no stops: nothing is painted.
    assert!(!line(&[100, 200, 500, 200, 100, 200], two()).contains("<path"));
    assert!(!line(&[100, 200, 500, 200, 100, 900], stops(0, &[])).contains("<path"));

    // From one circle to another.
    let within = stops(0, &[(0.25, 0, 1.0), (0.5, 2, 1.0)]);
    let circles = around(6, &[100, 200, 40, 500, 600, 240], within);
    let (text, whole) = written(&through(circles));
    assert!(whole && text.contains("</radialGradient>"));
    for (name, expected) in [
        (" fx", 200.0),
        (" fy", 300.0),
        (" fr", 90.0),
        (" cx", 300.0),
        (" cy", 400.0),
        (" r", 140.0),
    ] {
        near(&numbers(&text, name), &[expected], name);
    }
    // In the shape's own space, when the paint is moved and the shape is not.
    let moved = around(18, &[8192, 8192, 100, 200], around(4, &[0, 0, 9, 0, 0, 9], two()));
    let (text, _) = written(&through(moved));
    let own = numbers(&text, "gradientTransform");
    near(&own, &[0.5, 0.0, 0.0, 0.5, 50.0, 100.0], "a paint moved within");
    let outside = around(
        16,
        &[8192, 4096],
        through(around(14, &[30, 40], around(4, &[0, 0, 9, 0, 0, 9], two()))),
    );
    near(
        &numbers(&written(&outside).0, "gradientTransform"),
        &[1.0, 0.0, 0.0, 1.0, 30.0, 40.0],
        "both moved",
    );
    // Round a point, from a quarter of a turn to three (angles are kept as so much of half a turn, less one):
    // from the first stop to the last of them.
    let within = stops(1, &[(0.25, 0, 1.0), (0.75, 2, 1.0)]);
    let (text, whole) = written(&through(around(8, &[100, 200, -8192, 8192], within)));
    assert!(whole && text.contains("</sweepGradient>") && text.contains("spreadMethod='repeat'"));
    assert_eq!(text.matches("<stop").count(), 2);
    for (name, expected) in [(" cx", 100.0), (" cy", 200.0), (" x1", 0.375), (" x2", 0.625)] {
        near(&numbers(&text, name), &[expected], name);
    }
}

#[test]
fn a_drawing_is_as_large_as_its_shapes_and_no_longer_than_it_may_be() {
    let drawing = |paint: &Paint| {
        let (text, _) = written(paint);
        numbers(&text, "viewBox")
    };
    let plain = drawing(&through(solid(0, 1.0)));
    let moved = drawing(&around(14, &[100, 50], through(solid(0, 1.0))));
    near(&moved, &[plain[0] + 100.0, plain[1] - 50.0, plain[2], plain[3]], "moved");
    let larger = drawing(&around(16, &[16384, 8192], through(solid(0, 1.0))));
    near(&larger, &[plain[0], plain[1] / 2.0, plain[2], plain[3] / 2.0], "half as high");
    assert!(plain[2] > 100.0 && plain[3] > 100.0, "{plain:?}");
    // A list of documents: each for some glyphs.
    let list = words(&[3, 1, 4, 0, 38, 0, 3, 6, 6, 0, 41, 0, 2, 8, 9, 0, 43, 0, 9]);
    let svg = [words(&[0, 0, 10, 0, 0]), list, b"abcde".to_vec()].concat();
    let font = with(&[(b"SVG ", svg)]);
    let face = Face::parse(&font, 0).unwrap();
    let of = |glyph| match face.picture(glyph, OWN, &mut Fuel::new(100)) {
        Ok(Some(Picture::Document { data, glyph: own })) => {
            assert_eq!(own, glyph);
            Some(data.to_vec())
        }
        other => {
            assert_ne!(other, Err(Error::Exhausted));
            None
        }
    };
    let found = [0, 1, 4, 5, 6, 7, 8].map(of);
    let (one, two) = (Some(b"abc".to_vec()), Some(b"de".to_vec()));
    assert_eq!(found, [None, one.clone(), one, None, two, None, None]);
}

#[test]
fn a_shape_that_is_damaged_leaves_the_others() {
    // Two put together, one through a glyph that is not there.
    let one = |glyph: i16, entry: u16| around(10, &[glyph], solid(entry, 1.0)).bytes();
    let (source, under) = (one(40, 0), one(3, 1));
    let second = 8 + source.len() as u8;
    let both = [&[32, 0, 0, 8, 3, 0, 0, second][..], &source, &under].concat();
    let (text, whole) = written(&Paint(both, Vec::new()));
    assert!(!whole && text.contains("rgb(30,20,10)") && text.contains("<path d='M"), "{text}");
}
