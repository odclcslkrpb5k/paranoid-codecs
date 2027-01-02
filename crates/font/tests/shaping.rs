//! Whole fonts against `HarfBuzz` (`hb-shape`), which browsers shape with: glyphs, ligatures, kerning and
//! widths of words made of every pair of letters, in each font of resvg's drawings. And what a file
//! says of itself.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::disallowed_methods,
    reason = "a test: real fonts and a reference, where a failure is a test failure"
)]

mod made;

use made::{data, table, with, words};
use paranoid_font::{Char, Error, Face, Fuel, Shaping};
use paranoid_unicode::{is_ignorable, is_mark};
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

/// A glyph: its number, the character it stands for, how far it moves the next, and where it stands.
type Seen = (u16, usize, i32, (i32, i32));

/// Each line as `HarfBuzz` shapes it.
fn harfbuzz(font: &str, lines: &[String], how: Shaping) -> Vec<Vec<Seen>> {
    let on = |tag: &str, on: bool| format!("{}{tag}", if on { "+" } else { "-" });
    let features = [
        on("liga", how.ligatures),
        on("clig", how.ligatures),
        on("kern", how.kerning),
        on("smcp", how.small_capitals),
    ];
    harfbuzz_with(font, lines, how, &features.join(","))
}

fn harfbuzz_with(font: &str, lines: &[String], how: Shaping, features: &str) -> Vec<Vec<Seen>> {
    let mut child = Command::new("hb-shape")
        .arg(Path::new("/opt/resvg-fonts").join(font))
        .args([
            "--no-glyph-names",
            "--output-format=json",
            "--cluster-level=1",
            "--remove-default-ignorables",
        ])
        .arg(format!("--script={}", str::from_utf8(&how.script).unwrap().replace("lao ", "laoo")))
        .arg(format!("--direction={}", if how.backward { "rtl" } else { "ltr" }))
        .arg(format!("--features={features}"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let input = lines.join("\n") + "\n";
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(output.status.success(), "hb-shape failed");
    let number = |object: &str, key: &str| -> i32 {
        let rest = object.split_once(&format!("\"{key}\":")).unwrap().1;
        let end = rest.find([',', '}']).unwrap_or(rest.len());
        rest.get(..end).unwrap().parse().unwrap()
    };
    let line = |line: &str| {
        let objects = line.split('{').skip(1);
        objects
            .map(|o| {
                let of = |key| number(o, key);
                (of("g") as u16, of("cl") as usize, of("ax"), (of("dx"), of("dy")))
            })
            .collect()
    };
    String::from_utf8(output.stdout).unwrap().lines().map(line).collect()
}

fn ours(face: &Face<'_>, line: &str, how: Shaping) -> Vec<Seen> {
    let text: Vec<Char> =
        line.chars().enumerate().map(|(cluster, c)| Char { c, cluster, apart: false }).collect();
    let glyphs = face.shape(&text, how, &mut Fuel::new(1 << 24)).unwrap();
    glyphs.into_iter().map(|g| (g.id, g.cluster, g.advance, g.offset)).collect()
}

const PLAIN: Shaping = Shaping {
    script: *b"latn",
    backward: false,
    ligatures: true,
    kerning: true,
    small_capitals: false,
    vertical: false,
};
const ARABIC: Shaping = Shaping { script: *b"arab", backward: true, ..PLAIN };

/// Compares every line, and says how many differ, with the first few.
fn compare(font: &str, lines: &[String], how: Shaping) {
    let data = data(font);
    let face = Face::parse(&data, 0).unwrap();
    let theirs = harfbuzz(font, lines, how);
    assert_eq!(theirs.len(), lines.len());
    let mut wrong = Vec::new();
    for (line, theirs) in lines.iter().zip(theirs) {
        // (Of marks on a letter, which is counted under which says nothing.)
        let under_letters = |mut glyphs: Vec<Seen>| {
            let all: Vec<char> = line.chars().collect();
            let marks: Vec<bool> = all.iter().map(|&c| is_mark(c) || is_ignorable(c)).collect();
            for glyph in &mut glyphs {
                while is_ignorable(all[glyph.1]) && glyph.1 + 1 < all.len() {
                    glyph.1 += 1;
                }
                while glyph.1 > 0 && marks[glyph.1] {
                    glyph.1 -= 1;
                }
            }
            glyphs
        };
        let (ours, theirs) = (under_letters(ours(&face, line, how)), under_letters(theirs));
        if ours != theirs {
            let codes: Vec<String> = line.chars().map(|c| format!("{:X}", u32::from(c))).collect();
            let at = ours
                .iter()
                .zip(&theirs)
                .position(|(a, b)| a != b)
                .unwrap_or(ours.len().min(theirs.len()));
            wrong.push(format!(
                "{} at {at}:\n   ours {:?}\n theirs {:?}",
                codes.join(" "),
                &ours[at.saturating_sub(1)..(at + 3).min(ours.len())],
                &theirs[at.saturating_sub(1)..(at + 3).min(theirs.len())],
            ));
        }
    }
    let few = wrong.iter().take(6).cloned().collect::<Vec<_>>().join("\n");
    assert!(wrong.is_empty(), "{font}: {} of {} differ:\n{few}", wrong.len(), lines.len());
}

const FONTS: [&str; 9] = [
    "NotoSans-Regular.ttf",
    "NotoSans-Bold.ttf",
    "NotoSans-Italic.ttf",
    "NotoSerif-Regular.ttf",
    "NotoMono-Regular.ttf",
    "SourceSansPro-Regular.ttf",
    "Yellowtail-Regular.ttf",
    "SedgwickAveDisplay-Regular.ttf",
    "MPLUS1p-Regular.ttf",
];

#[test]
fn every_pair_of_letters_is_shaped_as_harfbuzz_shapes_it() {
    let letters: Vec<char> = (' '..='~').chain("ÀÉßçñøþŁőπДя–’“€".chars()).collect();
    // Each letter before every other, a line for each.
    let mut lines: Vec<String> =
        letters.iter().map(|a| letters.iter().flat_map(|b| [*a, *b]).collect()).collect();
    lines.extend(
        ["office affliction fjord fi ffi ffl ff Tj ft", "AVATAR To We. Yo, P."].map(str::to_owned),
    );
    for font in FONTS {
        for (ligatures, kerning) in [(true, true), (false, true), (true, false)] {
            compare(font, &lines, Shaping { ligatures, kerning, ..PLAIN });
        }
    }
}

/// Words of some characters, by chance, but the same ones each time.
fn words_of(characters: &str, count: usize, longest: usize) -> Vec<String> {
    let characters: Vec<char> = characters.chars().collect();
    let seed = std::env::var("SEED").map_or(0, |v| v.parse::<u64>().unwrap() << 7);
    let mut state = 0x9E37_79B9_7F4A_7C15u64 ^ seed;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 20) as usize % below
    };
    (0..count)
        .map(|_| (0..=next(longest)).map(|_| characters[next(characters.len())]).collect())
        .collect()
}

#[test]
fn arabic_is_written_as_harfbuzz_writes_it() {
    let real = "السلام عليكم ورحمة الله وبركاته|بِسْمِ ٱللَّهِ ٱلرَّحْمَٰنِ ٱلرَّحِيمِ|الويب|مفتاح معايير|لا إله إلا الله|محمد|شُكْرًا|پاکستان زندہ باد|گچپژ|١٢٣٤|(ألف)|ﷺ|كتــاب|لآلئ";
    let real: Vec<String> = real.split('|').map(str::to_owned).collect();
    compare("Amiri-Regular.ttf", &real, ARABIC);
    let letters = "ابتثجحخدذرزسشصضطظعغفقكلمنهويىةءأإآؤئ";
    compare("Amiri-Regular.ttf", &words_of(letters, 3000, 9), ARABIC);
    let more = "ابتجدرسلمنهويةكع َُِّْٰٓٔۡلاا ۖـ\u{200D}\u{200C}";
    compare("Amiri-Regular.ttf", &words_of(more, 3000, 9), ARABIC);
}

#[test]
fn marks_stand_where_harfbuzz_puts_them() {
    let letters = "aeiouAEOInzgyjqlЕИОиоеαωη\u{300}\u{301}\u{302}\u{303}\u{308}\u{30A}\u{323}\u{327}\u{328}\u{331}\u{336}\u{306}\u{30C}\u{315}\u{31B}\u{345}éộǖ ";
    for font in [
        "NotoSans-Regular.ttf",
        "NotoSerif-Regular.ttf",
        "NotoSans-Italic.ttf",
        "SourceSansPro-Regular.ttf",
        "MPLUS1p-Regular.ttf",
    ] {
        compare(font, &words_of(letters, 1500, 9), PLAIN);
    }
}

#[test]
fn a_font_says_what_it_is() {
    let of = |name: &str| {
        let data = data(name);
        let face = Face::parse(&data, 0).unwrap();
        let mut families: Vec<String> = Vec::new();
        face.families(|name| families.push(name.collect()));
        families.sort();
        families.dedup();
        let (style, metrics) = (face.style(), face.metrics());
        (families, (style.weight, style.width, style.italic), metrics, face.units_per_em())
    };
    let (families, style, metrics, em) = of("NotoSans-Regular.ttf");
    assert_eq!((families, style, em), (vec!["Noto Sans".to_owned()], (400, 5, false), 1000));
    assert_eq!((metrics.ascent, metrics.descent, metrics.x_height), (1069, -293, 536));
    let (families, style, ..) = of("NotoSans-Black.ttf");
    assert!(families.contains(&"Noto Sans".to_owned()), "{families:?}");
    assert_eq!(style, (900, 5, false));
    assert_eq!(of("NotoSans-Italic.ttf").1, (400, 5, true));
    // Without its `OS/2` table a font is regular, and its other heights are worked out.
    let (families, style, metrics, _) = of("NotoSansNoOS2.subset.ttf");
    assert_eq!((families, style), (vec!["Noto Sans No OS2".to_owned()], (400, 5, false)));
    assert!(metrics.x_height > 400 && metrics.subscript == 200 && metrics.superscript == 333);
    // CFF outlines.
    let data = data("CFF-and-SBIX.otf");
    let face = Face::parse(&data, 0).unwrap();
    let drawn = (0..300u16)
        .filter(|&g| face.outline(g, &mut Fuel::new(1 << 16)).is_ok_and(|o| !o.ops.is_empty()));
    assert!(drawn.count() > 0);
}

