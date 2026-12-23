//! What resvg's drawings do not say: sizes, damage, limits, and files made to do harm.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    reason = "a test: built files, where a failure is a test failure"
)]

use paranoid_svg::{Error, Image, Info, Limits, NoFonts, Size, probe, render};

const HEAD: &str =
    "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink'";

fn svg(attributes: &str, inside: &str) -> String {
    format!("{HEAD} {attributes}>{inside}</svg>")
}

fn draw(file: &str, limits: Limits) -> (Result<Image, Error>, u64) {
    let mut work = 0;
    let image = render(file.as_bytes(), Size::new(20, 20).unwrap(), &NoFonts, limits, &mut work);
    (image, work)
}

/// The colour at a place of a drawing 20 by 20, drawn as large.
fn at(image: &Image, x: usize, y: usize) -> [u8; 4] {
    let from = (y * 20 + x) * 4;
    image.raster.samples().get(from..from + 4).unwrap().try_into().unwrap()
}

fn pixel(inside: &str) -> [u8; 4] {
    let image = draw(&svg("width='20' height='20'", inside), Limits::default()).0.unwrap();
    assert!(image.complete, "{inside}");
    at(&image, 10, 10)
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const NOTHING: [u8; 4] = [0; 4];

#[test]
fn a_drawing_has_its_own_size() {
    let size = |attributes: &str| {
        let info = probe(svg(attributes, "").as_bytes(), Limits::default(), &mut 0);
        info.map(|Info { width, height }| (width, height))
    };
    assert_eq!(size("width='30' height='40px'"), Ok((30.0, 40.0)));
    assert_eq!(size("width='1in' height='2.54cm' viewBox='0 0 5 5'"), Ok((96.0, 96.0)));
    assert_eq!(size("viewBox='1 2 30 40'"), Ok((30.0, 40.0)));
    assert_eq!(size("viewBox='0,0,30,40' width='60'"), Ok((60.0, 80.0)));
    assert_eq!(size("viewBox='0 0 30 40' height='20'"), Ok((15.0, 20.0)));
    assert_eq!(size("viewBox='0 0 30 40' width='200%' height='50%'"), Ok((60.0, 20.0)));
    assert_eq!(size(""), Ok((100.0, 100.0)));
    assert_eq!(size("width='nonsense' height='7'"), Ok((100.0, 7.0)));
    for bad in ["width='0' height='5'", "width='-5' height='5'", "width='1e300' height='1e999'"] {
        let size = size(bad);
        assert!(size == Err(Error::NoSize) || size.is_ok_and(|s| s.0.is_finite()), "{bad}");
    }
    assert_eq!(size("width='0' height='5'"), Err(Error::NoSize));
}

#[test]
fn what_is_no_drawing_is_refused() {
    let refused = |data: &[u8]| {
        let size = Size::new(20, 20).unwrap();
        let drawn = render(data, size, &NoFonts, Limits::default(), &mut 0).unwrap_err();
        assert_eq!(probe(data, Limits::default(), &mut 0), Err(drawn));
        drawn
    };
    for data in ["", "nonsense", "<html/>", "<svg xmlns='urn:other'/>", "<a><svg/></a>", "<"] {
        assert_eq!(refused(data.as_bytes()), Error::NotSvg, "{data}");
    }
    assert_eq!(refused(b"<?xml version='1.0' encoding='EUC-JP'?><svg/>"), Error::Encoding);
    let little = Limits { max_side: 19, ..Limits::default() };
    let too_large = Err(Error::TooLarge { width: 20, height: 20 });
    assert_eq!(draw(&svg("", ""), little).0, too_large);
    assert!(draw(&svg("", ""), Limits { max_side: 20, ..Limits::default() }).0.is_ok());
    assert_eq!(draw(&svg("", ""), Limits { max_pixels: 399, ..Limits::default() }).0, too_large);
    assert!(draw(&svg("", ""), Limits { max_pixels: 400, ..Limits::default() }).0.is_ok());
    let said: std::collections::BTreeSet<String> = [
        Error::NotSvg,
        Error::NoSize,
        Error::TooLarge { width: 71, height: 72 },
        Error::WorkLimit,
        Error::OutOfMemory,
        Error::Encoding,
    ]
    .iter()
    .map(Error::to_string)
    .collect();
    assert_eq!(said.len(), 6);
    assert!(said.iter().any(|s| s.contains("71") && s.contains("72")));
}

#[test]
fn a_damaged_drawing_shows_what_came_before() {
    let whole = svg("width='20' height='20'", "<rect width='20' height='20' fill='red'/><g><rect");
    for cut in [whole.as_str(), whole.trim_end_matches("</svg>")] {
        let image = draw(cut, Limits::default()).0.unwrap();
        assert!(!image.complete);
        assert_eq!(at(&image, 10, 10), RED);
    }
    // Bytes that are no text.
    let start = svg("width='20' height='20'", "<rect width='20' height='20' fill='red'/>");
    let mut data = start.trim_end_matches("</svg>").as_bytes().to_vec();
    data.extend(b"\xFF<rect/></svg>");
    let image =
        render(&data, Size::new(20, 20).unwrap(), &NoFonts, Limits::default(), &mut 0).unwrap();
    assert!(!image.complete);
    assert_eq!(at(&image, 10, 10), RED);
    // Values that are nonsense leave their own element out, or as if they were not there.
    let good = "<rect width='20' height='20' fill='green'/>";
    for odd in [
        "<rect width='x' height='20' fill='red'/>",
        "<path d='nonsense' fill='red'/>",
        "<path fill='red'/>",
        "<polygon points='1' fill='red'/>",
        "<circle r='-5' fill='red'/>",
        "<use xlink:href='#nowhere'/>",
        "<use xlink:href='http://example.org/file.svg#a'/>",
        "<unknown><rect width='20' height='20' fill='red'/></unknown>",
        "<rect width='20' height='20' fill='red' transform='scale(0)'/>",
        "<style>rect { fill: </style>",
        "<style>}}}{{{</style>",
        "<style>@import url(file:///etc/passwd); @media print { rect { fill: red } }</style>",
    ] {
        assert_eq!(pixel(&format!("{good}{odd}")), GREEN, "{odd}");
    }
}

/// Until each is drawn, a picture without it says so.
#[test]
fn what_is_not_drawn_yet_is_not_passed_over_in_silence() {
    let whole = |inside: &str| {
        draw(&svg("width='20' height='20'", inside), Limits::default()).0.unwrap().complete
    };
    let rect = |own: &str| format!("<rect width='20' height='20' {own}/>");
    assert!(!whole("<text>a</text>") && !whole("<image href='a.png'/>"));
    let picture = "<filter id='f'><feImage href='a.png'/></filter>";
    assert!(!whole(&format!("{picture}{}", rect("filter='url(#f)'"))));
    let cut = "<clipPath id='c'><text>a</text></clipPath>";
    assert!(!whole(&format!("{cut}{}", rect("clip-path='url(#c)'"))));
    assert!(whole(&rect("clip-path='none' mask='none' filter='none' mix-blend-mode='normal'")));
}

#[test]
fn styles_apply_in_their_order() {
    let rect = |style: &str, attributes: &str| {
        pixel(&format!(
            "<style>{style}</style><g class='x y'><g><rect id='r' class='a b' fill='blue' \
             width='20' height='20' data-k='one-two' {attributes}/></g></g>"
        ))
    };
    let blue = [0, 0, 255, 255];
    assert_eq!(rect("", ""), blue);
    for matching in [
        "rect",
        "*",
        ".a",
        ".b.a",
        "#r",
        "rect#r.a",
        "g rect",
        ".x rect",
        "g > g > rect",
        ".y>g>*",
        "[data-k]",
        "[data-k='one-two']",
        "[data-k|=one]",
        "[data-k^=one]",
        "[data-k$='two']",
        "[data-k*='e-t']",
        "[class~=b]",
        "rect:first-child",
        "no, .a",
        "/* c */ rect /* d */",
    ] {
        assert_eq!(rect(&format!("{matching} {{ fill: red }}"), ""), RED, "{matching}");
    }
    for other in [
        "circle",
        ".c",
        ".A",
        "#a",
        "rect.c",
        "g > .x",
        ".x > rect",
        "[data-k=one]",
        "[other]",
        "[data-k~=one]",
        "[data-k|=two]",
        "[data-k^='']",
        "rect:hover",
        "rect::before",
        "rect + rect",
        "g:first-child .c",
        "",
    ] {
        assert_eq!(rect(&format!("{other} {{ fill: red }}"), ""), blue, "{other}");
    }
    // The more exact, then the later; a style attribute before both, `important` before all.
    assert_eq!(rect("#r { fill: red } .a { fill: green }", ""), RED);
    assert_eq!(rect(".a { fill: green } .b { fill: red }", ""), RED);
    assert_eq!(rect("#r { fill: green }", "style='fill:red'"), RED);
    assert_eq!(rect("rect { fill: red !important } #r { fill: green }", "style='fill:blue'"), RED);
    assert_eq!(rect("rect { fill: green; FILL: blue; fill : red ;; }", ""), RED);
}

/// How many columns of the middle row are painted, in all.
fn wide(inside: &str) -> f64 {
    let image = draw(&svg("width='20' height='20'", inside), Limits::default()).0.unwrap();
    (0..20).map(|x| f64::from(at(&image, x, 10)[3]) / 255.0).sum()
}

#[test]
fn sheets_are_read_past_what_is_odd_in_them() {
    let rect = |sheet: &str| {
        let rect = "<rect id='r' class='a' x-y='}' fill='blue' width='20' height='20'/>";
        pixel(&format!("<style>{sheet}</style>{rect}"))
    };
    let blue = [0, 0, 255, 255];
    for red in [
        "<![CDATA[<!-- rect { fill: red } -->]]>",
        "circle { fill: 'a}b'; stroke: \"}\" } rect { fill: red }",
        "circle { fill: url(a;b}c) } rect { fill: red }",
        "circle { /* } */ fill: green /* ; } */ } rect { fill: red }",
        "[x-y='}'] { fill: red }",
        "@media x { circle { fill: green } } rect { fill: red }",
        "#r { fill: red } rect.a[x-y] { fill: green }",
        "* { fill: red } nothing { fill: green }",
        ".a { fill: red } rect { fill: green }",
        "rect { fill: red !IMPORTANT } rect { fill: green }",
        "rect { fill: red/* why */ }",
    ] {
        assert_eq!(rect(red), RED, "{red}");
    }
    for other in ["[x-y$=''] { fill: red }", "[x-y*=''] { fill: red }", "rect { fill: }"] {
        assert_eq!(rect(other), blue, "{other}");
    }
    // Only one word makes a value important; with another it is no colour.
    assert_ne!(rect("rect { fill: red !nonsense }"), RED);
    // A selector has 16 parts at most.
    let deep = |n: usize| {
        let style = format!("<style>{} {{ fill: red }}</style>", vec!["g"; n].join(" "));
        let inside = "<rect width='20' height='20'/>";
        pixel(&format!("{style}{}{inside}{}", "<g>".repeat(20), "</g>".repeat(20)))
    };
    assert_eq!((deep(16), deep(17)), (RED, [0, 0, 0, 255]));
}

#[test]
fn colours_come_out_as_written() {
    let fill = |fill: &str| pixel(&format!("<rect width='20' height='20' fill='{fill}'/>"));
    for (text, [r, g, b, a]) in [
        ("#fa8072", [250, 128, 114, 255]),
        ("Salmon", [250, 128, 114, 255]),
        ("#1a2", [17, 170, 34, 255]),
        ("rgb(100% 50% 0%)", [255, 128, 0, 255]),
        ("rgb(300, -5, 7.4)", [255, 0, 7, 255]),
        ("hsl(30, 100%, 50%)", [255, 128, 0, 255]),
        ("hsl(200deg 50% 40%)", [51, 119, 153, 255]),
        ("hsl(-160, 50%, 40%)", [51, 119, 153, 255]),
        ("hsl(300, 100%, 25%)", [128, 0, 128, 255]),
        ("hsl(300, 100%, 75%)", [255, 128, 255, 255]),
        ("rgba(100, 50, 200, .5)", [100, 50, 199, 128]),
        ("rgb(100 50 200 / 50%)", [100, 50, 199, 128]),
        // No colours, and so what it was: black.
        ("rgb(1x, 2, 3)", [0, 0, 0, 255]),
        ("rgb(1, 2)", [0, 0, 0, 255]),
        ("#12345", [0, 0, 0, 255]),
        ("#ggg", [0, 0, 0, 255]),
        ("salmons", [0, 0, 0, 255]),
        // An element that is not there, and what to use instead.
        ("url(#no)", NOTHING),
        ("url(#no) none", NOTHING),
        ("url(&quot;#no&quot;) red", RED),
        ("url(#no) currentColor", [0, 0, 0, 255]),
    ] {
        assert_eq!(fill(text), [r, g, b, a], "{text}");
    }
}

#[test]
fn an_older_link_is_known_by_its_prefix_even_undeclared() {
    let draw_with = |prefix: &str| {
        let rect = "<defs><rect id='a' width='20' height='20' fill='red'/></defs>";
        let file = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'>{rect}<use {prefix}href='#a'/></svg>"
        );
        at(&draw(&file, Limits::default()).0.unwrap(), 10, 10)
    };
    assert_eq!((draw_with("xlink:"), draw_with("")), (RED, RED));
    assert_eq!(draw_with("other:"), NOTHING);
    // Among many names, each finds its own, the first of two alike.
    let many: String = (0..200)
        .map(|i| {
            format!("<g id='n{}'><rect x='{}' width='1' height='20'/></g>", i * 37 % 200, i % 5)
        })
        .collect::<Vec<_>>()
        .concat();
    for i in [0, 1, 99, 198, 199] {
        // (The 37th power of a place is undone by the 173rd: 37 times 173 is 1 past 32 times 200.)
        let place = i * 173 % 200 % 5;
        let twice = format!("<defs>{many}<g id='n{i}'/></defs><use href='#n{i}'/>");
        let image = draw(&svg("width='20' height='20'", &twice), Limits::default()).0.unwrap();
        let columns: Vec<usize> = (0..20).filter(|&x| at(&image, x, 10)[3] > 0).collect();
        assert_eq!(columns, [place], "n{i}");
    }
}

