//! What expat has no say in: names and scopes as the caller gets them, what is borrowed, places,
//! limits, entities, encodings, and what is left of a damaged document.
#![expect(
    clippy::unwrap_used,
    clippy::string_slice,
    reason = "a test: built inputs, where a failure is a test failure"
)]

use paranoid_xml::{Error, Kind, Limits, Namespace, Options, Reader, XML, text};
use std::borrow::Cow;

fn reader(document: &str) -> Reader<'_> {
    Reader::new(document, Options::default())
}

/// Every event in short, and how it ended.
fn all(document: &str, options: Options<'_>) -> (Vec<String>, Option<Error>) {
    let mut reader = Reader::new(document, options);
    let mut events = Vec::new();
    loop {
        let event = match reader.next_event() {
            Ok(Some(event)) => event,
            Ok(None) => return (events, None),
            Err(error) => {
                assert_eq!(reader.next_event().unwrap_err(), error, "the same error from then on");
                return (events, Some(error));
            }
        };
        events.push(match event.kind {
            Kind::Start(start) => {
                let values: Vec<&str> = start.attributes().map(|a| a.value.as_ref()).collect();
                format!("<{}{}", start.name().local, values.join("|"))
            }
            Kind::End(name) => format!("/{}", name.local),
            Kind::Text(text) => text.into_owned(),
            Kind::Comment(text) => format!("!{text}"),
            Kind::Instruction { target, .. } => format!("?{target}"),
            Kind::Doctype(doctype) => format!("%{}", doctype.name),
        });
    }
}

fn limited(document: &str, limits: Limits) -> Option<Error> {
    all(document, Options { limits, internal_entities: true, ..Options::default() }).1
}

#[test]
fn names_attributes_and_prefixes_resolve_where_they_stand() {
    let document = "<a xmlns='urn:d' xmlns:p='urn:p' p:x='1' x='2' q:x='3'>\
                    <p:b xmlns:p='urn:q' xmlns=''><c/></p:b></a>";
    let mut reader = reader(document);
    let Some(Kind::Start(start)) = reader.next_event().unwrap().map(|e| e.kind) else { panic!() };
    assert!(start.name().is("urn:d", "a") && !start.name().is("urn:p", "a"));
    assert!(!start.name().is("urn:d", "b"));
    assert_eq!(start.attribute(Some("urn:p"), "x"), Some("1"));
    assert_eq!(start.attribute(None, "x"), Some("2"));
    assert_eq!(start.attribute(Some("urn:d"), "x"), None);
    assert_eq!(start.attribute(None, "xmlns"), None);
    let names: Vec<_> = start.attributes().map(|a| (a.name.prefix, a.name.namespace)).collect();
    let expected =
        [("p", Namespace::Uri("urn:p")), ("", Namespace::None), ("q", Namespace::Undeclared)];
    assert_eq!(names, expected);
    assert_eq!(start.resolve(""), Namespace::Uri("urn:d"));
    assert_eq!(start.resolve("p"), Namespace::Uri("urn:p"));
    assert_eq!(start.resolve("xml"), Namespace::Uri(XML));
    assert_eq!(start.resolve("q"), Namespace::Undeclared);
    let Some(Kind::Start(start)) = reader.next_event().unwrap().map(|e| e.kind) else { panic!() };
    assert!(start.name().is("urn:q", "b"));
    assert_eq!(start.name().prefix, "p");
    assert_eq!(start.resolve(""), Namespace::None);
    let Some(Kind::Start(start)) = reader.next_event().unwrap().map(|e| e.kind) else { panic!() };
    assert_eq!(start.name().namespace, Namespace::None);
    // The ends, each in its own scope still.
    let mut ends = Vec::new();
    while let Some(event) = reader.next_event().unwrap() {
        let Kind::End(name) = event.kind else { panic!() };
        ends.push(format!("{} {:?}", name.local, name.namespace));
    }
    assert_eq!(ends, ["c None", "b Uri(\"urn:q\")", "a Uri(\"urn:d\")"]);
}