#[test]
fn a_map_of_all_of_unicode_goes_before_a_part_of_it() {
    // (These have both, the smaller first, and one of variants.)
    for (font, c) in [
        ("TwitterColorEmoji.subset.ttf", '😁'),
        ("NotoZnamennyMusicalNotation-Regular.ttf", '\u{1CF1C}'),
    ] {
        let data = data(font);
        assert!(Face::parse(&data, 0).unwrap().glyph(c).is_some(), "{font}");
    }
}

#[test]
fn a_collection_holds_several_fonts() {
    // Two fonts one after the other, their offsets moved, behind the header of a collection.
    let fonts = [data("NotoSansNoOS2.subset.ttf"), data("NotoColorEmojiCBDT.subset.ttf")];
    let mut out = [&b"ttcf"[..], &[0, 1, 0, 0], &2u32.to_be_bytes(), &[0; 8]].concat();
    for (i, font) in fonts.iter().enumerate() {
        let start = u32::try_from(out.len()).unwrap();
        out.splice(12 + 4 * i..16 + 4 * i, start.to_be_bytes());
        let mut font = font.clone();
        let tables = usize::from(u16::from_be_bytes([font[4], font[5]]));
        for t in 0..tables {
            let at = 12 + 16 * t + 8;
            let offset = u32::from_be_bytes(font[at..at + 4].try_into().unwrap()) + start;
            font.splice(at..at + 4, offset.to_be_bytes());
        }
        out.extend(font);
    }
    let first = Face::parse(&out, 0).unwrap();
    let alone = Face::parse(&fonts[0], 0).unwrap();
    let glyph = first.glyph('T').unwrap();
    assert_eq!(Some(glyph), alone.glyph('T'));
    let fuel = || Fuel::new(1 << 16);
    assert_eq!(first.outline(glyph, &mut fuel()), alone.outline(glyph, &mut fuel()));
    assert_eq!(Face::parse(&out, 2).err(), Some(Error::Malformed));
    assert_eq!(Face::parse(&fonts[0], 1).err(), Some(Error::Malformed));
}

/// `GSUB` of one script and one feature `liga`, which asks for `lookups` lookups of the list, with one
/// lookup of `kind` whose only part is `part`.
fn gsub(asked: &[u16], kind: u16, part: &[u8]) -> Vec<u8> {
    let script = words(&[1, 0x4446, 0x4C54, 8, 4, 0, 0, 0xFFFF, 1, 0]);
    let count = u16::try_from(asked.len()).unwrap();
    let feature = [words(&[1, 0x6C69, 0x6761, 8, 0, count]), words(asked)].concat();
    let list = [words(&[1, 4, kind, 0, 1, 8]), part.to_vec()].concat();
    let at = |before: usize| u16::try_from(10 + before).unwrap();
    let head = words(&[1, 0, 10, at(script.len()), at(script.len() + feature.len())]);
    [head, script, feature, list].concat()
}

/// A small font with this `GSUB`.
fn with_gsub(table: &[u8]) -> Vec<u8> {
    with(&[(b"GSUB", table.to_vec())])
}

/// Characters that the fonts made here have these glyphs for: they are of no script, and no marks.
fn glyphs(ids: &[u16]) -> Vec<Char> {
    let char = |(cluster, &id): (usize, &u16)| Char {
        c: char::from_u32(0xE000 + u32::from(id)).unwrap(),
        cluster,
        apart: false,
    };
    ids.iter().enumerate().map(char).collect()
}

fn shape(font: &[u8], given: &[Char], fuel: u64) -> Result<Vec<(u16, usize)>, Error> {
    let out = Face::parse(font, 0)?.shape(given, PLAIN, &mut Fuel::new(fuel))?;
    Ok(out.iter().map(|g| (g.id, g.cluster)).collect())
}

#[test]
fn ligatures_and_single_forms_are_put_in() {
    // 1 2 3 becomes 4, and 1 2 becomes 3: the longer goes first, as the font has it.
    let coverage = words(&[1, 1, 1]);
    let set = words(&[2, 6, 14, 4, 3, 2, 3, 3, 2, 2]);
    let part = [words(&[1, 8, 1, 14]), coverage, set].concat();
    let font = with_gsub(&gsub(&[0], 4, &part));
    let done = |ids: &[u16]| shape(&font, &glyphs(ids), 1000).unwrap();
    assert_eq!(done(&[1, 2, 3, 1, 2, 2]), [(4, 0), (3, 3), (2, 5)]);
    assert_eq!(done(&[1, 2]), [(3, 0)]);
    assert_eq!(done(&[1, 1, 3]), [(1, 0), (1, 1), (3, 2)]);
    // Letters set apart from the one before are not joined to it.
    let mut held = glyphs(&[1, 2, 3]);
    held[1].apart = true;
    assert_eq!(shape(&font, &held, 1000).unwrap(), [(1, 0), (2, 1), (3, 2)]);
    held[1].apart = false;
    held[2].apart = true;
    assert_eq!(shape(&font, &held, 1000).unwrap(), [(3, 0), (3, 2)]);
    // One glyph for another: by how far, and by a list, in a coverage of ranges.
    let by = [words(&[1, 6, 0xFFFF]), words(&[2, 1, 2, 3, 0])].concat();
    let font = with_gsub(&gsub(&[0], 1, &by));
    assert_eq!(
        shape(&font, &glyphs(&[1, 2, 3, 4]), 1000).unwrap(),
        [(1, 0), (1, 1), (2, 2), (4, 3)]
    );
    let list = [words(&[2, 10, 2, 7, 9]), words(&[2, 1, 2, 3, 0])].concat();
    let font = with_gsub(&gsub(&[0], 1, &list));
    assert_eq!(
        shape(&font, &glyphs(&[1, 2, 3, 4]), 1000).unwrap(),
        [(1, 0), (7, 1), (9, 2), (4, 3)]
    );
}

#[test]
fn a_lookup_asked_for_often_is_done_once_and_every_asking_is_paid_for() {
    let by = [words(&[1, 6, 1]), words(&[1, 3, 1, 2, 3])].concat();
    let font = with_gsub(&gsub(&vec![0; 20_000], 1, &by));
    // Done twice, 1 would become 3.
    assert_eq!(shape(&font, &glyphs(&[1]), 1 << 20).unwrap(), [(2, 0)]);
    assert_eq!(shape(&font, &glyphs(&[1]), 50_000), Err(Error::Exhausted));
}

#[test]
fn tables_cut_short_change_nothing() {
    let part = [words(&[1, 8, 1, 14]), words(&[1, 1, 1]), words(&[1, 4, 3, 2, 2])].concat();
    let whole = gsub(&[0], 4, &part);
    for len in 0..whole.len() {
        let done = shape(&with_gsub(&whole[..len]), &glyphs(&[1, 2]), 1000).unwrap();
        assert_eq!(done, [(1, 0), (2, 1)], "{len}");
    }
    assert_eq!(shape(&with_gsub(&whole), &glyphs(&[1, 2]), 1000).unwrap(), [(3, 0)]);
}

fn advances(font: &[u8], ids: &[u16], kerning: bool) -> Vec<i32> {
    let how = Shaping { kerning, ..PLAIN };
    let out = Face::parse(font, 0).unwrap().shape(&glyphs(ids), how, &mut Fuel::new(2000)).unwrap();
    out.iter().map(|g| g.advance).collect()
}

#[test]
fn heights_are_those_the_font_means() {
    let gaps = |across: i16, typographic: i16, flags: i16| {
        let os2 = table(96, &[(0, 4), (62, flags), (68, 700), (70, -100), (72, typographic)]);
        let hhea = table(36, &[(4, 900), (6, -200), (8, across), (34, 1)]);
        let font = with(&[(b"OS/2", os2), (b"hhea", hhea)]);
        Face::parse(&font, 0).unwrap().metrics().line_gap
    };
    assert_eq!((gaps(90, 50, 0), gaps(90, 50, 0x80), gaps(-5, 50, 0)), (90, 50, 0));
    let heights = |hhea: (i16, i16), typographic: (i16, i16), flags: i16| {
        let os2 = table(96, &[(0, 4), (62, flags), (68, typographic.0), (70, typographic.1)]);
        let hhea = table(36, &[(4, hhea.0), (6, hhea.1), (34, 1)]);
        let font = with(&[(b"OS/2", os2), (b"hhea", hhea)]);
        let metrics = Face::parse(&font, 0).unwrap().metrics();
        (metrics.ascent, metrics.descent)
    };
    assert_eq!(heights((900, -200), (700, -100), 0x40), (900, -200));
    assert_eq!(heights((900, -200), (700, -100), 0x80), (700, -100), "it asks for these");
    assert_eq!(heights((0, 0), (700, -100), 0), (700, -100));
    assert_eq!(heights((900, 0), (700, -100), 0), (900, 0), "one is enough");
    assert_eq!(heights((0, -200), (700, -100), 0), (0, -200));
    assert_eq!(heights((0, 0), (0, 0), 0), (800, -200), "of 1000 units");
}

