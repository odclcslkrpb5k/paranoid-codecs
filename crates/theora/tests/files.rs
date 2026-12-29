//! Films out of files, as a player has them: what `paranoid-film` hands over is what [`Run::new`] takes, and pictures are those that `FFmpeg` shows.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: made films, where a failure is a test failure"
)]

use paranoid_film::Reader;
use paranoid_theora::{Limits, Run};
use std::process::Command;
use std::sync::atomic::AtomicBool;

fn ffmpeg(args: &str) -> Vec<u8> {
    let args = format!("-hide_banner -loglevel error -nostdin -threads 1 {args}");
    let made = Command::new("ffmpeg").args(args.split(' ')).output().unwrap();
    assert!(made.status.success() && made.stderr.is_empty(), "{:?}", made.stderr.escape_ascii());
    made.stdout
}

fn opened(file: &[u8]) -> Reader {
    let mut reader = Reader::new(file.len() as u64, paranoid_film::Limits::default());
    while let Some(own) = reader.wants() {
        let own = own.start as usize..(own.end as usize).min(file.len());
        reader.give(&file[own]).unwrap();
    }
    reader
}

#[test]
fn films_are_played_out_of_files() {
    let folder = std::env::temp_dir().join(format!("paranoid-theora-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // (Of an Ogg file the head is what its first packets hold, of Matroska what the file has by itself.)
    for name in ["a.ogv", "a.mkv"] {
        let path = folder.join(name);
        let shown = path.to_str().unwrap();
        ffmpeg(&format!(
            "-f lavfi -i testsrc2=size=98x66:rate=25 -frames:v 20 -c:v libtheora -g 8 -q:v 5 {shown}"
        ));
        let theirs = ffmpeg(&format!("-i {shown} -f rawvideo -"));
        let bytes = std::fs::read(&path).unwrap();
        let reader = opened(&bytes);
        let film = reader.film();
        let track = &film.tracks()[0];
        let mut run = Run::new(track.setup(*b"priv").unwrap(), Limits::default()).unwrap();
        let mut samples = Vec::new();
        for number in 0..film.count(0) {
            let own = film.sample(0, number).unwrap();
            let mut data = Vec::new();
            let from = own.at as usize;
            film.unpack(0, number, &bytes[from..from + own.size as usize], &mut data).unwrap();
            assert_eq!(own.begins, Some(run.push(&data).unwrap().begins), "{name} {number}");
            samples.push(data);
        }
        let mut ours: Vec<u8> = Vec::new();
        for number in 0..samples.len() {
            let own = run.picture(number, |own| &samples[own], &AtomicBool::new(false));
            let own = own.unwrap().unwrap();
            assert!(own.complete);
            own.planes.iter().for_each(|own| ours.extend(&own.samples));
        }
        assert_eq!(samples.len(), 20);
        assert!(ours == theirs, "{name}");
    }
    std::fs::remove_dir_all(folder).unwrap();
}
