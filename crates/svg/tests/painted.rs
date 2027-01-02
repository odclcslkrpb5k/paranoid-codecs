//! Patterns, markers and pictures, to the pixel; and files made to do harm with them.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::disallowed_methods,
    reason = "a test: small pictures compared, where a failure is a test failure"
)]

use paranoid_svg::{Error, Image, Limits, NoFonts, Size, render};

fn try_draw(inside: &str, limits: Limits, work: &mut u64) -> Result<Image, Error> {
    let file =
        format!("<svg xmlns='http://www.w3.org/2000/svg' width='40' height='40'>{inside}</svg>");
    render(file.as_bytes(), Size::new(40, 40).unwrap(), &NoFonts, limits, work)
}

fn draw(inside: &str) -> Image {
    let image = try_draw(inside, Limits::default(), &mut 0).unwrap();
    assert!(image.complete, "{inside}");
    image
}

fn at(image: &Image, x: usize, y: usize) -> [u8; 4] {
    image.raster.samples()[(y * 40 + x) * 4..][..4].try_into().unwrap()
}

/// The first pixels of a row, each as a letter: red, green, blue, white, or `.` for nothing.
fn row(image: &Image, y: usize, len: usize) -> String {
    let letter = |x| match at(image, x, y) {
        [255, 0, 0, 255] => 'r',
        [0, 128, 0, 255] => 'g',
        [0, 0, 255, 255] => 'b',
        [255, 255, 255, 255] => 'w',
        [_, _, _, 0] => '.',
        _ => '?',
    };
    (0..len).map(letter).collect()
}

const ALL: &str = "width='40' height='40'";

#[test]
fn a_tile_is_laid_over_and_over() {
    let of = |pattern: &str, shape: &str| {
        draw(&format!(
            "<pattern id='p' {pattern}><rect width='2' height='2' fill='red'/>\
             <rect x='2' y='2' width='1' height='1' fill='blue'/></pattern><rect {shape} fill='url(#p)'/>"
        ))
    };
    let user = "patternUnits='userSpaceOnUse' width='4' height='3'";
    let image = of(user, ALL);
    assert_eq!([row(&image, 0, 10), row(&image, 2, 10)], ["rr..rr..rr", "..b...b..."]);
    assert_eq!(row(&image, 3, 10), "rr..rr..rr");
    // From where it says, which its content goes along with.
    let image = of(&format!("{user} x='1' y='1'"), ALL);
    assert_eq!([row(&image, 0, 10), row(&image, 1, 10)], ["...b...b..", ".rr..rr..r"]);
    // In parts of the shape's box; and its content too.
    let image = of("width='.25' height='.5'", "x='4' width='16' height='8'");
    assert_eq!(row(&image, 0, 16), "....rr..rr..rr..");
    let image = draw(
        "<pattern id='p' width='.5' height='1' patternContentUnits='objectBoundingBox'>\
         <rect width='.25' height='1' fill='red'/></pattern><rect x='4' width='16' height='8' fill='url(#p)'/>",
    );
    assert_eq!(row(&image, 0, 21), "....rrrr....rrrr.....");
    let image = of(&format!("{user} patternTransform='scale(2)'"), ALL);
    assert_eq!(row(&image, 0, 10), "rrrr....rr");
    // Its parts may be others', and those of no size paint nothing, so that what comes after `url` does.
    let image = draw(
        "<pattern id='a' href='#b' width='4' height='4'/><pattern id='b' patternUnits='userSpaceOnUse' \
         width='9' height='9'><rect width='2' height='4' fill='red'/></pattern><rect width='40' height='40' fill='url(#a)'/>",
    );
    assert_eq!(row(&image, 0, 10), "rr..rr..rr");
    let image = draw(
        "<pattern id='p' width='0' height='1'/><rect width='9' height='9' fill='url(#p) green'/>",
    );
    assert_eq!(row(&image, 0, 10), "ggggggggg.");
}

