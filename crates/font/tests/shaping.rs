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

use paranoid_font::{Char, Error, Face, Fuel, Shaping};
use paranoid_unicode::{is_ignorable, is_mark};
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

fn data(name: &str) -> Vec<u8> {
    std::fs::read(Path::new("/opt/resvg-fonts").join(name)).unwrap()
}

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
    let mut child = Command::new("hb-shape")
        .arg(Path::new("/opt/resvg-fonts").join(font))
        .args([
            "--no-glyph-names",
            "--output-format=json",
            "--cluster-level=1",
            "--remove-default-ignorables",
        ])
        .arg(format!("--script={}", str::from_utf8(&how.script).unwrap()))
        .arg(format!("--direction={}", if how.backward { "rtl" } else { "ltr" }))
        .arg(format!("--features={}", features.join(",")))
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
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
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

/// Big-endian words.
fn words(all: &[u16]) -> Vec<u8> {
    all.iter().flat_map(|v| v.to_be_bytes()).collect()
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

/// A small real font, with these tables in the place of its own or added.
fn with(own: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let font = data("NotoSansNoOS2.subset.ttf");
    // 63 glyphs of no width, at U+E001 and after.
    let mut cmap = words(&[0, 1, 3, 10, 0, 12, 12, 0]);
    cmap.extend([28u32, 0, 1, 0xE001, 0xE03F, 1].map(u32::to_be_bytes).concat());
    let known: [(&[u8; 4], Vec<u8>); 4] = [
        (b"cmap", cmap),
        (b"maxp", [&[0, 0, 0x50, 0][..], &[0, 64]].concat()),
        (b"hhea", table(36, &[(34, 1)])),
        (b"hmtx", vec![0; 4]),
    ];
    let asked = |tag: &[u8; 4]| own.iter().any(|(new, _)| *new == tag);
    let own: Vec<(&[u8; 4], Vec<u8>)> =
        own.iter().cloned().chain(known.into_iter().filter(|(tag, _)| !asked(tag))).collect();
    let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
    let number = |at: usize| u32::from_be_bytes(font[at..at + 4].try_into().unwrap()) as usize;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..count)
        .map(|i| 12 + 16 * i)
        .map(|at| {
            let start = number(at + 8);
            (font[at..at + 4].try_into().unwrap(), font[start..start + number(at + 12)].to_vec())
        })
        .filter(|(tag, _)| {
            !own.iter().any(|(new, _)| *new == tag) && tag != b"GPOS" && tag != b"GSUB"
        })
        .collect();
    tables.extend(own.iter().map(|(tag, table)| (**tag, table.clone())));
    let mut out =
        [&[0, 1, 0, 0][..], &u16::try_from(tables.len()).unwrap().to_be_bytes(), &[0; 6]].concat();
    let mut at = 12 + 16 * tables.len();
    for (tag, table) in &tables {
        let place = [at, table.len()].map(|v| u32::try_from(v).unwrap().to_be_bytes()).concat();
        out.extend([&tag[..], &[0; 4], &place].concat());
        at += table.len();
    }
    for (_, table) in tables {
        out.extend(table);
    }
    out
}

/// Words put at places of a table of `len` bytes.
fn table(len: usize, words: &[(usize, i16)]) -> Vec<u8> {
    let mut out = vec![0; len];
    for &(at, v) in words {
        out.splice(at..at + 2, v.to_be_bytes());
    }
    out
}

fn advances(font: &[u8], ids: &[u16], kerning: bool) -> Vec<i32> {
    let how = Shaping { kerning, ..PLAIN };
    let out = Face::parse(font, 0).unwrap().shape(&glyphs(ids), how, &mut Fuel::new(2000)).unwrap();
    out.iter().map(|g| g.advance).collect()
}

#[test]
fn heights_are_those_the_font_means() {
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
