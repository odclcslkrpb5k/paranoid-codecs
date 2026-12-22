//! Every document read as expat reads it (tools/reference/xml.c, compiled here): what is accepted,
//! what is refused, and every event of what is accepted. Written cases, then many more made by
//! damaging them. Where the two differ on purpose, the test says so and why.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "a test: a reference decoder and its comparison, where a failure is a test failure"
)]

use paranoid_xml::{Error, Kind, Name, Namespace, Options, Reader, text};
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// expat's answer to each document: its events, and `ok` or its error.
fn expat(documents: &[Vec<u8>]) -> Vec<(Vec<String>, String)> {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/reference/xml.c");
    let binary = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("xml-reference-{}", std::process::id()));
    let mut cc = Command::new("cc");
    let status = cc.arg("-O1").arg("-o").arg(&binary).arg(&source).arg("-lexpat").status().unwrap();
    assert!(status.success(), "the expat reference did not compile");
    let mut child =
        Command::new(&binary).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut input = Vec::new();
    for document in documents {
        input.extend(u32::try_from(document.len()).unwrap().to_le_bytes());
        input.extend(document);
    }
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(output.status.success(), "the expat reference failed: {}", output.status);
    let mut rest = output.stdout.as_slice();
    let mut answers = Vec::new();
    while let Some((len, after)) = rest.split_first_chunk::<4>() {
        let (answer, after) = after.split_at(usize::try_from(u32::from_le_bytes(*len)).unwrap());
        let answer = str::from_utf8(answer).unwrap();
        let mut events: Vec<String> = answer.split('\u{1}').map(str::to_owned).collect();
        let last = events.pop().unwrap();
        answers.push((events, last));
        rest = after;
    }
    assert_eq!(answers.len(), documents.len());
    answers
}

/// Ours gives comments and instructions as they are written, expat with their line ends normalised.
fn lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// What ours says, in the same words.
#[derive(Debug)]
struct Ours {
    events: Vec<String>,
    error: Option<Error>,
    /// A prefix nobody declared, which expat refuses.
    undeclared: bool,
}

fn ours(document: &[u8]) -> Ours {
    let mut ours = Ours { events: Vec::new(), error: None, undeclared: false };
    let read = match text(document) {
        Ok(read) => read,
        Err(error) => return Ours { error: Some(error), ..ours },
    };
    let mut reader =
        Reader::new(&read.text, Options { internal_entities: true, ..Options::default() });
    let mut in_text = false;
    let mut undeclared = false;
    loop {
        let event = match reader.next_event() {
            Ok(Some(event)) => event,
            Ok(None) => break,
            Err(error) => {
                ours.error = Some(error);
                break;
            }
        };
        let mut name = |name: Name<'_, '_>| {
            let uri = match name.namespace {
                Namespace::None => "",
                Namespace::Uri(uri) => uri,
                Namespace::Undeclared => {
                    undeclared = true;
                    "?"
                }
            };
            format!("{}\u{2}{}\u{2}{uri}\u{2}", name.prefix, name.local)
        };
        let words = match event.kind {
            Kind::Start(start) => {
                let mut words = format!("start\u{2}{}", name(start.name()));
                for attribute in start.attributes() {
                    words += &name(attribute.name);
                    words += attribute.value;
                    words.push('\u{2}');
                }
                words
            }
            Kind::End(ended) => format!("end\u{2}{}", name(ended)),
            Kind::Text(text) => {
                // Any number of these are one stretch of text.
                if text.is_empty() {
                    continue;
                }
                if in_text {
                    *ours.events.last_mut().unwrap() += &text;
                } else {
                    ours.events.push(format!("text\u{2}{text}"));
                }
                in_text = true;
                continue;
            }
            Kind::Comment(text) => format!("comment\u{2}{}\u{2}", lines(text)),
            Kind::Instruction { target, data } => {
                format!("instruction\u{2}{target}\u{2}{}\u{2}", lines(data))
            }
            Kind::Doctype(d) => {
                let or = |s: Option<&str>| s.unwrap_or("-").to_owned();
                format!("doctype\u{2}{}\u{2}{}\u{2}{}\u{2}", d.name, or(d.public), or(d.system))
            }
        };
        in_text = false;
        ours.events.push(words);
    }
    ours.undeclared = undeclared;
    if ours.error.is_none() {
        ours.error = read.problem;
    }
    ours
}

