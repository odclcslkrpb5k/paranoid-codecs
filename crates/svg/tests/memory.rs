//! Memory has bounds of its own: work allowed without end does not take it without end. (A file of 100
//! bytes once took 6 GB, 2026-12-22: its dashes were bounded by work alone.)

#![cfg(target_os = "linux")]
#![expect(
    clippy::unwrap_used,
    clippy::disallowed_methods,
    reason = "a test, which reads what the system says of its own process"
)]

use paranoid_svg::{Limits, NoFonts, Size, render};
use std::fmt::Write as _;

/// Properties enough.
const EVERYTHING: &str = "\
    fill:red;stroke:blue;opacity:.5;color:red;\
    stroke-width:2;stroke-linecap:round;stroke-linejoin:round;stroke-miterlimit:3;\
    stroke-dasharray:3;stroke-dashoffset:2;stroke-opacity:.5;fill-opacity:.5;\
    fill-rule:evenodd;clip-rule:evenodd;visibility:visible;display:inline;\
    font-size:3px;font-weight:bold;font-style:italic;font-family:a;\
    letter-spacing:1px;word-spacing:1px;text-anchor:end;mix-blend-mode:screen;\
    isolation:isolate;stop-color:red;stop-opacity:1;flood-color:red;\
    flood-opacity:1;lighting-color:red;marker-start:none;marker-mid:none;\
    marker-end:none;paint-order:stroke;shape-rendering:auto;image-rendering:auto;\
    ";

/// The most memory this process has had so far, in MB.
fn most() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:")).unwrap();
    line.trim().trim_end_matches(" kB").parse::<u64>().unwrap() / 1024
}

/// `count` times what `each` writes.
fn many(count: usize, each: impl Fn(&mut String, usize)) -> String {
    let mut out = String::new();
    (0..count).for_each(|i| each(&mut out, i));
    out
}

#[test]
fn no_drawing_takes_memory_without_end() {
    let all = "<rect width='1024' height='1024' fill='red' ";
    let curve = |reach: &'static str| {
        move |out: &mut String, i: usize| {
            write!(out, "C{} {reach} -{reach} {i} {} 5", i * 37 % 99_999, i % 1024).unwrap();
        }
    };
    let to = |out: &mut String, i: usize| {
        write!(out, "L{} {}", i * 37 % 1024, i * 53 % 1024).unwrap();
    };
    let chain = |tag: &'static str, by: &'static str| {
        let link = move |out: &mut String, i: usize| {
            write!(out, "<{tag} id='m{i}' {by}='url(#m{})'>{all}/></{tag}>", i + 1).unwrap();
        };
        format!("{}{all} {by}='url(#m0)'/>", many(100, link))
    };
    let kept = |step: &'static str| {
        let step =
            move |out: &mut String, i: usize| write!(out, "<{step} result='r{i}'/>").unwrap();
        let node = |out: &mut String, i: usize| write!(out, "<feMergeNode in='r{i}'/>").unwrap();
        let (steps, nodes) = (many(3000, step), many(3000, node));
        format!("<filter id='f'>{steps}<feMerge>{nodes}</feMerge></filter>{all} filter='url(#f)'/>")
    };
    let within = |tag: &str| format!("<{tag}>").repeat(100) + all + "/>" + &"</g>".repeat(100);
    let dashed = |own: &str| format!("<path fill='none' stroke='#000' {own}/>");
    let round = "stroke-linejoin='round' stroke-linecap='round'";
    let name = |out: &mut String, i: usize| write!(out, "--a{i}:red;").unwrap();
    let drawings = [
        ("endless dashes", dashed("d='M0 0H1e9' stroke-dasharray='.00001 .00001'")),
        (
            "dashes on many lines",
            dashed(&format!("stroke-dasharray='.5' d='M0 0{}'", many(20_000, to))),
        ),
        (
            "a pattern of many dashes",
            dashed(&format!("d='M0 0H1024' stroke-dasharray='{}'", "0.0001 ".repeat(100_000))),
        ),
        (
            "round dots",
            dashed(&format!(
                "{round} stroke-width='900' stroke-dasharray='0 1' d='M0 0H1e6V1e6H0'"
            )),
        ),
        ("far curves", format!("<path d='M0 0{}'/>", many(40_000, curve("1e9")))),
        (
            "round corners",
            dashed(&format!("{round} stroke-width='1e6' d='M0 0{}'", many(20_000, curve("1e6")))),
        ),
        ("masks of masks", chain("mask", "mask")),
        ("clips of clips", chain("clipPath", "clip-path")),
        ("results of a filter", kept("feOffset in='SourceGraphic' dx='1'")),
        ("colours of a filter", kept("feFlood flood-opacity='.5'")),
        ("groups seen through", within("g opacity='.9'")),
        (
            "patterns in patterns",
            // (Each ten times as large as what it is painted on.)
            many(9, |out, i| {
                let (own, next) = ("9".repeat(4 + i), i + 1);
                let size = format!("width='{own}' height='{own}'");
                write!(out, "<pattern id='p{i}' patternUnits='userSpaceOnUse' {size}>").unwrap();
                write!(out, "<rect {size} fill='url(#p{next})'/></pattern>").unwrap();
            }) + all
                + "style='fill:url(#p0)'/>",
        ),
        (
            "one text brought in often",
            format!(
                "<text id='a'>{}</text><text>{}</text>",
                "abcdefgh".repeat(10_000),
                "<tref href='#a'/>".repeat(1000)
            ),
        ),
        (
            "names for everything",
            format!("<style>*{{{}}}</style>{}", many(1000, name), "<g/>".repeat(100_000)),
        ),
        (
            "everything for everything",
            format!("<style>*{{{EVERYTHING}}}</style>{}", "<g/>".repeat(1_000_000)),
        ),
        (
            "a style for everything",
            format!(
                "<style>{}</style>{}",
                "*{fill:red;stroke:blue;opacity:.5}".repeat(20),
                "<g/>".repeat(100_000)
            ),
        ),
    ];
    let limits = Limits { max_work: 1 << 36, ..Limits::default() };
    for (name, inside) in drawings {
        let file = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='1024' height='1024'>{inside}</svg>"
        );
        let size = Size::new(1024, 1024).unwrap();
        let _drawn = render(file.as_bytes(), size, &NoFonts, limits, &mut 0);
        assert!(most() < 512, "{name}: {} MB", most());
    }
}