#[test]
fn markers_stand_on_corners() {
    let of = |marker: &str, path: &str| {
        draw(&format!(
            "<marker id='m' markerWidth='2' markerHeight='2' {marker}><rect width='9' height='9' fill='red'/></marker>\
             <path fill='none' {path}/>"
        ))
    };
    let path = "d='M5 5H15V15H25'";
    let image = of("", &format!("{path} marker-start='url(#m)'"));
    assert_eq!(
        [row(&image, 5, 20), row(&image, 7, 20)],
        [".....rr.............", "...................."]
    );
    let image = of("", &format!("{path} marker-mid='url(#m)'"));
    assert_eq!(
        [row(&image, 5, 30), row(&image, 15, 30)],
        ["...............rr.............", "...............rr............."]
    );
    let image = of("refX='1' refY='1'", &format!("{path} marker-end='url(#m)'"));
    assert_eq!(
        [row(&image, 14, 30), row(&image, 16, 30)],
        ["........................rr....", ".............................."]
    );
    // As wide as the stroke says, or by itself; and all of what is in it, if it may be seen.
    let image = of("", &format!("{path} stroke-width='3' marker-start='url(#m)'"));
    assert_eq!(row(&image, 10, 15), ".....rrrrrr....");
    let image = of(
        "markerUnits='userSpaceOnUse'",
        &format!("{path} stroke-width='3' marker-start='url(#m)'"),
    );
    assert_eq!([row(&image, 5, 10), row(&image, 7, 10)], [".....rr...", ".........."]);
    let image = of("overflow='visible'", &format!("{path} marker-start='url(#m)'"));
    assert_eq!(row(&image, 13, 15), ".....rrrrrrrrr.");
    // Down, it is turned by a quarter: from the corner to the left.
    let image = of("orient='auto'", "d='M10 10V20' marker-start='url(#m)'");
    assert_eq!(row(&image, 11, 15), "........rr.....");
    let image = of("orient='auto-start-reverse'", "d='M10 10V20' marker-start='url(#m)'");
    assert_eq!(row(&image, 9, 15), "..........rr...");
    let image = of("orient='.5turn'", "d='M10 10V20' marker-start='url(#m)'");
    assert_eq!(row(&image, 9, 15), "........rr.....");
    // A closed path ends where it began, turned half way between both ways: up and to the right here.
    let image = of("orient='auto' refX='1' refY='1'", "d='M10 10V20H20V10Z' marker-end='url(#m)'");
    assert_eq!(at(&image, 9, 9)[3] > 0, at(&image, 10, 10)[3] > 0);
}

#[test]
fn markers_and_uses_take_the_colours_around_them() {
    let image = draw(
        "<marker id='m' markerWidth='2' markerHeight='2'><rect width='1' height='2' fill='context-stroke'/>\
         <rect x='1' width='1' height='2' fill='context-fill'/></marker>\
         <path d='M5 5h.001' fill='blue' stroke='green' marker-end='url(#m)'/>",
    );
    assert_eq!(row(&image, 6, 8).trim_start_matches('.'), "gb.");
    let image = draw(
        "<defs><rect id='r' width='4' height='4' fill='context-fill'/></defs><use href='#r' fill='red'/>\
         <use href='#r' x='4' fill='blue'/><rect x='8' width='4' height='4' fill='context-fill'/>",
    );
    assert_eq!(row(&image, 0, 12), "rrrrbbbb....");
    // A gradient goes over all that the `use` brings in, not over each part.
    let image = draw(
        "<linearGradient id='l'><stop offset='.5' stop-color='red'/><stop offset='.5' stop-color='blue'/></linearGradient>\
         <defs><g id='g'><rect width='4' height='4' fill='context-fill'/><rect x='4' width='4' height='4' \
         fill='context-fill'/></g></defs><use href='#g' fill='url(#l)'/>",
    );
    assert!(row(&image, 0, 8).starts_with("rrr") && row(&image, 0, 8).ends_with("bbb"));
}

fn base64(data: &[u8]) -> String {
    let digits: Vec<char> =
        ('A'..='Z').chain('a'..='z').chain('0'..='9').chain(['+', '/']).collect();
    let of = |three: &[u8]| {
        let v = three.iter().fold(0u32, |v, &b| v << 8 | u32::from(b)) << (8 * (3 - three.len()));
        let known = (0..=three.len()).map(|i| digits[(v >> (18 - 6 * i) & 63) as usize]);
        known.chain(std::iter::repeat_n('=', 3 - three.len())).collect::<String>()
    };
    data.chunks(3).map(of).collect()
}

