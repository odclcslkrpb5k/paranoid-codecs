//! Where the parts of a film lie, of any bytes. Never a panic, and never without an end: each range that is wanted lies in
//! the file and has something in it. However much is given at once, the film is the same; and what is shown when a sample
//! is shown is shown at that time.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_film::{Error, Kind, Limits, Reader, Shown};

/// What a reader says that wants the same again and again: that is a fault of ours.
const CIRCLE: Error = Error::Invalid("a film that leads in a circle");

fn read(data: &[u8], more: usize, range: usize) -> (Reader, Option<Error>) {
    let length = data.len() as u64;
    let mut reader = Reader::new(length, Limits { range, index: 1 << 20 });
    while let Some(own) = reader.wants() {
        assert!(own.start < own.end && own.end <= length);
        let to = data.len().min(own.end as usize + more);
        if let Err(error) = reader.give(&data[own.start as usize..to]) {
            assert!(reader.film().is_whole() && error != CIRCLE);
            return (reader, Some(error));
        }
    }
    (reader, None)
}

/// Looks for a time without the index: that ends, having read no more than some times the file, and what is found is there.
fn look(reader: &Reader, data: &[u8], track: usize, time: i64) {
    let Some(mut near) = reader.near(track, time) else { return };
    let mut bytes = 0;
    while let Some(own) = near.wants() {
        assert!(own.start < own.end && own.end <= data.len() as u64);
        bytes += own.end - own.start;
        assert!(bytes < 1_000_000 + 40 * data.len() as u64, "{bytes}");
        if let Err(error) = near.give(&data[own.start as usize..own.end as usize]) {
            assert!(error != CIRCLE);
            break;
        }
    }
    let film = near.film();
    assert!(film.is_whole());
    if let Shown::Sample(shown) = film.at(track, time) {
        assert!(film.sample(track, shown).unwrap().shown <= time);
    }
}

/// Puts the sums of Ogg's pages right, without which nothing that is changed would be read.
fn summed(data: &mut [u8]) {
    let mut at = 0;
    while let Some(own) =
        data.get_mut(at..).filter(|own| own.len() >= 27 && own.starts_with(b"OggS"))
    {
        let head = 27 + usize::from(own[26]);
        let Some(table) = own.get(27..head) else { return };
        let size = head + table.iter().map(|own| usize::from(*own)).sum::<usize>();
        let Some(page) = own.get_mut(..size) else { return };
        page[22..26].fill(0);
        let sum = page.iter().fold(0u32, |sum, own| {
            (0..8).fold(sum ^ u32::from(*own) << 24, |sum, _| {
                sum << 1 ^ if sum >> 31 == 1 { 0x04C1_1DB7 } else { 0 }
            })
        });
        page[22..26].copy_from_slice(&sum.to_le_bytes());
        at += size;
    }
}

fuzz_target!(|data: &[u8]| {
    let mut data = data.to_vec();
    // (Not always: that a sum is wrong is to be tried as well.)
    if data.len() % 8 != 0 {
        summed(&mut data);
    }
    let data = &data[..];
    let length = data.len() as u64;
    let (one, first) = read(data, 0, 0);
    let (other, second) = read(data, 1000, 1 << 16);
    assert_eq!(first, second);
    for (track, time) in [(0, 0), (0, 90_000), (1, 400_000), (0, i64::MAX)] {
        look(&one, data, track, time);
    }
    let (film, same) = (one.film(), other.film());
    assert_eq!(film.tracks(), same.tracks());
    assert_eq!((film.container(), film.brands()), (same.container(), same.brands()));
    assert_eq!(film.layout(), same.layout());
    // (As text, since a number may be none, which is not equal to itself.)
    assert_eq!(format!("{:?}", film.notes()), format!("{:?}", same.notes()));
    assert!(film.notes().len() <= 4096);
    for own in film.tracks() {
        // (Whatever is said to be the first sample.)
        for first in [data, data.get(1..).unwrap_or_default(), &[]] {
            assert!(own.coding(first).is_none_or(|own| (1..=16).contains(&own.depth)));
            let _any = own.light(first);
            let sound = own.sound_coding(first);
            assert!(sound.is_none_or(|sound| own.kind == Kind::Sound && sound.speed != Some(0)));
            assert!(
                own.encoder(first).unwrap().is_none_or(|own| own.is_ascii() && own.len() < 1 << 13)
            );
        }
    }
    for track in 0..film.tracks().len() {
        assert_eq!(film.count(track), same.count(track));
        // (A table can say that there are four thousand million.)
        let last = film.count(track).saturating_sub(100);
        for number in (0..film.count(track).min(100)).chain(last..film.count(track)) {
            let own = film.sample(track, number);
            assert_eq!(own, same.sample(track, number));
            let Some(own) = own else { continue };
            // (In packets nothing is larger than the file; elsewhere it may say so.)
            if film.is_packed() && own.at < length {
                let from = &data[own.at as usize..];
                let bytes = &from[..from.len().min(own.size as usize)];
                let mut to = Vec::new();
                let _may_be_cut = film.unpack(track, number, bytes, &mut to);
                // (A Matroska may say once what all samples begin with.)
                // (Of Monkey's Audio a group of four that is cut off is filled up.)
                // (Of Musepack there is a byte before it.)
                // (Before a picture of RealMedia there is a list of its pieces: one byte for how many follow the first, and eight for each.)
                let is_picture =
                    data.starts_with(b".R") && film.tracks()[track].kind == Kind::Picture;
                let pieces =
                    to.first().filter(|_| is_picture).map_or(0, |own| usize::from(*own) + 1);
                let list = if is_picture { 1 + 8 * pieces } else { 0 };
                let most = bytes.len() + 4 + list;
                assert!(to.len() <= most || data.starts_with(b"\x1A\x45\xDF\xA3"));
            }
            assert!(own.until.is_none_or(|until| until > own.shown));
            assert!(film.begin(track, number).is_none_or(|begins| begins <= number));
            if data.starts_with(b"DKIF") || data.starts_with(b"\x1A\x45\xDF\xA3") {
                assert!(own.at + u64::from(own.size) <= data.len() as u64);
            }
            if let Shown::Sample(shown) = film.at(track, own.shown) {
                assert!(film.sample(track, shown).unwrap().shown <= own.shown);
            }
        }
    }
});