/// `document` without the letters that names may have since the fifth edition of XML 1.0 and expat,
/// which keeps to the fourth, refuses there.
fn older(document: &[u8]) -> Vec<u8> {
    let text = str::from_utf8(document).unwrap();
    let (mark, rest) = match text.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", text),
    };
    format!("{mark}{}", rest.replace(['\u{ffee}', '\u{feff}', '\u{fffd}'], "\u{e9}")).into_bytes()
}

/// Why the two differ on `document`, if they do and should not.
fn difference(document: &[u8], (events, last): &(Vec<String>, String)) -> Option<String> {
    let ours = ours(document);
    // expat's "unbound prefix": the caller's to judge with ours, which reads on.
    if last == "error 27" && ours.undeclared {
        return None;
    }
    let theirs = last == "ok";
    match ours.error {
        // An entity that holds markup is expat's to expand and ours to refuse.
        Some(Error::Unsupported("an entity that holds markup")) => None,
        Some(error) if theirs => Some(format!("ours refuses it: {error}")),
        None if !theirs => Some(format!("only expat refuses it: {last}")),
        None if ours.events != *events => {
            Some(format!("ours\n  {:?}\nexpat\n  {events:?}", ours.events))
        }
        _ => None,
    }
}

const GOOD: &[&str] = &[
    "<a/>",
    "<a></a>",
    "<a b='1' c=\"2\"/>",
    "\u{feff}<a/>",
    "<?xml version='1.0'?><a/>",
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone='yes' ?>\n<!-- c --><?p?><a/>\n<!--d--> <?q r ?>\n",
    "<a>one<b>two</b>three<b/>four</a >",
    "<a>&lt;&gt;&amp;&apos;&quot;&#65;&#x42;&#x1F600;</a>",
    "<a b='&lt;&gt;&amp;&apos;&quot;&#65;&#x42;&#10;&#9;x'/>",
    "<a b=' one\ttwo\nthree\r\nfour\rfive '>one\ttwo\nthree\r\nfour\rfive\r\r\n</a>",
    "<a><![CDATA[<b>&amp;]] ]>]]]]><![CDATA[>\r\n\r]]></a>",
    "<a>]] ] ]> ></a>",
    "<a xmlns='urn:d' xmlns:p='urn:p' p:x='1' x='2'><p:b/><c xmlns='' xmlns:p='urn:q'><p:d/><e/></c><f/></a>",
    "<p:a xmlns:p='urn:p&amp;&#33;' p:x=''/>",
    "<a xml:lang='en' xml:space='preserve'/>",
    "<a xmlns:xml='http://www.w3.org/XML/1998/namespace' xml:id='i'/>",
    "<a xmlns:p='urn:1' xmlns:q='urn:2' p:x='1' q:x='2'/>",
    "<!DOCTYPE a><a/>",
    "<!DOCTYPE a SYSTEM 'a.dtd'><a/>",
    "<!DOCTYPE a PUBLIC '-//X//Y' \"a.dtd\" [ <!-- c --> <?p i?> <!ELEMENT a ANY> ]><a/>",
    "<!DOCTYPE a [<!ENTITY e 'text &#38;#38; &f;'><!ENTITY f \"more\"><!ENTITY f 'not this'>]><a b='&e;'>&e;</a>",
    "<!DOCTYPE a [<!ENTITY e 'one\r\ntwo\tthree'>]><a b='&e;'>&e;</a>",
    "<!DOCTYPE a [<!ENTITY e SYSTEM 'x'><!ENTITY g SYSTEM 'x' NDATA n><!ENTITY % h 'x'><!NOTATION n SYSTEM 'y'>]><a/>",
    "<!DOCTYPE a [<!ENTITY ns 'urn:x'>]><a xmlns:p='&ns;'><p:b/></a>",
    "<\u{e9}l\u{e9}ment \u{fc}='\u{1F600}'>\u{e9}\u{ffee}\u{fffd}\u{ef00}</\u{e9}l\u{e9}ment>",
    "<a-b.c_1 d-e.f_2=''/>",
    "<a><!-- - -><&]]> --></a>",
    "<a><?p <&?>? >?></a>",
    "<a\n\tb = '1'\r\n/>",
];