#[test]
fn values_and_text_are_borrowed_unless_something_in_them_changed() {
    let document = "<a b='M 0 0 L 1 1' c='x&amp;y'>plain<b/>line\r\nend<b/><![CDATA[&]]></a>";
    let mut reader = reader(document);
    let mut kept: Vec<Cow<'_, str>> = Vec::new();
    while let Some(event) = reader.next_event().unwrap() {
        match event.kind {
            Kind::Start(start) => kept.extend(start.attributes().map(|a| a.value.clone())),
            Kind::Text(text) => kept.push(text),
            Kind::End(_) | Kind::Comment(_) | Kind::Instruction { .. } | Kind::Doctype(_) => {}
        }
    }
    // (They outlive the reader's events: that is the point.)
    let borrowed: Vec<_> =
        kept.iter().map(|t| (t.as_ref(), matches!(t, Cow::Borrowed(_)))).collect();
    let expected =
        [("M 0 0 L 1 1", true), ("x&y", false), ("plain", true), ("line\nend", false), ("&", true)];
    assert_eq!(borrowed, expected);
}

#[test]
fn events_and_errors_say_where() {
    let document = "\u{feff}<?p?>\n<a>x<b c='1'/>\u{e9}</a> <!--c-->";
    let mut reader = reader(document);
    let mut places = Vec::new();
    while let Some(event) = reader.next_event().unwrap() {
        places.push(event.at);
    }
    let at = |piece: &str| document.find(piece).unwrap();
    let expected = [
        at("<?p"),
        at("<a>"),
        at("x<"),
        // An empty element's end is where its beginning is.
        at("<b"),
        at("<b"),
        at("\u{e9}"),
        at("</a>"),
        at("<!--"),
    ];
    assert_eq!(places, expected);
    for (document, at) in [
        ("<a>&#0;</a>", 3),
        ("<a b='1' b='2'/>", 9),
        ("<a>text<b></c></a>", 12),
        ("<a>\n\u{1}</a>", 4),
        ("<!DOCTYPE a [<!ENTITY e 'one%'>]><a/>", 28),
    ] {
        let error = all(document, Options::default()).1;
        assert!(matches!(error, Some(Error::Syntax { at: found, .. }) if found == at), "{error:?}");
    }
}

#[test]
fn a_damaged_document_keeps_what_came_before() {
    let options = Options::default;
    assert_eq!(
        all("<a>one<b>two", options()),
        (["<a", "one", "<b", "two"].map(str::to_owned).to_vec(), Some(Error::Unfinished))
    );
    let (events, error) = all("<a>one<b></a>", options());
    assert_eq!(events, ["<a", "one", "<b"]);
    assert!(matches!(error, Some(Error::Syntax { at: 11, .. })), "{error:?}");
    // Bytes that are no text: what came before them, and the problem with it.
    let read = text(b"<a>one\xFF</a>").unwrap();
    assert_eq!(read.text, "<a>one");
    assert!(matches!(read.problem, Some(Error::Syntax { at: 6, .. })));
}

