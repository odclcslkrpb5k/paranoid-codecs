//! Filters against the same effects worked out here the slow and obvious way, on the picture without
//! the filter; and files made to do harm with them.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a test: small pictures compared, where a failure is a test failure"
)]

use paranoid_svg::{Error, Image, Limits, NoFonts, Size, render};

const SIDE: usize = 40;

/// Pixels with colours multiplied by alpha, from 0 to 255; nothing outside.
type Pixels = Vec<[f64; 4]>;

fn at(pixels: &Pixels, x: i64, y: i64) -> [f64; 4] {
    let inside = |v: i64| (0..SIDE as i64).contains(&v);
    if inside(x) && inside(y) { pixels[y as usize * SIDE + x as usize] } else { [0.0; 4] }
}

fn try_draw(inside: &str, limits: Limits, work: &mut u64) -> Result<Image, Error> {
    let file = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='{SIDE}' height='{SIDE}'>{inside}</svg>"
    );
    let size = Size::new(SIDE as u32, SIDE as u32).unwrap();
    render(file.as_bytes(), size, &NoFonts, limits, work)
}

fn draw(inside: &str) -> Pixels {
    let image = try_draw(inside, Limits::default(), &mut 0).unwrap();
    assert!(image.complete, "{inside}");
    let pixels = image.raster.samples().chunks(4);
    pixels
        .map(|p| {
            let a = f64::from(p[3]);
            let of = |v: u8| f64::from(v) * a / 255.0;
            [of(p[0]), of(p[1]), of(p[2]), a]
        })
        .collect()
}

/// Shapes of several colours, some of them half clear, one past the edge.
const SHAPES: &str = "<rect x='6' y='8' width='9' height='14' fill='#c86432'/>\
    <rect x='12' y='4' width='16' height='9' fill='#3264c8' fill-opacity='.5'/>\
    <circle cx='26' cy='26' r='7.5' fill='#fff'/><rect x='17' y='30' width='1' height='1'/>\
    <rect x='35' y='34' width='15' height='3' fill='#0f0'/>";

/// The shapes through these primitives, over all of the picture and in the colours as written.
fn filtered(primitives: &str) -> Pixels {
    draw(&format!(
        "<filter id='f' filterUnits='userSpaceOnUse' x='0' y='0' width='40' height='40' \
         color-interpolation-filters='sRGB'>{primitives}</filter><g filter='url(#f)'>{SHAPES}</g>"
    ))
}

fn alike(ours: &Pixels, expected: impl Fn(i64, i64) -> [f64; 4], within: f64, what: &str) {
    for y in 0..SIDE as i64 {
        for x in 0..SIDE as i64 {
            let (ours, theirs) = (at(ours, x, y), expected(x, y));
            let good = ours.iter().zip(theirs).all(|(a, b)| (a - b).abs() <= within);
            assert!(good, "{what} at {x}, {y}: {ours:?}, not {theirs:?}");
        }
    }
}

fn sum(values: impl Iterator<Item = ([f64; 4], f64)>) -> [f64; 4] {
    values.fold([0.0; 4], |sum, (v, by)| [0, 1, 2, 3].map(|i| sum[i] + v[i] * by))
}

