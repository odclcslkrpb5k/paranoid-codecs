//! resvg's own test drawings (tests/tests of its repository, one feature each), drawn 300 pixels wide
//! as it does and compared with its pictures. Each is right, or listed: in suite-not-yet.txt until
//! what it needs is drawn, or in suite-differs.txt with why ours is meant to be different. A list that
//! is out of date fails, so neither can hide anything. `RESVG_RECORD=path` writes the first anew;
//! `RESVG_ONE=folder/name` shows the pixels of one;
//! `RESVG_SHOW=path` writes there what ours look like where they differ.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::unwrap_in_result,
    clippy::cast_precision_loss,
    clippy::unreachable,
    clippy::format_collect,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test: files read and compared, where a failure is a test failure"
)]

use paranoid_svg::{
    Elements, Family, Library, Limits, Pictures, Size, Sources, probe, render_with,
};
use paranoid_xml::{Kind, Namespace, Options, Reader};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// How far a pixel may be from resvg's, of 255: it samples edges, and ours are exact.
const NEAR: i32 = 48;

/// The fonts resvg draws them with, and which are the generic ones.
fn fonts() -> &'static Library<'static> {
    static FILES: LazyLock<Vec<Vec<u8>>> = LazyLock::new(|| {
        let files =
            std::fs::read_dir("/opt/resvg-fonts").unwrap().map(|entry| entry.unwrap().path());
        let mut files: Vec<PathBuf> = files
            .filter(|path| path.extension().is_some_and(|e| e == "ttf" || e == "otf"))
            .collect();
        files.sort();
        files.iter().map(|path| std::fs::read(path).unwrap()).collect()
    });
    static FONTS: LazyLock<Library<'static>> = LazyLock::new(|| {
        let mut fonts = Library::new();
        for file in FILES.iter() {
            fonts.add(file).unwrap();
        }
        fonts.set_generic(Family::Serif, "Noto Serif").unwrap();
        fonts.set_generic(Family::SansSerif, "Noto Sans").unwrap();
        fonts.set_generic(Family::Cursive, "Yellowtail").unwrap();
        fonts.set_generic(Family::Fantasy, "Sedgwick Ave Display").unwrap();
        fonts.set_generic(Family::Monospace, "Noto Mono").unwrap();
        fonts.set_default("Noto Serif").unwrap();
        fonts
    });
    &FONTS
}

fn drawings(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            drawings(&path, found);
        } else if path.extension().is_some_and(|e| e == "svg") {
            found.push(path);
        }
    }
}

/// The pictures drawings name.
struct Files;

impl Pictures for Files {
    fn find(&self, address: &str) -> Option<Cow<'_, [u8]>> {
        let name = address.strip_prefix("../../../resources/")?;
        std::fs::read(Path::new("/opt/resvg-resources").join(name)).ok().map(Cow::Owned)
    }
}

