//! Fuel against the clock (docs/plan.md §3): every class of glyph, ordinary and hostile, timed in a
//! release build (the gate runs this file with `--release`). None may take more than 60 nanoseconds a
//! unit, which is a point or an operator with all it draws; paranoid-svg charges it as such.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the reader: built fonts, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
use clock::Clock;
use paranoid_font::{Char, Error, Face, Fuel, Outline, Shaping, cff, truetype};

/// Reads one glyph.
type Read<'f> = &'f dyn Fn(&mut Fuel) -> Result<Outline, Error>;

/// The best of five: nanoseconds a unit, and the units.
fn per_unit(read: Read<'_>) -> (f64, u64) {
    const ALL: u64 = 1 << 21;
    let (mut best, mut units) = (f64::MAX, 0);
    for _ in 0..5 {
        let mut fuel = Fuel::new(ALL);
        let start = Clock::now();
        let result = read(&mut fuel);
        best = best.min(start.elapsed().as_nanos() as f64);
        assert!(matches!(result, Ok(_) | Err(Error::Exhausted | Error::Malformed)), "{result:?}");
        units = ALL - fuel.remaining();
    }
    (best / units as f64, units)
}

fn words(all: &[u16]) -> Vec<u8> {
    all.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// A TrueType font of these glyphs.
fn truetype(glyphs: &[Vec<u8>]) -> truetype::Font<Vec<u8>> {
    let mut glyf = Vec::new();
    let mut loca = vec![0u8; 4];
    for glyph in glyphs {
        glyf.extend(glyph);
        loca.extend((glyf.len() as u32).to_be_bytes());
    }
    let mut head = vec![0u8; 54];
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[51] = 1;
    let count = (glyphs.len() as u16).to_be_bytes();
    let maxp = [&[0, 0, 0x50, 0], &count[..]].concat();
    let tables: [(&[u8; 4], Vec<u8>); 5] = [
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", vec![0; 36]),
        (b"loca", loca),
        (b"maxp", maxp),
    ];
    let mut out = [&[0, 1, 0, 0, 0, 5][..], &[0; 6]].concat();
    let mut at = 12 + 16 * tables.len() as u32;
    for (tag, data) in &tables {
        out.extend(tag.iter().chain(&[0; 4]));
        out.extend(at.to_be_bytes().iter().chain(&(data.len() as u32).to_be_bytes()));
        at += data.len() as u32;
    }
    for (_, data) in tables {
        out.extend(data);
    }
    truetype::Font::parse(out).unwrap()
}

/// A CFF font of these charstrings, with these global subroutines.
fn cff(glyphs: &[Vec<u8>], subroutines: &[Vec<u8>]) -> cff::Font<Vec<u8>> {
    let index = |objects: &[Vec<u8>]| {
        let mut out = (objects.len() as u16).to_be_bytes().to_vec();
        if objects.is_empty() {
            return out;
        }
        out.push(4);
        let mut at = 1u32;
        out.extend(at.to_be_bytes());
        for object in objects {
            at += object.len() as u32;
            out.extend(at.to_be_bytes());
        }
        out.extend(objects.concat());
        out
    };
    let build = |at: i32| {
        let top = [&[29][..], &at.to_be_bytes(), &[17]].concat();
        let start = [&[1, 0, 4, 4][..], &index(&[b"T".to_vec()]), &index(&[top]), &index(&[])];
        [start.concat(), index(subroutines)].concat()
    };
    let start = build(build(0).len() as i32);
    cff::Font::parse([start, index(glyphs)].concat()).unwrap()
}

#[test]
fn no_class_of_glyph_costs_more_than_its_fuel() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let points = 60_000u16;
    let simple = |flag: u8, contours: u16, delta: usize| {
        let mut glyph = [&contours.to_be_bytes()[..], &[0; 8]].concat();
        for i in 1..=contours {
            glyph.extend((points / contours * i - 1).to_be_bytes());
        }
        glyph.extend([0, 0]);
        glyph.extend(vec![flag; usize::from(points)]);
        glyph.extend(vec![1; usize::from(points) * delta]);
        glyph
    };
    // Eight components each, of the glyph after.
    let composite = |of: u16| {
        let mut glyph = vec![0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0];
        for i in 0..8 {
            let flags: u16 = if i < 7 { 0x0023 } else { 0x0003 };
            glyph.extend([flags.to_be_bytes(), of.to_be_bytes(), [0, 1], [0, 1]].concat());
        }
        glyph
    };
    let tree: Vec<Vec<u8>> = (1..=7).map(composite).chain([vec![]]).collect();
    let of_points: Vec<Vec<u8>> = vec![composite(1), simple(0x36, 1, 2)];
    let (steps, curves) = (truetype(&[simple(0x37, 1, 2)]), truetype(&[simple(0x36, 1, 2)]));
    let small = truetype(&[simple(0x37, points / 2, 2)]);
    let (tree, of_points) = (truetype(&tree), truetype(&of_points));
    // One point and next to nothing else, 2,000 times.
    let point = [words(&[1, 0, 0, 0, 0, 0, 0]), vec![0x37, 1, 1, 0]].concat();
    let mut many = words(&[0xFFFF, 0, 0, 0, 0]);
    many.extend((1..=2000).flat_map(|i| words(&[if i < 2000 { 0x22 } else { 2 }, 0, 0])));
    let tiny = truetype(&[point, many]);
    let numbers = |n: usize, op: u8| [vec![140; n], vec![op]].concat();
    let start = [140, 140, 21];
    let glyph = |body: Vec<u8>| cff(&[vec![14], [&start[..], &body, &[14]].concat()], &[]);
    // Each calls the next ten times.
    let call = |n: u8| [139 - 107 + n, 29].repeat(10).into_iter().chain([11]).collect::<Vec<u8>>();
    let calls: Vec<Vec<u8>> =
        (1..=9).map(call).chain([[numbers(48, 5), vec![11]].concat()]).collect();
    let calls = cff(&[vec![14], [&start[..], &[139 - 107, 29, 14]].concat()], &calls);
    let classes: [(&str, Read<'_>); 12] = [
        ("points on the curve", &|fuel| steps.outline(0, fuel)),
        ("points off the curve", &|fuel| curves.outline(0, fuel)),
        ("contours of two points", &|fuel| small.outline(0, fuel)),
        ("components in components", &|fuel| tree.outline(0, fuel)),
        ("one glyph many times", &|fuel| of_points.outline(0, fuel)),
        ("lines", &{
            let font = glyph(numbers(48, 5).repeat(1000));
            move |fuel| font.outline(1, fuel)
        }),
        ("curves", &{
            let font = glyph(numbers(48, 8).repeat(1000));
            move |fuel| font.outline(1, fuel)
        }),
        ("numbers", &{
            let font = glyph([numbers(48, 5)].concat().repeat(1000));
            move |fuel| font.outline(1, fuel)
        }),
        ("roots and sums", &{
            let font = glyph([140, 12, 26, 140, 12, 10, 12, 18].repeat(10_000));
            move |fuel| font.outline(1, fuel)
        }),
        ("rolls", &{
            let one = [vec![140; 40], [179, 140, 12, 30].repeat(500), numbers(0, 5)].concat();
            let font = glyph(one.repeat(20));
            move |fuel| font.outline(1, fuel)
        }),
        ("calls in calls", &|fuel| calls.outline(1, fuel)),
        ("components of a point each", &|fuel| tiny.outline(1, fuel)),
    ];
    let mut dearest = (0.0, "");
    for (name, read) in classes {
        let (mut ns, units) = per_unit(read);
        // What is too dear is timed again after a while: it stays so, unless it was the machine that was busy.
        for _ in 0..6 {
            if ns <= 60.0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
            ns = ns.min(per_unit(read).0);
        }
        eprintln!("{name:32} {units:>12} units {ns:>8.3} ns/unit");
        if ns > dearest.0 {
            dearest = (ns, name);
        }
    }
    // And a font that is all tables, each looked for among them.
    let data = std::fs::read("/opt/resvg-fonts/NotoSans-Regular.ttf").unwrap();
    let start = Clock::now();
    truetype::Font::parse(&data).unwrap();
    eprintln!("a real font parsed in {:?}", start.elapsed());
    assert!(dearest.0 <= 60.0, "{}: {:.3} ns/unit", dearest.1, dearest.0);
}

/// The best of five: nanoseconds a unit, and the units, for setting text.
fn per_unit_set(font: &[u8], text: &str, script: [u8; 4]) -> (f64, u64) {
    const ALL: u64 = 1 << 22;
    let face = Face::parse(font, 0).unwrap();
    let text: Vec<Char> =
        text.chars().enumerate().map(|(cluster, c)| Char { c, cluster, apart: false }).collect();
    let how = Shaping {
        script,
        backward: script == *b"arab",
        ligatures: true,
        kerning: true,
        small_capitals: false,
        vertical: false,
    };
    let (mut best, mut units) = (f64::MAX, 0);
    for _ in 0..5 {
        let mut fuel = Fuel::new(ALL);
        let start = Clock::now();
        let result = face.shape(&text, how, &mut fuel);
        best = best.min(start.elapsed().as_nanos() as f64);
        assert!(matches!(result, Ok(_) | Err(Error::Exhausted)), "{result:?}");
        units = ALL - fuel.remaining();
    }
    (best / units as f64, units)
}

#[test]
fn no_class_of_text_costs_more_than_its_fuel() {
    if cfg!(debug_assertions) {
        return;
    }
    let file = |name: &str| std::fs::read(format!("/opt/resvg-fonts/{name}")).unwrap();
    let (amiri, sans) = (file("Amiri-Regular.ttf"), file("NotoSans-Regular.ttf"));
    let deva = file("NotoSansDevanagari-Regular.ttf");
    let old = std::fs::read("/usr/share/fonts/truetype/Gargi/Gargi.ttf").unwrap();
    let telugu = "/usr/share/fonts/truetype/noto/NotoSansTelugu-Regular.ttf";
    let telugu = std::fs::read(telugu).unwrap();
    let (arab, latn, hindi, telu) = (b"arab", b"latn", b"deva", b"telu");
    let noto = |name: &str| {
        std::fs::read(format!("/usr/share/fonts/truetype/noto/{name}-Regular.ttf")).unwrap()
    };
    let (khmer, burmese) = (noto("NotoSansKhmer"), noto("NotoSansMyanmar"));
    let (sinhala, tibetan) = (noto("NotoSansSinhala"), noto("NotoSerifTibetan"));
    let (thai, cambodian, mymr) = (noto("NotoSansThai"), b"khmr", b"mymr");
    let (sinh, tibt) = (b"sinh", b"tibt");
    let classes = [
        ("Arabic", &amiri, "بِسْمِ ٱللَّهِ ٱلرَّحْمَٰنِ ".repeat(200), arab),
        ("Arabic letters", &amiri, "سسسبببلللا".repeat(500), arab),
        ("one letter in Arabic", &amiri, "ا".to_owned(), arab),
        ("Arabic marks", &amiri, "\u{64E}\u{651}".repeat(3000), arab),
        ("Latin", &sans, "Office fjord AVATAR ".repeat(500), latn),
        ("Latin marks", &sans, "e\u{301}\u{323}\u{308}".repeat(1000), latn),
        ("marks on one letter", &sans, format!("e{}", "\u{301}".repeat(5000)), latn),
        ("one letter", &sans, "a".to_owned(), latn),
        ("what shows nothing", &sans, "\u{200D}\u{200C}".repeat(5000), latn),
        ("Hindi", &deva, "क्षत्रिय हिन्दी स्त्री कर्म ".repeat(200), hindi),
        ("Hindi in an old font", &old, "क्षत्रिय हिन्दी स्त्री कर्म ".repeat(200), hindi),
        ("Telugu", &telugu, "స్త్రీ క్ష్మి రాజ్యం ".repeat(300), telu),
        ("one syllable without end", &deva, "क्".repeat(5000), hindi),
        ("signs without end", &deva, format!("क{}", "\u{93F}\u{94D}".repeat(5000)), hindi),
        ("signs behind half letters", &deva, "क्".repeat(1000) + &"क\u{93F}".repeat(1000), hindi),
        ("joiners that lead nowhere", &deva, "\u{200D}\u{200C}".repeat(5000), hindi),
        ("half letters divided", &deva, "क्\u{200C}".repeat(3000), hindi),
        ("syllables of nothing", &deva, "\u{93E}\u{902}\u{94D}".repeat(2000), hindi),
        (
            "all letters there are",
            &telugu,
            ('\u{C05}'..='\u{C39}').collect::<String>().repeat(100),
            telu,
        ),
        ("Khmer", &khmer, "ភាសាខ្មែរ ស្ត្រី ".repeat(300), cambodian),
        ("Khmer letters under one", &khmer, "ក".to_owned() + &"្រ".repeat(5000), cambodian),
        ("vowels before one letter", &khmer, "ក".to_owned() + &"្កេ".repeat(5000), cambodian),
        ("Khmer joiners", &khmer, "\u{200D}".repeat(10_000), cambodian),
        ("Burmese", &burmese, "မြန်မာဘာသာ င်္ဂ ".repeat(300), mymr),
        ("Burmese letters under one", &burmese, "က".to_owned() + &"္က".repeat(5000), mymr),
        ("Burmese vowels", &burmese, "က".to_owned() + &"ေ".repeat(5000), mymr),
        ("Sinhala", &sinhala, "ශ්\u{200D}රී ලංකාව සිංහල ".repeat(300), sinh),
        ("Sinhala letters in one", &sinhala, "ක්\u{200D}".repeat(4000) + "කෙ", sinh),
        ("Sinhala vowels", &sinhala, "ක".to_owned() + &"ෙ".repeat(5000), sinh),
        ("dividers before a joiner", &sinhala, "\u{200C}\u{200D}".repeat(5000), sinh),
        (
            "dividers and many joiners",
            &sinhala,
            "\u{200C}".repeat(5000) + &"\u{200D}".repeat(5000),
            sinh,
        ),
        ("Tibetan", &tibetan, "བོད་ཡིག བསྒྲུབས ".repeat(300), tibt),
        ("Tibetan letters under one", &tibetan, "ཀ".to_owned() + &"ྐ".repeat(5000), tibt),
        ("Thai", &thai, "ภาษาไทย น้ำ ".repeat(300), b"thai"),
        (
            "Thai `am` after many tones",
            &thai,
            "\u{E48}".repeat(3000) + &"\u{E33}".repeat(3000),
            b"thai",
        ),
        ("one letter of Hindi", &deva, "क".to_owned(), hindi),
    ];
    let mut dearest = (0.0, "");
    for (name, font, text, script) in &classes {
        let (mut ns, units) = per_unit_set(font, text, **script);
        for _ in 0..6 {
            if ns <= 60.0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
            ns = ns.min(per_unit_set(font, text, **script).0);
        }
        eprintln!("{name:32} {units:>12} units {ns:>8.3} ns/unit");
        if ns > dearest.0 {
            dearest = (ns, *name);
        }
    }
    assert!(dearest.0 <= 60.0, "{}: {:.3} ns/unit", dearest.1, dearest.0);
}