#[test]
fn font_sizes_by_name_measure_lengths() {
    let em = |size: &str| {
        wide(&format!("<g font-size='10'><rect font-size='{size}' width='1em' height='20'/></g>"))
    };
    for (size, pixels) in [
        ("xx-small", 6.94),
        ("x-small", 8.33),
        ("small", 10.0),
        ("medium", 12.0),
        ("large", 14.4),
        ("x-large", 17.28),
        ("smaller", 8.33),
        ("larger", 12.0),
        ("1.5em", 15.0),
        ("70%", 7.0),
        ("2ex", 10.0),
        ("9px", 9.0),
        ("nonsense", 10.0),
        ("-4", 10.0),
    ] {
        assert!((em(size) - pixels).abs() < 0.02, "{size}: {}", em(size));
    }
    let small = "<rect font-size='small' width='1em' height='20'/>";
    assert!(
        (wide(small) - 10.0).abs() < 0.02
            && (wide(&small.replace("small", "1em")) - 12.0).abs() < 0.02
    );
    let largest = "<rect font-size='xx-large' width='.5em' height='20'/>";
    assert!((wide(largest) - 10.37).abs() < 0.02);
}

#[test]
fn numbers_and_units_are_read_as_svg_has_them() {
    let width = |width: &str| wide(&format!("<rect width='{width}' height='20' fill='red'/>"));
    for (text, pixels) in [
        ("7", 7.0),
        ("+7.", 7.0),
        (".7e1", 7.0),
        ("70e-1", 7.0),
        ("0.07E+2", 7.0),
        (" 7 ", 7.0),
        ("35%", 7.0),
        ("3pt", 4.0),
        ("0.125in", 12.0),
        ("0.5pc", 8.0),
        ("2.54mm", 9.6),
        ("0.254cm", 9.6),
        // Not numbers, or units there are not: no width.
        ("7e", 0.0),
        (".", 0.0),
        ("-", 0.0),
        ("7 7", 0.0),
        ("7furlongs", 0.0),
        ("1e999", 0.0),
    ] {
        assert!((width(text) - pixels).abs() < 0.02, "{text}: {}", width(text));
    }
    // Neither across nor down: of the diagonal, over the root of 2. Here the root of (36 + 64) / 2.
    let circle = "<svg viewBox='0 0 6 8' width='6' height='8' overflow='visible'>\
                  <circle cx='10' cy='10.5' r='50%'/></svg>";
    assert!((wide(circle) - 50.0f64.sqrt()).abs() < 0.1, "{}", wide(circle));
    let moved = |how: &str| wide(&format!("<rect width='4' height='20' transform='{how}'/>"));
    for (how, pixels) in [
        ("", 4.0),
        ("none", 4.0),
        ("translate(18px)", 2.0),
        ("translate(18 0)", 2.0),
        ("rotate(180deg, 10, 10) scale(2,1)", 8.0),
        ("scale(3)", 12.0),
        ("scale(2),scale(2)", 16.0),
        // Not transforms: as if there were none.
        ("scale(3", 4.0),
        ("scale 3", 4.0),
        ("scale(1 2 3)", 4.0),
        ("grow(3)", 4.0),
        ("matrix(3 0 0 1 0)", 4.0),
    ] {
        assert!((moved(how) - pixels).abs() < 0.02, "{how}: {}", moved(how));
    }
    let boxed =
        |of: &str| wide(&format!("<svg viewBox='{of}'><rect width='4' height='40'/></svg>"));
    assert!((boxed("0 0 40 40") - 2.0).abs() < 0.02 && (boxed("0,0,10,10") - 8.0).abs() < 0.02);
    for bad in ["", "0 0 0 40", "0 0 40 0", "0 0 -40 40", "0 0 40", "0 0 40 40 40", "0 0 x 40"] {
        assert!((boxed(bad) - 4.0).abs() < 0.02, "{bad}: {}", boxed(bad));
    }
}

