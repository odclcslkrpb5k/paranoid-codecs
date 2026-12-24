//! Text, with a font made here whose letters are boxes: where each is painted can be told to the pixel.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: a built font, where a failure is a test failure"
)]

use paranoid_svg::{
    Error, Family, Font, Fonts, Image, Library, Limits, NoFonts, Query, Size, render,
};
use std::cell::Cell;

/// A box from the baseline up, `width` by `height` in thousandths.
fn boxed(width: i16, height: i16) -> Vec<u8> {
    let words = |v: &[i16]| v.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<_>>();
    // One contour of four points; no instructions; all on the line, their places in words.
    let mut out = words(&[1, 0, 0, width, height, 3, 0]);
    out.extend([1, 1, 1, 1]);
    out.extend(words(&[0, width, 0, -width]));
    out.extend(words(&[0, 0, height, 0]));
    out
}

/// A font of 1000 units: `A` is a full box, `B` half as wide, `C` half as high; `x` as `A`; and a space.
/// A letter it does not have is a small box, as in most fonts. `A` before `B` is 500 closer (`kern`). The baseline is at the foot of the box.
fn font(family: &str, bold: bool, letters: &str) -> Vec<u8> {
    let glyphs = [boxed(250, 250), vec![], boxed(1000, 1000), boxed(500, 1000), boxed(1000, 500)];
    let advances = [1000u16, 1000, 1000, 500, 1000];
    let (mut glyf, mut loca) = (Vec::new(), vec![0u32]);
    for glyph in &glyphs {
        glyf.extend(glyph);
        loca.push(glyf.len() as u32);
    }
    let set = |table: &mut Vec<u8>, at: usize, v: i16| {
        table.splice(at..at + 2, v.to_be_bytes());
    };
    let mut head = vec![0; 54];
    set(&mut head, 18, 1000);
    set(&mut head, 50, 1);
    let mut maxp = vec![0, 0, 0x50, 0, 0, 0];
    set(&mut maxp, 4, 5);
    let mut hhea = vec![0; 36];
    set(&mut hhea, 4, 1000);
    set(&mut hhea, 6, 0);
    set(&mut hhea, 34, 5);
    let hmtx = advances.iter().flat_map(|a| [a.to_be_bytes(), [0, 0]].concat()).collect();
    let mut os2 = vec![0; 96];
    for (at, v) in [
        (0, 2),
        (4, if bold { 700 } else { 400 }),
        (6, 5),
        (16, 200),
        (24, 400),
        (28, 500),
        (86, 500),
    ] {
        set(&mut os2, at, v);
    }
    let mut post = vec![0; 32];
    set(&mut post, 8, -200);
    set(&mut post, 10, 200);
    let glyph = |c: char| match c {
        ' ' => 1u32,
        'B' | 'ب' => 3,
        'C' | '口' => 4,
        _ => 2,
    };
    // Format 12: a group for each letter.
    let mut cmap = [0u16, 1, 3, 10, 0, 12, 12, 0].map(u16::to_be_bytes).concat();
    let mut sorted: Vec<char> = letters.chars().collect();
    sorted.sort_unstable();
    for v in [16 + 12 * sorted.len() as u32, 0, sorted.len() as u32] {
        cmap.extend(v.to_be_bytes());
    }
    for c in sorted {
        cmap.extend([u32::from(c), u32::from(c), glyph(c)].map(u32::to_be_bytes).concat());
    }
    // `CC` is written as `A`, where nothing sets the two apart.
    let mut gsub = [1u16, 0, 10, 30, 44].map(u16::to_be_bytes).concat();
    gsub.extend([1u16, 0x4446, 0x4C54, 8, 4, 0, 0, 0xFFFF, 1, 0].map(u16::to_be_bytes).concat());
    gsub.extend([1u16, 0x6C69, 0x6761, 8, 0, 1, 0].map(u16::to_be_bytes).concat());
    gsub.extend(
        [1u16, 4, 4, 0, 1, 8, 1, 8, 1, 14, 1, 1, 4, 1, 4, 2, 2, 4].map(u16::to_be_bytes).concat(),
    );
    let kern = [0u16, 1, 0, 20, 1, 1, 6, 0, 0, 2, 3, (-500i16).cast_unsigned()]
        .map(u16::to_be_bytes)
        .concat();
    let mut name =
        [0u16, 1, 18, 3, 1, 0x409, 1, 2 * family.len() as u16, 0].map(u16::to_be_bytes).concat();
    name.extend(family.encode_utf16().flat_map(u16::to_be_bytes));
    let tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"GSUB", gsub),
        (b"OS/2", os2),
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"kern", kern),
        (b"loca", loca.iter().flat_map(|o| o.to_be_bytes()).collect()),
        (b"maxp", maxp),
        (b"name", name),
        (b"post", post),
    ];
    let mut out = [&[0, 1, 0, 0][..], &(tables.len() as u16).to_be_bytes(), &[0; 6]].concat();
    let mut at = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend(
            [&tag[..], &[0; 4], &(at as u32).to_be_bytes(), &(data.len() as u32).to_be_bytes()]
                .concat(),
        );
        at += data.len();
    }
    for (_, data) in tables {
        out.extend(data);
    }
    out
}