/// A heavy font may have other forms for some letters: here 1 becomes 2, but from half of the way on 3, and at the
/// light end 4.
#[test]
fn forms_change_along_an_axis() {
    let long = |v: u32| v.to_be_bytes().to_vec();
    let script = words(&[1, 0x4446, 0x4C54, 8, 4, 0, 0, 0xFFFF, 1, 0]);
    let feature = |lookup: u16| words(&[0, 1, lookup]);
    let list = [words(&[1, 0x7276, 0x726E, 8]), feature(0)].concat(); // `rvrn`
    // Three lookups, each of one part: 1 to 2, to 3, to 4.
    let to = |by: u16| [words(&[1, 0, 1, 8, 1, 6, by]), words(&[1, 1, 1])].concat();
    let lookups = [words(&[3, 8, 28, 48]), to(1), to(2), to(3)].concat();
    // Conditions: from .5 to 1; from -1 to -.25. And a list of others for each, of feature 0.
    let condition =
        |least: u16, most: u16| [words(&[1]), long(6), words(&[1, 0, least, most])].concat();
    let others = |lookup: u16| [words(&[1, 0, 1, 0]), long(12), feature(lookup)].concat();
    let (heavy, light) = (condition(0x2000, 0x4000), condition(0xC000, 0xF000));
    let (three, four) = (others(1), others(2));
    let mut at = 24;
    let mut place = |len: usize| {
        at += len;
        long(u32::try_from(at - len).unwrap())
    };
    let places = [&heavy, &three, &light, &four].map(|part| place(part.len())).concat();
    let all = [words(&[1, 0]), long(2), places, heavy, three, light, four].concat();
    let (a, b) = (14 + script.len(), 14 + script.len() + list.len());
    let short = |v: usize| u16::try_from(v).unwrap();
    let end = long(u32::try_from(b + lookups.len()).unwrap());
    let head = [words(&[1, 1, 14, short(a), short(b)]), end].concat();
    let gsub = [head, script, list, lookups, all].concat();
    // One axis, from 0 by way of 400 to 1000.
    let fixed = |v: u32| long(v << 16);
    let axis = [b"wght".to_vec(), fixed(0), fixed(400), fixed(1000), words(&[0, 256])].concat();
    let fvar = [words(&[1, 0, 16, 2, 1, 20, 0, 8]), axis].concat();
    let font = with(&[(b"GSUB", gsub), (b"fvar", fvar)]);
    let path = std::env::temp_dir().join(format!("paranoid-forms-{}.ttf", std::process::id()));
    std::fs::write(&path, &font).unwrap();
    for (weight, expected) in
        [(0, 4), (299, 4), (300, 4), (301, 2), (400, 2), (699, 2), (700, 3), (1000, 3)]
    {
        let mut face = Face::parse(&font, 0).unwrap();
        face.set(&[(*b"wght", f64::from(weight))]).unwrap();
        let ours = face.shape(&glyphs(&[1]), PLAIN, &mut Fuel::new(1000)).unwrap();
        assert_eq!(ours[0].id, expected, "at {weight}");
        let output = Command::new("hb-shape")
            .args(["--no-glyph-names", "--no-positions", "--no-clusters", "--unicodes=E001"])
            .arg(format!("--variations=wght={weight}"))
            .arg(&path)
            .output()
            .unwrap();
        let theirs = String::from_utf8(output.stdout).unwrap();
        assert_eq!(theirs.trim(), format!("[{expected}]"), "HarfBuzz at {weight}");
    }
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn a_font_tells_what_is_not_read_of_it() {
    let of = |tag: &[u8; 4]| {
        let font = with(&[(tag, vec![0; 4])]);
        let face = Face::parse(&font, 0).unwrap();
        (face.varies(), face.has_pictures())
    };
    assert_eq!(of(b"fvar"), (true, false));
    for tag in [b"COLR", b"SVG ", b"sbix", b"CBDT"] {
        assert_eq!(of(tag), (false, true));
    }
    assert_eq!(of(b"none"), (false, false));
}

#[test]
fn names_are_read_in_each_encoding_there_is() {
    let mut name = words(&[0, 6, 6 + 72]);
    // Platform, encoding, language, which name, length, place.
    name.extend(words(&[1, 0, 0, 1, 2, 0])); // Macintosh, in Roman
    name.extend(words(&[1, 1, 0, 1, 2, 0])); // Macintosh, in Japanese: not read
    name.extend(words(&[0, 3, 0, 16, 4, 2])); // Unicode
    name.extend(words(&[3, 1, 0, 1, 4, 6])); // Windows
    name.extend(words(&[2, 0, 0, 1, 2, 0])); // no longer in use
    name.extend(words(&[3, 1, 0, 4, 4, 6])); // the full name, not the family
    name.extend(b"Ro\0U\0n\0W\0i");
    let font = with(&[(b"name", name)]);
    let mut names: Vec<String> = Vec::new();
    Face::parse(&font, 0).unwrap().families(|name| names.push(name.collect()));
    assert_eq!(names, ["Ro", "Un", "Wi"]);
}

#[test]
fn a_font_of_signs_has_them_at_two_places() {
    // Windows' map for signs, from U+F020 to U+F17F, or as if in Latin; past U+00FF only by its own place.
    let mut cmap = words(&[0, 1, 3, 0, 0, 12, 12, 0]);
    cmap.extend([28u32, 0, 1, 0xF020, 0xF17F, 1].map(u32::to_be_bytes).concat());
    let maxp = [&[0, 0, 0x50, 0][..], &[2, 0]].concat();
    let font = with(&[(b"cmap", cmap), (b"maxp", maxp)]);
    let face = Face::parse(&font, 0).unwrap();
    assert_eq!((face.glyph(' '), face.glyph('A')), (Some(1), Some(34)));
    assert_eq!((face.glyph('\u{FF}'), face.glyph('\u{100}')), (Some(224), None));
}

#[test]
fn the_older_kerning_is_read_where_there_is_no_newer() {
    // Of the version and format in use, across; pairs in order.
    let kern = |version: u16, how: u16| {
        words(&[version, 1, 0, 26, how, 2, 0, 0, 0, 1, 2, 0xFFCE, 2, 1, 30])
    };
    let of = |table: Vec<u8>| advances(&with(&[(b"kern", table)]), &[1, 2, 1, 1], true);
    assert_eq!(of(kern(0, 1)), [-50, 30, 0, 0]);
    assert_eq!(of(kern(0, 9)), [-50, 30, 0, 0], "in the place of others, of which there are none");
    for other in [kern(1, 1), kern(0, 0), kern(0, 3), kern(0, 5), kern(0, 0x201), vec![]] {
        assert_eq!(of(other), [0; 4]);
    }
    assert_eq!(advances(&with(&[(b"kern", kern(0, 1))]), &[1, 2], false), [0, 0]);
}

/// `GPOS` with one lookup of pairs for `kern`, of this part.
fn gpos(part: &[u8]) -> Vec<u8> {
    let mut table = gsub(&[0], 2, part);
    let at = table.windows(4).position(|tag| tag == b"liga").unwrap();
    table.splice(at..at + 4, *b"kern");
    table
}

#[test]
fn pairs_are_moved_by_glyph_and_by_class() {
    // By glyph: values of a place across and an advance for the first, an advance for the second.
    let set = words(&[2, 2, 7, 0xFFCE, 9, 3, 7, 30, 9]);
    let part = [words(&[1, 12, 5, 4, 1, 18]), words(&[1, 1, 1]), set].concat();
    let font = with(&[(b"GPOS", gpos(&part))]);
    assert_eq!(advances(&font, &[1, 2, 1, 3, 1, 4, 2, 2], true), [-50, 9, 30, 9, 0, 0, 0, 0]);
    // By class: first ones 1 and 2 by a list (class 1 and 0), second ones by ranges.
    let (rows, cover) = (words(&[0, 10, 0, 40]), words(&[1, 2, 1, 2]));
    let (first, second) = (words(&[1, 1, 1, 1]), words(&[2, 1, 3, 4, 1]));
    let part = [words(&[2, 24, 4, 0, 32, 40, 2, 2]), rows, cover, first, second].concat();
    let font = with(&[(b"GPOS", gpos(&part))]);
    assert_eq!(advances(&font, &[1, 3, 2, 4, 1, 2, 5], true), [40, 0, 10, 0, 0, 0, 0]);
    // A class past those there are moves nothing.
    let part = [
        words(&[2, 24, 4, 0, 32, 40, 1, 2]),
        words(&[0, 10, 0, 40]),
        words(&[1, 2, 1, 2]),
        words(&[1, 1, 1, 1]),
        words(&[2, 1, 3, 4, 1]),
    ];
    let font = with(&[(b"GPOS", gpos(&part.concat()))]);
    assert_eq!(advances(&font, &[1, 3, 2, 3], true), [0, 0, 10, 0]);
}

#[test]
fn lookups_are_done_in_the_fonts_order() {
    // Two lookups, one glyph up each: asked for in the wrong order, and one that is not there.
    let coverage = |glyph: u16| words(&[1, 1, glyph]);
    let lookup = |glyph: u16, by: u16| [words(&[1, 0, 1, 8, 1, 6, by]), coverage(glyph)].concat();
    let mut table = gsub(&[1, 0, 2], 1, &[]);
    let list = usize::from(u16::from_be_bytes([table[8], table[9]]));
    table.truncate(list);
    table.extend([words(&[2, 6, 26]), lookup(1, 1), lookup(2, 5)].concat());
    let font = with(&[(b"GSUB", table)]);
    assert_eq!(shape(&font, &glyphs(&[1, 2]), 1000).unwrap(), [(7, 0), (7, 1)]);
}

#[test]
fn small_capitals_are_those_of_the_font() {
    // (Of these fonts one has them.)
    let how = Shaping { small_capitals: true, ..PLAIN };
    for font in ["NotoSans-Regular.ttf", "SourceSansPro-Regular.ttf"] {
        compare(font, &["Small Capitals 123".to_owned()], how);
    }
}

#[test]
fn lookups_that_call_themselves_end() {
    // Where 1 stands, this very lookup twice over: six deep that is 126 times, and no deeper.
    let itself = [words(&[3, 1, 2, 16, 0, 0, 0, 0]), words(&[1, 1, 1])].concat();
    let font = with_gsub(&gsub(&[0], 5, &itself));
    assert_eq!(shape(&font, &glyphs(&[1, 2]), 5000).unwrap(), [(1, 0), (2, 1)]);
}

#[test]
fn a_row_grows_no_longer_than_its_text_allows() {
    // Each 1 becomes several: a few may be, thousands not.
    let into = |count: usize| {
        let sequence = [words(&[u16::try_from(count).unwrap()]), words(&vec![2; count])].concat();
        with_gsub(&gsub(&[0], 2, &[words(&[1, 8, 1, 14]), words(&[1, 1, 1]), sequence].concat()))
    };
    assert_eq!(shape(&into(3), &glyphs(&[3, 1]), 5000).unwrap(), [(3, 0), (2, 1), (2, 1), (2, 1)]);
    assert_eq!(shape(&into(0), &glyphs(&[3, 1, 3]), 5000).unwrap(), [(3, 0), (3, 2)]);
    assert_eq!(shape(&into(100), &glyphs(&[1; 60]), 1 << 24), Err(Error::Exhausted));
}

#[test]
fn every_form_of_a_font_is_as_harfbuzz_has_it() {
    // Width, and the box around it, of every letter, at places along each axis and off its ends.
    let data = data("RobotoFlex.subset.ttf");
    let letters: String = (' '..='~').collect();
    for axes in [
        vec![],
        vec![("wght", 700.0)],
        vec![("wght", 100.0)],
        vec![("wght", 5000.0)],
        vec![("wdth", 25.0)],
        vec![("wdth", 130.5)],
        vec![("slnt", -10.0)],
        vec![("opsz", 144.0)],
        vec![("opsz", 8.0)],
        vec![("GRAD", -200.0)],
        vec![("XTRA", 603.0)],
        vec![("YOPQ", 25.0)],
        vec![("none", 5.0)],
        vec![("wght", 850.0), ("wdth", 75.0), ("slnt", -5.0), ("opsz", 40.0)],
    ] {
        let mut face = Face::parse(&data, 0).unwrap();
        let known: Vec<([u8; 4], f64)> =
            axes.iter().map(|&(tag, v)| (tag.as_bytes().try_into().unwrap(), v)).collect();
        face.set(&known).unwrap();
        let said: Vec<String> = axes.iter().map(|(tag, v)| format!("{tag}={v}")).collect();
        let output = Command::new("hb-shape")
            .arg("/opt/resvg-fonts/RobotoFlex.subset.ttf")
            .arg(format!("--text={letters}"))
            .arg(format!("--variations={}", said.join(",")))
            .args([
                "--no-glyph-names",
                "--no-clusters",
                "--show-extents",
                "--features=-kern,-liga,-calt,-ccmp,-locl,-rvrn,-rclt",
            ])
            .output()
            .unwrap();
        let output = String::from_utf8(output.stdout).unwrap();
        let all = output.trim().trim_matches(['[', ']']).split('|');
        let mut count = 0;
        for (c, theirs) in letters.chars().zip(all) {
            // glyph+advance<x,y,width,height>
            let (id, rest) = theirs.split_once('+').unwrap();
            let (advance, extents) = rest.split_once('<').unwrap();
            let glyph: u16 = id.split('@').next().unwrap().parse().unwrap();
            assert_eq!(face.advance(glyph).to_string(), advance, "{axes:?} {c}: width");
            let extents: Vec<f64> =
                extents.trim_end_matches('>').split(',').map(|v| v.parse().unwrap()).collect();
            let outline = face.outline(glyph, &mut Fuel::new(1 << 16)).unwrap();
            // (HarfBuzz's box is around the points, those off the curve too.)
            let mut points = Vec::new();
            for op in &outline.ops {
                match *op {
                    paranoid_font::Op::MoveTo(p) | paranoid_font::Op::LineTo(p) => points.push(p),
                    paranoid_font::Op::QuadTo(a, p) => points.extend([a, p]),
                    paranoid_font::Op::CurveTo(a, b, p) => points.extend([a, b, p]),
                    paranoid_font::Op::Close => {}
                }
            }
            if points.is_empty() {
                assert!(extents.iter().all(|&v| v == 0.0), "{axes:?} {c}");
                continue;
            }
            let of = |f: fn(f64, f64) -> f64, v: fn(&paranoid_font::Point) -> f64| {
                points.iter().map(v).reduce(f).unwrap()
            };
            let (left, right) = (of(f64::min, |p| p.x), of(f64::max, |p| p.x));
            let (bottom, top) = (of(f64::min, |p| p.y), of(f64::max, |p| p.y));
            for (ours, theirs) in [left, top, right - left, bottom - top].into_iter().zip(&extents)
            {
                assert!(
                    (ours - theirs).abs() <= 2.0,
                    "{axes:?} {c}: {ours}, not {theirs}: {extents:?}"
                );
            }
            count += 1;
        }
        assert_eq!(count, 94);
    }
}

#[test]
fn kerning_varies_with_the_font() {
    let data = data("RobotoFlex.subset.ttf");
    let text = "AVATAR To We. Yo, P. LT Ty 'A' r. fj V, K- ToTa";
    let mut seen = Vec::new();
    for (weight, width) in [(400.0, 100.0), (1000.0, 100.0), (100.0, 25.0), (650.0, 140.0)] {
        let mut face = Face::parse(&data, 0).unwrap();
        face.set(&[(*b"wght", weight), (*b"wdth", width)]).unwrap();
        let output = Command::new("hb-shape")
            .args(["/opt/resvg-fonts/RobotoFlex.subset.ttf", "--no-glyph-names", "--no-clusters"])
            .args([format!("--text={text}"), format!("--variations=wght={weight},wdth={width}")])
            .output()
            .unwrap();
        let theirs = String::from_utf8(output.stdout).unwrap();
        let ours: Vec<String> = ours(&face, text, PLAIN)
            .iter()
            .map(|glyph| format!("{}+{}", glyph.0, glyph.2))
            .collect();
        assert_eq!(ours.join("|"), theirs.trim().trim_matches(['[', ']']), "{weight} {width}");
        seen.push(ours);
    }
    assert_ne!(seen[0], seen[1]);
}

/// A table: its words, and the tables that some of them are the offsets of.
#[derive(Default, Clone)]
struct Tree {
    words: Vec<u16>,
    under: Vec<(usize, Tree)>,
}

impl Tree {
    fn of(words: &[u16]) -> Self {
        Self { words: words.to_vec(), under: Vec::new() }
    }

    /// Adds a word that says where `under` is.
    fn to(mut self, under: Tree) -> Self {
        self.under.push((self.words.len(), under));
        self.words.push(0);
        self
    }

    fn all(self, under: impl IntoIterator<Item = Tree>) -> Self {
        under.into_iter().fold(self, Self::to)
    }

    fn and(mut self, words: &[u16]) -> Self {
        self.words.extend(words);
        self
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = words(&self.words);
        for (at, under) in &self.under {
            let offset = u16::try_from(out.len()).unwrap();
            out[at * 2..at * 2 + 2].copy_from_slice(&offset.to_be_bytes());
            out.extend(under.bytes());
        }
        out
    }
}

/// Fonts made up at random, of few glyphs, so that rules meet what they are for.
struct Chance(u64);

/// Glyphs that text and rules are made of; rules may make others.
const FEW: u16 = 9;
const GLYPHS: u16 = 24;

impl Chance {
    fn below(&mut self, end: u16) -> u16 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % u64::from(end)) as u16
    }

    fn one_in(&mut self, n: u16) -> bool {
        self.below(n) == 0
    }

    fn some(&mut self, most: u16, mut each: impl FnMut(&mut Self) -> u16) -> Vec<u16> {
        (0..self.below(most + 1)).map(|_| each(self)).collect()
    }

    fn glyph(&mut self) -> u16 {
        1 + if self.one_in(4) { self.below(GLYPHS - 1) } else { self.below(FEW) }
    }

    fn set(&mut self) -> Vec<u16> {
        let part = 2 + self.below(3);
        let mut set: Vec<u16> = (1..GLYPHS).filter(|_| !self.one_in(part)).collect();
        if set.is_empty() {
            set.push(1);
        }
        set
    }

    fn coverage(&mut self, set: &[u16]) -> Tree {
        if self.one_in(2) {
            return Tree::of(&[1, set.len() as u16]).and(set);
        }
        let mut ranges: Vec<[u16; 3]> = Vec::new();
        for (i, &glyph) in (0..).zip(set) {
            match ranges.last_mut() {
                Some(range) if range[1] + 1 == glyph => range[1] = glyph,
                _ => ranges.push([glyph, glyph, i]),
            }
        }
        Tree::of(&[2, ranges.len() as u16]).and(&ranges.concat())
    }

    fn any_coverage(&mut self) -> Tree {
        let set = self.set();
        self.coverage(&set)
    }

    fn classes(&mut self, count: u16) -> Tree {
        let from = 1 + self.below(3);
        let all: Vec<u16> = (from..GLYPHS).map(|_| self.below(count)).collect();
        if self.one_in(2) {
            return Tree::of(&[1, from, all.len() as u16]).and(&all);
        }
        let ranges: Vec<[u16; 3]> =
            (from..).zip(all).filter(|v| v.1 != 0).map(|(glyph, c)| [glyph, glyph, c]).collect();
        Tree::of(&[2, ranges.len() as u16]).and(&ranges.concat())
    }

    fn number(&mut self) -> u16 {
        self.below(400).wrapping_sub(200)
    }

    fn anchor(&mut self) -> Tree {
        let (x, y) = (self.number(), self.number());
        match self.below(3) {
            0 => Tree::of(&[1, x, y]),
            1 => Tree::of(&[2, x, y, 0]),
            _ => Tree::of(&[3, x, y, 0, 0]),
        }
    }

    /// Lookups to do at places of a match: of those further on in the list only.
    fn calls(&mut self, (own, all): (u16, u16)) -> Vec<u16> {
        let count = if own + 1 < all { self.below(4) } else { 0 };
        (0..count).flat_map(|_| [self.below(4), own + 1 + self.below(all - own - 1)]).collect()
    }

    /// A rule of glyphs or classes, after its first.
    fn rule(&mut self, chained: bool, most: u16, at: (u16, u16)) -> Tree {
        let mut v = |c: &mut Self| if most == 0 { c.glyph() } else { c.below(most) };
        let input = self.some(2, &mut v);
        let (back, ahead) = (self.some(2, &mut v), self.some(2, &mut v));
        let calls = self.calls(at);
        let (count, called) = (input.len() as u16 + 1, calls.len() as u16 / 2);
        if chained {
            let tree = Tree::of(&[back.len() as u16]).and(&back).and(&[count]).and(&input);
            tree.and(&[ahead.len() as u16]).and(&ahead).and(&[called]).and(&calls)
        } else {
            Tree::of(&[count, called]).and(&input).and(&calls)
        }
    }

    fn context(&mut self, chained: bool, at: (u16, u16)) -> Tree {
        let rules = |c: &mut Self, most: u16| {
            let count = 1 + c.below(3);
            Tree::of(&[count]).all((0..count).map(|_| c.rule(chained, most, at)))
        };
        match self.below(3) {
            0 => {
                let set = self.set();
                let sets: Vec<Tree> = set.iter().map(|_| rules(self, 0)).collect();
                Tree::of(&[1]).to(self.coverage(&set)).and(&[sets.len() as u16]).all(sets)
            }
            1 => {
                let tree = Tree::of(&[2]).to(self.any_coverage());
                let kinds = if chained { 3 } else { 1 };
                let tree = tree.all((0..kinds).map(|_| self.classes(3)));
                tree.and(&[3]).all((0..3).map(|_| rules(self, 3)))
            }
            _ => {
                let list = |c: &mut Self, least: u16| -> Vec<Tree> {
                    (0..least + c.below(3)).map(|_| c.any_coverage()).collect()
                };
                let (input, back, ahead) = (list(self, 1), list(self, 0), list(self, 0));
                let calls = self.calls(at);
                let (count, called) = (input.len() as u16, calls.len() as u16 / 2);
                if chained {
                    let tree = Tree::of(&[3, back.len() as u16]).all(back).and(&[count]).all(input);
                    tree.and(&[ahead.len() as u16]).all(ahead).and(&[called]).and(&calls)
                } else {
                    Tree::of(&[3, count, called]).all(input).and(&calls)
                }
            }
        }
    }

    /// A part of a lookup for forms.
    fn forms(&mut self, kind: u16, at: (u16, u16)) -> Tree {
        let set = self.set();
        let count = set.len() as u16;
        let cover = self.coverage(&set);
        match kind {
            1 if self.one_in(2) => Tree::of(&[1]).to(cover).and(&[self.below(4).wrapping_sub(1)]),
            1 => Tree::of(&[2]).to(cover).and(&[count]).and(&set.map_with(self, Self::glyph)),
            2 | 3 => {
                let least = kind - 2;
                let lists = set.iter().map(|_| {
                    let mut all = self.some(3, Self::glyph);
                    if all.len() < usize::from(least) {
                        all.push(1);
                    }
                    Tree::of(&[all.len() as u16]).and(&all)
                });
                let lists: Vec<Tree> = lists.collect();
                Tree::of(&[1]).to(cover).and(&[count]).all(lists)
            }
            4 => {
                let one = |c: &mut Self| {
                    let rest = c.some(2, Self::glyph);
                    Tree::of(&[c.glyph(), rest.len() as u16 + 1]).and(&rest)
                };
                let lists: Vec<Tree> = (0..count)
                    .map(|_| {
                        let count = 1 + self.below(3);
                        Tree::of(&[count]).all((0..count).map(|_| one(self)))
                    })
                    .collect();
                Tree::of(&[1]).to(cover).and(&[count]).all(lists)
            }
            5 | 6 => self.context(kind == 6, at),
            _ => {
                let sides = [self.below(3), self.below(3)];
                let tree = Tree::of(&[1]).to(cover);
                let tree = sides.into_iter().fold(tree, |tree, len| {
                    tree.and(&[len]).all((0..len).map(|_| self.any_coverage()))
                });
                tree.and(&[count]).and(&set.map_with(self, Self::glyph))
            }
        }
    }

    fn values(&mut self, format: u16) -> Vec<u16> {
        let own = (0..(format & 15).count_ones()).map(|_| self.number()).collect::<Vec<_>>();
        [own, vec![0; (format & 0xF0).count_ones() as usize]].concat()
    }

    fn format(&mut self) -> u16 {
        self.below(16) | if self.one_in(4) { self.below(16) << 4 } else { 0 }
    }

    /// A part of a lookup for places.
    fn places(&mut self, kind: u16, at: (u16, u16)) -> Tree {
        let set = self.set();
        let count = set.len() as u16;
        let cover = self.coverage(&set);
        match kind {
            1 => {
                let (one, format) = (self.one_in(2), self.format());
                let tree = Tree::of(&[if one { 1 } else { 2 }]).to(cover).and(&[format]);
                if one {
                    return tree.and(&self.values(format));
                }
                (0..count).fold(tree.and(&[count]), |tree, _| tree.and(&self.values(format)))
            }
            2 => {
                let formats = [self.format(), if self.one_in(2) { 0 } else { self.format() }];
                if self.one_in(2) {
                    let sets: Vec<Tree> = (0..count)
                        .map(|_| {
                            let seconds = self.set();
                            let tree = Tree::of(&[seconds.len() as u16]);
                            seconds.into_iter().fold(tree, |tree, second| {
                                let values = formats.map(|format| self.values(format)).concat();
                                tree.and(&[second]).and(&values)
                            })
                        })
                        .collect();
                    return Tree::of(&[1]).to(cover).and(&formats).and(&[count]).all(sets);
                }
                let tree = Tree::of(&[2]).to(cover).and(&formats);
                let tree = tree.to(self.classes(3)).to(self.classes(4)).and(&[3, 4]);
                (0..12).fold(tree, |tree, _| {
                    tree.and(&formats.map(|format| self.values(format)).concat())
                })
            }
            3 => {
                let tree = Tree::of(&[1]).to(cover).and(&[count]);
                (0..count * 2).fold(tree, |tree, _| match self.below(5) {
                    0 => tree.and(&[0]),
                    _ => tree.to(self.anchor()),
                })
            }
            4..=6 => {
                let under = self.set();
                let marks = set.iter().fold(Tree::of(&[count]), |tree, _| {
                    tree.and(&[self.below(2)]).to(self.anchor())
                });
                let row = |c: &mut Self, tree: Tree| tree.to(c.anchor()).to(c.anchor());
                let bases = under.iter().fold(Tree::of(&[under.len() as u16]), |tree, _| {
                    if kind == 5 {
                        let parts = 1 + self.below(3);
                        tree.to((0..parts).fold(Tree::of(&[parts]), |tree, _| row(self, tree)))
                    } else {
                        row(self, tree)
                    }
                });
                Tree::of(&[1]).to(cover).to(self.coverage(&under)).and(&[2]).to(marks).to(bases)
            }
            _ => self.context(kind == 8, at),
        }
    }

    /// `GSUB` or `GPOS`: some lookups asked for, and some that only others call.
    ///
    /// With `joined`, mostly ligatures with marks between their letters, and marks on their parts.
    fn layout(&mut self, forms: bool, joined: bool) -> Vec<u8> {
        let (asked, all) = (1 + self.below(4), 6);
        let kinds = if forms { 8 } else { 9 };
        let extension = if forms { 7 } else { 9 };
        let lookups = (0..all).map(|own| {
            let mut kind = 1 + self.below(kinds);
            if joined && !self.one_in(4) {
                kind = if forms {
                    [4, 4, 4, 2][usize::from(self.below(4))]
                } else {
                    4 + self.below(3)
                };
            }
            if kind == extension || (forms && kind == 8 && own >= asked) {
                kind = 1;
            }
            // (Of a lookup of several parts for marks on letters HarfBuzz looks for the letter once, by the
            // first part's list, and so passes over some that are in the second's.)
            let marks = !forms && (kind == 4 || kind == 5);
            let count = if marks { 1 } else { 1 + self.below(2) };
            let parts: Vec<Tree> = (0..count)
                .map(|_| {
                    let at = (own, all);
                    if forms { self.forms(kind, at) } else { self.places(kind, at) }
                })
                .collect();
            let looks_past = [0, 0, 0, 2, 4, 8, 8, 0x100, 0x200, 0x10][usize::from(self.below(10))];
            let looks_past = if joined && forms && !self.one_in(4) { 8 } else { looks_past };
            let flags = looks_past | self.below(2);
            let extended = self.one_in(6);
            let tree = Tree::of(&[if extended { extension } else { kind }, flags, count]);
            let tree = tree.all(parts.into_iter().map(|part| {
                if !extended {
                    return part;
                }
                // (Its offset has two words, the second of which is all there is to so small a table.)
                Tree::of(&[1, kind, 0]).to(part)
            }));
            if flags & 0x10 != 0 { tree.and(&[self.below(2)]) } else { tree }
        });
        let lookups = lookups.collect::<Vec<_>>();
        let list = Tree::of(&[all]).all(lookups);
        // Two features, which may ask for the same; and one of no name that is known, which is done if the
        // script cannot do without it.
        let names: [[u16; 2]; 3] = if forms {
            [[0x6361, 0x6C74], [0x6C69, 0x6761], [0x7A7A, 0x7A7A]]
        } else {
            [[0x6B65, 0x726E], [0x6D61, 0x726B], [0x7A7A, 0x7A7A]]
        };
        let features = names.into_iter().fold(Tree::of(&[3]), |tree, tag| {
            let own: Vec<u16> = (0..asked).filter(|_| !self.one_in(3)).collect();
            tree.and(&tag).to(Tree::of(&[0, own.len() as u16]).and(&own))
        });
        let needed = if self.one_in(4) { 2 } else { 0xFFFF };
        let language = Tree::of(&[0, needed, 3, 0, 1, 2]);
        let script = Tree { words: vec![0, 0], under: vec![(0, language)] };
        let scripts = Tree::of(&[1, 0x4446, 0x4C54]).to(script);
        Tree::of(&[1, 0]).to(scripts).to(features).to(list).bytes()
    }

    /// `GDEF`: which are letters, ligatures and marks, the marks' own classes, and sets of them.
    fn kinds(&mut self) -> Vec<u8> {
        let kinds: Vec<u16> =
            (1..GLYPHS).map(|_| [1, 1, 1, 0, 2, 3, 3, 3][usize::from(self.below(8))]).collect();
        let kinds = Tree::of(&[1, 1, GLYPHS - 1]).and(&kinds);
        let (own, sets) = (self.classes(3), [self.any_coverage(), self.any_coverage()]);
        // (Offsets of two words, the first of which is 0.)
        let sets = sets.into_iter().fold(Tree::of(&[1, 2]), |tree, set| tree.and(&[0]).to(set));
        Tree::of(&[1, 2]).to(kinds).and(&[0, 0]).to(own).to(sets).bytes()
    }
}