#[test]
fn a_blur_is_the_average_it_should_be() {
    let source = draw(SHAPES);
    for deviation in [0.4, 1.0, 1.9, 2.0, 2.4, 3.0, 5.0, 11.0] {
        // Along a line, one step after the other; what goes past the ends is gone.
        let line = |mut line: Vec<[f64; 4]>| -> Vec<[f64; 4]> {
            let len = SIDE as i64;
            if deviation < 2.0 {
                let share =
                    |away: i64| (-(away * away) as f64 / (2.0 * deviation * deviation)).exp();
                let all: f64 = (-6..=6).map(share).sum();
                let of = |v: i64| {
                    let near = (v - 6..=v + 6).filter(|i| (0..len).contains(i));
                    sum(near.map(|i| (line[i as usize], share(i - v) / all)))
                };
                return (0..len).map(of).collect();
            }
            // Three boxes, as Filter Effects 1, 9.14 has them.
            let d = (deviation * 3.0 * (2.0 * std::f64::consts::PI).sqrt() / 4.0 + 0.5) as i64;
            let boxes = if d % 2 == 1 {
                [(d / 2, d / 2); 3]
            } else {
                [(d / 2, d / 2 - 1), (d / 2 - 1, d / 2), (d / 2, d / 2)]
            };
            for (back, on) in boxes {
                let of = |v: i64| {
                    let near = (v - back..=v + on).filter(|i| (0..len).contains(i));
                    sum(near.map(|i| (line[i as usize], 1.0 / (back + on + 1) as f64)))
                };
                line = (0..len).map(of).collect();
            }
            line
        };
        let across: Pixels = source.chunks(SIDE).flat_map(|row| line(row.to_vec())).collect();
        let columns: Vec<Vec<[f64; 4]>> = (0..SIDE)
            .map(|x| line(across.iter().skip(x).step_by(SIDE).copied().collect()))
            .collect();
        let blurred = filtered(&format!("<feGaussianBlur stdDeviation='{deviation}'/>"));
        alike(&blurred, |x, y| columns[x as usize][y as usize], 1.6, "both ways");
        let once = filtered(&format!("<feGaussianBlur stdDeviation='{deviation} 0'/>"));
        alike(&once, |x, y| at(&across, x, y), 1.6, "across");
    }
}

#[test]
fn the_least_and_the_greatest_around_are_found() {
    let source = draw(SHAPES);
    for (rx, ry) in [(1, 1), (2, 1), (1, 4), (3, 3), (7, 2), (13, 19), (20, 1), (39, 39), (200, 1)]
    {
        for (operator, greatest) in [("erode", false), ("dilate", true)] {
            let ours =
                filtered(&format!("<feMorphology operator='{operator}' radius='{rx} {ry}'/>"));
            let expected = |x: i64, y: i64| {
                let around = (y - ry..=y + ry).flat_map(|y| (x - rx..=x + rx).map(move |x| (x, y)));
                let all = around.map(|(x, y)| at(&source, x, y));
                all.reduce(|a, b| {
                    [0, 1, 2, 3].map(|i| if greatest { a[i].max(b[i]) } else { a[i].min(b[i]) })
                })
                .unwrap()
            };
            alike(&ours, expected, 1.0, &format!("{operator} {rx} {ry}"));
        }
    }
}

#[test]
fn a_matrix_is_laid_on_turned_about() {
    let source = draw(SHAPES);
    let held = |v: i64| v.clamp(0, SIDE as i64 - 1);
    let round = |v: i64| v.rem_euclid(SIDE as i64);
    let edges: [(&str, &dyn Fn(i64) -> i64); 3] =
        [("none", &|v| v), ("duplicate", &held), ("wrap", &round)];
    let matrix = [1.0, 2.0, 0.0, -1.0, 3.0, 1.0];
    for (mode, edge) in edges {
        for (tx, ty) in [(0, 0), (1, 1), (2, 0)] {
            let ours = filtered(&format!(
                "<feConvolveMatrix order='3 2' kernelMatrix='1 2 0 -1 3 1' targetX='{tx}' targetY='{ty}' \
                 divisor='8' bias='.1' edgeMode='{mode}'/>"
            ));
            let expected = |x: i64, y: i64| {
                let cells = (0..2i64).flat_map(|i| (0..3i64).map(move |j| (i, j)));
                let all = sum(cells.map(|(i, j)| {
                    let pixel = at(&source, edge(x - tx + j), edge(y - ty + i));
                    (pixel, matrix[((1 - i) * 3 + 2 - j) as usize])
                }));
                let v = all.map(|v| (v / 8.0 + 25.5).clamp(0.0, 255.0));
                [v[0].min(v[3]), v[1].min(v[3]), v[2].min(v[3]), v[3]]
            };
            alike(&ours, expected, 1.5, &format!("{mode} {tx} {ty}"));
        }
    }
    // One that is wrong changes nothing.
    for wrong in
        ["order='0'", "order='2.5'", "order='4'", "targetX='3'", "targetY='-1'", "order='-3'"]
    {
        let ours =
            filtered(&format!("<feConvolveMatrix kernelMatrix='1 1 1 1 1 1 1 1 1' {wrong}/>"));
        alike(&ours, |x, y| at(&source, x, y), 1.0, wrong);
    }
}