#[test]
fn what_is_inherited_can_be_set_back() {
    // A shape within itself: a hole by one rule, none by the other.
    let twice = "d='M0 0H20V20H0ZM5 5H15V15H5Z'";
    let ring =
        |own: &str| pixel(&format!("<g fill-rule='evenodd'><path {twice} fill='red' {own}/></g>"));
    assert_eq!((ring(""), ring("fill-rule='nonzero'")), (NOTHING, RED));
    assert_eq!(ring("fill-rule='inherit'"), NOTHING);
    let line = |own: &str| {
        wide(&format!(
            "<g stroke-linecap='square' stroke='red' stroke-width='4'><path d='M8 10H12' {own}/></g>"
        ))
    };
    assert!((line("") - 8.0).abs() < 0.02 && (line("stroke-linecap='butt'") - 4.0).abs() < 0.02);
    // A corner's outer point is there with a miter, and not with a bevel.
    let corner = |own: &str| {
        pixel(&format!(
            "<g stroke-linejoin='bevel' stroke='red' stroke-width='8' fill='none'>\
             <path d='M-9 14.2H6.2V40' {own} transform='translate(0 0)'/></g>"
        ))
    };
    assert_eq!(corner(""), NOTHING);
    assert_eq!(corner("stroke-linejoin='miter'")[3], 41);
    let order = |own: &str| {
        pixel(&format!("<path d='M10 0V20H30' fill='red' stroke='green' stroke-width='9' {own}/>"))
    };
    assert_eq!(order(""), GREEN);
    assert_eq!(order("paint-order='fill stroke'"), GREEN);
    assert_eq!(order("paint-order='markers'"), GREEN);
    assert_eq!(order("paint-order='stroke'"), RED);
    assert_eq!(order("paint-order='markers stroke fill'"), RED);
}

