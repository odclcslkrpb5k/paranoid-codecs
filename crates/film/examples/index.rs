//! Prints what a film's file holds, how many reads its index took, and which samples are shown at some times.
//!     index FILM [TIME...]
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
            "{number}: {} {track:?}, {} samples",
            track.codec.escape_ascii(),
            film.count(number)
        );
        println!(
            "   last: {:?}",
            film.count(number).checked_sub(1).and_then(|n| film.sample(number, n))
        );
    }
    for time in args {
        println!("at {time}: {:?}", film.at(0, time.parse()?));
    }
    Ok(())
}