#[test]
fn things_are_moved_and_repeated() {
    let source = draw(SHAPES);
    for (dx, dy) in [(0, 0), (3, 5), (-4, 2), (6, -7), (-39, 0), (0, 40), (100, 100), (-41, -3)] {
        let ours = filtered(&format!("<feOffset dx='{dx}' dy='{dy}'/>"));
        alike(&ours, |x, y| at(&source, x - dx, y - dy), 1.0, &format!("{dx} {dy}"));
    }
    let ours = filtered("<feOffset x='7' y='9' width='11' height='6'/><feTile/>");
    let expected =
        |x: i64, y: i64| at(&source, 7 + (x - 7).rem_euclid(11), 9 + (y - 9).rem_euclid(6));
    alike(&ours, expected, 1.0, "tiles");
    // A map of one colour moves everything alike: red 1 is half of the scale on, green 0 half back.
    let ours = filtered(
        "<feFlood flood-color='#f00' result='m'/>\
         <feDisplacementMap in='SourceGraphic' in2='m' scale='8' xChannelSelector='R' yChannelSelector='G'/>",
    );
    alike(&ours, |x, y| at(&source, x + 4, y - 4), 1.0, "displaced");
}

/// How much there is of each picture, by the alpha of both.
type Share = fn(f64, f64) -> (f64, f64);

#[test]
fn two_pictures_are_put_together_as_porter_and_duff_have_it() {
    let source = draw(SHAPES);
    let other = |x: i64, y: i64| {
        let inside = (10..30).contains(&x) && (10..30).contains(&y);
        if inside { [128.0, 0.0, 64.0, 128.0] } else { [0.0; 4] }
    };
    let k = [0.5, 0.25, 0.75, 0.1];
    let ways: [(&str, Share); 6] = [
        ("over", |a, _| (1.0, 1.0 - a)),
        ("in", |_, b| (b, 0.0)),
        ("out", |_, b| (1.0 - b, 0.0)),
        ("atop", |a, b| (b, 1.0 - a)),
        ("xor", |a, b| (1.0 - b, 1.0 - a)),
        ("lighter", |_, _| (1.0, 1.0)),
    ];
    let of = |operator: &str| {
        filtered(&format!(
            "<feFlood x='10' y='10' width='20' height='20' flood-color='#ff007f' flood-opacity='.502' \
             result='b'/><feComposite in='SourceGraphic' in2='b' {operator} x='0' y='0' width='40' height='40'/>"
        ))
    };
    for (operator, share) in ways {
        let expected = |x: i64, y: i64| {
            let (a, b) = (at(&source, x, y), other(x, y));
            let (of_a, of_b) = share(a[3] / 255.0, b[3] / 255.0);
            [0, 1, 2, 3].map(|i| (a[i] * of_a + b[i] * of_b).min(255.0))
        };
        alike(&of(&format!("operator='{operator}'")), expected, 2.5, operator);
    }
    let expected = |x: i64, y: i64| {
        let (a, b) = (at(&source, x, y), other(x, y));
        let one = |i: usize| {
            let v = k[0] * a[i] * b[i] / 255.0 + k[1] * a[i] + k[2] * b[i] + k[3] * 255.0;
            v.clamp(0.0, 255.0)
        };
        [one(0).min(one(3)), one(1).min(one(3)), one(2).min(one(3)), one(3)]
    };
    let ours = of("operator='arithmetic' k1='.5' k2='.25' k3='.75' k4='.1'");
    alike(&ours, expected, 2.0, "arithmetic");
}

#[test]
fn what_is_outside_the_picture_comes_into_it() {
    // A shape beyond the edge: its shadow and its blur are seen.
    let shifted = |x: i32| {
        draw(&format!(
            "<filter id='f' x='-1' y='-1' width='3' height='3' color-interpolation-filters='sRGB'>\
             <feGaussianBlur stdDeviation='4'/></filter>\
             <g transform='translate({x})'><rect x='10' y='10' width='12' height='12' filter='url(#f)'/></g>"
        ))
    };
    let (here, there) = (shifted(0), shifted(-24));
    assert!(at(&there, 0, 16)[3] > 5.0);
    alike(&there, |x, y| at(&here, x + 24, y), 0.0, "moved out");
    let shadow = draw(
        "<filter id='f' x='0' y='0' width='4' height='1' color-interpolation-filters='sRGB'>\
         <feOffset dx='30'/></filter><rect x='-20' y='5' width='10' height='10' filter='url(#f)'/>",
    );
    alike(
        &shadow,
        |x, y| {
            if (10..20).contains(&x) && (5..15).contains(&y) {
                [0.0, 0.0, 0.0, 255.0]
            } else {
                [0.0; 4]
            }
        },
        0.0,
        "moved in",
    );
}