const ALL: &str = " ABCx";

fn try_with(fonts: &dyn Fonts, inside: &str, limits: Limits) -> Result<Image, Error> {
    let file = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' \
         width='100' height='40'><g font-family='Box' font-size='10'>{inside}</g></svg>"
    );
    render(file.as_bytes(), Size::new(100, 40).unwrap(), fonts, limits, &mut 0)
}

/// The boxes of one colour in a drawing 100 by 40: each run of painted pixels along the row `y`.
fn runs(image: &Image, y: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for x in 0..100 {
        if image.raster.samples()[(y * 100 + x) * 4 + 3] < 128 {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.1 == x => last.1 = x + 1,
            _ => out.push((x, x + 1)),
        }
    }
    out
}

fn draw(inside: &str) -> Image {
    let data = font("Box", false, ALL);
    let mut fonts = Library::new();
    fonts.add(&data).unwrap();
    let image = try_with(&fonts, inside, Limits::default()).unwrap();
    assert!(image.complete, "{inside}");
    image
}

/// The rows painted in the column `x`.
fn rows(image: &Image, x: usize) -> Vec<usize> {
    (0..40).filter(|y| image.raster.samples()[(y * 100 + x) * 4 + 3] >= 128).collect()
}

/// What is painted along the row 15 of a text at (20, 20), whose letters go from 10 to 20.
fn text(attributes: &str, inside: &str) -> Vec<(usize, usize)> {
    runs(&draw(&format!("<text y='20' {attributes}>{inside}</text>")), 15)
}

#[test]
fn letters_go_one_after_the_other() {
    assert_eq!(text("x='20'", "A"), [(20, 30)]);
    assert_eq!(text("x='20'", "A A"), [(20, 30), (40, 50)]);
    // `B` goes 5 closer to an `A` before it, unless told not to.
    assert_eq!(text("x='20'", "AB"), [(20, 30)]);
    assert_eq!(text("x='20' style='font-kerning:none'", "AB"), [(20, 35)]);
    assert_eq!(text("x='20' kerning='0'", "AB"), [(20, 35)]);
    let image = draw("<text x='20' y='20'>A</text>");
    assert_eq!(rows(&image, 25), (10..20).collect::<Vec<_>>());
    assert_eq!(rows(&draw("<text x='20' y='20'>C</text>"), 25), (15..20).collect::<Vec<_>>());
}

#[test]
fn white_space_is_one_space_and_none_at_the_ends() {
    assert_eq!(text("x='20'", "  \n A \t\n A  "), [(20, 30), (40, 50)]);
    assert_eq!(text("x='20' xml:space='preserve'", " A  A"), [(30, 40), (60, 70)]);
    assert_eq!(text("x='20'", "A <tspan> A</tspan>"), [(20, 30), (40, 50)]);
    // That at the end is not there for the anchor either.
    assert_eq!(text("x='50' text-anchor='end'", "\n A \n"), [(40, 50)]);
}

#[test]
fn an_anchor_is_at_the_beginning_middle_or_end() {
    assert_eq!(text("x='50' text-anchor='middle'", "AA"), [(40, 60)]);
    assert_eq!(text("x='50' text-anchor='end'", "AA"), [(30, 50)]);
    // For each part with a place of its own.
    assert_eq!(text("x='30 60' text-anchor='end'", "AA"), [(20, 30), (50, 60)]);
    assert_eq!(text("x='50' dx='0 -20' text-anchor='start'", "AA"), [(50, 70)]);
    // (The second is ten before the first: from its beginning to the first's end.)
    let image = draw("<text x='50' y='20' dx='0 -20'>AC</text>");
    assert_eq!((runs(&image, 12), runs(&image, 17)), (vec![(60, 70)], vec![(50, 70)]));
}

#[test]
fn characters_have_places_of_their_own() {
    assert_eq!(text("x='10 40'", "AAA"), [(10, 20), (40, 60)]);
    assert_eq!(text("x='10' dx='5 5'", "AA"), [(15, 25), (30, 40)]);
    assert_eq!(text("x='10' dx='0 1e'", "AA"), [(10, 30)], "a list that is wrong is none");
    let inside = "A<tspan x='50 70'>AA</tspan>A";
    assert_eq!(text("x='10 20 30'", inside), [(10, 20), (50, 60), (70, 90)]);
    // A quarter turn, about the letter's own place: a box from the baseline up lies to the right.
    let image = draw("<text x='20' y='20' rotate='90'>C</text>");
    assert_eq!((runs(&image, 25), rows(&image, 22)), (vec![(20, 25)], (20..30).collect()));
    let image = draw("<text x='20 40' y='20' rotate='90'>CC</text>");
    assert_eq!(runs(&image, 25), [(20, 25), (40, 45)], "the last angle is for all that follow");
}

