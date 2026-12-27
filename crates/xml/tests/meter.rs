//! The work meter against the clock (docs/plan.md §3), as for the codecs: every class of document,
//! ordinary and hostile, timed in a release build (the gate runs this file with `--release`). None
//! may take more than 4 nanoseconds a unit.
#![expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    reason = "a test timing the reader: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
use clock::Clock;
use paranoid_xml::{Error, Limits, Options, Reader};

/// The best of five readings: nanoseconds a unit, and the units.
fn per_unit(document: &str) -> (f64, u64) {
    let limits = Limits {
        max_depth: usize::MAX,
        max_expansion: usize::MAX,
        max_work: u64::MAX,
        ..Limits::default()
    };
    let table = [("nbsp", "\u{a0}"); 1];
    let options = Options { limits, entities: &table, internal_entities: true };
    let (mut best, mut units) = (f64::MAX, 0);
    for _ in 0..5 {
        let start = Clock::now();
        let mut reader = Reader::new(document, options);
        let result = loop {
            match reader.next_event() {
                Ok(Some(_)) => {}
                Ok(None) => break Ok(()),
                Err(error) => break Err(error),
            }
        };
        best = best.min(start.elapsed().as_nanos() as f64);
        units = reader.work();
        assert!(!matches!(result, Err(Error::Limit { .. } | Error::WorkLimit)), "{result:?}");
    }
    (best / units as f64, units)
}

#[test]
fn no_class_of_document_costs_more_than_it_is_charged() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let long = 1usize << 20;
    let within = |inner: &str, n: usize| format!("<a>{}</a>", inner.repeat(n));
    let attributes = |name: &dyn Fn(usize) -> String, n: usize| {
        let all: String = (0..n).map(|i| format!(" {}=''", name(i))).collect::<Vec<_>>().concat();
        within(&format!("<b{all}/>"), 20)
    };
    let filler = "n".repeat(2000);
    let spaces: String =
        (0..250).map(|i| format!(" xmlns:{filler}{i:03}='u{i}'")).collect::<Vec<_>>().concat();
    let entities: String =
        (0..250).map(|i| format!("<!ENTITY e{i:03} ''>")).collect::<Vec<_>>().concat();
    let classes = [
        ("path data", format!("<a d='{}'/>", "M 10.5 20 L 3 4 ".repeat(long / 16))),
        ("text", within("Some words of text. ", long / 20)),
        ("text of two bytes a letter", within("\u{e9}\u{e8}", long / 4)),
        ("text of U+FFFD", within("\u{fffd}", long / 3)),
        ("text of brackets", within("]", long)),
        ("carriage returns", within("\r", long)),
        ("references to characters", within("&#1;".replace('1', "65").as_str(), long / 5)),
        ("references by name", within("&amp;", long / 5)),
        ("references to the caller's", within("&nbsp;", long / 6)),
        ("white space in a value", format!("<a d='{}'/>", "\n".repeat(long))),
        ("quotes in a value", format!("<a d='{}'/>", "\"".repeat(long))),
        ("empty elements", within("<b/>", long / 4)),
        ("small elements", within("<b c='1'>x</b>", long / 14)),
        ("deep elements", format!("{}{}", "<b>".repeat(long / 8), "</b>".repeat(long / 8))),
        ("dashes in a comment", format!("<a><!--{}--></a>", "- ".repeat(long / 2))),
        ("? in an instruction", format!("<a><?p {}?></a>", "?".repeat(long))),
        ("brackets in CDATA", format!("<a><![CDATA[{}]]></a>", "]".repeat(long))),
        ("empty CDATA", within("<![CDATA[]]>", long / 12)),
        ("comments", within("<!---->", long / 7)),
        ("500 attributes", attributes(&|i| format!("n{i:03}"), 500)),
        ("500 attributes, long alike names", attributes(&|i| format!("{filler}{i:03}"), 500)),
        ("prefixes among 250", format!("<a{spaces}>{}</a>", "<x:b/>".repeat(long / 8))),
        (
            "long prefixes among 250",
            format!("<a{spaces}>{}</a>", format!("<{filler}000:b/>").repeat(500)),
        ),
        ("a long name", format!("<{}/>", "n".repeat(long))),
        ("a long name of other letters", format!("<{}/>", "\u{e9}".repeat(long / 2))),
        (
            "empty entities",
            format!("<!DOCTYPE a [{entities}]><a>{}</a>", "&e249;".repeat(long / 16)),
        ),
        (
            "entities in entities",
            format!(
                "<!DOCTYPE a [<!ENTITY e ''><!ENTITY f '{}'>]><a>{}</a>",
                "&e;".repeat(1000),
                "&f;".repeat(300)
            ),
        ),
        ("declarations", format!("<!DOCTYPE a [{}]><a/>", "<!ENTITY e 'v'>".repeat(long / 15))),
    ];
    let mut dearest = (0.0, "");
    for (name, document) in &classes {
        let (ns, units) = per_unit(document);
        eprintln!("{name:36} {units:>12} units {ns:>8.3} ns/unit");
        if ns > dearest.0 {
            dearest = (ns, name);
        }
    }
    assert!(dearest.0 <= 4.0, "{}: {:.3} ns/unit", dearest.1, dearest.0);
}