#[test]
fn a_filter_goes_before_clip_mask_and_opacity() {
    let ours = draw(
        "<clipPath id='c'><rect width='20' height='40'/></clipPath>\
         <filter id='f' filterUnits='userSpaceOnUse' x='0' y='0' width='40' height='40'>\
         <feFlood flood-color='#fff'/></filter>\
         <rect width='5' height='5' filter='url(#f)' clip-path='url(#c)' opacity='.4'/>",
    );
    alike(&ours, |x, _| if x < 20 { [102.0; 4] } else { [0.0; 4] }, 1.0, "clipped after");
}

/// What a bomb comes to: it ends, having spent no more than it may, and says it is not whole.
fn bomb(inside: &str, max_work: u64) {
    let mut work = 0;
    let limits = Limits { max_work, ..Limits::default() };
    let image = try_draw(inside, limits, &mut work).unwrap();
    assert!(!image.complete && work <= max_work + (1 << 20), "{work}");
}

#[test]
fn size_is_not_paid_for_and_numbers_are() {
    let work = |primitive: &str| {
        let mut work = 0;
        let file = format!(
            "<filter id='f' x='-9' y='-9' width='99' height='99'>{primitive}</filter>\
             <rect width='30' height='30' filter='url(#f)'/>"
        );
        try_draw(&file, Limits::default(), &mut work).unwrap();
        work
    };
    // The frame is at most four pictures, whatever the radius.
    let small = work("<feGaussianBlur stdDeviation='6'/>");
    for huge in ["100", "1e6", "1e300"] {
        assert!(work(&format!("<feGaussianBlur stdDeviation='{huge}'/>")) < 6 * small, "{huge}");
        assert!(work(&format!("<feMorphology operator='dilate' radius='{huge}'/>")) < 6 * small);
        assert!(work(&format!("<feOffset dx='{huge}' dy='-{huge}'/>")) < 6 * small);
    }
    let cells = |n: usize| {
        let matrix = "1 ".repeat(n * n);
        work(&format!("<feConvolveMatrix order='{n}' kernelMatrix='{matrix}'/>"))
    };
    assert!(cells(30) > 20 * cells(3));
    let noise =
        |octaves: &str| work(&format!("<feTurbulence baseFrequency='.1' numOctaves='{octaves}'/>"));
    assert!(noise("10") > 5 * noise("1") && noise("1e9") < 2 * noise("10"));
}

#[test]
fn many_and_nested_filters_end_at_their_work() {
    let blurs = "<feGaussianBlur stdDeviation='9'/>".repeat(20_000);
    let of = |parts: &str| {
        format!("<filter id='f'>{parts}</filter><rect width='40' height='40' filter='url(#f)'/>")
    };
    bomb(&of(&blurs), 1 << 26);
    // Every step kept for the end: only so many at once.
    let sixty = |one: &dyn Fn(i32) -> String| (0..60).map(one).collect::<Vec<_>>().concat();
    let kept = sixty(&|i| format!("<feFlood result='r{i}'/>"));
    let nodes = sixty(&|i| format!("<feMergeNode in='r{i}'/>"));
    bomb(&of(&format!("{kept}<feMerge>{nodes}</feMerge>")), 1 << 32);
    // Pictures within pictures: each filter shows an element that has the next twice.
    let level = |i: u32| {
        format!(
            "<filter id='f{i}'><feImage href='#e{}'/></filter>\
             <g id='e{i}'><g filter='url(#f{i})'><rect width='40' height='40'/></g>\
             <g filter='url(#f{i})'><rect width='40' height='40'/></g></g>",
            i + 1
        )
    };
    let levels: String = (0..30).map(level).collect();
    bomb(
        &format!("<defs>{levels}<rect id='e30' width='9' height='9'/></defs><use href='#e0'/>"),
        1 << 26,
    );
    // Groups with filters within each other: as many as there are layers.
    let groups = "<g filter='blur(1px)'>".repeat(20);
    bomb(&format!("{groups}<rect width='40' height='40'/>{}", "</g>".repeat(20)), 1 << 32);
}