#[test]
fn letters_with_places_of_their_own_are_not_joined() {
    assert_eq!(text("x='20'", "CC"), [(20, 30)]);
    let tops = |attributes: &str| {
        let image = draw(&format!("<text x='20' y='20' {attributes}>CC</text>"));
        rows(&image, 25)[0]
    };
    assert_eq!(tops(""), 10, "joined, as high as `A`");
    for apart in ["dx='0 1'", "dy='0 1'", "letter-spacing='1'"] {
        assert_eq!(tops(apart), 15, "{apart}");
    }
    assert_eq!(rows(&draw("<text x='20 30' y='20'>CC</text>"), 25)[0], 15);
    assert_eq!(rows(&draw("<text x='20' y='20 20'>CC</text>"), 25)[0], 15);
}

#[test]
fn lengths_are_of_the_letters_own_size() {
    let big = "<tspan font-size='20' x='1em' textLength='3em'>CA</tspan>";
    let image = draw(&format!("<text x='0' y='30'>{big}</text>"));
    assert_eq!(runs(&image, 25), [(20, 40), (60, 80)]);
    // Stretched to nothing it is as it was; and one letter alone is not set apart from anything.
    let none = "x='20' textLength='0' lengthAdjust='spacingAndGlyphs'";
    assert_eq!(text(none, "AA"), [(20, 40)]);
    assert_eq!(text("x='20' textLength='40'", "A"), [(20, 30)]);
}

#[test]
fn letters_and_words_are_set_apart() {
    assert_eq!(text("x='20' letter-spacing='5'", "AA"), [(20, 30), (35, 45)]);
    // Nothing after the last, for the anchor.
    assert_eq!(text("x='60' letter-spacing='5' text-anchor='end'", "AA"), [(35, 45), (50, 60)]);
    assert_eq!(text("x='20' word-spacing='5'", "A A"), [(20, 30), (45, 55)]);
    assert_eq!(text("x='20' textLength='40'", "AA"), [(20, 30), (50, 60)]);
    assert_eq!(text("x='20' textLength='40' lengthAdjust='spacingAndGlyphs'", "AA"), [(20, 60)]);
}

#[test]
fn lines_go_along_with_letters() {
    // Two high, about 2 below the line (21 to 23), 5 above it (14 to 16), and at the top.
    let rows_of = |line: &str| {
        let image = draw(&format!("<text x='20' y='20' text-decoration='{line}'>A A</text>"));
        rows(&image, 35)
    };
    assert_eq!(rows_of("underline"), [21, 22]);
    assert_eq!(rows_of("line-through"), [14, 15]);
    assert_eq!(rows_of("overline"), [9, 10]);
    assert_eq!(rows_of("overline underline"), [9, 10, 21, 22]);
    assert_eq!(rows_of("underline nonsense"), [0; 0]);
    // It has the colour of the element that asked, and one outline from end to end.
    let image = draw(
        "<text x='20' y='20' fill='red' text-decoration='underline'>A<tspan fill='blue'>A</tspan></text>",
    );
    let at = |x: usize, y: usize| image.raster.samples()[(y * 100 + x) * 4..][..4].to_vec();
    assert_eq!((at(35, 15), at(35, 21)), (vec![0, 0, 255, 255], vec![255, 0, 0, 255]));
    let image = draw(
        "<text x='20' y='20' fill='none' stroke='red' stroke-width='.2' text-decoration='underline'>  A A</text>",
    );
    let faint = |x: usize| image.raster.samples()[(21 * 100 + x) * 4 + 3];
    assert!(faint(30) == faint(35) && faint(40) == faint(35));
}

#[test]
fn text_is_moved_up_and_down() {
    let first = |attributes: &str| {
        let image = draw(&format!("<text x='20' y='20'><tspan {attributes}>C</tspan></text>"));
        rows(&image, 25).first().copied().unwrap()
    };
    assert_eq!(first(""), 15);
    assert_eq!(first("baseline-shift='super'"), 11);
    assert_eq!(first("baseline-shift='sub'"), 17);
    assert_eq!(first("baseline-shift='3'"), 12);
    assert_eq!(first("baseline-shift='-50%'"), 20);
    // The font goes from 0 to 1000: its top is 10 up, its middle 5; an `x` is 5 high.
    for (name, down) in
        [("text-before-edge", 10), ("central", 5), ("hanging", 8), ("mathematical", 5)]
    {
        assert_eq!(first(&format!("alignment-baseline='{name}'")), 15 + down, "{name}");
        assert_eq!(first(&format!("dominant-baseline='{name}'")), 15 + down, "{name}");
    }
    assert_eq!(first("dominant-baseline='hanging' alignment-baseline='alphabetic'"), 15);
}