#[test]
fn an_element_is_passed_over_whole_and_checked() {
    let document = "<a><b><b/>x<c>y</c></b><d/>z<e><f></e></a>";
    let mut reader = reader(document);
    // Nothing begun: nothing to pass over.
    reader.skip_element().unwrap();
    let mut seen = Vec::new();
    let error = loop {
        let name = match reader.next_event() {
            Ok(Some(event)) => match event.kind {
                Kind::Start(start) => start.name().local.to_owned(),
                Kind::End(name) => format!("/{}", name.local),
                Kind::Text(text) => text.into_owned(),
                Kind::Comment(_) | Kind::Instruction { .. } | Kind::Doctype(_) => panic!(),
            },
            Ok(None) => panic!("the damage was passed over"),
            Err(error) => break error,
        };
        let skip = ["b", "d", "e"].contains(&name.as_str());
        seen.push(name);
        if skip && let Err(error) = reader.skip_element() {
            break error;
        }
    };
    assert_eq!(seen, ["a", "b", "d", "z", "e"]);
    assert!(matches!(error, Error::Syntax { at: 36, .. }), "{error:?}");
    // After an end, the rest of the element around it.
    let mut reader = Reader::new("<a><b><c/>x</b>y</a>", Options::default());
    for _ in 0..4 {
        reader.next_event().unwrap();
    }
    reader.skip_element().unwrap();
    let Some(Kind::Text(text)) = reader.next_event().unwrap().map(|e| e.kind) else { panic!() };
    assert_eq!(text, "y");
}

#[test]
fn entities_are_the_callers_or_asked_for() {
    let table = [("nbsp", "\u{a0}"), ("raw", "<&amp;")];
    let known = Options { entities: &table, ..Options::default() };
    let document = "<a b='&nbsp;&raw;'>&nbsp;&raw;</a>";
    assert_eq!(all(document, known).0, ["<a\u{a0}<&amp;", "\u{a0}<&amp;", "/a"]);
    let error = all(document, Options::default()).1;
    assert_eq!(error, Some(Error::UnknownEntity { at: 6 }));
    // The document's own: only when asked for, and the caller's come first.
    let document = "<!DOCTYPE a [<!ENTITY e 'v'><!ENTITY nbsp 'w'>]><a>&e;&nbsp;</a>";
    let at = document.find("&e;").unwrap();
    assert_eq!(all(document, known).1, Some(Error::UnknownEntity { at }));
    let asked = Options { internal_entities: true, ..known };
    assert_eq!(all(document, asked).0, ["%a", "<a", "v\u{a0}", "/a"]);
    let document = "<!DOCTYPE a [<!ENTITY e '<b/>'>]><a>&e;</a>";
    assert!(matches!(all(document, asked).1, Some(Error::Unsupported(_))));
}

#[test]
fn each_limit_holds_at_its_value() {
    let limits = Limits::default();
    let deep = |n: usize| format!("{}{}", "<a>".repeat(n), "</a>".repeat(n));
    let over =
        |what| move |e: Option<Error>| matches!(e, Some(Error::Limit { what: w, .. }) if w == what);
    let two = Limits { max_depth: 2, ..limits };
    assert_eq!(limited(&deep(2), two), None);
    assert!(over("elements within elements")(limited(&deep(3), two)));

    let two = Limits { max_attributes: 2, ..limits };
    assert_eq!(limited("<a b='' xmlns=''/>", two), None);
    assert!(over("attributes of an element")(limited("<a b='' c='' xmlns=''/>", two)));

    let two = Limits { max_namespaces: 2, ..limits };
    let one = "<b xmlns:q='2'/>";
    assert_eq!(limited(&format!("<a xmlns:p='1'>{one}{one}{one}</a>"), two), None);
    let document = "<a xmlns:p='1'><b xmlns:q='2' xmlns:r='3'/></a>";
    assert!(over("namespaces in scope")(limited(document, two)));

    let two = Limits { max_entities: 2, ..limits };
    let entities = "<!ENTITY e ''><!ENTITY f ''><!ENTITY e ''>";
    assert_eq!(limited(&format!("<!DOCTYPE a [{entities}]><a/>"), two), None);
    let document = format!("<!DOCTYPE a [{entities}<!ENTITY g ''>]><a/>");
    assert!(over("entities declared")(limited(&document, two)));

    // Each use counts its text and 16 more: 4 + 16, twice.
    let document = "<!DOCTYPE a [<!ENTITY e 'four'>]><a b='&e;'>&e;</a>";
    assert_eq!(limited(document, Limits { max_expansion: 40, ..limits }), None);
    let error = limited(document, Limits { max_expansion: 39, ..limits });
    assert!(over("what entities expand to")(error));

    // Eight entities, each in the next, are read; nine are not.
    let nested = |n: usize| {
        let inner: String =
            (1..n).map(|i| format!("<!ENTITY e{i} '&e{};'>", i - 1)).collect::<Vec<_>>().concat();
        format!("<!DOCTYPE a [<!ENTITY e0 'x'>{inner}]><a>&e{};</a>", n - 1)
    };
    assert_eq!(limited(&nested(8), limits), None);
    assert!(over("entities within entities")(limited(&nested(9), limits)));
}