#[test]
fn origins_shapes_and_frames_at_their_edges() {
    // Turned half round about its origin, a mark goes to the other side of it.
    let mark = |origin: &str| {
        let file = format!(
            "<rect width='2' height='2' transform='rotate(180)' transform-origin='{origin}'/>"
        );
        let image = draw(&svg("width='20' height='20'", &file), Limits::default()).0.unwrap();
        (0..400).find(|i| at(&image, i % 20, i / 20)[3] > 0).map(|i| (i % 20, i / 20))
    };
    for (origin, place) in [
        ("center", (18, 18)),
        ("center center", (18, 18)),
        ("5", (8, 18)),
        ("5 3", (8, 4)),
        ("5 center", (8, 18)),
        ("left center", (0, 18)),
        ("center top", (18, 0)),
        ("top center", (18, 0)),
        ("25% 10px 9", (8, 18)),
    ] {
        let place = if place.0 == 0 || place.1 == 0 { None } else { Some(place) };
        assert_eq!(mark(origin), place, "{origin}");
    }
    let line = "stroke='red' stroke-width='30' stroke-linecap='round'";
    assert_eq!(pixel(&format!("<polyline points='9 9' {line}/>")), NOTHING);
    assert_eq!(pixel(&format!("<rect y='10' width='20' height='0' {line}/>")), NOTHING);
    assert_eq!(pixel(&format!("<polyline points='0 10 20 10' {line}/>")), RED);
    assert_eq!(pixel("<ellipse cx='10' cy='10' rx='0' ry='9' fill='red'/>"), NOTHING);
    assert_eq!(pixel("<ellipse cx='10' cy='10' rx='9' ry='9' fill='red'/>"), RED);
    let framed = |size: &str| {
        let rect = "<rect width='20' height='20' fill='red'/>";
        pixel(&format!("<svg overflow='visible' {size}>{rect}</svg>"))
    };
    assert_eq!(framed("width='1' height='1'"), RED);
    assert_eq!(
        (framed("width='0' height='1'"), framed("width='1' height='0'")),
        (NOTHING, NOTHING)
    );
}

#[test]
fn gradients_paint_what_their_stops_say_and_none_goes_on_for_ever() {
    let row = |gradient: &str, rect: &str| {
        let rect = format!("<rect width='20' height='20' fill='url(#g) blue' {rect}/>");
        let image =
            draw(&svg("width='20' height='20'", &format!("{gradient}{rect}")), Limits::default());
        let image = image.0.unwrap();
        assert!(image.complete);
        [0, 5, 10, 15, 19].map(|x| at(&image, x, 10))
    };
    let reds = |row: [[u8; 4]; 5]| row.map(|[r, ..]| r);
    let stops = "<stop offset='0' stop-color='black'/><stop offset='1' stop-color='red'/>";
    let linear = |own: &str| {
        reds(row(&format!("<linearGradient id='g' {own}>{stops}</linearGradient>"), ""))
    };
    let radial = |own: &str| {
        reds(row(&format!("<radialGradient id='g' {own}>{stops}</radialGradient>"), ""))
    };
    // At the middle of each pixel.
    assert_eq!(linear(""), [6, 70, 134, 198, 249]);
    assert_eq!(linear("x1='.5'"), [0, 0, 13, 140, 242]);
    assert_eq!(linear("x2='.5'"), [13, 140, 255, 255, 255]);
    assert_eq!(linear("x2='.5' spreadMethod='repeat'"), [13, 140, 13, 140, 242]);
    assert_eq!(linear("x2='.5' spreadMethod='reflect'"), [13, 140, 242, 115, 13]);
    assert_eq!(linear("x1='.5' x2='1' spreadMethod='reflect'"), [242, 115, 13, 140, 242]);
    assert_eq!(linear("x1='1' x2='0'"), [249, 185, 121, 57, 6]);
    assert_eq!(linear("gradientUnits='userSpaceOnUse' x2='10'"), [13, 140, 255, 255, 255]);
    assert_eq!(linear("x2='0'"), [255; 5]);
    assert_eq!(linear("gradientTransform='scale(.5)'"), [13, 140, 255, 255, 255]);
    // From the middle out; in row 10, half a pixel from it.
    assert_eq!(radial(""), [243, 115, 18, 141, 243]);
    assert_eq!(radial("r='.25'"), [255, 231, 36, 255, 255]);
    assert_eq!(radial("fr='.25'")[1..4], [0, 0, 27]);
    // Seen from a side, that side is shorter.
    let aside = radial("fx='.25'");
    assert_eq!(aside, [230, 14, 94, 179, 247]);
    // Beside the middle both ways, and beginning within a circle or past the last: worked out apart, by
    // trying every circle for the greatest through the pixel.
    for (own, expected) in [
        ("fx='0.25' fy='0.3' fr='0.1' r='0.5'", [218, 54, 90, 171, 246]),
        ("fx='0.6' fy='0.2' fr='0' r='0.5'", [245, 154, 105, 142, 240]),
        ("fx='0.5' fy='0.5' fr='0.4' r='0.2'", [0, 221, 255, 158, 0]),
    ] {
        let got = radial(own);
        let far = got.iter().zip(expected).any(|(a, b)| a.abs_diff(b) > 1);
        assert!(!far, "{own}: {got:?}, not {expected:?}");
    }
    // Neither circle within the other: a cone, here from the left edge opening to the right, and nothing
    // beside it.
    let cone = "<radialGradient id='g' cx='.75' r='.25' fx='0'><stop/></radialGradient>\
                <radialGradient id='h' cx='.75' r='.25' fx='0'>S</radialGradient>";
    let cone = cone.replace('S', stops);
    let rect = "<rect width='20' height='20' fill='url(#h)'/>";
    let file = svg("width='20' height='20'", &format!("{cone}{rect}"));
    let image = draw(&file, Limits::default()).0.unwrap();
    // It is as wide as 1 to the root of 8 either way: at 15.5, 5.5 up and down from the middle.
    let open: Vec<usize> = (0..20).filter(|&y| at(&image, 15, y)[3] > 0).collect();
    assert_eq!(open, (5..=14).collect::<Vec<_>>());
    assert!(
        at(&image, 19, 10) == RED && at(&image, 1, 10)[3] == 255 && at(&image, 1, 2) == NOTHING
    );
    // Faint stops, and the shape's own opacity on top.
    let faint =
        "<linearGradient id='g'><stop stop-color='red' stop-opacity='.5'/></linearGradient>";
    assert_eq!(row(faint, "fill-opacity='.5'")[2], [255, 0, 0, 64]);
    // Mixed as light: worked out apart, by sRGB's own curve.
    for (from, to, expected) in [
        ("#ff0008", "lime", [[252, 44, 8], [221, 143, 6], [183, 192, 4], [130, 228, 2]]),
        ("black", "rgb(20,60,255)", [[1, 4, 44], [6, 29, 143], [12, 43, 192], [17, 53, 228]]),
    ] {
        let gradient = format!(
            "<linearGradient id='g' color-interpolation='linearRGB'><stop stop-color='{from}'/>\
             <stop offset='1' stop-color='{to}'/></linearGradient>"
        );
        for (got, expected) in row(&gradient, "").iter().zip(expected) {
            let far = got.iter().zip(expected).any(|(a, b)| a.abs_diff(b) > 1);
            assert!(!far, "{from} to {to}: {got:?}, not {expected:?}");
        }
    }
    // Links: the nearest that says it; not for ever; not to itself; none without stops.
    let blue = [[0, 0, 255, 255]; 5];
    assert_eq!(row("<linearGradient id='g'/>", ""), blue);
    assert_eq!(row("<linearGradient id='g' href='#g'/>", ""), blue);
    let around = "<linearGradient id='g' href='#h'/><radialGradient id='h' href='#g'/>";
    assert_eq!(row(around, ""), blue);
    let chain = |n: usize| {
        let links: String = (1..n)
            .map(|i| {
                let name = if i == 1 { "g".to_owned() } else { format!("g{i}") };
                format!("<linearGradient id='{name}' href='#g{}'/>", i + 1)
            })
            .collect::<Vec<_>>()
            .concat();
        row(&format!("{links}<linearGradient id='g{n}'>{stops}</linearGradient>"), "")
    };
    assert_eq!(reds(chain(32)), linear(""));
    assert_eq!(chain(33), blue);
    // Stops out of order, or out of bounds.
    let odd = "<stop offset='.5' stop-color='red'/><stop offset='.2' stop-color='black'/>\
               <stop offset='7' stop-color='lime'/><stop offset='-1' stop-color='red'/>";
    let [first, .., last] = row(&format!("<linearGradient id='g'>{odd}</linearGradient>"), "");
    assert_eq!((first, last), (RED, [0, 242, 0, 255]));
}