#[test]
fn text_goes_along_a_path() {
    let along = |path: &str, attributes: &str, inside: &str| {
        draw(&format!(
            "<path id='p' d='{path}' {attributes}/><text><textPath xlink:href='#p' {inside}</textPath></text>"
        ))
    };
    let none = "fill='none'";
    assert_eq!(runs(&along("M20 20H60", none, ">AA"), 15), [(20, 40)]);
    assert_eq!(runs(&along("M20 20H60", none, "startOffset='10'>A"), 15), [(30, 40)]);
    assert_eq!(runs(&along("M20 20H60", none, "startOffset='50%'>A"), 15), [(40, 50)]);
    let long = "fill='none' pathLength='4'";
    assert_eq!(runs(&along("M20 20H60", long, "startOffset='1'>A"), 15), [(30, 40)]);
    // Letters whose middle is past the end are left out.
    assert_eq!(runs(&along("M20 20H60", none, ">AAAAAA"), 15), [(20, 60)]);
    assert_eq!(runs(&along("M20 20H60", none, "startOffset='-14'>A A"), 15), [(26, 36)]);
    // Down, letters lie on their backs: their tops to the right.
    assert_eq!(runs(&along("M20 5V35", none, ">C"), 10), [(20, 25)]);
    // On to the next line where one ends.
    assert_eq!(runs(&along("M20 20H30M50 20H60", none, ">AA"), 15), [(20, 30), (50, 60)]);
    // One that is not there takes its text with it.
    let lost = "<text x='20' y='20'>A<textPath xlink:href='#q'>AAA</textPath></text>";
    assert_eq!(runs(&draw(lost), 15), [(20, 30)]);
}

#[test]
fn text_cuts_out_and_takes_gradients_as_a_whole() {
    let image = draw(
        "<clipPath id='c'><text x='20 25' y='20' clip-rule='evenodd'>AA</text></clipPath>\
         <rect width='100' height='40' clip-path='url(#c)'/>",
    );
    assert_eq!(rows(&image, 22), (10..20).collect::<Vec<_>>());
    // The box is around all of the text's letters: half red, half blue, whatever part one is in.
    let image = draw(
        "<linearGradient id='g'><stop offset='.5' stop-color='red'/><stop offset='.5' stop-color='blue'/>\
         </linearGradient><text x='20' y='20' fill='url(#g)'>AA<tspan>AA</tspan></text>",
    );
    let at = |x: usize| image.raster.samples()[(15 * 100 + x) * 4..][..3].to_vec();
    assert_eq!((at(38), at(41)), (vec![255, 0, 0], vec![0, 0, 255]));
}

#[test]
fn the_nearest_font_is_found() {
    let files = [font("Box", false, ALL), font("Box", true, "B"), font("Other", false, "Aé")];
    let mut fonts = Library::new();
    for file in &files {
        fonts.add(file).unwrap();
    }
    fonts.set_generic(Family::Serif, "Other").unwrap();
    let data = |families: &[Family<'_>], weight: u16| {
        let query = Query { families, weight, width: 5, italic: false };
        let found = fonts.find(&query)?;
        files.iter().position(|file| std::ptr::eq(file.as_slice(), found.data))
    };
    assert_eq!(data(&[Family::Name("box")], 400), Some(0));
    assert_eq!(data(&[Family::Name("Box")], 700), Some(1));
    assert_eq!(data(&[Family::Name("Box")], 500), Some(0));
    assert_eq!(data(&[Family::Name("Box")], 600), Some(1));
    assert_eq!(data(&[Family::Name("Nowhere"), Family::Serif], 400), Some(2));
    assert_eq!(data(&[Family::Name("Nowhere")], 400), None);
    // Generic names are not those of families.
    let names = [
        ("serif", Family::Serif),
        ("sans-serif", Family::SansSerif),
        ("cursive", Family::Cursive),
        ("fantasy", Family::Fantasy),
        ("monospace", Family::Monospace),
        ("'serif x'", Family::Name("serif x")),
    ];
    for (name, family) in names {
        let seen = Seen(Cell::new(false), family);
        let inside = format!("<text font-family=\"{name}\">A</text>");
        try_with(&seen, &inside, Limits::default()).unwrap();
        assert!(seen.0.get(), "{name}");
    }
    fonts.set_default("Box").unwrap();
    let query = Query { families: &[], weight: 400, width: 5, italic: false };
    assert!(std::ptr::eq(fonts.find(&query).unwrap().data, files[0].as_slice()));
    // A character the font does not have comes from one that does.
    assert!(std::ptr::eq(fonts.with('é', &query).unwrap().data, files[2].as_slice()));
    let image = try_with(&fonts, "<text x='20' y='20'>é</text>", Limits::default()).unwrap();
    assert!(image.complete && runs(&image, 15) == [(20, 30)]);
    assert_eq!(Library::new().add(b"nonsense").err(), Some(Error::NoFont));
}

/// Says whether it was asked for one family.
struct Seen<'f>(Cell<bool>, Family<'f>);