/// The classic attacks: each doubling the last, by text and by empty uses.
#[test]
fn an_expansion_bomb_ends_early() {
    for seed in ["lol", ""] {
        let mut declared = format!("<!ENTITY e0 '{seed}'>");
        for i in 1..8 {
            let uses = format!("&e{};", i - 1).repeat(10);
            declared = [declared, format!("<!ENTITY e{i} '{uses}'>")].concat();
        }
        let document = format!("<!DOCTYPE a [{declared}]><a>&e7;</a>");
        let options = Options { internal_entities: true, ..Options::default() };
        let mut reader = Reader::new(&document, options);
        let error = loop {
            match reader.next_event() {
                Ok(event) => assert!(event.is_some()),
                Err(error) => break error,
            }
        };
        assert!(matches!(error, Error::Limit { .. }), "{error:?}");
        assert!(reader.work() < 1 << 23, "{} units", reader.work());
    }
}

#[test]
fn work_is_counted_and_ends_a_document_at_its_limit() {
    let document = "<a b='some value' c='1'>text &amp; more<b/></a>";
    let mut reader = reader(document);
    while reader.next_event().unwrap().is_some() {}
    let work = reader.work();
    assert!(work >= u64::try_from(document.len()).unwrap());
    let limits = |max_work| Limits { max_work, ..Limits::default() };
    assert_eq!(limited(document, limits(work)), None);
    assert_eq!(limited(document, limits(work - 1)), Some(Error::WorkLimit));
    // Counted after an error too.
    let mut reader = Reader::new("<a>text<", Options::default());
    while reader.next_event().is_ok() {}
    assert!(reader.work() >= 7);
}

/// The length of the long names below.
const LONG: u64 = 16_000;
/// A document around a name or value.
type Shape = fn(&str) -> String;

/// What long names and values add to the work, beyond the same document with short ones.
#[test]
fn length_is_charged_wherever_it_costs_time() {
    let work = |document: &str| {
        let mut reader = reader(document);
        while reader.next_event().unwrap().is_some() {}
        reader.work()
    };
    let long = "n".repeat(16_000);
    // Each document, how many of its bytes are the long text's, those of a name counted twice, and how
    // many comparisons of the whole of it there are, at 16 bytes a unit.
    let shapes: [(Shape, u64, u64); 6] = [
        (|n| format!("<a>{n}</a>"), 1, 0),
        (|n| format!("<a b='{n}'/>"), 1, 0),
        (|n| format!("<a {n}x='' {n}y=''/>"), 4, 1),
        // The declaration; an element that looks past `xml` to it.
        (|n| format!("<a xmlns:{n}=''/>").replace("''", "'u'"), 2, 0),
        (|n| format!("<{n}:a xmlns:{n}='u'/>"), 4, 1),
        // Two attributes of one local name: their prefixes, then their namespaces.
        (|n| format!("<a xmlns:p='{n}x' xmlns:q='{n}y' p:b='' q:b=''/>"), 2, 1),
    ];
    for (i, (shape, bytes, compared)) in shapes.into_iter().enumerate() {
        let added = work(&shape(&long)) - work(&shape("n"));
        let least = LONG * bytes + LONG / 16 * compared - 100;
        assert!((least..least + 1300).contains(&added), "shape {i}: {added}, at least {least}");
    }
}