trait MapWith {
    fn map_with(&self, chance: &mut Chance, each: impl Fn(&mut Chance) -> u16) -> Vec<u16>;
}

impl MapWith for Vec<u16> {
    fn map_with(&self, chance: &mut Chance, each: impl Fn(&mut Chance) -> u16) -> Vec<u16> {
        self.iter().map(|_| each(chance)).collect()
    }
}

/// Fonts of every kind of rule there is, and texts in them, as `HarfBuzz` has them.
#[test]
fn made_up_fonts_are_shaped_as_harfbuzz_shapes_them() {
    let fonts: u64 = std::env::var("FONTS").map_or(400, |v| v.parse().unwrap());
    let first: u64 = std::env::var("FIRST").map_or(1, |v| v.parse().unwrap());
    let folder = std::env::temp_dir().join(format!("paranoid-font-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut wrong = Vec::new();
    for seed in first..first + fonts {
        let mut chance = Chance(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let widths: Vec<u16> = (0..64).flat_map(|i| [500 + 10 * i, 0]).collect();
        let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
            (b"hhea", table(36, &[(0, 1), (34, 64)])),
            (b"hmtx", words(&widths)),
            (b"GDEF", chance.kinds()),
        ];
        // (One of the two is often enough, and easier to see through.)
        let which = if seed % 3 == 0 { 0 } else { chance.below(3) };
        if which != 2 {
            tables.push((b"GSUB", chance.layout(true, seed % 3 == 0)));
        }
        if which != 1 {
            tables.push((b"GPOS", chance.layout(false, seed % 3 == 0)));
        }
        let font = with(&tables);
        let path = folder.join(format!("{seed}.ttf"));
        std::fs::write(&path, &font).unwrap();
        let lines: Vec<String> = (0..60)
            .map(|_| {
                let len = 1 + chance.below(9);
                (0..len)
                    .map(|_| match chance.below(30) {
                        0 => '\u{200C}',
                        1 => '\u{200D}',
                        _ => char::from_u32(0xE000 + u32::from(1 + chance.below(FEW))).unwrap(),
                    })
                    .collect()
            })
            .collect();
        let face = Face::parse(&font, 0).unwrap();
        for backward in [false, true] {
            let script = if backward { *b"thaa" } else { *b"latn" };
            let how = Shaping { script, backward, ..PLAIN };
            let theirs = harfbuzz(path.to_str().unwrap(), &lines, how);
            let plain =
                |all: Vec<Seen>| all.into_iter().map(|g| (g.0, g.2, g.3)).collect::<Vec<_>>();
            for (line, theirs) in lines.iter().zip(theirs) {
                let (ours, theirs) = (plain(ours(&face, line, how)), plain(theirs));
                // (Of letters that stand by one another in a row of more than 64 HarfBuzz leaves off.)
                if ours != theirs && ours.len() <= 64 {
                    let line: Vec<u32> = line.chars().map(|c| u32::from(c) & 0xFFF).collect();
                    wrong.push((
                        seed,
                        backward,
                        line.len(),
                        format!("{line:?}\n  ours   {ours:?}\n  theirs {theirs:?}"),
                    ));
                }
            }
        }
    }
    std::fs::remove_dir_all(&folder).unwrap();
    wrong.sort_by_key(|one| one.2);
    let mut seeds: Vec<u64> = wrong.iter().map(|one| one.0).collect();
    seeds.sort_unstable();
    seeds.dedup();
    let shown: Vec<String> = wrong
        .iter()
        .take(6)
        .map(|(seed, back, _, what)| format!("font {seed}, backward {back}: {what}"))
        .collect();
    assert!(wrong.is_empty(), "{} in fonts {seeds:?}\n{}", wrong.len(), shown.join("\n"));
}

#[test]
fn marks_on_two_parts_of_a_ligature_stay_two() {
    // 1 and 2 become 3, marks between them passed over; and marks 4 and 5 next to each other become 6.
    let one = |first: u16, second: u16, whole: u16| {
        let sets = Tree::of(&[1]).to(Tree::of(&[whole, 2, second]));
        Tree::of(&[1]).to(Tree::of(&[1, 1, first])).and(&[1]).to(sets)
    };
    let list = Tree::of(&[2])
        .all([Tree::of(&[4, 8, 1]).to(one(1, 2, 3)), Tree::of(&[4, 0, 1]).to(one(4, 5, 6))]);
    let feature = Tree::of(&[1, 0x6C69, 0x6761]).to(Tree::of(&[0, 2, 0, 1]));
    let script = Tree::of(&[]).to(Tree::of(&[0, 0xFFFF, 1, 0])).and(&[0]);
    let scripts = Tree::of(&[1, 0x4446, 0x4C54]).to(script);
    let table = Tree::of(&[1, 0]).to(scripts).to(feature).to(list).bytes();
    let kinds = Tree::of(&[1, 0]).to(Tree::of(&[1, 1, 6, 1, 1, 2, 3, 3, 3])).and(&[0, 0, 0]);
    let font = with(&[(b"GSUB", table), (b"GDEF", kinds.bytes())]);
    let ids = |given: &[u16]| -> Vec<u16> {
        shape(&font, &glyphs(given), 1000).unwrap().iter().map(|glyph| glyph.0).collect()
    };
    assert_eq!(ids(&[4, 5]), [6]);
    assert_eq!(ids(&[1, 2, 4, 5]), [3, 6]);
    assert_eq!(ids(&[1, 4, 5, 2]), [3, 6]);
    assert_eq!(ids(&[1, 4, 2, 5]), [3, 4, 5]);
}

/// A run of Indic text compared: glyphs and places. (Which characters they stand for `HarfBuzz` says for the
/// ones that changed places only; ours for the whole syllable as far as it did.)
fn compare_indic(font: &str, lines: &[String], script: [u8; 4]) {
    let how = Shaping { script, ..PLAIN };
    let data = data(font);
    let face = Face::parse(&data, 0).unwrap();
    // (Ligatures of Latin's kind are not asked for: asked for by name they would be made.)
    let theirs = harfbuzz_with(font, lines, how, "");
    assert_eq!(theirs.len(), lines.len());
    let mut wrong = Vec::new();
    for (line, theirs) in lines.iter().zip(theirs) {
        let ours = ours(&face, line, how);
        // (Marks that change places keep their numbers where a script has no rules of its own.)
        let plain = matches!(&script, b"thai" | b"lao " | b"lana");
        assert!(plain || ours.is_sorted_by_key(|glyph| glyph.1), "{line}: {ours:?}");
        let glyphs = |all: &[Seen]| all.iter().map(|g| (g.0, g.2, g.3)).collect::<Vec<_>>();
        let (ours, theirs) = (glyphs(&ours), glyphs(&theirs));
        if ours != theirs {
            let codes: Vec<String> = line.chars().map(|c| format!("{:X}", u32::from(c))).collect();
            wrong.push(format!("{}\n   ours {ours:?}\n theirs {theirs:?}", codes.join(" ")));
        }
    }
    wrong.sort_by_key(String::len);
    let few = wrong.iter().take(8).cloned().collect::<Vec<_>>().join("\n");
    assert!(wrong.is_empty(), "{font}: {} of {} differ:\n{few}", wrong.len(), lines.len());
}

/// Fonts for each script, some made for the rules of 2005 and some for those before.
const INDIAN: [(&[u8; 4], u32, &[&str]); 9] = [
    (
        b"deva",
        0x900,
        &[
            "/opt/resvg-fonts/NotoSansDevanagari-Regular.ttf",
            "noto/NotoSerifDevanagari-Regular.ttf",
            "lohit-devanagari/Lohit-Devanagari.ttf",
            "Gargi/Gargi.ttf",
        ],
    ),
    (b"beng", 0x980, &["noto/NotoSansBengali-Regular.ttf", "lohit-bengali/Lohit-Bengali.ttf"]),
    (b"guru", 0xA00, &["noto/NotoSansGurmukhi-Regular.ttf", "lohit-punjabi/Lohit-Gurmukhi.ttf"]),
    (b"gujr", 0xA80, &["noto/NotoSerifGujarati-Regular.ttf", "lohit-gujarati/Lohit-Gujarati.ttf"]),
    (b"orya", 0xB00, &["noto/NotoSansOriya-Regular.ttf", "lohit-oriya/Lohit-Odia.ttf"]),
    (b"taml", 0xB80, &["noto/NotoSerifTamil-Regular.ttf", "lohit-tamil/Lohit-Tamil.ttf"]),
    (b"telu", 0xC00, &["noto/NotoSansTelugu-Regular.ttf", "lohit-telugu/Lohit-Telugu.ttf"]),
    (b"knda", 0xC80, &["noto/NotoSansKannada-Regular.ttf", "lohit-kannada/Lohit-Kannada.ttf"]),
    (
        b"mlym",
        0xD00,
        &[
            "/opt/resvg-fonts/NotoSansMalayalam-Regular.ttf",
            "noto/NotoSerifMalayalam-Regular.ttf",
            "lohit-malayalam/Lohit-Malayalam.ttf",
        ],
    ),
];

/// All characters of a script from `first` on, and what joins and divides them; and mostly those that
/// syllables are made of.
fn letters_of(first: u32) -> [String; 2] {
    let known = |c: &char| paranoid_unicode::script(*c) != *b"zzzz";
    let all: String = (first..first + 0x80).filter_map(char::from_u32).filter(known).collect();
    let some = [
        0x15, 0x24, 0x28, 0x2F, 0x30, 0x32, 0x37, 0x3E, 0x3F, 0x40, 0x41, 0x46, 0x47, 0x4A, 0x4D,
        0x4D, 0x4D, 0x4D, 0x02,
    ];
    let some = some.iter().filter_map(|v| char::from_u32(first + v)).filter(known);
    let joiners = "\u{200C}\u{200D}";
    [all + joiners + "\u{25CC} ", some.chain(joiners.chars()).collect()]
}

/// Syllables as they are built, by chance, of a script whose letters begin at `first`: consonants, each with a
/// virama to the next, `r` among them more often than others; then signs; and here and there what is not letters.
fn syllables_of(first: u32, all: &str, count: usize) -> Vec<String> {
    let of = |places: &[u32]| -> Vec<char> {
        let known = |c: &char| all.contains(*c);
        places.iter().filter_map(|v| char::from_u32(first + v)).filter(known).collect()
    };
    let letters = of(&[
        0x15, 0x17, 0x1F, 0x24, 0x26, 0x28, 0x2C, 0x2E, 0x2F, 0x30, 0x30, 0x30, 0x32, 0x33, 0x35,
        0x37,
    ]);
    let signs =
        of(&[0x3E, 0x3F, 0x40, 0x41, 0x42, 0x43, 0x46, 0x47, 0x48, 0x4A, 0x4B, 0x4C, 0x57, 0x62]);
    let (last, virama) = (of(&[1, 2, 3]), of(&[0x4D]));
    // Accents of the Vedas, signs like letters, places for letters, numbers small and raised.
    let others: Vec<char> = "\u{1CD0}\u{1CD2}\u{1CD4}\u{1CE1}\u{1CE2}\u{1CE9}\u{1CED}\u{1CEE}\u{1CF2}\u{1CF4}\u{1CF5}\u{A8E0}\u{A8E8}\u{A8F2}\u{A8FB}\u{951}\u{952}\u{953}\u{964}\u{A0}\u{D7}\u{2010}\u{2013}\u{2022}\u{25CC}\u{25FB}\u{B2}\u{2074}\u{2082} -("
        .chars()
        .collect();
    let mut state = 0x2545_F491_4F6C_DD1D_u64 ^ u64::from(first);
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 20) as usize % below
    };
    let nukta = of(&[0x3C]);
    (0..count)
        .map(|_| {
            let mut out = String::new();
            for _ in 0..=next(2) {
                for i in 0..=next(4) {
                    if i > 0 {
                        out.extend(virama.iter());
                        out.push_str(["", "", "", "", "\u{200D}", "\u{200C}"][next(6)]);
                    }
                    out.push(letters[next(letters.len())]);
                    out.extend(nukta.iter().filter(|_| next(8) == 0));
                }
                for _ in 0..next(3) {
                    out.push(signs[next(signs.len())]);
                }
                out.extend(virama.iter().filter(|_| next(6) == 0));
                if next(4) == 0 {
                    out.push(last[next(last.len())]);
                }
                if next(5) == 0 {
                    out.push(others[next(others.len())]);
                }
            }
            out
        })
        .collect()
}