#[test]
fn clips_and_masks_let_through_what_they_say() {
    let red = "<rect width='20' height='20' fill='red'";
    let middle = |defs: &str, own: &str| wide(&format!("{defs}{red} {own}/>"));
    let near = |a: f64, b: f64| assert!((a - b).abs() < 0.05, "{a}, not {b}");
    let clip = |inside: &str| {
        middle(&format!("<clipPath id='c'>{inside}</clipPath>"), "clip-path='url(#c)'")
    };
    near(clip("<rect x='3' width='4.5' height='20'/>"), 4.5);
    // Together they open more, never twice as much; a stroke opens nothing, and colours do not matter.
    near(clip("<rect x='3' width='4.5' height='20'/><rect x='3' width='8.5' height='20'/>"), 8.5);
    near(clip("<rect width='5' height='20' fill='none' stroke='red' opacity='0'/>"), 5.0);
    near(clip("<rect width='5' height='20' visibility='hidden'/>"), 0.0);
    near(clip("<g><rect width='5' height='20'/></g>"), 0.0);
    near(clip("<use href='#r'/><use href='#g'/>"), 0.0);
    near(clip(""), 0.0);
    // Not there, not a clip path, or its own: as if there were none.
    for own in ["clip-path='url(#no)'", "clip-path='nonsense'", "mask='url(#no)'"] {
        near(middle("", own), 20.0);
    }
    near(clip("<rect width='5' height='20' clip-path='url(#c)'/>"), 5.0);
    // In parts of the element's box: here from 4 on, 12 wide.
    let boxed = "<clipPath id='b' clipPathUnits='objectBoundingBox'>\
                 <rect x='.25' width='.5' height='1'/></clipPath>";
    let shape = "<rect x='4' width='12' height='20' fill='red'";
    near(wide(&format!("{boxed}{shape} clip-path='url(#b)'/>")), 6.0);
    // And the same around a group, whose box is that of all in it, however it is moved.
    let two = "<rect width='6' height='20'/><rect width='6' height='20' transform='translate(6)'/>";
    let group = format!("{boxed}<g clip-path='url(#b)' transform='translate(4)'>{two}</g>");
    near(wide(&group), 6.0);
    // A box without a height is no box.
    near(
        wide(&format!(
            "{boxed}<path d='M0 10H20' stroke='red' stroke-width='9' clip-path='url(#b)'/>"
        )),
        0.0,
    );
    // Overlapping shapes in a group do not show twice through its edge.
    let half = "<clipPath id='c'><rect x='9.5' width='1' height='20'/></clipPath>";
    for times in [1, 9] {
        let shapes = format!("{red}/>").repeat(times);
        near(wide(&format!("{half}<g clip-path='url(#c)'>{shapes}</g>")), 1.0);
    }
    let mask = |attributes: &str, inside: &str| {
        middle(&format!("<mask id='m' {attributes}>{inside}</mask>"), "mask='url(#m)'")
    };
    let white = |own: &str| format!("<rect width='20' height='20' fill='white' {own}/>");
    near(mask("", &white("")), 20.0);
    near(mask("", &white("width='5'").replacen("width='20' ", "", 1)), 5.0);
    near(mask("", &white("opacity='.5'")), 20.0 * 128.0 / 255.0);
    near(mask("", &white("fill='x'").replace("fill='white'", "")), 0.0);
    near(mask("mask-type='alpha'", &white("").replace("white", "black")), 20.0);
    near(mask("maskUnits='userSpaceOnUse' x='2' width='7'", &white("")), 7.0);
    near(mask("x='.25' width='.25'", &white("")), 5.0);
    near(mask("maskContentUnits='objectBoundingBox'", &white("").replace("'20'", "'.25'")), 0.0);
    near(mask("width='0'", &white("")), 0.0);
    near(mask("height='0'", &white("")), 0.0);
    near(mask("height='.25' y='.4'", &white("")), 20.0);
    // One that has no colour is masked by none; a layer's own opacity counts once.
    near(
        middle(
            "<mask id='m'>W</mask>".replace('W', &white("")).as_str(),
            "mask='url(#m)' opacity='.5'",
        ),
        20.0 * 128.0 / 255.0,
    );
    near(mask("", ""), 0.0);
    near(mask("mask='url(#m)'", &white("")), 20.0);
    // Green is lighter than blue.
    let light = |colour: &str| mask("", &white("").replace("white", colour)) / 20.0;
    assert!((light("lime") - 0.7154).abs() < 0.01 && (light("blue") - 0.0721).abs() < 0.01);
}