/// Deflate's way of not compressing: blocks as they are.
fn stored(data: &[u8]) -> Vec<u8> {
    let last = data.len().div_ceil(60_000).max(1) - 1;
    let block = |(i, data): (usize, &[u8])| {
        let len = data.len() as u16;
        [&[u8::from(i == last)][..], &len.to_le_bytes(), &(!len).to_le_bytes(), data].concat()
    };
    data.chunks(60_000).enumerate().flat_map(block).collect()
}

/// An RGBA PNG.
fn png(width: u32, height: u32, pixels: &[[u8; 4]]) -> Vec<u8> {
    let crc = |data: &[u8]| {
        !data.iter().fold(!0u32, |crc, &b| {
            (0..8).fold(
                crc ^ u32::from(b),
                |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 },
            )
        })
    };
    let chunk = |kind: &[u8], data: &[u8]| {
        let body = [kind, data].concat();
        [&(data.len() as u32).to_be_bytes()[..], &body, &crc(&body).to_be_bytes()].concat()
    };
    let rows: Vec<u8> =
        pixels.chunks(width as usize).flat_map(|row| [vec![0], row.concat()].concat()).collect();
    let (a, b) = rows.iter().fold((1u32, 0u32), |(a, b), &v| {
        let a = (a + u32::from(v)) % 65521;
        (a, (b + a) % 65521)
    });
    let data = [&[0x78, 1][..], &stored(&rows), &(b << 16 | a).to_be_bytes()].concat();
    let head = [&width.to_be_bytes()[..], &height.to_be_bytes(), &[8, 6, 0, 0, 0]].concat();
    [
        &b"\x89PNG\r\n\x1a\n"[..],
        &chunk(b"IHDR", &head),
        &chunk(b"IDAT", &data),
        &chunk(b"IEND", &[]),
    ]
    .concat()
}

const R: [u8; 4] = [255, 0, 0, 255];
const B: [u8; 4] = [0, 0, 255, 255];
const W: [u8; 4] = [255; 4];

#[test]
fn a_picture_fills_the_place_it_is_given() {
    let file = base64(&png(2, 1, &[R, B]));
    let of = |own: &str| draw(&format!("<image {own} href='data:image/png;base64,{file}'/>"));
    assert_eq!(row(&of("x='3' y='1'"), 1, 7), "...rb..", "as large as it is");
    let sharp = "image-rendering='pixelated'";
    let image = of(&format!("width='8' height='4' {sharp}"));
    assert_eq!([row(&image, 0, 10), row(&image, 3, 10)], ["rrrrbbbb.."; 2]);
    // One side gives the other; in the middle of a place of another shape, or cut to it.
    assert_eq!(row(&of(&format!("width='8' {sharp}")), 3, 10), "rrrrbbbb..");
    let image = of(&format!("width='8' height='8' {sharp}"));
    assert_eq!([row(&image, 1, 9), row(&image, 2, 9)], [".........", "rrrrbbbb."]);
    let cut = format!("width='4' height='4' preserveAspectRatio='xMinYMin slice' {sharp}");
    assert_eq!(row(&of(&cut), 0, 9), "rrrr.....");
    let wide = format!("width='8' height='8' preserveAspectRatio='none' {sharp}");
    assert_eq!(row(&of(&wide), 7, 9), "rrrrbbbb.");
    // Smooth, it goes from one colour to the other, and is whole at its edges.
    let image = of("width='8' height='4'");
    assert_eq!((at(&image, 0, 0), at(&image, 7, 3)), (R, B));
    let middle = at(&image, 3, 1);
    assert!(middle[0] > 100 && middle[2] > 50 && middle[3] == 255, "{middle:?}");
    assert_eq!(row(&of("width='0' height='4'"), 0, 4), "....");
}