#[test]
fn what_an_entity_may_hold() {
    let asked = Options { internal_entities: true, ..Options::default() };
    let with = |value: &str, place: &str| {
        all(&format!("<!DOCTYPE a [<!ENTITY e '{value}'>]>{place}"), asked).1
    };
    // The end of character data, in a value but not in text.
    assert_eq!(with("]]>", "<a b='&e;'/>"), None);
    assert!(matches!(with("]]>", "<a>&e;</a>"), Some(Error::Syntax { .. })));
    // A reference cut short by the value's end is wrong there, not a document cut short.
    let what = |value: &str| match with(value, "<a/>") {
        Some(Error::Syntax { at: 26, what }) => what,
        other => panic!("{other:?}"),
    };
    assert_eq!(what("x&f"), "a reference that does not end");
    assert_ne!(what("x&#0;"), "a reference that does not end");
}

#[test]
fn encodings_are_told_apart_and_converted() {
    let document = "<?xml version='1.0' encoding='UTF-16'?><a>\u{e9}\u{1F600}</a>";
    let units: Vec<u16> = document.encode_utf16().collect();
    let big: Vec<u8> = units.iter().flat_map(|u| u.to_be_bytes()).collect();
    let little: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    for data in
        [[&[0xFE, 0xFF][..], &big].concat(), [&[0xFF, 0xFE][..], &little].concat(), big, little]
    {
        let read = text(&data).unwrap();
        assert_eq!((read.text.as_ref(), read.problem), (document, None));
        // Cut within a unit, and within a pair: what came before.
        let odd = text(&data[..data.len() - 1]).unwrap();
        let whole = &document[..document.len() - 1];
        assert_eq!(odd.text, whole);
        let at = data.len() - 2;
        assert!(matches!(odd.problem, Some(Error::Syntax { at: found, .. }) if found == at));
        let half = text(&data[..data.len() - 10]).unwrap();
        assert!(half.text.ends_with('\u{e9}'), "{half:?}");
        let at = data.len() - 12;
        assert!(matches!(half.problem, Some(Error::Syntax { at: found, .. }) if found == at));
    }
    let latin = b"<?xml version='1.0' encoding = \"ISO-8859-1\"?><a>\xE9</a>";
    let read = text(latin).unwrap();
    assert!(read.text.ends_with("<a>\u{e9}</a>") && read.problem.is_none());
    for name in ["utf-8", "US-ASCII", "UTF-16"] {
        let document = format!("<?xml version='1.0' encoding='{name}'?><a>\u{e9}</a>");
        let read = text(document.as_bytes()).unwrap();
        assert_eq!(read.text, document);
        assert!(matches!(read.text, Cow::Borrowed(_)));
    }
    let other = b"<?xml version='1.0' encoding='EUC-JP'?><a/>";
    assert!(matches!(text(other), Err(Error::Unsupported(_))));
    // Only a declaration declares, and a mark says more than it does.
    assert!(text(b"<a encoding='EUC-JP'?>").is_ok());
    assert!(text(b"\xEF\xBB\xBF<?xml version='1.0' encoding='EUC-JP'?><a/>").is_ok());
}

#[test]
fn every_error_says_something_of_its_own() {
    let errors = [
        Error::Syntax { at: 71, what: "one thing" },
        Error::Unfinished,
        Error::UnknownEntity { at: 72 },
        Error::Unsupported("another"),
        Error::Limit { at: 73, what: "a third" },
        Error::WorkLimit,
        Error::OutOfMemory,
    ];
    let said: std::collections::BTreeSet<String> = errors.iter().map(Error::to_string).collect();
    assert_eq!(said.len(), errors.len());
    for part in ["71", "one thing", "72", "another", "73", "a third"] {
        assert!(said.iter().any(|s| s.contains(part)), "{part}");
    }
}
