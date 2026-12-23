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
    // Alpha kept, the colours are those not multiplied by it.
    let ours = filtered(
        "<feConvolveMatrix order='3 2' kernelMatrix='1 2 0 -1 3 1' divisor='8' bias='.1' edgeMode='none' \
         preserveAlpha='true'/>",
    );
    let expected = |x: i64, y: i64| {
        let own = at(&source, x, y)[3];
        let cells = (0..2i64).flat_map(|i| (0..3i64).map(move |j| (i, j)));
        let all = sum(cells.map(|(i, j)| {
            let [r, g, b, a] = at(&source, x - 1 + j, y - 1 + i);
            let straight = |v: f64| if a > 0.0 { v / a } else { 0.0 };
            ([straight(r), straight(g), straight(b), 0.0], matrix[((1 - i) * 3 + 2 - j) as usize])
        }));
        let of = |v: f64| (v / 8.0 + 0.1).clamp(0.0, 1.0) * own;
        [of(all[0]), of(all[1]), of(all[2]), own]
    };
    alike(&ours, expected, 1.5, "alpha kept");
    // One that is wrong changes nothing.
    for wrong in ["order='0'", "order='2.5'", "order='4'", "order='-3'"] {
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
    // And the other two channels: blue a quarter on, alpha as opaque as it is.
    let ours = filtered(
        "<feFlood flood-color='#0000bf' result='m'/>\
         <feDisplacementMap in='SourceGraphic' in2='m' scale='8' xChannelSelector='B' yChannelSelector='A'/>",
    );
    alike(&ours, |x, y| at(&source, x + 2, y + 4), 1.0, "displaced by the others");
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

/// Four colours, one of them half clear, each in a quarter.
const COLOURS: [[f64; 4]; 4] = [
    [200.0, 100.0, 50.0, 1.0],
    [10.0, 180.0, 240.0, 1.0],
    [128.0, 128.0, 20.0, 1.0],
    [250.0, 5.0, 90.0, 0.5],
];

/// The quarters through a `filter`; and what `change` makes of colours from 0 to 1.
fn check_colours(filter: &str, change: &dyn Fn([f64; 3]) -> [f64; 3]) {
    let quarter = |(i, [r, g, b, a]): (usize, &[f64; 4])| {
        let (x, y) = (i % 2 * 20, i / 2 * 20);
        format!("<rect x='{x}' y='{y}' width='20' height='20' fill='rgba({r},{g},{b},{a})'/>")
    };
    let quarters: Vec<String> = COLOURS.iter().enumerate().map(quarter).collect();
    let (defs, value) = match filter.strip_prefix('<') {
        Some(rest) => (
            format!(
                "<filter id='f' filterUnits='userSpaceOnUse' x='0' y='0' width='40' height='40'><{rest}</filter>"
            ),
            "url(#f)",
        ),
        None => (String::new(), filter),
    };
    let ours = draw(&format!("{defs}<g style='filter: {value}'>{}</g>", quarters.concat()));
    for (i, [r, g, b, a]) in COLOURS.into_iter().enumerate() {
        let expected = change([r, g, b].map(|v| v / 255.0));
        let expected = expected.map(|v| v.clamp(0.0, 1.0) * 255.0 * a);
        let ours = at(&ours, i as i64 % 2 * 20 + 10, i as i64 / 2 * 20 + 10);
        for (ours, expected) in ours.iter().zip(expected) {
            assert!((ours - expected).abs() <= 1.6, "{filter}, {i}: {ours}, not {expected}");
        }
    }
}

fn mixed(rows: [[f64; 3]; 3]) -> impl Fn([f64; 3]) -> [f64; 3] {
    move |c| rows.map(|row| row[0] * c[0] + row[1] * c[1] + row[2] * c[2])
}

#[test]
fn colours_become_what_the_specification_says() {
    let grey = |v: f64| {
        mixed([
            [0.213 + 0.787 * v, 0.715 - 0.715 * v, 0.072 - 0.072 * v],
            [0.213 - 0.213 * v, 0.715 + 0.285 * v, 0.072 - 0.072 * v],
            [0.213 - 0.213 * v, 0.715 - 0.715 * v, 0.072 + 0.928 * v],
        ])
    };
    check_colours("saturate(1.7)", &grey(1.7));
    check_colours("saturate(30%)", &grey(0.3));
    check_colours("grayscale(.4)", &grey(0.6));
    let srgb = "color-interpolation-filters='sRGB'";
    check_colours(&format!("<feColorMatrix {srgb} type='saturate' values='.3'/>"), &grey(0.3));
    // More numbers than there may be, and it does nothing.
    for wrong in
        ["type='saturate' values='.3 .4'", "type='hueRotate' values='30 40'", "values='1 2'"]
    {
        check_colours(&format!("<feColorMatrix {srgb} {wrong}/>"), &|c| c);
    }
    for v in [0.4, 1.0] {
        let less = 1.0 - v;
        let sepia = mixed([
            [0.393 + 0.607 * less, 0.769 - 0.769 * less, 0.189 - 0.189 * less],
            [0.349 - 0.349 * less, 0.686 + 0.314 * less, 0.168 - 0.168 * less],
            [0.272 - 0.272 * less, 0.534 - 0.534 * less, 0.131 + 0.869 * less],
        ]);
        check_colours(&format!("sepia({v})"), &sepia);
    }
    for degrees in [20.0f64, 135.0, 300.0] {
        let (s, c) = degrees.to_radians().sin_cos();
        let turned = mixed([
            [
                0.213 + c * 0.787 - s * 0.213,
                0.715 - c * 0.715 - s * 0.715,
                0.072 - c * 0.072 + s * 0.928,
            ],
            [
                0.213 - c * 0.213 + s * 0.143,
                0.715 + c * 0.285 + s * 0.140,
                0.072 - c * 0.072 - s * 0.283,
            ],
            [
                0.213 - c * 0.213 - s * 0.787,
                0.715 - c * 0.715 + s * 0.715,
                0.072 + c * 0.928 + s * 0.072,
            ],
        ]);
        let (grad, rad, turn) = (degrees / 0.9, degrees.to_radians(), degrees / 360.0);
        for angle in [
            format!("{degrees}deg"),
            format!("{grad}grad"),
            format!("{rad}rad"),
            format!("{turn}turn"),
        ] {
            check_colours(&format!("hue-rotate({angle})"), &turned);
        }
    }
    check_colours("hue-rotate(0)", &|c| c);
    // (Without a unit it is no angle, and all of the value is as if it were not there.)
    check_colours("invert(1) hue-rotate(20)", &|c| c);
    check_colours("brightness(1.3)", &|c| c.map(|v| v * 1.3));
    check_colours("contrast(60%)", &|c| c.map(|v| (v - 0.5) * 0.6 + 0.5));
    check_colours("invert(.8)", &|c| c.map(|v| 0.8 - 0.6 * v));
    // In light's own amounts, unless it says otherwise.
    let light = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let back =
        |v: f64| if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    let functions = |own: &str| {
        let each = ["R", "G", "B"]
            .map(|c| format!("<feFunc{c} type='linear' slope='.7' intercept='.1'/>"));
        format!("<feComponentTransfer {own}>{}</feComponentTransfer>", each.concat())
    };
    check_colours(&functions(srgb), &|c| c.map(|v| 0.7 * v + 0.1));
    for own in ["", "color-interpolation-filters='linearRGB'", "color-interpolation-filters='auto'"]
    {
        check_colours(&functions(own), &|c| c.map(|v| back(0.7 * light(v) + 0.1)));
    }
}

/// How steep a surface is at a pixel, by the specification's nine tables: for each, a factor across and
/// its matrix, and the same down.
fn steepness(alpha: &dyn Fn(i64, i64) -> f64, x: i64, y: i64) -> (f64, f64) {
    let last = SIDE as i64 - 1;
    let across = |rows: &[(i64, f64)], (from, to, by): (i64, i64, f64)| -> f64 {
        rows.iter()
            .map(|(dy, w)| w * (alpha(x + to, y + dy) - alpha(x + from, y + dy)))
            .sum::<f64>()
            * by
    };
    let down = |columns: &[(i64, f64)], (from, to, by): (i64, i64, f64)| -> f64 {
        columns
            .iter()
            .map(|(dx, w)| w * (alpha(x + dx, y + to) - alpha(x + dx, y + from)))
            .sum::<f64>()
            * by
    };
    let sides = |v: i64| match v {
        0 => (vec![(0, 2.0), (1, 1.0)], 3.0, (0, 1), 1.0),
        v if v == last => (vec![(-1, 1.0), (0, 2.0)], 3.0, (-1, 0), 1.0),
        _ => (vec![(-1, 1.0), (0, 2.0), (1, 1.0)], 4.0, (-1, 1), 2.0),
    };
    let ((columns, wide, (left, right), long), (rows, high, (above, below), tall)) =
        (sides(x), sides(y));
    (
        across(&rows, (left, right, 2.0 / high / long)),
        down(&columns, (above, below, 2.0 / wide / tall)),
    )
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let long = v.iter().map(|v| v * v).sum::<f64>().sqrt();
    v.map(|v| v / long)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

#[test]
fn light_falls_as_the_specification_says() {
    let source = draw(SHAPES);
    let alpha = |x: i64, y: i64| at(&source, x, y)[3] / 255.0;
    let height = 3.0;
    let normal = |x: i64, y: i64| {
        let (dx, dy) = steepness(&alpha, x, y);
        unit([-height * dx, -height * dy, 1.0])
    };
    // From afar: 30 degrees round, 50 up.
    let (round, up) = (30.0f64.to_radians(), 50.0f64.to_radians());
    let afar = [round.cos() * up.cos(), round.sin() * up.cos(), up.sin()];
    let ours = filtered(
        "<feDiffuseLighting surfaceScale='3' diffuseConstant='.9' lighting-color='#ff8000'>\
         <feDistantLight azimuth='30' elevation='50'/></feDiffuseLighting>",
    );
    let lit = |x, y| {
        let v = (0.9 * dot(normal(x, y), afar)).max(0.0) * 255.0;
        [v.min(255.0), (v * 128.0 / 255.0).min(255.0), 0.0, 255.0]
    };
    alike(&ours, lit, 1.5, "from afar");
    // From a lamp near by, shining to one side; and the shine of it.
    let (lamp, aim) = ([12.0, 30.0, 14.0], [22.0, 16.0, 0.0]);
    let way = unit([aim[0] - lamp[0], aim[1] - lamp[1], aim[2] - lamp[2]]);
    let cone = 35.0f64.to_radians().cos();
    let from = |x: i64, y: i64| {
        unit([lamp[0] - x as f64, lamp[1] - y as f64, lamp[2] - height * alpha(x, y)])
    };
    let spot = "<feSpotLight x='12' y='30' z='14' pointsAtX='22' pointsAtY='16' specularExponent='4' limitingConeAngle='35'/>";
    let ours = filtered(&format!(
        "<feSpecularLighting surfaceScale='3' specularConstant='1.2' specularExponent='7' lighting-color='#fff'>{spot}</feSpecularLighting>"
    ));
    let shine = |x, y| {
        let to = from(x, y);
        let along = -dot(to, way);
        let strength = if along >= cone { along.powf(4.0) } else { 0.0 };
        let half = unit([to[0], to[1], to[2] + 1.0]);
        [(1.2 * strength * dot(normal(x, y), half).max(0.0).powf(7.0)).min(1.0) * 255.0; 4]
    };
    alike(&ours, shine, 1.6, "a shine");
    let ours = filtered(
        "<feDiffuseLighting surfaceScale='3'><fePointLight x='12' y='30' z='14'/></feDiffuseLighting>",
    );
    let near = |x, y| {
        let v = dot(normal(x, y), from(x, y)).max(0.0) * 255.0;
        [v, v, v, 255.0]
    };
    alike(&ours, near, 1.5, "near by");
}

#[test]
fn numbers_may_be_parts_of_the_box() {
    // A box of 20 by 10 at 8, 6: each number of the one filter is what that of the other comes to.
    let of = |units: &str, parts: &str| {
        draw(&format!(
            "<filter id='f' x='-1' y='-1' width='4' height='4' primitiveUnits='{units}' \
             color-interpolation-filters='sRGB'>{parts}</filter>\
             <rect x='8' y='6' width='20' height='10' rx='4' fill='#c84' filter='url(#f)'/>"
        ))
    };
    let both = f64::midpoint(400.0, 100.0).sqrt();
    let z = 0.5 * both;
    for (part, own) in [
        ("<feOffset dx='.25' dy='.5'/>".into(), "<feOffset dx='5' dy='5'/>".into()),
        ("<feGaussianBlur stdDeviation='.1 .3'/>".into(), "<feGaussianBlur stdDeviation='2 3'/>".into()),
        ("<feMorphology radius='.1 .3'/>".into(), "<feMorphology radius='2 3'/>".into()),
        (
            "<feFlood x='.5' y='.2' width='.25' height='.5'/>".into(),
            "<feFlood x='18' y='8' width='5' height='5'/>".into(),
        ),
        (
            "<feDiffuseLighting><fePointLight x='.75' y='.2' z='.5'/></feDiffuseLighting>".to_owned(),
            format!("<feDiffuseLighting><fePointLight x='23' y='8' z='{z}'/></feDiffuseLighting>"),
        ),
        (
            "<feDiffuseLighting><feSpotLight x='.75' y='.2' z='.5' pointsAtX='.1' pointsAtY='.9' specularExponent='2'/></feDiffuseLighting>"
                .to_owned(),
            format!(
                "<feDiffuseLighting><feSpotLight x='23' y='8' z='{z}' pointsAtX='10' pointsAtY='15' specularExponent='2'/></feDiffuseLighting>"
            ),
        ),
    ] {
        let (ours, theirs) = (of("objectBoundingBox", &part), of("userSpaceOnUse", &own));
        assert!(ours.iter().any(|v| v[3] > 0.0), "{part}");
        alike(&ours, |x, y| at(&theirs, x, y), 0.0, &part);
    }
}

#[test]
fn turned_by_a_quarter_everything_is_the_same_but_turned() {
    // The frame is then the element's own; its pixels fall on the picture's.
    let of = |transform: &str, parts: &str| {
        draw(&format!(
            "<filter id='f' x='-1' y='-1' width='3' height='3' color-interpolation-filters='sRGB'>{parts}</filter>\
             <g transform='{transform}'><g filter='url(#f)'><rect x='3' y='12' width='11' height='7' fill='#c84'/>\
             <rect x='-9' y='15' width='20' height='2' fill='#26c'/></g></g>"
        ))
    };
    for parts in [
        "<feGaussianBlur stdDeviation='3 1'/>",
        "<feOffset dx='6' dy='-4'/>",
        "<feMorphology operator='dilate' radius='4 1'/>",
        "<feDropShadow dx='5' dy='2' stdDeviation='1'/>",
        "<feFlood x='4' y='9' width='12' height='3'/><feOffset dx='3'/>",
        "<feTile x='4' y='12' width='5' height='3'/>",
    ] {
        let straight = of("", parts);
        let last = SIDE as i64 - 1;
        alike(&of("rotate(90 20 20)", parts), |x, y| at(&straight, y, last - x), 1.5, parts);
        alike(
            &of("rotate(180 20 20)", parts),
            |x, y| at(&straight, last - x, last - y),
            1.5,
            parts,
        );
        alike(&of("matrix(-1 0 0 1 40 0)", parts), |x, y| at(&straight, last - x, y), 1.5, parts);
    }
}

#[test]
fn clouds_that_are_to_join_do() {
    // (Two waves at least each way: of a single one the steps the specification prints join badly, and
    // ours are those.)
    // The step from the last pixel back to the first is between that before and that after it, or near.
    for (kind, seed) in
        [("fractalNoise", 1), ("fractalNoise", 5), ("fractalNoise", 9), ("fractalNoise", 23)]
    {
        for (fx, fy, octaves) in [("0.07", "0.11", 1), ("0.05", "0.04", 3), ("0.063", "0.09", 2)] {
            let of = |stitch: &str| {
                filtered(&format!(
                    "<feTurbulence x='7' y='4' width='30' height='32' type='{kind}' seed='{seed}' \
                     baseFrequency='{fx} {fy}' numOctaves='{octaves}' stitchTiles='{stitch}'/>"
                ))
            };
            let clouds = of("stitch");
            let value = |x: i64, y: i64| at(&clouds, x, y)[3];
            let good = |[a, b, c, d]: [f64; 4]| {
                let (before, seam, after) = (b - a, c - b, d - c);
                seam > before.min(after) - 8.0 && seam < before.max(after) + 8.0
            };
            // (Without being told to they do not, or this would show nothing.)
            let loose = of("noStitch");
            let value_of = |x: i64| [35, 36, 7, 8].map(|column| at(&loose, column, x)[3]);
            assert!((4..36).any(|y| !good(value_of(y))), "{fx} {fy} {octaves} {seed}");
            for y in 4..36 {
                let four = [value(35, y), value(36, y), value(7, y), value(8, y)];
                assert!(good(four), "{fx} {fy} {octaves} {seed}, across at {y}: {four:?}");
            }
            for x in 7..37 {
                let four = [value(x, 34), value(x, 35), value(x, 4), value(x, 5)];
                assert!(good(four), "{fx} {fy} {octaves} {seed}, down at {x}: {four:?}");
            }
        }
    }
}

#[test]
fn clouds_are_made_of_waves_and_waves_of_half_their_length() {
    let of = |own: &str| {
        filtered(&format!(
            "<feTurbulence width='30' height='30' type='fractalNoise' seed='4' {own}/>"
        ))
    };
    // To join, a whole number of waves goes in: the nearest, more or fewer.
    for (asked, taken) in
        [("0.07", 2.0 / 30.0), ("0.09", 3.0 / 30.0), ("0.0821", 3.0 / 30.0), ("0.0815", 2.0 / 30.0)]
    {
        let ours = of(&format!("baseFrequency='{asked}' stitchTiles='stitch'"));
        let whole = of(&format!("baseFrequency='{taken}' stitchTiles='stitch'"));
        alike(&ours, |x, y| at(&whole, x, y), 1.0, asked);
    }
    // Each octave is half as strong and twice as fine.
    let alone: Vec<Pixels> =
        ["0.03", "0.06", "0.12", "0.24"].map(|f| of(&format!("baseFrequency='{f}'"))).into();
    let all = of("baseFrequency='0.03' numOctaves='4'");
    for y in 0..30 {
        for x in 0..30 {
            let half = |i: usize| (at(&alone[i], x, y)[3] - 127.5) / f64::from(1u8 << i);
            let expected = 127.5 + (0..4).map(half).sum::<f64>();
            assert!((at(&all, x, y)[3] - expected).abs() <= 2.0, "{x} {y}");
        }
    }
}

/// A picture `width` by `height`, the colours multiplied by alpha.
fn picture(inside: &str, (width, height): (usize, usize)) -> Vec<[f64; 4]> {
    let file = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='{width}' height='{height}'>{inside}</svg>"
    );
    let size = Size::new(width as u32, height as u32).unwrap();
    let image = render(file.as_bytes(), size, &NoFonts, Limits::default(), &mut 0).unwrap();
    let of = |p: &[u8]| [p[0], p[1], p[2], 255].map(|v| f64::from(v) * f64::from(p[3]) / 255.0);
    image.raster.samples().chunks(4).map(of).collect()
}

#[test]
fn a_wide_blur_is_the_same_average() {
    // Done on a smaller copy, which nothing shows: up to the edges, whatever the sides, and each way
    // by itself.
    let shapes = "<rect x='40' y='31' width='90' height='77' fill='#c86432'/>\
        <circle cx='190' cy='100' r='60' fill='#fff'/><rect x='0' y='150' width='70' height='99'/>\
        <rect x='250' y='5' width='99' height='40' fill='#0f0'/><path d='M130 0L139 220L133 0'/>";
    let sizes = [(301, 203), (256, 160), (99, 239)];
    for (i, (dx, dy)) in [
        (9.9, 9.9),
        (10.0, 10.0),
        (13.7, 11.2),
        (20.0, 31.0),
        (45.0, 0.0),
        (3.0, 27.0),
        (52.0, 1.2),
        (81.0, 90.0),
        (400.0, 333.0),
    ]
    .into_iter()
    .enumerate()
    {
        let (width, height) = sizes[i % sizes.len()];
        let line = |mut line: Vec<[f64; 4]>, deviation: f64| -> Vec<[f64; 4]> {
            let len = line.len();
            if deviation == 0.0 {
                return line;
            }
            if deviation < 2.0 {
                let share =
                    |away: usize| (-((away * away) as f64) / (2.0 * deviation * deviation)).exp();
                let all: f64 = 2.0 * (1..=6).map(share).sum::<f64>() + 1.0;
                let near = |v: usize| {
                    let near = v.saturating_sub(6)..(v + 7).min(len);
                    sum(near.map(|i| (line[i], share(i.abs_diff(v)) / all)))
                };
                return (0..len).map(near).collect();
            }
            let d = (deviation * 3.0 * (2.0 * std::f64::consts::PI).sqrt() / 4.0 + 0.5) as usize;
            let boxes = if d % 2 == 1 {
                [(d / 2, d / 2); 3]
            } else {
                [(d / 2, d / 2 - 1), (d / 2 - 1, d / 2), (d / 2, d / 2)]
            };
            for (back, on) in boxes {
                let mut sums = vec![[0.0; 4]];
                for pixel in &line {
                    let last = sums[sums.len() - 1];
                    sums.push([0, 1, 2, 3].map(|k| last[k] + pixel[k]));
                }
                let of = |v: usize| {
                    let (from, to) = (v.saturating_sub(back), (v + on + 1).min(len));
                    [0, 1, 2, 3].map(|k| (sums[to][k] - sums[from][k]) / (back + on + 1) as f64)
                };
                line = (0..len).map(of).collect();
            }
            line
        };
        let source = picture(shapes, (width, height));
        let across: Vec<[f64; 4]> =
            source.chunks(width).flat_map(|row| line(row.to_vec(), dx)).collect();
        let columns: Vec<Vec<[f64; 4]>> = (0..width)
            .map(|x| line(across.iter().skip(x).step_by(width).copied().collect(), dy))
            .collect();
        let blurred = format!(
            "<filter id='f' filterUnits='userSpaceOnUse' x='0' y='0' width='{width}' height='{height}' \
             color-interpolation-filters='sRGB'><feGaussianBlur stdDeviation='{dx} {dy}'/></filter>\
             <g filter='url(#f)'>{shapes}</g>"
        );
        let ours = picture(&blurred, (width, height));
        let mut worst = (0.0f64, 0, 0);
        for (i, pixel) in ours.iter().enumerate() {
            let (x, y) = (i % width, i / width);
            for (a, b) in pixel.iter().zip(columns[x][y]) {
                if (a - b).abs() > worst.0 {
                    worst = ((a - b).abs(), x, y);
                }
            }
        }
        // (Rounding alone is 1.4 of it; the rest is where a side is no whole number of the copy's pixels.)
        assert!(worst.0 < 3.6, "{dx} {dy} of {width} by {height}: {worst:?}");
    }
}

#[test]
fn a_surface_is_lit_the_same_however_large_it_is_drawn() {
    let lamps = [
        "<feDiffuseLighting surfaceScale='9'><feDistantLight azimuth='30' elevation='40'/></feDiffuseLighting>",
        "<feSpecularLighting surfaceScale='9' specularExponent='4'><feDistantLight azimuth='30' elevation='40'/></feSpecularLighting>",
        "<feDiffuseLighting surfaceScale='9'><fePointLight x='12' y='9' z='20'/></feDiffuseLighting>",
    ];
    for lamp in lamps {
        let drawn = |times: usize| {
            let file = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='40'><filter id='f' \
                 filterUnits='userSpaceOnUse' x='0' y='0' width='40' height='40'>\
                 <feGaussianBlur stdDeviation='4'/>{lamp}</filter>\
                 <circle cx='20' cy='20' r='10' filter='url(#f)'/></svg>"
            );
            let size = Size::new(40 * times as u32, 40 * times as u32).unwrap();
            render(file.as_bytes(), size, &NoFonts, Limits::default(), &mut 0).unwrap().raster
        };
        let (small, large) = (drawn(2), drawn(6));
        let mut steep = 0;
        // Around the same place in both, five pixels a side and fifteen: heights are of 256 steps, which
        // light shows one by one.
        let around = |raster: &paranoid_pixels::Raster, times: usize, x: usize, y: usize| {
            let pixels = (0..25 * times * times).map(|i| (i % (5 * times), i / (5 * times)));
            let place = |(dx, dy)| (((y - 2) * times + dy) * 80 * times + (x - 2) * times + dx) * 4;
            let seen =
                |at: usize| f64::from(raster.samples()[at]) * f64::from(raster.samples()[at + 3]);
            let sum: f64 = pixels.map(|at| seen(place(at)) / 255.0).sum();
            sum / (25 * times * times) as f64
        };
        for y in 12..68 {
            for x in 12..68 {
                let (one, other) = (around(&small, 1, x, y), around(&large, 3, x, y));
                assert!((one - other).abs() < 9.0, "{lamp} at {x}, {y}: {one}, not {other}");
                steep += usize::from((one - around(&small, 1, 79 - x, y)).abs() > 40.0);
            }
        }
        assert!(steep > 200, "{lamp}: {steep}");
    }
}