#[test]
fn a_picture_made_smaller_is_the_average_of_what_it_was() {
    // A board of single pixels, eight to one.
    let clear = [255, 0, 0, 0];
    let board: Vec<[u8; 4]> =
        (0..64 * 64).map(|i| if (i + i / 64) % 2 == 0 { W } else { [0, 0, 0, 255] }).collect();
    let faint: Vec<[u8; 4]> = (0..64 * 64).map(|i| if i % 2 == 0 { B } else { clear }).collect();
    let of = |pixels: &[[u8; 4]]| {
        let file = base64(&png(64, 64, pixels));
        draw(&format!("<image width='8' height='8' href='data:;base64,{file}'/>"))
    };
    let (board, faint) = (of(&board), of(&faint));
    for i in 0..8 {
        assert!(at(&board, i, i)[0].abs_diff(128) <= 1 && at(&board, i, i)[3] == 255);
        // Clear pixels have no colour, whatever the file says it is.
        assert_eq!(at(&faint, i, i)[..3], [0, 0, 255]);
        assert!(at(&faint, i, i)[3].abs_diff(128) <= 1);
    }
}

#[test]
fn a_drawing_may_carry_another() {
    let inner = "<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'><rect width='2' height='4' fill='red'/></svg>";
    let escaped = inner
        .replace('%', "%25")
        .replace('<', "%3c")
        .replace('>', "%3E")
        .replace('\'', "%27")
        .replace('#', "%23");
    let image =
        draw(&format!("<image x='2' width='8' height='8' href='data:image/svg+xml,{escaped}'/>"));
    assert_eq!(row(&image, 7, 12), "..rrrr......");
    let image = draw(&format!(
        "<image href='data:image/svg+xml;charset=utf-8;base64,\n {}'/>",
        base64(inner.as_bytes())
    ));
    assert_eq!(row(&image, 3, 6), "rr....");
    // Compressed: with every part a header may have, and the check after it.
    let head =
        [&[0x1F, 0x8B, 8, 0x1E, 0, 0, 0, 0, 0, 0, 3, 0, 1, 2, 3][..], b"name\0remark\0", &[9, 9]]
            .concat();
    let zipped = [head, stored(inner.as_bytes()), vec![0; 8]].concat();
    let image = draw(&format!("<image href='data:;base64,{}'/>", base64(&zipped)));
    assert_eq!(row(&image, 3, 6), "rr....");
}

#[test]
fn nothing_outside_the_file_is_looked_for_and_damage_is_said() {
    let whole = |href: &str| {
        let image = try_draw(
            &format!("<image width='9' height='9' href='{href}'/>"),
            Limits::default(),
            &mut 0,
        );
        image.unwrap().complete
    };
    for href in [
        "/etc/passwd",
        "file:///etc/passwd",
        "http://127.0.0.1/",
        "a.png",
        "//host/a",
        "data:",
        "data:,",
        "data:;base64,!!!",
        "data:;base64,iVBORw0KGgo=",
        "data:image/png;base64,AAAA",
        "data:;base64,H4sI",
    ] {
        assert!(!whole(href), "{href}");
    }
    // As much of it as there is.
    let file = png(2, 2, &[R, R, R, R]);
    let cut = base64(&file[..file.len() - 24]);
    let image = try_draw(&format!("<image href='data:;base64,{cut}'/>"), Limits::default(), &mut 0)
        .unwrap();
    assert!(!image.complete && row(&image, 0, 3) == "rr.");
}

/// What paranoid-font writes for a letter coloured round a point; SVG has none such.
#[test]
fn colours_go_round_a_point() {
    let of = |more: &str| {
        draw(&format!(
            "<sweepGradient id='g' gradientUnits='userSpaceOnUse' cx='20' cy='20' {more}>\
             <stop offset='0' stop-color='#000'/><stop offset='1' stop-color='#fff'/>\
             </sweepGradient><rect {ALL} fill='url(#g)'/>"
        ))
    };
    // A little past each quarter of a turn: to the right, below, to the left, above.
    let around =
        |image: &Image| [(39, 20), (19, 39), (0, 19), (20, 0)].map(|(x, y)| at(image, x, y)[0]);
    let near = |found: [u8; 4], expected: [u8; 4], what: &str| {
        let far = found.iter().zip(expected).any(|(a, b)| a.abs_diff(b) > 3);
        assert!(!far, "{what}: {found:?}, not {expected:?}");
    };
    near(around(&of("x1='0' x2='1'")), [1, 65, 129, 193], "all the way round");
    near(around(&of("x1='1' x2='0'")), [254, 190, 126, 62], "the other way");
    near(around(&of("x1='.25' x2='.75'")), [0, 2, 129, 255], "half of it");
    near(around(&of("x1='0' x2='.5' spreadMethod='repeat'")), [2, 130, 2, 130], "twice");
    near(around(&of("x1='0' x2='.5' spreadMethod='reflect'")), [2, 130, 253, 125], "and back");
    near(around(&of("x1='.4' x2='.4'")), [0, 0, 255, 255], "at once");
}