#[test]
fn layers_blend_with_what_is_under_them() {
    let on = |under: &str, own: &str| {
        pixel(&format!(
            "<rect width='20' height='20' fill='{under}'/><rect width='20' height='20' {own}/>"
        ))
    };
    let blend = |mode: &str| {
        on("rgb(200,100,50)", &format!("fill='rgb(100,200,50)' style='mix-blend-mode:{mode}'"))
    };
    for (mode, [r, g, b]) in [
        ("normal", [100, 200, 50]),
        ("nonsense", [100, 200, 50]),
        ("multiply", [78, 78, 10]),
        ("screen", [222, 222, 90]),
        ("darken", [100, 100, 50]),
        ("lighten", [200, 200, 50]),
        ("difference", [100, 100, 0]),
        ("exclusion", [143, 143, 80]),
        ("hard-light", [157, 188, 20]),
        ("overlay", [188, 157, 20]),
        ("color-dodge", [255, 255, 62]),
        ("color-burn", [115, 57, 0]),
        ("plus-lighter", [255, 255, 100]),
    ] {
        let got = blend(mode);
        let far = got.iter().zip([r, g, b, 255]).any(|(a, b)| a.abs_diff(b) > 1);
        assert!(!far, "{mode}: {got:?}");
    }
    // The modes that mix the three colours, and the one with roots: worked out apart, by the formulas
    // of W3C's Compositing and Blending 1.
    let modes = ["soft-light", "hue", "saturation", "color", "luminosity"];
    for (under, above, all) in [
        (
            "200,100,50",
            "100,200,50",
            [[191, 134, 26], [71, 171, 21], [200, 100, 50], [71, 171, 21], [229, 129, 79]],
        ),
        (
            "40,250,10",
            "250,240,20",
            [[98, 252, 2], [186, 178, 0], [45, 246, 16], [186, 178, 0], [170, 255, 158]],
        ),
        (
            "10,20,250",
            "255,255,120",
            [[36, 63, 250], [48, 48, 0], [24, 30, 159], [48, 48, 0], [238, 239, 255]],
        ),
        (
            "90,90,90",
            "30,200,120",
            [[45, 125, 87], [90, 90, 90], [90, 90, 90], [0, 139, 74], [140, 140, 140]],
        ),
    ] {
        for (mode, [r, g, b]) in modes.into_iter().zip(all) {
            let got = on(
                &format!("rgb({under})"),
                &format!("fill='rgb({above})' style='mix-blend-mode:{mode}'"),
            );
            let far = got.iter().zip([r, g, b, 255]).any(|(a, b)| a.abs_diff(b) > 1);
            assert!(!far, "{mode} of {above} on {under}: {got:?}, not {r} {g} {b}");
        }
    }
    // Where neither covers all, each shows by itself too.
    for (mode, expected) in [
        ("multiply", [141, 114, 37, 194]),
        ("soft-light", [176, 132, 42, 194]),
        ("hue", [138, 143, 41, 194]),
    ] {
        let got = pixel(&format!(
            "<rect width='20' height='20' fill='rgb(200,100,50)' fill-opacity='.6'/>\
             <rect width='20' height='20' fill='rgb(100,200,50)' fill-opacity='.4' \
             style='mix-blend-mode:{mode}'/>"
        ));
        let far = got.iter().zip(expected).any(|(a, b)| a.abs_diff(b) > 2);
        assert!(!far, "{mode}: {got:?}, not {expected:?}");
    }
    // Only a style may ask for it.
    assert_eq!(on("red", "fill='blue' mix-blend-mode='multiply'"), [0, 0, 255, 255]);
    // In a group apart there is nothing under it.
    let apart = "<rect width='20' height='20' fill='red'/><g style='isolation:isolate'>\
                 <rect width='20' height='20' fill='lime' style='mix-blend-mode:multiply'/></g>";
    assert_eq!(pixel(apart), [0, 255, 0, 255]);
}

/// Clip paths and masks that lead back to themselves, and those that are a tree: 2^40 of them.
#[test]
fn clips_and_masks_within_each_other_come_to_an_end() {
    for tag in ["clipPath", "mask"] {
        let own = if tag == "mask" { "mask" } else { "clip-path" };
        let rect = |name: &str| {
            format!("<rect width='20' height='20' fill='white' {own}='url(#{name})'/>")
        };
        let two = format!("<{tag} id='a'>{}</{tag}><{tag} id='b'>{}</{tag}>", rect("b"), rect("a"));
        assert!((wide(&format!("{two}{}", rect("a"))) - 20.0).abs() < 0.05, "{tag}");
        let mut all = format!("<{tag} id='n0'><rect width='1' height='1'/></{tag}>");
        for i in 1..40 {
            let before = rect(&format!("n{}", i - 1)).repeat(2);
            all = [all, format!("<{tag} id='n{i}'>{before}</{tag}>")].concat();
        }
        let file = svg(
            "width='20' height='20'",
            &format!("<rect width='20' height='20'/>{all}{}", rect("n39")),
        );
        let limits = Limits { max_work: 1 << 24, ..Limits::default() };
        let (image, work) = draw(&file, limits);
        assert!(!image.unwrap().complete && work < 1 << 25, "{tag}: {work}");
    }
}

