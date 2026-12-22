//! XML on arbitrary bytes. The first byte picks the options. Never a panic; elements begin and end in
//! pairs; passing over the document's element comes to the same end as reading it; and the work is
//! in proportion to the document.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_xml::{Error, Kind, Limits, Options, Reader, text};

fuzz_target!(|data: &[u8]| {
    let Some((&pick, data)) = data.split_first() else { return };
    let Ok(read) = text(data) else { return };
    let document = read.text.as_ref();
    let table = [("nbsp", "\u{a0}"), ("e", "<&amp;")];
    let limits = Limits { max_expansion: 1 << 16, ..Limits::default() };
    let options = Options {
        limits,
        entities: if pick & 1 == 0 { &[] } else { &table },
        internal_entities: pick & 2 != 0,
    };
    let mut reader = Reader::new(document, options);
    let mut open: Vec<String> = Vec::new();
    let mut last = 0;
    let end = loop {
        match reader.next_event() {
            Ok(Some(event)) => {
                assert!(event.at >= last && document.is_char_boundary(event.at));
                last = event.at;
                match event.kind {
                    Kind::Start(start) => {
                        open.push(start.name().local.to_owned());
                        for attribute in start.attributes() {
                            assert!(!attribute.name.local.is_empty());
                        }
                    }
                    Kind::End(name) => assert_eq!(open.pop().as_deref(), Some(name.local)),
                    Kind::Text(_) => assert!(!open.is_empty()),
                    Kind::Comment(text) => assert!(!text.contains("--")),
                    Kind::Instruction { data, .. } => assert!(!data.contains("?>")),
                    Kind::Doctype(_) => assert!(open.is_empty()),
                }
            }
            Ok(None) => break None,
            Err(error) => break Some(error),
        }
    };
    assert!(end.is_some() || open.is_empty());
    assert_ne!(end, Some(Error::OutOfMemory));
    // 250 names compared with each other, or looked for among as many, are the dearest a byte has.
    assert!(reader.work() < (document.len() as u64 + 64) * 4096 + (1 << 22), "{}", reader.work());
    let mut passing = Reader::new(document, options);
    let passed = loop {
        match passing.next_event() {
            Ok(Some(event)) => {
                if matches!(event.kind, Kind::Start(_))
                    && let Err(error) = passing.skip_element()
                {
                    break Some(error);
                }
            }
            Ok(None) => break None,
            Err(error) => break Some(error),
        }
    };
    assert_eq!(passed, end);
    assert_eq!(passing.work(), reader.work());
});