#[test]
fn a_jpeg_in_four_inks_has_their_colours() {
    // Cyan 133, magenta 138, yellow 143 and black 148, as Adobe stores them: how much is not there.
    let plain = "data:;base64,/9j/7gAOQWRvYmUAZAAAAAAA/9sAQwABAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEB \
        AQEBAQEBAQEBAQEBAQEBAQEBAQEB/8AAFAgACAAIBAERAAIRAAMRAAQRAP/EABYAAAMAAAAAAAAAAAAAAAAAAAYH \
        CP/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAOBAEAAgADAAQAAD8AKDQPhUD/2Q==";
    // The same with a colour profile, which is not read: about right, and it says so.
    let profiled = "data:;base64,/9j/4gAUSUNDX1BST0ZJTEUAAQFub25l/+4ADkFkb2JlAGQAAAAAAP/bAEMAAQEBAQEBAQEBAQEBAQEBAQEBAQEB \
        AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAf/AABQIAAgACAQBEQACEQADEQAEEQD/ \
        xAAWAAADAAAAAAAAAAAAAAAAAAAGBwj/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/9oADgQBAAIAAwAEAAA/ACg0D4VA \
        /9k=";
    for (href, left_out) in [(plain, false), (profiled, true)] {
        let inside = format!("<image width='8' height='8' href='{href}'/>");
        let image = try_draw(&inside, Limits::default(), &mut 0).unwrap();
        assert_eq!(at(&image, 3, 3), [77, 80, 83, 255]);
        assert_eq!((image.missing.left_out, image.complete), (left_out, !left_out));
    }
}

#[test]
fn what_is_missing_says_why() {
    let of = |inside: &str, limits: Limits| {
        let image = try_draw(inside, limits, &mut 0).unwrap();
        assert_eq!(image.complete, image.missing.is_nothing(), "{inside}");
        (image.missing.damaged, image.missing.limited, image.missing.left_out)
    };
    let picture = |href: &str| format!("<image width='9' height='9' href='{href}'/>");
    let data = |bytes: &[u8]| picture(&format!("data:;base64,{}", base64(bytes)));
    let (damaged, limited, left_out) =
        ((true, false, false), (false, true, false), (false, false, true));
    let good = png(2, 2, &[R, R, R, R]);
    let inner = "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>";
    let within = |inside: &str| data(format!("{inner}{inside}</svg>").as_bytes());
    // A stream within gzip that ends early, and one that is whole but for its drawing.
    let zipped = |bytes: &[u8]| [&[0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 3][..], bytes].concat();
    let whole = stored(format!("{inner}</svg>").as_bytes());
    let all = Limits::default();
    for (inside, limits, why) in [
        ("<rect width='9' height='9'/>".to_owned(), all, (false, false, false)),
        (data(&good), all, (false, false, false)),
        (data(&zipped(&whole)), all, (false, false, false)),
        // In another file, of a kind that is not read, and letters without a font.
        (picture("beside.svg"), all, left_out),
        (picture("http://example.org/a.png"), all, left_out),
        (data(b"BM and so on"), all, left_out),
        ("<text>a</text>".to_owned(), all, left_out),
        (within("<text>a</text>"), all, left_out),
        (within(&picture("beside.svg")), all, left_out),
        // Not what it says it is, or not all of it.
        ("<g><rect".to_owned(), all, damaged),
        (picture("data:"), all, damaged),
        (picture("data:;base64,!!!"), all, damaged),
        (data(&good[..20]), all, damaged),
        (data(&good[..good.len() - 24]), all, damaged),
        (data(b"\xFF\xD8\xFF"), all, damaged),
        (data(b"GIF89a"), all, damaged),
        (data(b"RIFF\x04\0\0\0WEBP"), all, damaged),
        (data(b"<svg"), all, damaged),
        (within("<g"), all, damaged),
        (data(&zipped(&whole[..whole.len() - 6])), all, damaged),
        (data(&zipped(b"")), all, (true, false, true)),
        // Sound, and more than there may be.
        (data(&good), Limits { max_pixels: 3, ..all }, limited),
        (within("<g/>"), Limits { max_depth: 4, ..all }, limited),
        ("<g/>".repeat(9), Limits { max_elements: 5, ..all }, limited),
        ("<g>".repeat(9) + &"</g>".repeat(9), Limits { max_depth: 5, ..all }, limited),
        // More than one of them.
        (picture("beside.svg") + "<g><rect", all, (true, false, true)),
    ] {
        // (A limit on pixels is one on the whole picture as well.)
        if limits.max_pixels == 3 {
            let size = Size::new(1, 1).unwrap();
            let file = format!("<svg xmlns='http://www.w3.org/2000/svg'>{inside}</svg>");
            let image = render(file.as_bytes(), size, &NoFonts, limits, &mut 0).unwrap();
            assert!(image.missing.limited && !image.missing.damaged && !image.missing.left_out);
            continue;
        }
        assert_eq!(of(&inside, limits), why, "{inside}");
    }
    let (mut work, busy) = (0, "<rect width='9' height='9'/>".repeat(400));
    try_draw(&busy, all, &mut work).unwrap();
    assert_eq!(of(&busy, Limits { max_work: work * 3 / 4, ..all }), limited);
}

