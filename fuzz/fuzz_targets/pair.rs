//! Subtitles of DVDs in two files, of any bytes: an index of text, up to the first byte that is 0, and the stream after it. Never a panic; each language is
//! in order, what is to be read is never more than it may be, and no subtitle has more bytes than it can have.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_film::{Limits, Reader, Shown};
use paranoid_subtitles::pictures;

/// The most that is to be read for one subtitle, and the most bytes it can have.
const RANGE: u32 = 1 << 17;
const LONGEST: usize = 65_535;
/// More than a DVD has: 32 languages.
const LANGUAGES: usize = 32;

fuzz_target!(|data: &[u8]| {
    let end = data.iter().position(|own| *own == 0).unwrap_or(data.len());
    let (index, stream) = data.split_at(end);
    let limits = Limits { index: 1 << 16, ..Limits::default() };
    let Ok(reader) = Reader::beside(index, stream.len() as u64, limits) else { return };
    let film = reader.film();
    assert!(reader.wants().is_none() && film.is_whole() && film.tracks().len() <= LANGUAGES);
    assert!(
        film.tracks().is_empty() || film.tracks().iter().filter(|own| own.is_default).count() == 1
    );
    let sides = pictures::Limits { side: 1000, pixels: 1 << 18, memory: 1 << 18 };
    for (track, told) in film.tracks().iter().enumerate() {
        assert!(film.count(track) > 0);
        let setup = told.setup(*b"priv").unwrap();
        let mut decoder = pictures::Decoder::new(told.codec, setup, sides).ok();
        let mut last = i64::MIN;
        for number in 0..film.count(track) {
            let own = film.sample(track, number).unwrap();
            assert!(own.shown >= last && own.size <= RANGE);
            assert!(own.until.is_none_or(|until| until > own.shown));
            last = own.shown;
            let Shown::Sample(shown) = film.at(track, own.shown) else {
                panic!("nothing is shown")
            };
            assert!(shown >= number && film.sample(track, shown).unwrap().shown == own.shown);
            if number >= 50 {
                continue;
            }
            let bytes = usize::try_from(own.at).ok().and_then(|from| stream.get(from..));
            let bytes = bytes.unwrap_or_default();
            assert!(bytes.is_empty() || own.size as usize <= bytes.len());
            let mut to = Vec::new();
            let is_whole = film.unpack(track, number, bytes, &mut to).is_ok();
            assert!(!is_whole || to.len() <= LONGEST);
            if let Some(decoder) = &mut decoder {
                let _may_be_too_large = decoder.packet(&to).is_ok();
            }
        }
    }
});