const BAD: &[&str] = &[
    "",
    " ",
    "a",
    "<",
    "<a",
    "<a>",
    "<a b",
    "<a b=",
    "<a b='",
    "<a b='1'",
    "<a/",
    "<a></",
    "<a></a",
    "<a/><b/>",
    "<a/>x",
    "x<a/>",
    " <?xml version='1.0'?><a/>",
    "<a></b>",
    "<a><b></a></b>",
    "</a>",
    "<a b=1/>",
    "<a b/>",
    "<a b='<'/>",
    "<a b='1'c='2'/>",
    "<a b='1' b='2'/>",
    "<a / >",
    "< a/>",
    "<1/>",
    "<a 1='2'/>",
    "<a>&</a>",
    "<a>& </a>",
    "<a>&b</a>",
    "<a>&b;</a>",
    "<a>&#0;</a>",
    "<a>&#x110000;</a>",
    "<a>&#xFFFE;</a>",
    "<a>&#xD800;</a>",
    "<a>&#;</a>",
    "<a>&#x;</a>",
    "<a>&#1a;</a>",
    "<a>&#X41;</a>",
    "<a>\u{1}</a>",
    "<a>\u{ffff}</a>",
    "<a b='\u{fffe}'/>",
    "<!--\u{1}--><a/>",
    "<a>]]></a>",
    "<a><!-- -- --></a>",
    "<a><!-- ---></a>",
    "<!--><a/>",
    "<a><!x></a>",
    "<![CDATA[x]]><a/>",
    "<a><![CDATA[x</a>",
    "<a><![cdata[x]]></a>",
    "<?p",
    "<?p x",
    "<? p?><a/>",
    "<?p+?><a/>",
    "<a><?xml version='1.0'?></a>",
    "<a><?XmL x?></a>",
    "<?xml version='1 0'?><a/>",
    "<?xml?><a/>",
    "<?xml encoding='UTF-8'?><a/>",
    "<?xml version='1.0' standalone='maybe'?><a/>",
    "<?xml version='1.0'encoding='UTF-8'?><a/>",
    "<?xml version='1.0' standalone='yes' encoding='UTF-8'?><a/>",
    "<a/><!DOCTYPE a>",
    "<!DOCTYPE a><!DOCTYPE a><a/>",
    "<!DOCTYPE><a/>",
    "<!DOCTYPE a [<a/>",
    "<!DOCTYPE a [x]><a/>",
    "<!DOCTYPE a PUBLIC 'x'><a/>",
    "<!DOCTYPE a PUBLIC '{' 'x'><a/>",
    "<!doctype a><a/>",
    "<a><!DOCTYPE a></a>",
    "<!DOCTYPE a [<!ENTITY e '&e;'>]><a>&e;</a>",
    "<!DOCTYPE a [<!ENTITY e '&f;'>]><a>&e;</a>",
    "<!DOCTYPE a [<!ENTITY e '&#38; x'>]><a>&e;</a>",
    "<!DOCTYPE a [<!ENTITY e '&'>]><a/>",
    "<!DOCTYPE a [<!ENTITY e '%p;'>]><a/>",
    "<!DOCTYPE a [<!ENTITY e 'x' NDATA n>]><a/>",
    "<!DOCTYPE a [<!ENTITY e>]><a/>",
    "<!DOCTYPE a [<!ENTITY e SYSTEM 'x'>]><a b='&e;'/>",
    "<!DOCTYPE a [<!ENTITY e '&#60;'>]><a b='&e;'/>",
    "<a:b:c xmlns:a='x'/>",
    "<:a/>",
    "<a:/>",
    "<a:1 xmlns:a='x'/>",
    "<p:a/>",
    "<a p:b=''/>",
    "<a xmlns:p=''/>",
    "<a xmlns:xmlns='x'/>",
    "<a xmlns:xml='x'/>",
    "<a xmlns:p='http://www.w3.org/XML/1998/namespace'/>",
    "<a xmlns='http://www.w3.org/2000/xmlns/'/>",
    "<a xmlns:p='x' xmlns:p='y'/>",
    "<a xmlns='x' xmlns='y'/>",
    "<a xmlns:p='x' xmlns:q='x' p:b='' q:b=''/>",
];