/// What a bomb comes to: it ends, having spent no more than it may, and says it is not whole.
fn bomb(inside: &str, max_work: u64) {
    let mut work = 0;
    let limits = Limits { max_work, ..Limits::default() };
    let image = try_draw(inside, limits, &mut work).unwrap();
    assert!(!image.complete && work <= max_work + (1 << 20), "{work}");
}

#[test]
fn bombs_of_tiles_markers_and_pictures_end_at_their_work() {
    // Each tile painted with the next, twice.
    let tile = |i: u32| {
        let rect = format!("<rect width='30' height='30' fill='url(#p{})'/>", i + 1);
        format!(
            "<pattern id='p{i}' patternUnits='userSpaceOnUse' width='30' height='30'>{rect}{rect}</pattern>"
        )
    };
    let tiles: Vec<String> = (0..40).map(tile).collect();
    bomb(&format!("{}<rect width='40' height='40' fill='url(#p0)'/>", tiles.concat()), 1 << 26);
    // Markers on the corners of markers.
    let marker = |i: u32| {
        format!(
            "<marker id='m{i}' overflow='visible'><path d='M0 0h1v1h1' marker-start='url(#m{0})' \
             marker-mid='url(#m{0})' marker-end='url(#m{0})'/></marker>",
            i + 1
        )
    };
    let markers: Vec<String> = (0..60).map(marker).collect();
    bomb(&format!("{}<path d='M9 9h9' marker-start='url(#m0)'/>", markers.concat()), 1 << 26);
    // A drawing within a drawing, and so on, each with a level fewer.
    let mut inner = "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><rect width='9' height='9'/></svg>".to_owned();
    for _ in 0..12 {
        inner = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><image href='data:;base64,{}'/></svg>",
            base64(inner.as_bytes())
        );
    }
    bomb(&format!("<image href='data:;base64,{}'/>", base64(inner.as_bytes())), 1 << 32);
    // One that says it is far larger than it is.
    let mut huge = png(1, 1, &[R]);
    huge.splice(16..24, [0, 1, 0, 0, 0, 1, 0, 0]);
    bomb(&format!("<image width='9' height='9' href='data:;base64,{}'/>", base64(&huge)), 1 << 32);
}

#[test]
fn a_picture_is_read_once_however_often_it_is_shown() {
    let file = base64(&png(60, 60, &[W; 3600]));
    let work = |times: usize| {
        let mut work = 0;
        let uses = "<use href='#i'/>".repeat(times);
        let one = format!("<image id='i' width='6' height='6' href='data:;base64,{file}'/>");
        try_draw(&format!("{one}{uses}"), Limits::default(), &mut work).unwrap();
        work
    };
    assert!(work(100) - work(1) < 99 * 3600 * 4, "{} {}", work(100), work(1));
}