/// (`COUNT` times as many strings, begun from `SEED`: for a longer look.)
#[test]
fn indian_scripts_are_written_as_harfbuzz_writes_them() {
    let count: usize = std::env::var("COUNT").map_or(1, |v| v.parse().unwrap());
    let mut done = 0;
    std::thread::scope(|scope| {
        for (script, first, fonts) in INDIAN {
            for font in fonts {
                done += 1;
                scope.spawn(move || {
                    let font = Path::new("/usr/share/fonts/truetype").join(font);
                    let [all, some] = letters_of(first);
                    let each: Vec<char> = all.chars().collect();
                    // Each letter before every other.
                    let pairs = each.iter().flat_map(|a| each.iter().map(move |b| [*a, *b]));
                    let mut lines: Vec<String> = pairs.map(|pair| pair.iter().collect()).collect();
                    lines.extend(words_of(&all, 1000 * count, 7));
                    lines.extend(syllables_of(first, &all, 3000 * count));
                    lines.extend(words_of(&some, 1500 * count, 12));
                    lines.extend(words_of(&(some + &all), 1000 * count, 12));
                    compare_indic(font.to_str().unwrap(), &lines, *script);
                });
            }
        }
    });
    assert_eq!(done, 21);
}

/// Other scripts whose letters change places, by the tag fonts have, with their fonts.
const OTHERS: [(&[u8; 4], &[&str]); 31] = [
    (b"sinh", &["SansSinhala", "SerifSinhala"]),
    (b"khmr", &["SansKhmer", "SerifKhmer"]),
    (b"mymr", &["SansMyanmar", "SerifMyanmar"]),
    (b"thai", &["SansThai", "SerifThai"]),
    (b"lao ", &["SansLao", "SerifLao"]),
    (b"tibt", &["SerifTibetan"]),
    (b"java", &["SansJavanese"]),
    (b"bali", &["SansBalinese", "SerifBalinese"]),
    (b"lana", &["SansTaiTham"]),
    (b"cham", &["SansCham"]),
    (b"bugi", &["SansBuginese"]),
    (b"limb", &["SansLimbu"]),
    (b"lepc", &["SansLepcha"]),
    (b"sund", &["SansSundanese"]),
    (b"tale", &["SansTaiLe"]),
    (b"tavt", &["SansTaiViet"]),
    (b"mtei", &["SansMeeteiMayek"]),
    (b"cakm", &["SansChakma"]),
    (b"batk", &["SansBatak"]),
    (b"rjng", &["SansRejang"]),
    (b"kali", &["SansKayahLi"]),
    (b"saur", &["SansSaurashtra"]),
    (b"brah", &["SansBrahmi"]),
    (b"gran", &["SansGrantha", "SerifGrantha"]),
    (b"sylo", &["SansSylotiNagri"]),
    (b"tglg", &["SansTagalog"]),
    (b"newa", &["SansNewa"]),
    (b"shrd", &["SansSharada"]),
    (b"kthi", &["SansKaithi"]),
    (b"marc", &["SansMarchen"]),
    (b"bhks", &["SansBhaiksuki"]),
];