/// How many pixels are not near, in a thousand; or why there is nothing to compare.
fn difference(svg: &Path) -> Result<f64, String> {
    let data = std::fs::read(svg).unwrap();
    let png = std::fs::read(svg.with_extension("png")).map_err(|_e| "no picture".to_owned())?;
    let theirs = paranoid_png::decode(&png, paranoid_png::Limits::default()).unwrap().raster;
    let info = probe(&data, Limits::default(), &mut 0).map_err(|e| e.to_string())?;
    let size = Size::new(300, ((300.0 / info.width * info.height).ceil() as u32).max(1)).unwrap();
    if (size.width(), size.height()) != (theirs.size().width(), theirs.size().height()) {
        return Err(format!("{size:?}, not {:?}", theirs.size()));
    }
    let sources = Sources { fonts: fonts(), pictures: &Files };
    let ours =
        render_with(&data, size, sources, Limits::default(), &mut 0).map_err(|e| e.to_string())?;
    // Both over white and over black: the greatest difference of either.
    let channels = theirs.channels().count();
    let over = |pixel: &[u8], ground: i32| {
        let (colours, alpha) = match pixel {
            [v] => ([*v; 3], 255),
            [v, a] => ([*v; 3], *a),
            [r, g, b] => ([*r, *g, *b], 255),
            [r, g, b, a] => ([*r, *g, *b], *a),
            _ => unreachable!(),
        };
        colours.map(|c| (i32::from(c) * i32::from(alpha) + ground * (255 - i32::from(alpha))) / 255)
    };
    let pairs = ours.raster.samples().chunks(4).zip(theirs.samples().chunks(channels));
    let far = pairs.filter(|(a, b)| {
        [0, 255].iter().any(|&ground| {
            over(a, ground).iter().zip(over(b, ground)).any(|(a, b)| (a - b).abs() > NEAR)
        })
    });
    if std::env::var("RESVG_ONE").is_ok() {
        // Both on a grid, for a look at one drawing.
        for y in (15..size.height()).step_by(30) {
            let at = |samples: &[u8], x: u32, n: usize| {
                let from = (y * size.width() + x) as usize * n;
                samples.get(from..from + n).unwrap().iter().map(|v| format!("{v:02x}")).collect()
            };
            let row = |samples, n| -> Vec<String> {
                (15..size.width()).step_by(30).map(|x| at(samples, x, n)).collect()
            };
            eprintln!("{y:3} ours   {}", row(ours.raster.samples(), 4).join(" "));
            eprintln!("    theirs {}", row(theirs.samples(), channels).join(" "));
        }
    }
    let apart = far.count() as f64 * 1000.0 / size.pixels() as f64;
    if let Ok(folder) = std::env::var("RESVG_SHOW")
        && apart > 1.0
    {
        // Ours, for a look at it beside theirs.
        let samples = ours.raster.into_samples();
        let named = svg
            .with_extension("")
            .to_string_lossy()
            .rsplit('/')
            .take(2)
            .collect::<Vec<_>>()
            .join("@");
        let file =
            format!("{named}@{apart:.0}@{}@{}@{}", size.width(), size.height(), ours.complete);
        std::fs::write(Path::new(&folder).join(file), samples).unwrap();
    }
    Ok(apart)
}

#[test]
fn resvgs_drawings_look_as_resvg_draws_them() {
    let root = std::env::var("RESVG_TESTS").unwrap_or("/opt/resvg-tests".to_owned());
    let mut all = Vec::new();
    drawings(Path::new(&root), &mut all);
    all.sort();
    if let Ok(one) = std::env::var("RESVG_ONE") {
        all.retain(|svg| svg.with_extension("").ends_with(&one));
    }
    if std::env::var("RESVG_ONE").is_ok() {
        for svg in &all {
            eprintln!("{:?}", difference(svg));
        }
        return;
    }
    let list = |text: &'static str| -> BTreeMap<&str, &str> {
        let lines = text.lines().filter(|line| !line.is_empty() && !line.starts_with('#'));
        lines.map(|line| line.split_once(": ").unwrap_or((line, ""))).collect()
    };
    let not_yet = list(include_str!("suite-not-yet.txt"));
    let differs = list(include_str!("suite-differs.txt"));
    // A reason may begin with how far apart the two may be, in thousandths: `(up to 12)`.
    let limit = |name: &str| -> f64 {
        let limit = differs.get(name).and_then(|reason| reason.strip_prefix("(up to "));
        limit.map_or(1000.0, |rest| rest.split_once(')').unwrap().0.parse().unwrap())
    };
    assert!(differs.values().all(|reason| !reason.is_empty()), "a difference without its reason");
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let results: Vec<(String, Result<f64, String>)> = std::thread::scope(|scope| {
        let work = |part: usize| {
            let own = all.iter().skip(part).step_by(threads);
            let name = |svg: &PathBuf| {
                svg.strip_prefix(&root).unwrap().with_extension("").display().to_string()
            };
            own.map(|svg| (name(svg), difference(svg))).collect::<Vec<_>>()
        };
        let parts: Vec<_> = (0..threads).map(|part| scope.spawn(move || work(part))).collect();
        parts.into_iter().flat_map(|part| part.join().unwrap()).collect()
    });
    let mut folders: BTreeMap<&str, (u32, u32)> = BTreeMap::new();
    let mut wrong = Vec::new();
    let mut waiting = Vec::new();
    for (name, result) in &results {
        let good = matches!(result, Ok(apart) if *apart <= 1.0);
        let folder = folders.entry(name.rsplit_once('/').unwrap().0).or_default();
        folder.1 += 1;
        folder.0 += u32::from(good);
        let listed = not_yet.contains_key(name.as_str()) || differs.contains_key(name.as_str());
        if !good && !differs.contains_key(name.as_str()) {
            waiting.push(name.as_str());
        }
        let too_far = result.as_ref().is_ok_and(|apart| *apart > limit(name));
        if good == listed || too_far {
            wrong.push(format!("{name}: {result:?}{}", if good { ", and listed" } else { "" }));
        }
    }
    for (folder, (good, all)) in &folders {
        eprintln!("= {folder} {good}/{all}");
    }
    let good: u32 = folders.values().map(|f| f.0).sum();
    eprintln!("= all {good}/{}", results.len());
    if let Ok(record) = std::env::var("RESVG_RECORD") {
        waiting.sort_unstable();
        std::fs::write(record, waiting.join("\n") + "\n").unwrap();
        return;
    }
    assert!(results.len() > 1800, "only {} drawings", results.len());
    wrong.sort();
    assert!(wrong.is_empty(), "{} not as listed:\n{}", wrong.len(), wrong.join("\n"));
}