#[test]
fn tiles_that_lead_back_to_themselves_are_passed_over_there() {
    let user = "patternUnits='userSpaceOnUse' width='40' height='40'";
    let image = draw(&format!(
        "<pattern id='a' {user}><rect {ALL} fill='red'/><rect width='9' height='9' fill='url(#b)'/></pattern>\
         <pattern id='b' {user}><rect {ALL} fill='blue'/><rect {ALL} fill='url(#a)'/></pattern><rect {ALL} fill='url(#a)'/>"
    ));
    assert_eq!(row(&image, 0, 12), "bbbbbbbbbrrr");
}

#[test]
fn a_large_tile_is_no_larger_than_the_picture() {
    let work = |side: &str| {
        let mut work = 0;
        let file = format!(
            "<pattern id='p' patternUnits='userSpaceOnUse' width='{side}' height='{side}'><rect width='9' \
             height='9' fill='red'/></pattern><rect width='40' height='40' fill='url(#p)'/>"
        );
        let image = try_draw(&file, Limits::default(), &mut work).unwrap();
        (work, image.complete)
    };
    let (small, whole) = work("80");
    assert!(whole);
    for huge in ["2000", "1e9", "1e300"] {
        let (work, whole) = work(huge);
        assert!(!whole && work < 2 * small, "{huge}: {work}, not {small}");
    }
}

/// An address of a file among resvg's.
fn carried(name: &str) -> String {
    let file = std::fs::read(std::path::Path::new("/opt/resvg-resources").join(name)).unwrap();
    format!("data:;base64,{}", base64(&file))
}

#[test]
fn what_may_be_done_is_told_to_every_reader() {
    // Each of these is larger than may be, takes more work than there is, or both.
    let clear = png(300, 200, &vec![[9, 9, 9, 9]; 60_000]);
    let noise: String = (0..3000)
        .map(|i| ["<g opacity='.5'>", "<rect width='99' height='99'/>", "</g>"][i % 3])
        .collect();
    let drawing =
        format!("<svg xmlns='http://www.w3.org/2000/svg' width='99' height='99'>{noise}</svg>");
    let files = [
        format!("data:;base64,{}", base64(&clear[..])),
        carried("image.png"),
        carried("image.jpg"),
        carried("image.gif"),
        format!("data:;base64,{}", base64(drawing.as_bytes())),
    ];
    for (i, href) in files.iter().enumerate() {
        let file = format!("<image width='40' height='40' href='{href}'/>");
        let mut whole = 0;
        assert!(try_draw(&file, Limits::default(), &mut whole).unwrap().complete, "{i}");
        // Wherever the work runs out, no more is done but to write out the picture: a
        // reader told nothing would go on to its end.
        for part in 1..16 {
            let max_work = whole / 16 * part;
            let mut work = 0;
            let image = try_draw(&file, Limits { max_work, ..Limits::default() }, &mut work);
            assert!(image.is_err() || !image.unwrap().complete, "{i}, {part}");
            // (The drawing within has a picture of its own.)
            let written = 40 * 40 * 4 * if i == 4 { 2 } else { 1 };
            assert!(work <= max_work + written, "{i}: {work}, for {max_work} of {whole}");
        }
        // (A drawing has the size it is asked for, so pixels say nothing of it.)
        if i < 4 {
            let limits = Limits { max_pixels: 2000, ..Limits::default() };
            assert!(!try_draw(&file, limits, &mut 0).unwrap().complete, "{i}: too many pixels");
        }
    }
    // Layers within count with those around.
    let groups = |n: usize| {
        format!("{}<rect width='9' height='9'/>{}", "<g opacity='.5'>".repeat(n), "</g>".repeat(n))
    };
    let of = |outside: usize, inside: usize| {
        let inner = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>{}</svg>",
            groups(inside)
        );
        let image = format!("<image href='data:;base64,{}'/>", base64(inner.as_bytes()));
        let file =
            format!("{}{image}{}", "<g opacity='.5'>".repeat(outside), "</g>".repeat(outside));
        try_draw(&file, Limits::default(), &mut 0).unwrap().complete
    };
    assert!(of(3, 3) && !of(6, 6));
}

