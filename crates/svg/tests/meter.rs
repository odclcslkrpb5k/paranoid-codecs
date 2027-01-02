//! The work meter against the clock (docs/plan.md §3), as for the codecs: every class of file,
//! ordinary and hostile, timed in a release build (the gate runs this file with `--release`). None
//! may take more than 4 nanoseconds a unit.
#![expect(
    clippy::unwrap_used,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the drawing: built files, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
use clock::Clock;
use paranoid_svg::{Library, Limits, Size, render};

/// The best of three: nanoseconds a unit, and the units.
fn per_unit(file: &str, fonts: &Library<'_>) -> (f64, u64) {
    let (mut best, mut units) = (f64::MAX, 0);
    let limits = Limits { max_work: 1 << 28, ..Limits::default() };
    for _ in 0..3 {
        units = 0;
        let start = Clock::now();
        let image =
            render(file.as_bytes(), Size::new(1000, 1000).unwrap(), fonts, limits, &mut units);
        best = best.min(start.elapsed().as_nanos() as f64);
        assert!(matches!(image, Ok(_) | Err(paranoid_svg::Error::WorkLimit)), "{image:?}");
    }
    (best / units as f64, units)
}

/// A picture of many colours through these primitives.
fn filter(primitives: &str) -> String {
    format!(
        "<radialGradient id='r' spreadMethod='repeat' r='.1'><stop stop-color='#fc4' stop-opacity='.3'/>\
         <stop offset='1' stop-color='#24f'/></radialGradient><filter id='f'>{primitives}</filter>\
         <rect width='100' height='100' fill='url(#r)' filter='url(#f)'/>"
    )
}

/// Rectangles painted with a pattern of two boxes.
fn pattern(tile: &str, times: usize, size: &str) -> String {
    format!(
        "<pattern id='p' patternUnits='userSpaceOnUse' {tile}><rect width='5' height='5' fill='red'/>\
         <rect x='4' y='4' width='5' height='5' fill='blue' opacity='.5'/></pattern>{}",
        format!("<rect {size} fill='url(#p)'/>").repeat(times)
    )
}