impl Fonts for Seen<'_> {
    fn find(&self, query: &Query<'_>) -> Option<Font<'_>> {
        self.0.set(query.families == [self.1]);
        None
    }

    fn with(&self, _c: char, _query: &Query<'_>) -> Option<Font<'_>> {
        None
    }
}

/// `font` of another weight, width and slant.
fn styled(weight: u16, width: u16, italic: bool) -> Vec<u8> {
    let mut file = font("Box", false, ALL);
    let entry = file.windows(4).position(|tag| tag == b"OS/2").unwrap();
    let at = u32::from_be_bytes(file[entry + 8..entry + 12].try_into().unwrap()) as usize;
    file.splice(at + 4..at + 8, [weight.to_be_bytes(), width.to_be_bytes()].concat());
    file.splice(at + 62..at + 64, u16::from(italic).to_be_bytes());
    file
}

#[test]
fn width_goes_before_slant_and_slant_before_weight() {
    // CSS Fonts 3, 5.2: narrower first for normal and narrow, wider first for wide; lighter first below 400,
    // bolder first above 500, and between them what is up to 500, then lighter, then bolder.
    let nearest = |all: &[(u16, u16, bool)], (weight, width, italic): (u16, u16, bool)| {
        let files: Vec<Vec<u8>> = all.iter().map(|&(a, b, c)| styled(a, b, c)).collect();
        let mut fonts = Library::new();
        for file in &files {
            fonts.add(file).unwrap();
        }
        let query = Query { families: &[Family::Name("Box")], weight, width, italic };
        let found = fonts.find(&query).unwrap();
        all[files.iter().position(|file| std::ptr::eq(file.as_slice(), found.data)).unwrap()]
    };
    let widths = |all: [u16; 2], wanted: u16| {
        nearest(&all.map(|width| (400, width, false)), (400, wanted, false)).1
    };
    assert_eq!([widths([6, 2], 5), widths([5, 4], 5), widths([4, 1], 3)], [2, 5, 1]);
    assert_eq!([widths([5, 9], 6), widths([6, 7], 6), widths([5, 3], 7)], [9, 6, 5]);
    let weights = |all: [u16; 2], wanted: u16| {
        nearest(&all.map(|weight| (weight, 5, false)), (wanted, 5, false)).0
    };
    assert_eq!(
        [weights([100, 350], 300), weights([350, 100], 300), weights([400, 300], 300)],
        [100, 100, 300]
    );
    assert_eq!([weights([600, 900], 700), weights([500, 900], 600)], [900, 900]);
    assert_eq!(
        [weights([300, 500], 400), weights([300, 600], 400), weights([300, 450], 500)],
        [500, 300, 450]
    );
    assert_eq!(weights([600, 501], 450), 501);
    assert_eq!(nearest(&[(400, 5, false), (900, 5, true)], (400, 5, true)), (900, 5, true));
    assert_eq!(nearest(&[(400, 4, false), (400, 5, true)], (400, 5, false)), (400, 5, true));
}

/// Counts what it is asked.
struct Counting<'f>(&'f [u8], Cell<u32>, Cell<u32>);