#[test]
fn written_documents_read_as_expat_reads_them() {
    let documents: Vec<Vec<u8>> = GOOD.iter().chain(BAD).map(|d| d.as_bytes().to_vec()).collect();
    let answers = expat(&documents);
    let mut wrong = Vec::new();
    for (i, (document, answer)) in documents.iter().zip(&answers).enumerate() {
        let shown = String::from_utf8_lossy(document);
        // The lists say what is expected of both; an undeclared prefix is ours to pass on.
        if (answer.1 == "ok") != (i < GOOD.len()) {
            wrong.push(format!("{shown:?}: expat says {}", answer.1));
        }
        if let Some(difference) = difference(document, answer) {
            wrong.push(format!("{shown:?}: {difference}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The written documents, each changed in a few places: a piece of markup put in, some characters
/// taken out, or two documents joined within.
fn damaged(count: usize) -> Vec<Vec<u8>> {
    const PIECES: &[&str] = &[
        "<",
        ">",
        "/",
        "&",
        ";",
        "'",
        "\"",
        "=",
        ":",
        " ",
        "\r",
        "\n",
        "!",
        "?",
        "-",
        "]",
        "[",
        "#",
        "%",
        "x",
        "1",
        "a",
        "p:",
        "xmlns",
        "xmlns:p='u'",
        "xml",
        "<!--",
        "-->",
        "<![CDATA[",
        "]]>",
        "<?p ",
        "?>",
        "&amp;",
        "&#65;",
        "&#x41;",
        "&e;",
        "<b>",
        "</b>",
        "<a>",
        "</a>",
        "\u{e9}",
        "\u{ffee}",
        "\u{ffff}",
        "\u{1}",
        "<!ENTITY e 'v'>",
        "<!DOCTYPE a [",
        "]>",
        "\t",
    ];
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut random = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state >> 33).unwrap() % below
    };
    // Declarations of elements and notations are passed over, not checked: none are damaged here.
    let unchecked = |d: &str| d.contains("<!ELEMENT") || d.contains("<!NOTATION");
    let good: Vec<&str> = GOOD.iter().copied().filter(|d| !unchecked(d)).collect();
    let all: Vec<Vec<char>> = good.iter().chain(BAD).map(|d| d.chars().collect()).collect();
    let mut documents = Vec::new();
    for _ in 0..count {
        // Mostly from the good ones, which have more in them to go wrong.
        let from = if random(8) == 0 { all.len() } else { good.len() };
        let mut document = all[random(from)].clone();
        for _ in 0..=random(3) {
            let at = random(document.len() + 1);
            match random(4) {
                0 | 1 => {
                    document.splice(at..at, PIECES[random(PIECES.len())].chars());
                }
                2 => {
                    let end = (at + 1 + random(4)).min(document.len());
                    document.drain(at..end);
                }
                _ => {
                    let other = &all[random(good.len())];
                    let from = random(other.len() + 1);
                    document.splice(at.., other[from..].iter().copied());
                }
            }
        }
        documents.push(document.into_iter().collect::<String>().into_bytes());
    }
    documents
}

#[test]
fn damaged_documents_read_as_expat_reads_them() {
    let documents = damaged(100_000);
    let answers = expat(&documents);
    let accepted = answers.iter().filter(|answer| answer.1 == "ok").count();
    assert!(accepted > 5000, "only {accepted} were accepted: too few to compare events");
    let newer: Vec<bool> = documents
        .iter()
        .zip(&answers)
        .map(|(document, answer)| answer.1 == "error 4" && difference(document, answer).is_some())
        .collect();
    let again: Vec<Vec<u8>> = documents.iter().map(|document| older(document)).collect();
    let answers_again = expat(&again);
    let mut wrong = 0;
    let mut shown = Vec::new();
    for (i, newer) in newer.into_iter().enumerate() {
        let (document, answer) =
            if newer { (&again[i], &answers_again[i]) } else { (&documents[i], &answers[i]) };
        if let Some(difference) = difference(document, answer) {
            wrong += 1;
            shown.push(format!("{:?}: {difference}", String::from_utf8_lossy(document)));
        }
    }
    shown.sort_by_key(String::len);
    shown.truncate(25);
    assert!(wrong == 0, "{wrong} differ, {accepted} accepted\n{}", shown.join("\n"));
}
