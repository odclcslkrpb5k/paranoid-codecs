//! What resvg's drawings do not say: sizes, damage, limits, and files made to do harm.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    reason = "a test: built files, where a failure is a test failure"
)]

use paranoid_svg::{Error, Image, Info, Limits, Size, probe, render};

const HEAD: &str =
    "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink'";

fn svg(attributes: &str, inside: &str) -> String {
    format!("{HEAD} {attributes}>{inside}</svg>")
}

fn draw(file: &str, limits: Limits) -> (Result<Image, Error>, u64) {
    let mut work = 0;
    let image = render(file.as_bytes(), Size::new(20, 20).unwrap(), limits, &mut work);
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
        let drawn = render(data, size, Limits::default(), &mut 0).unwrap_err();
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
    let image = render(&data, Size::new(20, 20).unwrap(), Limits::default(), &mut 0).unwrap();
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
    let mut twice = 5;
    probe(file.as_bytes(), Limits::default(), &mut twice).unwrap();
    assert!(twice > 5 && twice < work);
}