impl Fonts for Counting<'_> {
    fn find(&self, _query: &Query<'_>) -> Option<Font<'_>> {
        self.1.set(self.1.get() + 1);
        Some(Font { data: self.0, index: 0 })
    }

    fn with(&self, _c: char, _query: &Query<'_>) -> Option<Font<'_>> {
        self.2.set(self.2.get() + 1);
        None
    }
}

#[test]
fn fonts_are_asked_for_once_and_no_more_than_work_allows() {
    let file = font("Box", false, ALL);
    let fonts = Counting(&file, Cell::new(0), Cell::new(0));
    let many = "<text x='20' y='20'>AéA é<tspan>é</tspan></text>".repeat(50);
    let image = try_with(&fonts, &many, Limits::default()).unwrap();
    assert!(!image.complete, "a letter no font has");
    assert_eq!((fonts.1.get(), fonts.2.get()), (1, 1));
    // Every letter another one that is missing: each question is paid for.
    let strange: String = (0x4E00..0x9000).filter_map(char::from_u32).collect();
    let fonts = Counting(&file, Cell::new(0), Cell::new(0));
    let limits = Limits { max_work: 1 << 26, ..Limits::default() };
    let image = try_with(&fonts, &format!("<text>{strange}</text>"), limits).unwrap();
    assert!(!image.complete && fonts.2.get() <= 256, "{}", fonts.2.get());
}

#[test]
fn text_from_right_to_left_is_seen_so() {
    // `ا` is as high as `A`, `ب` as wide as `B`; neither joins in this font.
    let file = font("Box", false, "ABC اب(");
    let mut fonts = Library::new();
    fonts.add(&file).unwrap();
    let seen = |attributes: &str, inside: &str| {
        let image = try_with(
            &fonts,
            &format!("<text y='20' {attributes}>{inside}</text>"),
            Limits::default(),
        );
        let image = image.unwrap();
        assert!(image.complete, "{inside}");
        (runs(&image, 12), runs(&image, 18))
    };
    // `C` is seen only in the lower row.
    let place = "x='20'";
    assert_eq!(seen(place, "اC"), (vec![(20, 30)], vec![(20, 40)]));
    let (upper, lower) = seen(place, "ا C");
    assert_eq!((upper, lower), (vec![(20, 30)], vec![(20, 30), (40, 50)]));
    // Two words from right to left: the first is on the right.
    let (upper, _) = seen(place, "<tspan font-size='10'>ا</tspan> <tspan fill='none'>ا</tspan>");
    assert_eq!(upper, [(40, 50)]);
    // What direction says: where a line begins, and the order of words of both kinds.
    let right = "x='60' direction='rtl'";
    assert_eq!(seen(right, "AA").0, [(40, 60)]);
    assert_eq!(seen(&format!("{right} text-anchor='end'"), "AA").0, [(60, 80)]);
    assert_eq!(seen(right, "A ا<tspan fill='none'>ا</tspan>").0, [(30, 40), (50, 60)]);
    let turned = "x='20' direction='rtl' unicode-bidi='bidi-override' text-anchor='end'";
    assert_eq!(seen(turned, "CAA"), (vec![(20, 40)], vec![(20, 50)]));
    // Shifts add up as letters are written: the second and third are moved, the first is not.
    let (upper, _) = seen("x='20' dx='0 -5'", "ااا");
    assert_eq!(upper, [(20, 40), (45, 55)]);
}

#[test]
fn text_from_top_to_bottom_lies_or_stands() {
    let file = font("Box", false, "ABC 口本");
    let mut fonts = Library::new();
    fonts.add(&file).unwrap();
    let seen = |attributes: &str, inside: &str| {
        let text = format!("<text writing-mode='tb' {attributes}>{inside}</text>");
        let image = try_with(&fonts, &text, Limits::default()).unwrap();
        assert!(image.complete, "{inside}");
        image
    };
    let (ten, twenty) = ((10..20).collect::<Vec<_>>(), (10..30).collect::<Vec<_>>());
    // The line goes through the middle of letters, which are ten high here.
    let image = seen("x='20' y='10'", "A本");
    assert_eq!(
        (runs(&image, 12), runs(&image, 28), rows(&image, 20)),
        (vec![(15, 25)], vec![(15, 25)], twenty.clone())
    );
    // One half as high lies on its side: its foot is on the left. One that stands has it below.
    let image = seen("x='20' y='10'", "C");
    assert_eq!((runs(&image, 12), rows(&image, 17)), (vec![(15, 20)], ten.clone()));
    let image = seen("x='20' y='10'", "口");
    assert_eq!((runs(&image, 17), rows(&image, 23)), (vec![(15, 25)], (15..20).collect()));
    // Anchors, spacing and lengths go down too, and shifts go where they say.
    let image = seen("x='20' y='20' text-anchor='middle'", "A本");
    assert_eq!(rows(&image, 20), twenty);
    let image = seen("x='20' y='30' text-anchor='end' letter-spacing='5'", "A本");
    assert_eq!(rows(&image, 20), (5..15).chain(20..30).collect::<Vec<_>>());
    let image = seen("x='20' y='10' textLength='25'", "A本");
    assert_eq!(rows(&image, 20), (10..20).chain(25..35).collect::<Vec<_>>());
    let image = seen("x='20' y='10' dx='0 5' dy='0 2'", "A本");
    assert_eq!((runs(&image, 15), runs(&image, 25)), (vec![(15, 25)], vec![(20, 30)]));
    // A line under it is on the left, from end to end.
    let image = seen("x='20' y='10' text-decoration='underline'", "A 本");
    assert_eq!(runs(&image, 25), [(12, 14)]);
}

#[test]
fn what_text_cannot_do_yet_it_says() {
    let file = font("Box", false, "ABC\u{A840}\u{A841}");
    let mut fonts = Library::new();
    fonts.add(&file).unwrap();
    let inside = "<text x='20' y='20'>\u{A840}\u{A841}</text>";
    assert!(!try_with(&fonts, inside, Limits::default()).unwrap().complete);
    // Without a font there is no text, and the picture is not whole.
    let image = try_with(&NoFonts, "<text x='20' y='20'>A</text>", Limits::default()).unwrap();
    assert!(!image.complete && runs(&image, 15).is_empty());
}

/// The fuzz targets use this font too. `BOX_WRITE=1` writes it anew.
#[test]
fn the_font_the_fuzzers_use_is_this_one() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fuzz/seeds/font/box");
    let made = [&[0, 0, b'A'][..], &font("Box", false, ALL)].concat();
    if std::env::var("BOX_WRITE").is_ok() {
        std::fs::write(path, &made).unwrap();
    }
    assert_eq!(std::fs::read(path).unwrap(), made);
}

