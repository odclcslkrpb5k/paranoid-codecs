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
        'C' => 4,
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
fn what_text_cannot_do_yet_it_says() {
    let file = font("Box", false, "ABC\u{D15}\u{D4D}");
    let mut fonts = Library::new();
    fonts.add(&file).unwrap();
    for inside in [
        "<text x='20' y='20'>\u{D15}\u{D4D}</text>",
        "<text x='20' y='20' writing-mode='tb'>A</text>",
    ] {
        assert!(!try_with(&fonts, inside, Limits::default()).unwrap().complete, "{inside}");
    }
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