/// Words as they are written, with what strings by chance have hardly ever: letters over others, and under them.
fn real_words(script: [u8; 4]) -> &'static [&'static str] {
    match &script {
        b"mymr" => &[
            "မြန်မာဘာသာ",
            "အင်္ဂလိပ်",
            "သင်္ဘော",
            "င်္က",
            "င်္ကြွေ",
            "င်္ဂျီ",
            "င်္",
            "ရ်္က",
            "ၚ်္ဂ",
            "ကျွန်ုပ်",
            "ဗုဒ္ဓ",
            "မင်္ဂလာပါ",
        ],
        b"khmr" => &["ភាសាខ្មែរ", "ស្ត្រី", "ក្រុមហ៊ុន", "ព្រះ", "សង្គ្រាម", "ខ្ញុំ", "ក្រោយ", "អង្គរ"],
        b"sinh" => {
            &["ශ්\u{200D}රී ලංකාව", "සිංහල", "ක්\u{200D}ෂේත්\u{200D}ර", "ර්\u{200D}ක", "ප්\u{200D}රෝ", "කෞ"]
        }
        b"tibt" => &["བོད་ཡིག", "བསྒྲུབས", "རྫོང་ཁ", "ཨོཾ་མ་ཎི་པདྨེ་ཧཱུྃ"],
        b"java" => &["ꦧꦱꦗꦮ", "ꦏꦿꦺꦴ", "ꦱꦿꦶ", "ꦤ꧀ꦢꦺ"],
        b"bali" => &["ᬩᬮᬶ", "ᬓ᭄ᬭᭀ", "ᬰ᭄ᬭᬷ"],
        b"thai" => &["ภาษาไทย", "น้ำ", "ทั้งหมด", "กตัญญู"],
        b"lao " => &["ພາສາລາວ", "ນ້ຳ"],
        _ => &[],
    }
}