/// Big-endian words.
fn words(all: &[u16]) -> Vec<u8> {
    all.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// A font with these tables besides its own.
fn with_tables(font: &[u8], more: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
    let number = |at: usize| u32::from_be_bytes(font[at..at + 4].try_into().unwrap()) as usize;
    let own = (0..count)
        .map(|i| 12 + 16 * i)
        .map(|at| (font[at..at + 4].to_vec(), font[number(at + 8)..][..number(at + 12)].to_vec()));
    let all: Vec<(Vec<u8>, Vec<u8>)> =
        own.chain(more.iter().map(|(tag, table)| (tag.to_vec(), table.clone()))).collect();
    let mut out = [&font[..4], &(all.len() as u16).to_be_bytes(), &[0; 6]].concat();
    let mut at = 12 + 16 * all.len();
    for (tag, table) in &all {
        let place = [at as u32, table.len() as u32].map(u32::to_be_bytes).concat();
        out.extend([&tag[..], &[0; 4], &place].concat());
        at += table.len();
    }
    for (_, table) in all {
        out.extend(table);
    }
    out
}

/// Red, green, blue and half-clear black.
fn palette() -> Vec<u8> {
    let colours = [[0, 0, 255, 255], [0, 128, 0, 255], [255, 0, 0, 255], [0, 0, 0, 128]].concat();
    [words(&[0, 4, 1, 4, 0, 14, 0]), colours].concat()
}

/// A paint whose offsets are to the paints after it, one after the other.
fn paint(head: &[u8], after: &[u8], inner: &[&[u8]]) -> Vec<u8> {
    let mut at = head.len() + 3 * inner.len() + after.len();
    let mut out = head.to_vec();
    if let [source, under] = inner {
        // (The one kind of two has its mode between them.)
        out.extend(&(at as u32).to_be_bytes()[1..]);
        out.extend(after);
        at += source.len();
        out.extend(&(at as u32).to_be_bytes()[1..]);
        return [out, source.to_vec(), under.to_vec()].concat();
    }
    out.extend(&(at as u32).to_be_bytes()[1..]);
    out.extend(after);
    [out, inner[0].to_vec()].concat()
}

/// `glyph`, filled with one colour of the palette.
fn solid(glyph: u16, entry: u16) -> Vec<u8> {
    let own = [&[2][..], &entry.to_be_bytes(), &0x4000u16.to_be_bytes()].concat();
    paint(&[10], &glyph.to_be_bytes(), &[&own])
}

/// `COLR` of version 1: `A` is this paint, and these are the layers it may name.
fn colours(of_a: &[u8], layers: &[Vec<u8>]) -> Vec<u8> {
    let bases = [&1u32.to_be_bytes()[..], &2u16.to_be_bytes(), &10u32.to_be_bytes(), of_a].concat();
    let mut list = (layers.len() as u32).to_be_bytes().to_vec();
    let mut at = 4 + 4 * layers.len();
    for layer in layers {
        list.extend((at as u32).to_be_bytes());
        at += layer.len();
    }
    list.extend(layers.concat());
    let mut head = words(&[1, 0, 0, 0, 0, 0, 0]);
    head.extend(34u32.to_be_bytes());
    head.extend((34 + bases.len() as u32).to_be_bytes());
    head.extend([0; 12]);
    [head, bases, list].concat()
}

/// The colours of the letter `A`, ten pixels a side at (10, 10): a row and a column of it and what is
/// around, as letters, and whether the picture is whole.
fn coloured(table: Vec<u8>) -> (String, String, bool) {
    let font = with_tables(&font("Box", false, ALL), &[(b"COLR", table), (b"CPAL", palette())]);
    let mut fonts = Library::new();
    fonts.add(&font).unwrap();
    let text = "<text x='10' y='20' fill='#0000fe'>A</text>";
    let image = try_with(&fonts, text, Limits::default()).unwrap();
    let letter = |x: usize, y: usize| match image.raster.samples()[(y * 100 + x) * 4..][..4] {
        [255, 0, 0, 255] => 'r',
        [0, 128, 0, 255] => 'g',
        [0, 0, 255, 255] => 'b',
        [0, 0, 254, 255] => 'o',
        [_, _, _, 0] => '.',
        _ => '?',
    };
    let row = (9..21).map(|x| letter(x, 15)).collect();
    (row, (9..21).map(|y| letter(15, y)).collect(), image.complete)
}

#[test]
fn letters_of_layers_have_the_palettes_colours() {
    // Version 0: `A` is all of itself in red, half its width in green, and half its height in its own.
    let table = [words(&[0, 1, 0, 14, 0, 20, 3, 2, 0, 3]), words(&[2, 0, 3, 1, 4, 0xFFFF])];
    assert_eq!(coloured(table.concat()), (".oooooooooo.".into(), ".rrrrrooooo.".into(), true));
}

#[test]
fn letters_of_paints_are_as_the_paints_say() {
    let red = solid(2, 0);
    assert_eq!(coloured(colours(&red, &[])).0, ".rrrrrrrrrr.");
    // Half as wide, moved by a quarter; made smaller about the middle; turned about it.
    let moved = paint(&[14], &words(&[250, 0]), &[&solid(3, 1)]);
    let seen = coloured(colours(&moved, &[])).0;
    assert!(seen.contains("ggggg") || seen.contains("gggg"), "{seen}");
    assert!(seen.starts_with("...") && seen.ends_with("..."), "{seen}");
    let smaller = paint(&[22], &words(&[0x2000, 500, 500]), &[&red]);
    let seen = coloured(colours(&smaller, &[]));
    assert!(
        seen.0.contains("rrrr") && seen.0.matches('r').count() <= 5 && seen.0 == seen.1,
        "{seen:?}"
    );
    // A quarter turn to the left puts the left half below.
    let turned = paint(&[26], &words(&[0x2000, 500, 500]), &[&solid(3, 1)]);
    assert_eq!(
        coloured(colours(&turned, &[])),
        (".gggggggggg.".into(), "......ggggg.".into(), true)
    );
    // Layers one on the other; and one glyph that is another's paint.
    let layers = [red.clone(), solid(3, 2)];
    let both = [&[1, 2][..], &0u32.to_be_bytes()].concat();
    assert_eq!(coloured(colours(&both, &layers)).0, ".bbbbbrrrrr.");
    // From red to blue at the middle; and round it, green within.
    let stops = |a: u16, b: u16| {
        let stop = |at: u16, entry: u16| words(&[at, entry, 0x4000]);
        [&[0, 0, 4][..], &stop(0, a), &stop(0x2000, a), &stop(0x2000, b), &stop(0x4000, b)].concat()
    };
    let across = paint(&[4], &words(&[0, 0, 1000, 0, 0, 1000]), &[&stops(0, 2)]);
    let across = paint(&[10], &2u16.to_be_bytes(), &[&across]);
    assert_eq!(
        coloured(colours(&across, &[])),
        (".rrrrrbbbbb.".into(), ".bbbbbbbbbb.".into(), true)
    );
    let round = paint(&[6], &words(&[500, 500, 0, 500, 500, 500]), &[&stops(1, 2)]);
    let round = paint(&[10], &2u16.to_be_bytes(), &[&round]);
    let (seen, _, whole) = coloured(colours(&round, &[]));
    assert!(
        whole && seen.starts_with(".b") && seen.contains("gggg") && seen.ends_with("b."),
        "{seen}"
    );
}

#[test]
fn paints_are_put_together_as_their_mode_says() {
    // The source is the left half in green, what is under it the lower half in blue; seen along the
    // row through the upper half, and the lower.
    let seen = |mode: u8| {
        let table = colours(&paint(&[32], &[mode], &[&solid(3, 1), &solid(4, 2)]), &[]);
        let font = with_tables(&font("Box", false, ALL), &[(b"COLR", table), (b"CPAL", palette())]);
        let mut fonts = Library::new();
        fonts.add(&font).unwrap();
        let image = try_with(&fonts, "<text x='10' y='20'>A</text>", Limits::default()).unwrap();
        assert!(image.complete, "{mode}");
        [(12, 12), (17, 12), (12, 17), (17, 17)]
            .map(|(x, y)| match image.raster.samples()[(y * 100 + x) * 4..][..4] {
                [0, 128, 0, 255] => 'g',
                [0, 0, 255, 255] => 'b',
                [0, 128, 255, 255] => '+',
                [0, 0, 0, 255] => 'x',
                [_, _, _, 0] => '.',
                _ => '?',
            })
            .iter()
            .collect::<String>()
    };
    for (mode, expected) in [
        (0, "...."),
        (1, "g.g."),
        (2, "..bb"),
        (3, "g.gb"),
        (4, "g.bb"),
        (5, "..g."),
        (6, "..b."),
        (7, "g..."),
        (8, "...b"),
        (9, "..gb"),
        (10, "g.b."),
        (11, "g..b"),
        (12, "g.+b"),
        (13, "g.+b"),
        (23, "g.xb"),
        (99, "...."),
    ] {
        assert_eq!(seen(mode), expected, "mode {mode}");
    }
}

#[test]
fn paints_that_go_on_without_end_are_cut_off() {
    // Layers that are the same layers again, 255 of them; and a glyph that is painted as itself.
    let itself = [&[1, 255][..], &0u32.to_be_bytes()].concat();
    let layers = vec![itself.clone(); 255];
    assert!(!coloured(colours(&itself, &layers)).2);
    let glyph = [&[11][..], &2u16.to_be_bytes()].concat();
    assert!(!coloured(colours(&glyph, &[])).2);
    // Put together with themselves over and over: each writes both parts twice.
    let mut both = solid(3, 1);
    for _ in 0..20 {
        both = paint(&[32], &[11], &[&both, &solid(4, 2)]);
    }
    assert!(!coloured(colours(&both, &[])).2);
    // Cut short anywhere they do no harm.
    let whole = colours(&paint(&[32], &[5], &[&solid(3, 1), &solid(4, 2)]), &[solid(2, 0)]);
    for len in 0..whole.len() {
        coloured(whole[..len].to_vec());
    }
}

#[test]
fn the_coloured_font_the_fuzzers_use_is_this_one() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fuzz/seeds/font/colours");
    let stops = [&[1, 0, 2][..], &words(&[0, 0, 0x4000, 0x2000, 2, 0x3000])].concat();
    let round = paint(&[6], &words(&[500, 500, 0, 400, 500, 500]), &[&stops]);
    let round = paint(&[10], &2u16.to_be_bytes(), &[&round]);
    let turned = paint(&[26], &words(&[0x1000, 500, 500]), &[&solid(3, 1)]);
    let layers = [&[1, 2][..], &0u32.to_be_bytes()].concat();
    let all = paint(&[32], &[9], &[&layers, &turned]);
    let table = colours(&all, &[round, solid(4, 3)]);
    let font = with_tables(&font("Colours", false, "A"), &[(b"COLR", table), (b"CPAL", palette())]);
    let made = [&[0, 0, b'A'][..], &font].concat();
    if std::env::var("BOX_WRITE").is_ok() {
        std::fs::write(path, &made).unwrap();
    }
    assert_eq!(std::fs::read(path).unwrap(), made);
}