#[test]
fn filters_that_lead_back_to_themselves_are_passed_over_there() {
    let green = |inside: &str| {
        let ours = draw(inside);
        assert_eq!(at(&ours, 20, 20), [0.0, 128.0, 0.0, 255.0], "{inside}");
    };
    let region = "filterUnits='userSpaceOnUse' x='0' y='0' width='40' height='40'";
    green(&format!(
        "<filter id='a' {region}><feImage href='#r'/></filter>\
         <rect id='r' width='40' height='40' fill='green' filter='url(#a)'/>"
    ));
    green(&format!(
        "<filter id='a' {region}><feImage href='#q'/></filter><filter id='b' {region}><feImage href='#r'/></filter>\
         <defs><rect id='q' width='40' height='40' fill='green' filter='url(#b)'/></defs>\
         <rect id='r' width='40' height='40' fill='green' filter='url(#a)'/>"
    ));
    // And one that takes its parts from itself, by way of another.
    green(&format!(
        "<filter id='a' href='#b'/><filter id='b' {region} href='#a'><feFlood flood-color='green'/></filter>\
         <rect width='40' height='40' fill='red' filter='url(#a)'/>"
    ));
}

#[test]
fn a_matrix_whose_sums_are_no_number_does_no_harm() {
    // Infinite both ways, so that the sum is neither: found by the panic inventory, not by a crash.
    for alpha in ["true", "false"] {
        filtered(&format!(
            "<feConvolveMatrix order='2' kernelMatrix='1e308 1e308 -1e308 -1e308' divisor='1e-308' \
             preserveAlpha='{alpha}'/><feConvolveMatrix order='2' kernelMatrix='1e308 1e308 1e308 -1e308' \
             bias='-1e308' divisor='1e-300' preserveAlpha='{alpha}'/>"
        ));
    }
}

#[test]
fn strange_numbers_and_slants_do_no_harm() {
    let numbers = ["0", "-1", "1e308", "-1e308", "1e-308", "NaN", "", "1 2 3", "4%"];
    let parts = [
        "<feGaussianBlur stdDeviation='#'/>",
        "<feMorphology radius='#' operator='dilate'/>",
        "<feOffset dx='#' dy='#'/>",
        "<feTurbulence baseFrequency='#' seed='#' numOctaves='#' stitchTiles='stitch'/>",
        "<feDropShadow dx='#' stdDeviation='#'/>",
        "<feDisplacementMap in2='SourceGraphic' scale='#'/>",
        "<feConvolveMatrix order='#' kernelMatrix='# # # # # # # # #' divisor='#' bias='#'/>",
        "<feSpecularLighting surfaceScale='#' specularConstant='#' specularExponent='#'><feSpotLight x='#' y='#' \
         z='#' pointsAtX='#' specularExponent='#' limitingConeAngle='#'/></feSpecularLighting>",
        "<feDiffuseLighting diffuseConstant='#'><feDistantLight azimuth='#' elevation='#'/></feDiffuseLighting>",
        "<feColorMatrix type='saturate' values='#'/>",
        "<feComponentTransfer><feFuncR type='gamma' amplitude='#' exponent='#' offset='#'/>\
         <feFuncA type='table' tableValues='# #'/></feComponentTransfer>",
        "<feFlood x='#' width='#'/><feTile/>",
        "<feComposite operator='arithmetic' k1='#' k2='#' k3='#' k4='#'/>",
    ];
    let slants =
        ["", "scale(1e-9 1)", "skewX(89.99)", "rotate(30) scale(3 -.1)", "matrix(1e6 0 1e6 1 0 0)"];
    for part in parts {
        for number in numbers {
            for (i, slant) in slants.iter().enumerate() {
                let region =
                    ["", "x='#' y='#'", "width='#' height='#'"][i % 3].replace('#', number);
                let part = part.replace('#', number);
                let file = format!(
                    "<filter id='f' {region}>{part}</filter>\
                     <g transform='{slant}'><rect x='5' y='5' width='20' height='20' filter='url(#f)'/></g>"
                );
                let limits = Limits { max_work: 1 << 28, ..Limits::default() };
                try_draw(&file, limits, &mut 0).unwrap();
            }
        }
    }
}
