//! Subtitles of any bytes, as files and as samples. Never a panic; cues are in order, marks lie between letters, and limits hold.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_subtitles::{Decoder, File, Letters, Limits, Text};

fn check(own: &Text) {
    assert!(!own.text.trim().is_empty() && own.text.len() <= 1 << 14);
    assert!(own.text.chars().all(|own| own == '\n' || !own.is_control()));
    let mut at = 0;
    for mark in &own.marks {
        assert!(at <= mark.from && mark.from < mark.until);
        assert!(own.text.get(mark.from..mark.until).is_some());
        at = mark.until;
    }
}

/// Events written from these bytes, in any order: none is lost, and those that begin together stay as they were.
fn sorted(data: &[u8]) {
    let mut all = String::from("[Events]\n");
    for (number, from) in data.iter().enumerate() {
        all += &format!("Dialogue: 0,0:00:{:02},0:01:00.00,,,0,0,0,,{number}\n", from % 60);
    }
    let Ok(own) = File::read(all.as_bytes(), None, Limits::default()) else { return };
    let number = |own: &str| own.parse::<usize>().unwrap();
    let found: Vec<_> = own.cues.iter().map(|own| (own.from, number(&own.text.text))).collect();
    assert!(found.len() == data.len() && found.is_sorted());
}

fuzz_target!(|data: &[u8]| {
    sorted(&data[..data.len().min(300)]);
    let Some((which, data)) = data.split_first() else { return };
    let named = [None, Some(Letters::Windows1251), Some(Letters::Utf16Low), Some(Letters::Utf8)];
    let limits = Limits { cues: 50, memory: 1 << 14, ..Limits::default() };
    if let Ok(own) = File::read(data, named[usize::from(*which) % 4], limits) {
        assert!(own.cues.len() <= 50 && own.cues.is_sorted_by_key(|own| own.from));
        for own in &own.cues {
            assert!(own.from < own.until);
            check(&own.text);
        }
    }
    // (What sets it up comes first, with its length.)
    let (setup, sample) = data.split_at(usize::from(*which).min(data.len()));
    let mut texts = Vec::new();
    for codec in [b"utf8", b"wvtt", b"webv", b"tx3g", b"text", b"ass "] {
        let own = Decoder::new(*codec, setup).unwrap();
        own.sample(sample, &mut texts).unwrap();
        own.sample(data, &mut texts).unwrap();
    }
    texts.iter().for_each(check);
});