/// Every element bringing in the one before, twice: 2^40 rectangles in 4 KB.
#[test]
fn a_bomb_of_uses_ends_at_its_work_and_shows_a_part() {
    let mut inside =
        "<rect width='20' height='20' fill='red'/><g id='u0'><rect width='1' height='1'/></g>"
            .to_owned();
    for i in 1..40 {
        let before = format!("<use xlink:href='#u{}'/>", i - 1);
        inside = [inside, format!("<g id='u{i}'>{before}{before}</g>")].concat();
    }
    let limits = Limits { max_work: 1 << 22, ..Limits::default() };
    let (image, work) = draw(&svg("width='20' height='20'", &inside), limits);
    let image = image.unwrap();
    assert!(!image.complete);
    assert_eq!(at(&image, 10, 10), RED);
    assert!(work < (1 << 22) + (1 << 20), "{work}");
}

#[test]
fn uses_that_bring_themselves_in_are_left_out() {
    let green = "<rect width='20' height='20' fill='green'/>";
    for (loop_, drawn) in [
        ("<g id='a'><use xlink:href='#a'/>G</g>", true),
        ("<g id='a'>G<use xlink:href='#b'/></g><g id='b'><use xlink:href='#a'/></g>", true),
        ("<use id='a' xlink:href='#a'/>", false),
        ("<use id='a' xlink:href='#b'/><use id='b' xlink:href='#a'/>", false),
    ] {
        let expected = if drawn { GREEN } else { NOTHING };
        assert_eq!(pixel(&loop_.replace('G', green)), expected, "{loop_}");
    }
}

#[test]
fn each_limit_holds_at_its_value() {
    let red = "<rect width='20' height='20' fill='red'/>";
    let file = |inside: &str| svg("width='20' height='20'", inside);
    let limits = Limits::default();
    // Elements: the outermost, and two.
    let two = Limits { max_elements: 3, ..limits };
    let image = draw(&file(&format!("<g/>{red}")), two).0.unwrap();
    assert!(image.complete && at(&image, 10, 10) == RED);
    let image = draw(&file(&format!("<g/><g/>{red}")), two).0.unwrap();
    assert!(!image.complete && at(&image, 10, 10) == NOTHING);
    // Depth.
    let deep = |n: usize| file(&format!("{}{red}{}", "<g>".repeat(n), "</g>".repeat(n)));
    let three = Limits { max_depth: 4, ..limits };
    let image = draw(&deep(2), three).0.unwrap();
    assert!(image.complete && at(&image, 10, 10) == RED);
    let image = draw(&deep(3), three).0.unwrap();
    assert!(!image.complete && at(&image, 10, 10) == NOTHING);
    // The deepest there may be by default, all of them with a layer: no stack or memory runs out.
    let deepest = "<svg><g opacity='0.99'>".repeat(400);
    let image = draw(&file(&deepest), limits).0.unwrap();
    assert!(!image.complete);
    // Layers: without one the parts show through each other.
    let faint = "<g opacity='.5'><g opacity='.5'><rect width='20' height='20' fill='red'/></g></g>";
    let image = draw(&file(faint), limits).0.unwrap();
    assert!(image.complete && at(&image, 10, 10)[3] == 64, "{:?}", at(&image, 10, 10));
    let image = draw(&file(faint), Limits { max_layers: 1, ..limits }).0.unwrap();
    assert!(!image.complete && at(&image, 10, 10)[3] == 128);
}

#[test]
fn work_is_counted_and_enough_is_enough() {
    let inside = "<style>rect { fill: red }</style><g opacity='.5'><rect width='9' height='9'/></g>\
                  <circle r='9' stroke='red' stroke-dasharray='1 2'/>";
    let file = svg("width='20' height='20'", inside);
    let (whole, work) = draw(&file, Limits::default());
    let whole = whole.unwrap();
    assert!(whole.complete);
    for part in 0..=20 {
        let max_work = work * part / 20;
        let (image, spent) = draw(&file, Limits { max_work, ..Limits::default() });
        match image {
            // (The last of the work is done whatever is left: just under all of it is enough.)
            Ok(image) => {
                assert!(image.complete == (image == whole) && (part < 20 || image.complete));
                assert!(part > 10 || !image.complete);
            }
            Err(error) => assert!(error == Error::WorkLimit && part < 20, "{error}"),
        }
        // (Turning what is there into a picture is done, and counted, whatever is left.)
        assert!(spent <= work + 4 * 400 * 9, "{spent} of {work}");
    }
    // What is only read counts too, and ends at the limit.
    let long = svg("", &format!("<!--{}-->", "-x".repeat(500_000)));
    let (image, spent) = draw(&long, Limits { max_work: 1_100_000, ..Limits::default() });
    assert_eq!(image, Err(Error::WorkLimit));
    assert!(spent < 1_300_000, "{spent}");
    let mut twice = 5;
    probe(file.as_bytes(), Limits::default(), &mut twice).unwrap();
    assert!(twice > 5 && twice < work);
}

#[test]
fn a_value_that_is_wrong_hides_none_said_before_it() {
    let red = |file: &str| {
        assert_eq!(at(&draw(file, Limits::default()).0.unwrap(), 10, 10), RED, "{file}");
    };
    let rect = |own: &str| {
        svg("width='20' height='20' fill='none'", &format!("<rect width='20' height='20' {own}/>"))
    };
    for wrong in ["color(display-p3 1 0 0)", "nonsense", "#12", "rgb(1,2)", "url(#x) nonsense"] {
        red(&rect(&format!("style='fill:#f00;fill:{wrong}'")));
        red(&rect(&format!("fill='#f00' style='fill:{wrong}'")));
        let sheet = format!(
            "<style>rect{{fill:red}} rect{{fill:{wrong}}}</style><rect width='20' height='20'/>"
        );
        red(&svg("width='20' height='20' fill='none'", &sheet));
    }
    let faint =
        "style='fill:red;opacity:1;opacity:much;display:inline;visibility:visible;visibility:no'";
    red(&rect(faint));
}

