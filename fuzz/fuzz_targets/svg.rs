//! SVG on arbitrary bytes: never a panic, no more work than allowed, and the same picture twice, and when it is handed over
//! element by element. A picture by address is the file itself.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_svg::{Elements, Error, Library, Limits, Pictures, Size, Sources, probe, render_with};
use paranoid_xml::{Kind, Namespace, Options, Reader};
use std::borrow::Cow;

struct Itself<'d>(&'d [u8]);

impl Pictures for Itself<'_> {
    fn find(&self, _address: &str) -> Option<Cow<'_, [u8]>> {
        Some(Cow::Borrowed(self.0))
    }
}

/// Hands a drawing over; whether all of it was read.
fn handed_over<'a>(text: &'a str, to: &mut Elements<'a>) -> Result<bool, Error> {
    let mut reader = Reader::new(text, Options { internal_entities: true, ..Options::default() });
    loop {
        match reader.next_event().map(|event| event.map(|event| event.kind)) {
            Ok(Some(Kind::Start(start))) => {
                let space = |own| match own {
                    Namespace::Uri(uri) => Some(uri),
                    Namespace::None => None,
                    Namespace::Undeclared => Some("?"),
                };
                let all = start.attributes();
                let all =
                    all.map(|own| (space(own.name.namespace), own.name.local, own.value.clone()));
                to.begin(space(start.name().namespace), start.name().local, all)?;
            }
            Ok(Some(Kind::End(_))) => to.end(),
            Ok(Some(Kind::Text(own))) => to.text(own)?,
            Ok(Some(_)) => {}
            Ok(None) => return Ok(true),
            Err(_) => return Ok(false),
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_work: 1 << 22, max_layers: 3, max_depth: 40, ..Limits::default() };
    let Some(size) = Size::new(48, 32) else { return };
    // (Made by crates/svg/tests/text.rs; three bytes are the font target's own.)
    let font = include_bytes!("../seeds/font/box");
    let mut fonts = Library::new();
    fonts.add(&font[3..]).unwrap();
    let colours = include_bytes!("../seeds/font/colours");
    fonts.add(&colours[3..]).unwrap();
    fonts.set_default("Box").unwrap();
    let mut work = 0;
    let sources = Sources { fonts: &fonts, pictures: &Itself(data) };
    let image = render_with(data, size, sources, limits, &mut work);
    // (Reading may go past the limit by one step, and the end is made whatever is left.)
    assert!(work < (1 << 22) + (1 << 20) + data.len() as u64 * 64, "{work}");
    assert_ne!(image, Err(Error::OutOfMemory));
    let info = probe(data, limits, &mut 0);
    match image {
        Ok(image) => {
            assert_eq!(image.raster.size(), size);
            let info = info.unwrap();
            assert!(info.width > 0.0 && info.height > 0.0);
            let again = render_with(data, size, sources, limits, &mut 0);
            let mut all = Elements::new(limits);
            // (What reading takes is counted in another way, and an older prefix not declared is told only to files.)
            if let Ok(text) = std::str::from_utf8(data)
                && !text.starts_with('\u{FEFF}')
                && !text.contains("xlink")
                && image.complete
                && handed_over(text, &mut all) == Ok(true)
                && let Ok(own) = all.finish()
                && let Ok(own) = own.render(size, sources, &mut 0)
                && own.complete
            {
                assert!(own == image);
            }
            assert_eq!(again, Ok(image));
        }
        Err(Error::NotSvg | Error::NoSize | Error::Encoding) => assert!(info.is_err()),
        Err(_) => {}
    }
});
