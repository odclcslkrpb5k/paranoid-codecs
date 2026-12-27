//! Prints what a film's file holds, what it says about itself, how many reads its index took, and which samples are shown at some times.
//!     index FILM [TIME...]
//!     index FILM samples         each: track, place, size, when shown, whether decoding can begin there
#![expect(
    clippy::print_stdout,
    clippy::disallowed_methods,
    reason = "an example that reads a file and prints"
)]

use paranoid_film::{Limits, Reader};
use std::io::{Read, Seek, SeekFrom};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut own = std::fs::File::open(args.next().ok_or("index FILM [TIME...]")?)?;
    let mut reader = Reader::new(own.metadata()?.len(), Limits::default());
    let (mut reads, mut bytes) = (0u32, Vec::new());
    let mut problem = None;
    while let Some(wanted) = reader.wants() {
        own.seek(SeekFrom::Start(wanted.start))?;
        bytes.clear();
        own.by_ref().take(wanted.end.saturating_sub(wanted.start)).read_to_end(&mut bytes)?;
        problem = reader.give(&bytes).err();
        reads = reads.saturating_add(1);
    }
    println!("{reads} reads; {problem:?}");
    let film = reader.film();
    for (number, track) in film.tracks().iter().enumerate() {
        println!(
            "{number}: {:?} {}, {} samples, {} units in {} s; from {} to {:?}{}",
            track.kind,
            track.codec.escape_ascii(),
            film.count(number),
            track.second.0,
            track.second.1,
            track.starts,
            track.ends,
            if track.is_edited { "; in parts" } else { "" },
        );
        println!(
            "   {:?}, pixels {:?}, crop {:?}, turn {} {}, {:?}, {:?}, {:?}",
            track.size,
            track.pixel,
            track.crop,
            track.turn,
            track.is_mirrored,
            track.colour,
            track.sound,
            track.language.map(|own| own.escape_ascii().to_string()),
        );
        println!(
            "   last: {:?}",
            film.count(number).checked_sub(1).and_then(|n| film.sample(number, n))
        );
    }
    println!("{:?} {:?}", film.container(), film.brands().first().map(|own| own.escape_ascii()));
    for own in film.notes() {
        println!("   {own:?}");
    }
    if film.notes_left_out() > 0 {
        println!("   and {} more", film.notes_left_out());
    }
    let times: Vec<_> = args.collect();
    if times.first().is_some_and(|own| own == "samples") {
        for track in 0..film.tracks().len() {
            for own in (0..film.count(track)).filter_map(|number| film.sample(track, number)) {
                println!("{track},{},{},{},{:?}", own.at, own.size, own.shown, own.begins);
            }
        }
        return Ok(());
    }
    for time in times {
        println!("at {time}: {:?}", film.at(0, time.parse()?));
    }
    Ok(())
}