#[test]
fn values_may_have_names() {
    let of = |outer: &str, inside: &str| {
        let file = svg(&format!("width='20' height='20' {outer}"), inside);
        at(&draw(&file, Limits::default()).0.unwrap(), 10, 10)
    };
    let rect = |own: &str| format!("<rect width='20' height='20' {own}/>");
    // One that is not known is what comes after it, which may have a name in it too, and commas.
    assert_eq!(of("fill='none'", &rect("fill='var(--a, #f00)'")), RED);
    assert_eq!(of("fill='none'", &rect("style='fill:var(--a,rgb(255,0,0))'")), RED);
    assert_eq!(of("fill='none'", &rect("style='fill:var(--a, var(--b, red))'")), RED);
    // One that is known is that of the nearest that says it.
    let group = "<g style='--a: green'>";
    assert_eq!(of("style='--a:red'", &rect("fill='var(--a, blue)'")), RED);
    assert_eq!(of("style='--a:red'", &format!("{group}{}</g>", rect("fill='var(--a)'"))), GREEN);
    let sheet = "<style>:root{--main:red} rect{fill:var(--main)}</style>";
    assert_eq!(of("", &format!("{sheet}{}", rect(""))), RED);
    // A name within one is that of where it was said, not of where it is used.
    let within = format!("<g style='--b:blue'>{}</g>", rect("fill='var(--a)'"));
    assert_eq!(of("style='--a:var(--b);--b:red'", &within), RED);
    // One that comes to nothing leaves what is inherited, not what was said before it.
    assert_eq!(of("fill='red'", &rect("style='fill:green;fill:var(--none)'")), RED);
    assert_eq!(of("fill='red' style='--a:var(--b);--b:var(--a)'", &rect("fill='var(--a)'")), RED);
}

#[test]
fn what_lies_over_itself_is_no_thicker() {
    let ink = |file: &str| -> f64 {
        let image = draw(&svg("width='20' height='20'", file), Limits::default()).0.unwrap();
        image.raster.samples().chunks(4).map(|p| f64::from(p[3]) / 255.0).sum()
    };
    // There and back, or three times over: as much ink as once, which is its length times its width.
    for width in ["0.4", "1.3", "2.6"] {
        let of = |path: &str| {
            ink(&format!("<path d='{path}' stroke='#000' fill='none' stroke-width='{width}'/>"))
        };
        let once = of("M3 4L16 17");
        let expected = 13.0 * 2f64.sqrt() * width.parse::<f64>().unwrap();
        assert!((once - expected).abs() < 0.2, "{once}, {expected}");
        assert!(
            (of("M3 4L16 17L3 4") - once).abs() < 0.3,
            "{width}: {} {once}",
            of("M3 4L16 17L3 4")
        );
        assert!((of("M3 4L16 17L3 4L16 17") - once).abs() < 0.3, "{width}");
    }
    // A shape drawn twice is itself, and by the other rule nothing.
    let star = "M10 1.3L15.2 17.1L1.7 7.4H18.3L4.8 17.1Z";
    let once = ink(&format!("<path d='{star}'/>"));
    assert!((ink(&format!("<path d='{star}{star}'/>")) - once).abs() < 0.2);
    assert!(ink(&format!("<path fill-rule='evenodd' d='{star}{star}'/>")) < 0.2);
}

#[test]
fn named_values_take_no_more_memory_than_work_allows() {
    // A thousand names for each of many elements: refused long before they are all kept.
    let names = (0..1000).map(|i| format!("--a{i}:red;")).collect::<Vec<_>>().concat();
    let rects = "<rect width='9' height='9'/>".repeat(20_000);
    let file = svg("width='20' height='20'", &format!("<style>*{{{names}}}</style>{rects}"));
    assert!(draw(&file, Limits::default()).0.is_err());
}

#[test]
fn groups_within_groups_are_seen() {
    let rect = "<rect x='5' y='5' width='10' height='10' fill='red'/>";
    let file =
        svg("width='20' height='20'", &format!("<g opacity='.99'><g opacity='.99'>{rect}</g></g>"));
    let image = draw(&file, Limits::default()).0.unwrap();
    assert!(at(&image, 5, 5)[3] > 240 && at(&image, 14, 14)[3] > 240);
    assert_eq!(at(&image, 4, 4)[3], 0);
}

#[test]
fn a_group_seen_through_keeps_its_colours() {
    // Each of the four by itself: none has a part of its neighbour's.
    let rect =
        "<rect width='20' height='20' fill='#ff00c8'/><rect width='20' height='9' fill='#01fe64'/>";
    for of in (15..=255u8).step_by(5) {
        let opacity = f64::from(of) / 255.0;
        let file = svg("width='20' height='20'", &format!("<g opacity='{opacity}'>{rect}</g>"));
        let image = draw(&file, Limits::default()).0.unwrap();
        for (y, colour) in [(15, [255, 0, 200]), (4, [1, 254, 100])] {
            let [r, g, b, a] = at(&image, 10, y);
            assert_eq!(a, of);
            for (v, expected) in [r, g, b].into_iter().zip(colour) {
                let apart = f64::from(v.abs_diff(expected));
                assert!(apart <= 128.0 / f64::from(of) + 1.0, "{of}: {v}, not {expected}");
            }
        }
    }
}

#[test]
fn endless_dashes_are_drawn_as_far_as_they_are_seen() {
    let line = |dashes: &str| {
        let line = format!(
            "<path d='M0 10H1e9' stroke='#000' stroke-width='6' stroke-dasharray='{dashes}'/>"
        );
        draw(&svg("width='20' height='20'", &line), Limits::default())
    };
    // Finer than any pixel: half of each is covered, or a quarter.
    for (dashes, share) in [("0.00001 0.00001", 128), ("0.000003 0.000009", 64)] {
        let (image, work) = line(dashes);
        let image = image.unwrap();
        assert!(image.complete && work < 1 << 20, "{work}");
        for x in 1..19 {
            assert!(at(&image, x, 10)[3].abs_diff(share) < 6, "{:?}", at(&image, x, 10));
        }
    }
    let (image, work) = line("4 4");
    let image = image.unwrap();
    assert!(image.complete && work < 1 << 20, "{work}");
    assert_eq!([2, 6, 10, 14, 18].map(|x| at(&image, x, 10)[3]), [255, 0, 255, 0, 255]);
}

#[test]
fn a_shape_with_too_many_points_is_left_out_and_no_other() {
    let curves = "C1e6 1e6 -1e6 5 5 5".repeat(20_000);
    let round = "fill='none' stroke='red' stroke-linejoin='round' stroke-width='1e6'";
    let after = "<rect width='20' height='20' fill='#008000'/>";
    let file = svg("width='20' height='20'", &format!("<path {round} d='M0 0{curves}'/>{after}"));
    let image = draw(&file, Limits { max_work: 1 << 40, ..Limits::default() }).0.unwrap();
    assert!(!image.complete);
    assert_eq!(at(&image, 10, 10), GREEN);
}