/// Every class of file, by name: what is within the drawing.
#[expect(clippy::too_many_lines, reason = "a list")]
fn classes() -> Vec<(&'static str, String)> {
    let many = |n: usize, one: &str| one.repeat(n);
    let rules: String =
        (0..300).map(|i| format!("g .c{i} [x] {{ fill: red }}")).collect::<Vec<_>>().concat();
    let ids: String =
        (0..60_000).rev().map(|i| format!("<g id='i{i}'/>")).collect::<Vec<_>>().concat();
    let uses = "<use href='#i7'/>".repeat(40_000);
    let two = "<stop/><stop offset='1' stop-color='red'/>";
    let linear =
        format!("<linearGradient id='l' spreadMethod='reflect' x2='.1'>{two}</linearGradient>");
    let radial = format!(
        "<radialGradient id='r' spreadMethod='repeat' fx='.4' r='.1' fr='.05'>{two}</radialGradient>"
    );
    vec![
        ("nothing", String::new()),
        ("small rectangles", many(100_000, "<rect x='5' y='5' width='3' height='3'/>")),
        ("large rectangles", many(200, "<rect width='100' height='100'/>")),
        (
            "large, half clear",
            many(200, "<rect width='100' height='100' opacity='1' fill-opacity='.5'/>"),
        ),
        ("empty groups", many(200_000, "<g/>")),
        ("a long path", format!("<path d='M0 0{}'/>", many(200_000, "l.1 .2-.1-.2"))),
        ("a path of arcs", format!("<path d='M0 0{}'/>", many(60_000, "a1 2 3 01.5.5"))),
        ("a path of nonsense", format!("<path d='M0 0{}'/>", many(300_000, " , "))),
        ("a long polygon", format!("<polygon points='{}'/>", many(200_000, "1 2,3 1 "))),
        (
            "long dashes",
            format!("<path d='M0 0h9' stroke='red' stroke-dasharray='{}'/>", many(300_000, "1 ")),
        ),
        (
            "long dashes, inherited",
            format!(
                "<g stroke='red' stroke-dasharray='1{}1'>{}</g>",
                many(1_000_000, " "),
                many(1000, "<path d='M0 0h9'/>")
            ),
        ),
        (
            "long names of fonts, inherited",
            format!(
                "<g font-family='{}'>{}</g>",
                many(200_000, "serif,"),
                (100..900).map(|i| format!("<text font-weight='{i}'>A</text>")).collect::<Vec<_>>().concat()
            ),
        ),
        (
            "many transforms",
            many(100_000, "<g transform='scale(1) rotate(5 5 5) matrix(1 0 0 1 0 0)'/>"),
        ),
        ("a long transform", format!("<g transform='{}'/>", many(200_000, "scale(1)"))),
        ("layers", many(60, "<g opacity='.5'><rect width='1' height='1'/></g>")),
        (
            "drawings within",
            many(60, "<svg width='9' height='9'><rect width='1' height='1'/></svg>"),
        ),
        (
            "rules on elements",
            format!("<style>{rules}</style>{}", many(20_000, "<g class='a b' x='1'/>")),
        ),
        ("rules within deep elements", format!("<style>{rules}</style>{}", many(100, "<g x='1'>"))),
        (
            "selectors that go back",
            format!("<style>{} b{{fill:red}}</style>{}", many(14, "g "), many(100, "<g>")),
        ),
        (
            "a long value sought in another",
            format!(
                "<style>[x*='{}b'] {{ fill: red }}</style><g x='{}'/>",
                "a".repeat(20_000),
                "a".repeat(40_000)
            ),
        ),
        ("a long sheet", format!("<style>{}</style>", many(100_000, "a{fill:red}"))),
        ("a long sheet of comments", format!("<style>{}</style>", many(300_000, "/**/"))),
        (
            "long styles",
            many(10_000, "<g style='fill:red;stroke:blue;opacity:.5;color:rgb(1,2,3);x:y'/>"),
        ),
        ("names and uses", format!("{ids}{uses}")),
        (
            "uses in uses",
            format!("<g id='a'>{}</g>{}", many(300, "<g/>"), many(3000, "<use href='#a'/>")),
        ),
        (
            "colours by name",
            many(100_000, "<g fill='LightGoldenRodYellow' stroke='lightgoldenrodyello'/>"),
        ),
        (
            "a linear gradient",
            format!("{linear}{}", many(60, "<rect width='100' height='100' fill='url(#l)'/>")),
        ),
        (
            "a radial gradient",
            format!("{radial}{}", many(60, "<rect width='100' height='100' fill='url(#r)'/>")),
        ),
        (
            "a gradient round a point",
            format!("<sweepGradient id='s' cx='.5' cy='.5'><stop/><stop offset='1' stop-color='red'/></sweepGradient>{}", many(60, "<rect width='100' height='100' fill='url(#s)'/>")),
        ),
        (
            "gradients on small shapes",
            format!("{linear}{}", many(10_000, "<rect width='1' height='1' fill='url(#l)'/>")),
        ),
        (
            "small gradients mixed as light",
            format!(
                "<linearGradient id='l' color-interpolation='linearRGB'><stop stop-color='#123'/><stop offset='1' stop-color='#fed'/></linearGradient>{}",
                many(10_000, "<rect width='1' height='1' fill='url(#l)'/>")
            ),
        ),
        (
            "a gradient of many stops",
            format!(
                "<linearGradient id='m'>{}</linearGradient>{}",
                many(50_000, "<stop offset='.5' stop-color='red'/>"),
                many(5, "<rect width='1' height='1' fill='url(#m)'/>")
            ),
        ),
        (
            "a gradient deep within",
            format!(
                "{}<linearGradient id='d'><stop stop-color='inherit'/></linearGradient>{}<g>{}</g>",
                many(900, "<g stop-color='inherit'>"),
                many(900, "</g>"),
                many(500, "<rect width='1' height='1' fill='url(#d)'/>")
            ),
        ),
        (
            "clip paths",
            format!(
                "<clipPath id='c'><circle r='90'/></clipPath>{}",
                many(40, "<g clip-path='url(#c)'><rect width='1' height='1'/></g>")
            ),
        ),
        (
            "clip paths of many shapes",
            format!(
                "<clipPath id='c'>{}</clipPath><rect width='9' height='9' clip-path='url(#c)'/>",
                many(60, "<circle r='90'/>")
            ),
        ),
        (
            "small clip paths",
            format!(
                "<clipPath id='c'><rect width='1' height='1'/></clipPath>{}",
                many(20_000, "<rect width='1' height='1' clip-path='url(#c)'/>")
            ),
        ),
        (
            "clip paths of a box",
            format!(
                "<clipPath id='c' clipPathUnits='objectBoundingBox'><rect width='1' height='1'/></clipPath><g clip-path='url(#c)'>{}</g>",
                many(20_000, "<rect width='1' height='1'/>")
            ),
        ),
        (
            "boxes in boxes",
            format!(
                "<clipPath id='c' clipPathUnits='objectBoundingBox'><rect width='.01' height='.01'/></clipPath>{}{}",
                many(60, "<g clip-path='url(#c)'>"),
                many(3000, "<rect width='1' height='1'/>")
            ),
        ),
        (
            "masks",
            format!(
                "<mask id='m'><rect width='100' height='100' fill='red'/></mask>{}",
                many(20, "<rect width='100' height='100' mask='url(#m)'/>")
            ),
        ),
        (
            "masks as light",
            format!(
                "<mask id='m' color-interpolation='linearRGB'><rect width='100' height='100' fill='red'/></mask>{}",
                many(5, "<rect width='100' height='100' mask='url(#m)'/>")
            ),
        ),
        (
            "blending, by part",
            many(
                20,
                "<rect width='100' height='100' fill='red' fill-opacity='.5' style='mix-blend-mode:soft-light'/>",
            ),
        ),
        (
            "blending, by hue",
            many(
                20,
                "<rect width='100' height='100' fill='#123456' fill-opacity='.5' style='mix-blend-mode:hue'/>",
            ),
        ),
        (
            "cut miters",
            format!(
                "<path stroke='red' stroke-linejoin='miter-clip' d='M0 0{}'/>",
                many(100_000, "l9 1-9 1")
            ),
        ),
        ("a long text", format!("<text>{}</text>", many(50_000, "Abc de "))),
        ("a long text in Arabic", format!("<text font-family='Amiri'>{}</text>", many(3000, "السلام عليكم "))),
        ("both directions", format!("<text font-family='Amiri'>{}</text>", many(5000, "aب1 "))),
        ("directions in directions", format!("<text>{}</text>", many(40_000, "\u{2067}a\u{2066}"))),
        ("marks on marks", format!("<text>a{}</text>", many(50_000, "\u{301}\u{323}"))),
        ("small texts in Arabic", many(3000, "<text font-family='Amiri'>ا</text>")),
        ("emoji", format!("<text font-family='Noto Color Emoji COLR'>{}</text>", many(3000, "🐶🐝"))),
        ("emoji of all sizes", (1..300).map(|i| format!("<text font-size='{i}' font-family='Noto Color Emoji COLR'>🐶</text>")).collect::<Vec<_>>().concat()),
        ("emoji that are pictures", (1..200).map(|i| format!("<text font-size='{i}' font-family='Noto Color Emoji'>😀</text>")).collect::<Vec<_>>().concat()),
        ("emoji that are documents", (1..200).map(|i| format!("<text font-size='{i}' font-family='Twitter Color Emoji'>😁</text>")).collect::<Vec<_>>().concat()),
        ("forms of a font", (100..900).map(|i| format!("<text font-weight='{i}' font-family='Roboto Flex'>Abg</text>")).collect::<Vec<_>>().concat()),
        ("text going down", format!("<text writing-mode='tb'>{}</text>", many(5000, "Ab本"))),
        ("lines over themselves", format!("<path fill='none' stroke='red' stroke-width='3' d='M0 0{}'/>", (0..20_000).map(|i| format!("L{} {}", i * 37 % 211, i * 53 % 197)).collect::<Vec<_>>().concat())),
        ("rows full of lines", format!("<path d='M0 0{}'/>", (0..20_000).map(|i| format!("L{} {}", i * 37 % 211, 9 + i % 2)).collect::<Vec<_>>().concat())),
        ("named values", format!("{}{}", (0..60).map(|i| format!("<g style='--a{i}:red'>")).collect::<Vec<_>>().concat(), "<rect width='1' height='1' fill='var(--b, var(--a0))'/>".repeat(3000)) + &"</g>".repeat(60)),
        ("names for everything", format!("<style>*{{{}}}</style>{}", (0..300).map(|i| format!("--a{i}:red;")).collect::<Vec<_>>().concat(), "<rect fill='var(--a7)' width='1' height='1'/>".repeat(1000))),
        ("many texts", many(20_000, "<text x='5' y='9'>A</text>")),
        ("tspans", format!("<text>{}</text>", many(20_000, "<tspan>A</tspan>"))),
        (
            "letters with places",
            format!("<text x='{}'>{}</text>", many(5000, "1 "), many(5000, "A")),
        ),
        (
            "places in places",
            format!("{}{}", many(100, "<text><tspan x='1 2' dy='1'>"), many(3000, "A")),
        ),
        (
            "tspans in tspans with places",
            format!(
                "<text>{}{}{}</text>",
                many(100, "<tspan rotate='5'>"),
                many(20_000, "A"),
                many(100, "</tspan>")
            ),
        ),
        ("a long list of places", format!("<text dx='{}'>A</text>", many(300_000, "1 "))),
        (
            "text on a long path",
            format!(
                "<path id='p' d='M0 0{}'/><text>{}</text>",
                many(20_000, "h1v1"),
                many(40, "<textPath href='#p'>Abc</textPath>")
            ),
        ),
        (
            "lengths of text",
            format!("<text>{}</text>", many(3000, "<tspan textLength='50'>Ab</tspan>")),
        ),
        (
            "lines with text",
            many(3000, "<text text-decoration='underline' rotate='5'>Abcdef</text>"),
        ),
        (
            "fonts by name",
            (0..3000)
                .map(|i| format!("<text font-family='f{i}'>A</text>"))
                .collect::<Vec<_>>()
                .concat(),
        ),
        (
            "characters no font has",
            format!(
                "<text>{}</text>",
                (0xE000..0xF000).filter_map(char::from_u32).collect::<String>()
            ),
        ),
        ("words of white space", format!("<text>{}</text>", many(300_000, " \n"))),
        (
            "long properties, used often",
            format!(
                "<g id='a' systemLanguage='{0}' paint-order='{0}' text-decoration='{1}'/>{2}",
                many(20_000, "de,"),
                many(20_000, "underline "),
                many(3000, "<use href='#a'/>")
            ),
        ),
        (
            "long attributes, used often",
            format!(
                "<rect id='a' x='{0}1' width='{0}1' height='{0}1' rx='{0}1'/>{1}",
                many(50_000, " "),
                many(3000, "<use href='#a'/>")
            ),
        ),
        (
            "a drawing within, of long values",
            format!(
                "<svg id='a' viewBox='{0}0 0 1 1' preserveAspectRatio='{0}none' width='1' height='1'/>{1}",
                many(50_000, " "),
                many(3000, "<use href='#a'/>")
            ),
        ),
        (
            "a gradient of long values",
            format!(
                "<linearGradient id='l' x1='{0}1' gradientTransform='{1}'>{two}<stop offset='{0}1' stop-color='{0}red'/></linearGradient>{2}",
                many(50_000, " "),
                many(5000, "scale(1)"),
                many(3000, "<rect width='1' height='1' fill='url(#l)'/>")
            ),
        ),
        (
            "a mask of long values",
            format!(
                "<mask id='m' x='{0}0' y='{0}0' maskUnits='{0}' width='{0}1' height='1'><rect width='1' height='1'/></mask>{1}",
                many(50_000, " "),
                many(1000, "<rect width='1' height='1' mask='url(#m)'/>")
            ),
        ),
        (
            "a line of long values",
            format!(
                "<path id='p' pathLength='{0}5' d='M0 0H9'/><text><textPath id='t' startOffset='{0}1' textLength='{0}5' xlink:href='{0}#p'>AB</textPath></text>{1}",
                many(50_000, " "),
                many(1000, "<use href='#t'/><text><textPath href='#p'>A</textPath></text>")
            ),
        ),
        ("a filter of many steps", filter(&many(1000, "<feOffset dx='1'/>"))),
        ("a blur", filter(&many(9, "<feGaussianBlur stdDeviation='9'/>"))),
        ("a small blur", filter(&many(9, "<feGaussianBlur stdDeviation='1.9'/>"))),
        ("greatest", filter(&many(9, "<feMorphology operator='dilate' radius='7'/>"))),
        ("a matrix", filter("<feConvolveMatrix kernelMatrix='1 1 1 1 1 1 1 1 1'/>")),
        (
            "a large matrix",
            filter(&format!(
                "<feConvolveMatrix order='9' edgeMode='wrap' kernelMatrix='{}'/>",
                many(81, "1 ")
            )),
        ),
        (
            "a matrix of one",
            filter("<feConvolveMatrix order='1' preserveAlpha='true' kernelMatrix='1'/>"),
        ),
        ("clouds", filter("<feTurbulence baseFrequency='.1'/>")),
        (
            "clouds of clouds",
            filter("<feTurbulence baseFrequency='.1' numOctaves='9' stitchTiles='stitch'/>"),
        ),
        ("small clouds", {
            let one = "<rect width='1' height='1' filter='url(#f)'/>";
            format!("<filter id='f'><feTurbulence baseFrequency='.1'/></filter>{}", many(3000, one))
        }),
        (
            "a spot light",
            filter(
                "<feSpecularLighting specularExponent='9'><feSpotLight z='9' specularExponent='3' limitingConeAngle='70'/></feSpecularLighting>",
            ),
        ),
        (
            "light from afar",
            filter("<feDiffuseLighting><feDistantLight elevation='40'/></feDiffuseLighting>"),
        ),
        ("a matrix of colours", filter(&many(9, "<feColorMatrix type='hueRotate' values='9'/>"))),
        (
            "colours by table",
            filter(&many(
                9,
                "<feComponentTransfer><feFuncR type='gamma' exponent='2'/></feComponentTransfer>",
            )),
        ),
        ("tiles", filter(&many(9, "<feTile x='20' y='20' width='7' height='7'/>"))),
        ("displaced", filter(&many(9, "<feDisplacementMap in2='SourceGraphic' scale='9'/>"))),
        ("blended", filter(&many(9, "<feBlend mode='soft-light' in2='SourceGraphic'/>"))),
        (
            "by arithmetic",
            filter(&many(
                9,
                "<feComposite operator='arithmetic' k1='.5' k2='.5' in2='SourceGraphic'/>",
            )),
        ),
        ("shadows", filter(&many(9, "<feDropShadow dx='3' stdDeviation='3'/>"))),
        (
            "a filter at a slant",
            format!(
                "<filter id='f'><feOffset/></filter><g transform='rotate(30)'>{}</g>",
                many(9, "<rect width='90' height='90' fill='red' filter='url(#f)'/>")
            ),
        ),
        (
            "small filters",
            format!(
                "<filter id='f'><feGaussianBlur stdDeviation='.1'/></filter>{}",
                many(5000, "<rect width='1' height='1' filter='url(#f)'/>")
            ),
        ),
        (
            "small merges",
            format!(
                "<filter id='f'><feMerge>{}</feMerge></filter>{}",
                many(10_000, "<feMergeNode in='SourceGraphic'/>"),
                many(10, "<rect width='1' height='1' filter='url(#f)'/>")
            ),
        ),
        (
            "small steps of every kind",
            format!(
                "<filter id='f'><feColorMatrix/><feMorphology radius='1'/><feComponentTransfer><feFuncR type='gamma' exponent='3'/><feFuncG type='gamma' exponent='3'/></feComponentTransfer><feDiffuseLighting><feDistantLight/></feDiffuseLighting><feConvolveMatrix kernelMatrix='1 1 1 1 1 1 1 1 1'/><feTile/><feFlood/><feBlend in2='SourceGraphic'/><feDisplacementMap in2='SourceGraphic'/></filter>{}",
                many(5000, "<rect width='1' height='1' filter='url(#f)'/>")
            ),
        ),
        (
            "functions",
            format!("<rect width='1' height='1' filter='{}'/>", many(2000, "opacity(.9) ")),
        ),
        (
            "names in merges",
            filter(&format!(
                "{}<feMerge>{}</feMerge>",
                many(2000, "<feOffset width='1' result='a'/>"),
                many(5000, "<feMergeNode in='b'/>")
            )),
        ),
        (
            "tables of many values",
            filter(&many(
                5,
                &format!(
                    "<feComponentTransfer><feFuncR type='table' tableValues='{}'/></feComponentTransfer>",
                    many(50_000, "0 1 ")
                ),
            )),
        ),
        ("a pattern", pattern("width='9' height='9'", 1, "width='100' height='100'")),
        ("a pattern at a slant", pattern("width='9' height='9' patternTransform='rotate(9)'", 9, "width='100' height='100'")),
        ("patterns on small shapes", pattern("width='.1' height='.1'", 5000, "width='1' height='1'")),
        ("a large pattern", pattern("width='999' height='999'", 9, "width='9' height='9'")),
        (
            "patterns in patterns",
            format!(
                "{}<rect width='100' height='100' fill='url(#p0)'/>",
                (0..6)
                    .map(|i| {
                        format!(
                            "<pattern id='p{i}' patternUnits='userSpaceOnUse' width='30' height='30'>{}</pattern>",
                            format!("<rect width='30' height='30' fill='url(#p{})'/>", i + 1).repeat(4)
                        )
                    })
                    .collect::<Vec<_>>()
                    .concat()
            ),
        ),
        (
            "markers",
            format!(
                "<marker id='m' orient='auto'><rect width='1' height='1'/></marker><path fill='none' marker-mid='url(#m)' d='M0 0{}'/>",
                many(20_000, "l1 1-1 0")
            ),
        ),
        (
            "markers of nothing on corners that go nowhere",
            format!(
                "<marker id='m' orient='auto' overflow='visible'/><path fill='none' marker-mid='url(#m)' d='M0 0{}'/>",
                many(3000, "l0 0")
            ),
        ),
        (
            "markers on small shapes",
            format!(
                "<marker id='m'><rect width='1' height='1'/></marker>{}",
                many(5000, "<path d='M0 0h1' marker-end='url(#m)'/>")
            ),
        ),
        (
            "what a use is painted with",
            format!(
                "<g id='a'>{}</g>{}",
                many(50, "<rect width='1' height='1' fill='context-fill'/>"),
                many(500, "<use href='#a' fill='red'/>")
            ),
        ),
        (
            "drawings carried",
            many(
                2000,
                "<image width='9' height='9' href='data:,%3Csvg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\"/%3E'/>",
            ),
        ),
        (
            "one drawing shown often",
            format!(
                "<image id='a' width='9' height='9' href='data:,%3Csvg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\"/%3E'/>{}",
                many(5000, "<use href='#a'/>")
            ),
        ),
        (
            "a long address of nothing",
            format!(
                "<image id='a' width='9' height='9' href='data:;base64,{}'/>{}",
                many(100_000, "AAAA"),
                many(100, "<use href='#a'/>")
            ),
        ),
        (
            "languages",
            format!(
                "<switch>{}</switch>",
                many(2000, &format!("<g systemLanguage='{}'/>", many(200, "de,")))
            ),
        ),
    ]
}

#[test]
fn no_class_of_file_costs_more_than_it_is_charged() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let folder = std::fs::read_dir("/opt/resvg-fonts").unwrap();
    let files: Vec<Vec<u8>> = folder
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "ttf" || e == "otf"))
        .map(|path| std::fs::read(path).unwrap())
        .collect();
    let mut fonts = Library::new();
    for file in &files {
        fonts.add(file).unwrap();
    }
    fonts.set_default("Noto Sans").unwrap();
    let mut dearest = (0.0, "");
    for (name, inside) in &classes() {
        let head = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'>";
        let file = format!("{head}{inside}</svg>");
        let (mut ns, units) = per_unit(&file, &fonts);
        // What is too dear is timed again after a while: what shares a processor's core makes it slower.
        for _ in 0..5 {
            if ns <= 4.0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
            ns = ns.min(per_unit(&file, &fonts).0);
        }
        eprintln!("{name:32} {units:>12} units {ns:>8.3} ns/unit");
        if ns > dearest.0 {
            dearest = (ns, name);
        }
    }
    assert!(dearest.0 <= 4.0, "{}: {:.3} ns/unit", dearest.1, dearest.0);
}