#[test]
fn a_picture_shown_at_two_sizes_is_right_at_both() {
    let board: Vec<[u8; 4]> = (0..256).map(|i| if (i + i / 16) % 2 == 0 { R } else { B }).collect();
    let href = format!("data:;base64,{}", base64(&png(16, 16, &board)));
    let image = draw(&format!(
        "<defs><image id='i' width='16' height='16' href='{href}'/></defs><use href='#i' transform='scale(.25)'/>\
         <use href='#i' x='10'/>"
    ));
    assert_eq!(row(&image, 0, 16).trim_start_matches('?'), "......rbrbrb");
    // Two in turn are each read once.
    let work = |times: usize| {
        let one = |id: &str| format!("<image id='{id}' width='6' height='6' href='{href}'/>");
        let uses = "<use href='#a'/><use href='#b'/>".repeat(times);
        let mut work = 0;
        try_draw(
            &format!("<defs>{}{}</defs>{uses}", one("a"), one("b")),
            Limits::default(),
            &mut work,
        )
        .unwrap();
        work
    };
    assert!(work(41) - work(1) < 80 * (href.len() as u64 * 8), "{} {}", work(41), work(1));
}

#[test]
fn small_rules_of_tiles_and_markers_hold() {
    // Too wide alone is too large already; and nothing is painted by one without a height.
    let of = |own: &str| {
        let file = format!(
            "<pattern id='p' patternUnits='userSpaceOnUse' {own}><rect width='2' height='40' fill='red'/></pattern>\
             <rect width='40' height='40' fill='url(#p)'/>"
        );
        try_draw(&file, Limits::default(), &mut 0).unwrap()
    };
    assert!(!of("width='900' height='4'").complete && !of("width='4' height='900'").complete);
    for none in
        ["width='4' height='0'", "width='0' height='4'", "width='-4' height='4'", "width='4'"]
    {
        assert_eq!(row(&of(none), 0, 4), "....", "{none}");
    }
    let line = "<pattern id='p' width='.5' height='1'><rect width='9' height='9' fill='red'/></pattern>\
                <path d='M0 5H30' stroke='url(#p) green' stroke-width='4'/>";
    assert_eq!(row(&draw(line), 5, 4), "gggg", "a box without a height has no parts");
    // About a place of its own.
    let image = of("width='4' height='40' patternTransform='scale(-1 1)' transform-origin='1 0'");
    assert_eq!(row(&image, 0, 8), "rr..rr..");
    let marker = |own: &str| {
        draw(&format!(
            "<marker id='m' {own}><rect width='9' height='9' fill='red'/></marker>\
             <path fill='none' d='M20 5V9' marker-start='url(#m)'/>"
        ))
    };
    for none in ["markerWidth='0'", "markerHeight='0'", "markerWidth='-1'", "viewBox='0 0 0 5'"] {
        assert_eq!(row(&marker(none), 6, 40).trim_matches('.'), "", "{none}");
    }
    // What is around says what `currentColor` is, too.
    let image = draw(
        "<defs><g id='g' color='blue'><rect width='4' height='4' fill='context-fill'/></g></defs>\
         <g color='red'><use href='#g' fill='currentColor'/></g>",
    );
    assert_eq!(row(&image, 0, 5), "rrrr.");
}

/// What costs time again for each shape is paid for at each, wherever it was said.
#[test]
fn what_is_said_once_is_paid_for_wherever_it_is_used() {
    let work = |around: &str, each: &str| {
        let mut work = 0;
        let file = format!("{around}{}</g>", each.repeat(100));
        try_draw(&file, Limits::default(), &mut work).unwrap();
        work
    };
    let line = "<path d='M0 0h9'/>";
    let dashes = |spaces: usize| {
        work(&format!("<g stroke='red' stroke-dasharray='1{}1'>", " ".repeat(spaces)), line)
    };
    assert!(dashes(10_000) - dashes(1) > 8 * 100 * 9_999);
    let gradient = |how: &str| {
        let stops = "<stop stop-color='#123'/><stop offset='1' stop-color='#fed'/>";
        let around = format!(
            "<linearGradient id='l' color-interpolation='{how}'>{stops}</linearGradient><g>"
        );
        work(&around, "<rect width='1' height='1' fill='url(#l)'/>")
    };
    // (Three powers for each of 1,024 colours.)
    assert!(gradient("linearRGB") - gradient("sRGB") > 50 * 100 * 1024);
}