#[test]
fn scripts_of_south_east_asia_are_written_as_harfbuzz_writes_them() {
    let count: usize = std::env::var("COUNT").map_or(1, |v| v.parse().unwrap());
    let only = std::env::var("ONLY").unwrap_or_default();
    std::thread::scope(|scope| {
        for (script, fonts) in OTHERS {
            for font in fonts.iter().filter(|font| font.contains(&only)) {
                scope.spawn(move || {
                    let known = |c: &char| paranoid_unicode::script(*c) == *script;
                    let own = ('\u{E00}'..='\u{11FFF}').filter(known).collect::<String>();
                    let signs: String = own.chars().filter(|&c| is_mark(c)).collect();
                    let all = own.clone() + "\u{200C}\u{200D}\u{25CC} ";
                    let each: Vec<char> = all.chars().collect();
                    let pairs = each.iter().flat_map(|a| each.iter().map(move |b| [*a, *b]));
                    let mut lines: Vec<String> = pairs.map(|pair| pair.iter().collect()).collect();
                    lines.truncate(12_000);
                    lines.extend(real_words(*script).iter().map(|&word| word.to_owned()));
                    lines.extend(words_of(&all, 2000 * count, 7));
                    lines.extend(words_of(&(own.repeat(2) + &signs.repeat(5)), 2000 * count, 9));
                    let name = format!("/usr/share/fonts/truetype/noto/Noto{font}-Regular.ttf");
                    compare_indic(&name, &lines, *script);
                });
            }
        }
    });
}

