//! Subtitles that `FFmpeg` puts into films, or turns into other files, are what they were before.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made films, where a failure is a test failure"
)]

use paranoid_film::{Kind, Reader};
use paranoid_subtitles::{Cue, Decoder, File, Form, Limits, Text};
use std::process::Command;

const SRT: &str = "1\n00:00:01,000 --> 00:00:02,500\nHello <i>there</i>,\nyou two\n\n\
    2\n00:00:03,000 --> 00:00:04,000\n<b>Größe</b> <font color=\"#ff8000\">日本</font> end\n\n\
    3\n00:00:04,000 --> 00:00:05,250\n{\\an8}above\n\n\
    4\n00:00:07,000 --> 00:00:08,000\nlast\n";

fn turned(name: &str, how: &str) -> Vec<u8> {
    let path =
        |name: &str| format!("{}/subs-{}-{name}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    let (from, to) = (path(&format!("{name}.srt")), path(name));
    std::fs::write(&from, SRT).unwrap();
    let all = ["-v", "error", "-y", "-i", &from].into_iter().chain(how.split(' ')).chain([&*to]);
    assert!(Command::new("ffmpeg").args(all).status().unwrap().success(), "{how}");
    #[expect(clippy::disallowed_methods, reason = "the files are made here")]
    let own = std::fs::read(&to).unwrap();
    std::fs::remove_file(&from).unwrap();
    std::fs::remove_file(&to).unwrap();
    own
}

/// What a track has: when each is shown in milliseconds, and what.
fn track(data: &[u8]) -> Vec<(i64, i64, Text)> {
    let mut reader =
        Reader::new(u64::try_from(data.len()).unwrap(), paranoid_film::Limits::default());
    while let Some(own) = reader.wants() {
        let own = usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap();
        reader.give(&data[own]).unwrap();
    }
    let film = reader.film();
    let track = &film.tracks()[0];
    assert_eq!(track.kind, Kind::Text);
    let setup = [*b"priv", *b"tx3g"].into_iter().find_map(|own| track.setup(own));
    let decoder = Decoder::new(track.codec, setup.unwrap_or_default()).unwrap();
    let mut all = Vec::new();
    for number in 0..film.count(0) {
        let own = film.sample(0, number).unwrap();
        let mut bytes = Vec::new();
        let from = usize::try_from(own.at).unwrap();
        let size = usize::try_from(own.size).unwrap();
        film.unpack(0, number, &data[from..from + size], &mut bytes).unwrap();
        let mut texts = Vec::new();
        decoder.sample(&bytes, &mut texts).unwrap();
        let to = |own: i64| own * 1000 * i64::from(track.second.1) / i64::from(track.second.0);
        all.extend(texts.into_iter().map(|text| (to(own.shown), to(own.until.unwrap()), text)));
    }
    all
}

fn wanted() -> Vec<Cue> {
    File::read(SRT.as_bytes(), None, Limits::default()).unwrap().cues
}

#[test]
fn tracks_have_what_the_file_had() {
    for (name, how, is_coloured, is_placed) in [
        ("a.mkv", "-c:s srt", true, true),
        ("b.mkv", "-c:s ass", true, true),
        ("c.mkv", "-c:s webvtt", false, false),
        ("d.mp4", "-c:s mov_text", false, false),
        ("e.mov", "-c:s mov_text", false, false),
    ] {
        let own = track(&turned(name, how));
        let wanted = wanted();
        assert_eq!(own.len(), wanted.len(), "{name}");
        for (own, wanted) in own.iter().zip(&wanted) {
            let times = (i64::try_from(wanted.from).unwrap(), i64::try_from(wanted.until).unwrap());
            assert_eq!((own.0, own.1), times, "{name}");
            assert_eq!(own.2.text, wanted.text.text, "{name}");
            // (`FFmpeg` puts no colours into the others.)
            let marks =
                wanted.text.marks.iter().filter(|own| is_coloured || own.style.colour.is_none());
            assert!(own.2.marks.iter().eq(marks), "{name}: {:?}", own.2.marks);
            if is_placed {
                assert_eq!(own.2.place, wanted.text.place, "{name}");
            }
        }
    }
}

#[test]
fn files_have_what_the_file_had() {
    for (name, form) in [("f.ass", Form::Ass), ("g.vtt", Form::WebVtt), ("h.srt", Form::Srt)] {
        let own = File::read(&turned(name, "-map 0"), None, Limits::default()).unwrap();
        assert_eq!((own.form, own.left_out), (form, 0));
        for (own, wanted) in own.cues.iter().zip(&wanted()) {
            assert_eq!((own.from, own.until), (wanted.from, wanted.until), "{name}");
            assert_eq!(own.text.text, wanted.text.text, "{name}");
            // (`FFmpeg`'s WebVTT has no colours, nor where a text is.)
            if form != Form::WebVtt {
                assert_eq!(own.text, wanted.text, "{name}");
            }
        }
        assert_eq!(own.cues.len(), 4);
    }
}