/// Hands a drawing over as another document's reader would, that knows nothing of drawings; whether the file was sound.
fn handed_over<'a>(text: &'a str, to: &mut Elements<'a>) -> bool {
    let mut reader = Reader::new(text, Options { internal_entities: true, ..Options::default() });
    loop {
        match reader.next_event().map(|event| event.map(|event| event.kind)) {
            Ok(Some(Kind::Start(start))) => {
                let space = |own| match own {
                    Namespace::Uri(uri) => Some(uri),
                    Namespace::None | Namespace::Undeclared => None,
                };
                let all =
                    start.attributes().filter(|own| own.name.namespace != Namespace::Undeclared);
                let all =
                    all.map(|own| (space(own.name.namespace), own.name.local, own.value.clone()));
                to.begin(space(start.name().namespace), start.name().local, all).unwrap();
            }
            Ok(Some(Kind::End(_))) => to.end(),
            Ok(Some(Kind::Text(own))) => to.text(own).unwrap(),
            Ok(Some(Kind::Comment(_) | Kind::Instruction { .. } | Kind::Doctype(_))) => {}
            Ok(None) => return true,
            Err(_) => return false,
        }
    }
}

/// A drawing given element by element is the same as the file.
#[test]
fn a_drawing_handed_over_is_the_same() {
    let mut files = Vec::new();
    drawings(Path::new("/opt/resvg-tests"), &mut files);
    let sources = Sources { fonts: fonts(), pictures: &Files };
    let size = Size::new(40, 30).unwrap();
    let mut same = 0;
    for path in files {
        let data = std::fs::read(&path).unwrap();
        let Ok(text) = std::str::from_utf8(&data) else { continue };
        let mut all = Elements::new(Limits::default());
        // (What a prefix that is not declared stands for, a file's own reader guesses.)
        if !handed_over(text, &mut all)
            || (text.contains("xlink:") && !text.contains("xmlns:xlink"))
        {
            continue;
        }
        let whole = render_with(&data, size, sources, Limits::default(), &mut 0);
        let own = all.finish().and_then(|own| own.render(size, sources, &mut 0));
        assert!(own == whole, "{}", path.display());
        same += 1;
    }
    assert!(same > 1700, "{same}");
}