/// Letters and signs of scripts that are set by syllables, the most telling first; each is a glyph of a font made
/// here, 23 of them. By the tag the font has, and the script's.
const OF_SYLLABLES: [(&[u8; 4], &[u8; 4], &str); 14] = [
    (
        b"dev2",
        b"deva",
        "\u{915}\u{930}\u{94D}\u{93F}\u{937}\u{93E}\u{902}\u{93C}\u{924}\u{92F}\u{941}\u{947}\u{905}\u{951}\u{93D}\u{25CC}\u{903}\u{967}\u{94B}\u{926}\u{939}\u{91C}\u{945}",
    ),
    (
        b"deva",
        b"deva",
        "\u{915}\u{930}\u{94D}\u{93F}\u{937}\u{93E}\u{902}\u{93C}\u{924}\u{92F}\u{941}\u{947}\u{905}\u{951}\u{93D}\u{25CC}\u{903}\u{967}\u{94B}\u{926}\u{939}\u{91C}\u{945}",
    ),
    (
        b"bng2",
        b"beng",
        "\u{995}\u{9B0}\u{9CD}\u{9BF}\u{9AF}\u{9BE}\u{9C7}\u{9BC}\u{9A4}\u{9B7}\u{9C1}\u{9CB}\u{985}\u{981}\u{9BD}\u{25CC}\u{983}\u{9E7}\u{9D7}\u{9A6}\u{9A8}\u{9C0}\u{9CE}",
    ),
    (
        b"tel2",
        b"telu",
        "\u{C15}\u{C30}\u{C4D}\u{C3F}\u{C37}\u{C3E}\u{C02}\u{C46}\u{C24}\u{C2F}\u{C41}\u{C47}\u{C05}\u{C55}\u{C3D}\u{25CC}\u{C03}\u{C67}\u{C4A}\u{C26}\u{C28}\u{C40}\u{C56}",
    ),
    (
        b"knda",
        b"knda",
        "\u{C95}\u{CB0}\u{CCD}\u{CBF}\u{CB7}\u{CBE}\u{C82}\u{CC6}\u{CA4}\u{CAF}\u{CC1}\u{CD5}\u{C85}\u{CBC}\u{CBD}\u{25CC}\u{C83}\u{CE7}\u{CC2}\u{CA6}\u{CA8}\u{CC0}\u{CD6}",
    ),
    (
        b"mlm2",
        b"mlym",
        "\u{D15}\u{D30}\u{D4D}\u{D46}\u{D2F}\u{D3E}\u{D02}\u{D4E}\u{D35}\u{D32}\u{D41}\u{D47}\u{D05}\u{D3F}\u{D3D}\u{25CC}\u{D03}\u{D67}\u{D4A}\u{D24}\u{D28}\u{D57}\u{D7A}",
    ),
    (
        b"mlym",
        b"mlym",
        "\u{D15}\u{D30}\u{D4D}\u{D46}\u{D2F}\u{D3E}\u{D02}\u{D4E}\u{D35}\u{D32}\u{D41}\u{D47}\u{D05}\u{D3F}\u{D3D}\u{25CC}\u{D03}\u{D67}\u{D4A}\u{D24}\u{D28}\u{D57}\u{D7A}",
    ),
    (
        b"khmr",
        b"khmr",
        "\u{1780}\u{179A}\u{17D2}\u{17C1}\u{17BE}\u{17B7}\u{17BB}\u{17B6}\u{17C9}\u{17C6}\u{17C7}\u{17CB}\u{178F}\u{179F}\u{17CA}\u{25CC}\u{1784}\u{17B9}\u{17C4}\u{17D0}\u{17E1}\u{17A2}\u{17C0}",
    ),
    (
        b"mym2",
        b"mymr",
        "\u{1000}\u{1004}\u{103A}\u{1039}\u{1031}\u{103C}\u{103B}\u{102F}\u{1036}\u{103D}\u{103E}\u{102D}\u{1037}\u{1038}\u{101B}\u{25CC}\u{102C}\u{FE00}\u{1032}\u{1063}\u{1021}\u{1041}\u{1060}",
    ),
    (
        b"java",
        b"java",
        "\u{A98F}\u{A9AB}\u{A9C0}\u{A9BA}\u{A9B6}\u{A9B8}\u{A9B4}\u{A982}\u{A9BF}\u{A9BE}\u{A9B3}\u{A983}\u{A981}\u{A9BD}\u{A9BC}\u{25CC}\u{A9A4}\u{A9D1}\u{A9B1}\u{A984}\u{A9AE}\u{A9BB}\u{A9AD}",
    ),
    (
        b"sinh",
        b"sinh",
        "\u{D9A}\u{DBB}\u{DCA}\u{DD9}\u{DCF}\u{DD2}\u{D82}\u{DBA}\u{DD4}\u{DDC}\u{D83}\u{DDA}\u{D85}\u{DD0}\u{DDF}\u{25CC}\u{DC2}\u{DE7}\u{DDE}\u{DB1}\u{DB8}\u{DD6}\u{DC3}",
    ),
    (
        b"lana",
        b"lana",
        "\u{1A20}\u{1A41}\u{1A60}\u{1A6E}\u{1A65}\u{1A69}\u{1A63}\u{1A55}\u{1A56}\u{1A75}\u{1A74}\u{1A58}\u{1A6F}\u{1A7A}\u{1A61}\u{25CC}\u{1A36}\u{1A81}\u{1A5B}\u{1A4B}\u{1A3E}\u{1A7F}\u{1A57}",
    ),
    (
        b"tibt",
        b"tibt",
        "\u{F40}\u{F62}\u{F92}\u{F72}\u{F71}\u{F74}\u{F7A}\u{FB2}\u{F90}\u{F7E}\u{F39}\u{F84}\u{F0B}\u{F7C}\u{F83}\u{25CC}\u{F66}\u{F21}\u{F35}\u{FAD}\u{F68}\u{F3E}\u{F3F}",
    ),
    (
        b"brah",
        b"brah",
        "\u{11013}\u{1102D}\u{11046}\u{11042}\u{11038}\u{1103A}\u{1103C}\u{11001}\u{11002}\u{1107F}\u{11052}\u{11053}\u{11003}\u{11004}\u{11005}\u{25CC}\u{11020}\u{11066}\u{1105B}\u{11047}\u{11022}\u{11044}\u{11030}",
    ),
];

/// All that these scripts are asked to have, and some all have.
const ASKED: [&[u8; 4]; 27] = [
    b"locl", b"ccmp", b"nukt", b"akhn", b"rphf", b"rkrf", b"pref", b"blwf", b"abvf", b"half",
    b"pstf", b"vatu", b"cjct", b"cfar", b"init", b"pres", b"abvs", b"blws", b"psts", b"haln",
    b"isol", b"medi", b"fina", b"rlig", b"calt", b"clig", b"rclt",
];

impl Chance {
    /// `GSUB` of one script: features by chance, each of a lookup of its own, and some lookups that others call.
    fn syllables(&mut self, script: [u8; 4]) -> Vec<u8> {
        let mut asked: Vec<&[u8; 4]> = Vec::new();
        for _ in 0..9 {
            let one = ASKED[usize::from(self.below(27))];
            if !asked.contains(&one) {
                asked.push(one);
            }
        }
        asked.sort_unstable();
        let count = asked.len() as u16;
        let all = count + 2;
        let lookups = (0..all).map(|own| {
            let kind = [1, 1, 1, 2, 4, 4, 4, 5, 6, 6][usize::from(self.below(10))];
            let part = self.forms(kind, (own, all));
            let flags = [0, 0, 0, 0, 8, 2][usize::from(self.below(6))];
            Tree::of(&[kind, flags, 1]).to(part)
        });
        let list = Tree::of(&[all]).all(lookups.collect::<Vec<_>>());
        let two = |tag: &[u8; 4]| [[tag[0], tag[1]], [tag[2], tag[3]]].map(u16::from_be_bytes);
        let features = (0..).zip(&asked).fold(Tree::of(&[count]), |tree, (i, tag)| {
            tree.and(&two(tag)).to(Tree::of(&[0, 1, i]))
        });
        let numbers: Vec<u16> = (0..count).collect();
        let language = Tree::of(&[0, 0xFFFF, count]).and(&numbers);
        let own = Tree { words: vec![0, 0], under: vec![(0, language)] };
        let scripts = Tree::of(&[1]).and(&two(&script)).to(own);
        Tree::of(&[1, 0]).to(scripts).to(features).to(list).bytes()
    }
}

/// Fonts made up for scripts that are set by syllables: every feature those have, with rules by chance, on strings
/// by chance. (Real fonts have few of them each, and some none has that is at hand.)
#[test]
fn made_up_fonts_of_syllables_are_shaped_as_harfbuzz_shapes_them() {
    let fonts: u64 = std::env::var("FONTS").map_or(280, |v| v.parse().unwrap());
    let first: u64 = std::env::var("FIRST").map_or(1, |v| v.parse().unwrap());
    let folder = std::env::temp_dir().join(format!("paranoid-syllables-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut wrong: Vec<(usize, String)> = Vec::new();
    for seed in first..first + fonts {
        let mut chance = Chance(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let (tag, script, letters) = OF_SYLLABLES[(seed % 14) as usize];
        let letters: Vec<char> = letters.chars().collect();
        assert_eq!(letters.len(), 23);
        // Each letter its own group: from, to, and its glyph.
        let mut groups: Vec<[u32; 3]> =
            (1..).zip(&letters).map(|(id, &c)| [c.into(), c.into(), id]).collect();
        groups.sort_unstable();
        let long = |v: u32| v.to_be_bytes().to_vec();
        let head = [words(&[0, 1, 3, 10, 0, 12, 12, 0]), long(16 + 12 * 23), long(0), long(23)];
        let cmap = [head.concat(), groups.concat().into_iter().flat_map(long).collect()].concat();
        let widths: Vec<u16> = (0..64).flat_map(|i| [500 + 10 * i, 0]).collect();
        let font = with(&[
            (b"cmap", cmap),
            (b"hhea", table(36, &[(0, 1), (34, 64)])),
            (b"hmtx", words(&widths)),
            (b"GDEF", chance.kinds()),
            (b"GSUB", chance.syllables(*tag)),
        ]);
        let path = folder.join(format!("{seed}.ttf"));
        std::fs::write(&path, &font).unwrap();
        let line = |chance: &mut Chance| -> String {
            let one = |chance: &mut Chance| match chance.below(24) {
                0 => '\u{200C}',
                1 => '\u{200D}',
                2 => ' ',
                // (The virama, often.)
                3..=5 => letters[2],
                6..=9 => letters[usize::from(chance.below(23))],
                _ => letters[usize::from(chance.below(9))],
            };
            (0..=chance.below(9)).map(|_| one(chance)).collect()
        };
        let lines: Vec<String> = (0..80).map(|_| line(&mut chance)).collect();
        let face = Face::parse(&font, 0).unwrap();
        let how = Shaping { script: *script, ..PLAIN };
        let theirs = harfbuzz_with(path.to_str().unwrap(), &lines, how, "");
        let plain = |all: Vec<Seen>| all.into_iter().map(|g| (g.0, g.2, g.3)).collect::<Vec<_>>();
        for (line, theirs) in lines.iter().zip(theirs) {
            let (ours, theirs) = (plain(ours(&face, line, how)), plain(theirs));
            if ours != theirs && ours.len() <= 64 {
                let codes: Vec<String> =
                    line.chars().map(|c| format!("{:X}", u32::from(c))).collect();
                let ids =
                    |all: &[(u16, i32, (i32, i32))]| all.iter().map(|g| g.0).collect::<Vec<_>>();
                let tag = str::from_utf8(tag).unwrap();
                wrong.push((
                    line.len(),
                    format!(
                        "{seed} {tag}: {}\n  ours   {:?}\n  theirs {:?}",
                        codes.join(" "),
                        ids(&ours),
                        ids(&theirs)
                    ),
                ));
            }
        }
    }
    if std::env::var("KEEP").is_err() {
        std::fs::remove_dir_all(&folder).unwrap();
    }
    wrong.sort();
    let shown: Vec<String> = wrong.iter().take(20).map(|one| one.1.clone()).collect();
    assert!(wrong.is_empty(), "{} differ\n{}", wrong.len(), shown.join("\n"));
}
