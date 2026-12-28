//! Films of HEVC on arbitrary bytes, under small limits, cut into samples as a bare stream is, or (after 0xFF) in pieces with their length,
//! the first being what a container has apart: pictures forwards, and in another order, on threads and read ahead, which changes none; and
//! what follows a stream finds the same pictures. Never a panic; the planes are as large as the film says.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_hevc::{Heads, Limits, Picture, Run, Samples, Unit, cut, units};
use std::num::NonZeroUsize;
use std::sync::atomic::AtomicBool;

fn check(picture: &Picture) {
    let format = &picture.format;
    let (width, height) = (picture.width as usize, picture.height as usize);
    assert_eq!(picture.planes.len(), if format.grey { 1 } else { 3 });
    for (number, plane) in picture.planes.iter().enumerate() {
        let half =
            |side: usize, halved: bool| if number > 0 && halved { side.div_ceil(2) } else { side };
        let (wide, high) = (half(width, format.halved.0), half(height, format.halved.1));
        assert_eq!((plane.width, plane.height, plane.samples.len()), (wide, high, wide * high));
        let depth = if number > 0 { format.colour_depth } else { format.depth };
        if let Samples::Wide(own) = &plane.samples {
            assert!(own.iter().all(|own| *own < 1 << depth));
        }
    }
}

/// What follows a stream comes to no more pictures than there are first slices, and goes on from anywhere.
fn follow(data: &[u8]) {
    let mut heads = Heads::new();
    let (mut begun, mut ended) = (0, 0);
    for unit in units(data) {
        let few = unit.get(..Heads::WANTED).unwrap_or(unit);
        begun += usize::from(heads.unit(few).unwrap() == Unit::Begins);
        ended += usize::from(heads.ended().is_some());
    }
    heads.end();
    ended += usize::from(heads.ended().is_some());
    assert_eq!(begun, ended);
    assert!(heads.again().unwrap().held() <= heads.held());
}

/// What is told of a picture for others to decode lies in its sample, and is made of samples before it.
fn told(run: &mut Run, at: usize, sample: &[u8]) {
    let Ok(Some(own)) = run.coded(at, sample) else { return };
    let (wide, high) = own.sequence.size;
    let side = |long: u32| long.div_ceil(1 << own.sequence.blocks.1);
    let tiles = own.tiles.each_ref().map(|own| own.iter().sum::<u32>());
    assert_eq!(tiles, [side(wide), side(high)]);
    assert!(own.held.iter().all(|own| own.sample.is_none_or(|own| own < at)));
    assert!(own.is_whole <= !own.slices.is_empty());
    for slice in &own.slices {
        assert!(slice.at.end <= sample.len() && slice.skip <= slice.at.len());
        assert!(slice.guards < slice.skip && slice.first < tiles[0] * tiles[1]);
        for (list, count) in slice.lists.iter().zip(slice.header.counts) {
            assert_eq!(list.len(), usize::from(count));
            assert!(list.iter().all(|own| own.sample.is_none_or(|own| own < at)));
        }
    }
}

/// Pieces, each with its length in two bytes before it.
fn pieces(mut data: &[u8]) -> Vec<&[u8]> {
    let mut all = Vec::new();
    while let Some((head, rest)) = data.split_first_chunk::<2>() {
        let long = usize::from(u16::from_be_bytes(*head)).min(rest.len());
        let (own, rest) = rest.split_at(long);
        all.push(own);
        data = rest;
    }
    all
}

/// The most samples of a film that are looked at.
const MOST: usize = 10;

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 2048, max_pixels: 1 << 17, max_work: 1 << 25 };
    let threads = NonZeroUsize::new(if data.len() % 4 == 0 { 3 } else { 1 }).unwrap();
    let mut run = Run::new(limits);
    let mut other = Run::new(limits).on_threads(threads);
    other.read_ahead(data.len() % 3);
    let mut samples: Vec<&[u8]> = match data.split_first() {
        Some((0xFF, rest)) => {
            let mut all = pieces(rest);
            if !all.is_empty() {
                let head = all.remove(0);
                assert!(run.setup(head) == other.setup(head));
            }
            all
        }
        _ => {
            follow(data);
            cut(data).collect()
        }
    };
    samples.truncate(MOST);
    for sample in &samples {
        let said = run.push(sample);
        assert!(run.spent() <= limits.max_work);
        assert!(said == other.push(sample));
    }
    let go = AtomicBool::new(false);
    let mut pictures = Vec::new();
    for at in 0..samples.len() {
        let own = run.picture(at, |at| samples[at], &go);
        assert!(run.spent() <= limits.max_work && run.held() <= limits.max_pixels);
        if let Ok(Some(own)) = &own {
            check(own);
        }
        told(&mut run, at, samples[at]);
        assert!(run.spent() <= limits.max_work);
        pictures.push(own);
    }
    // The last first, and those near it kept. (Where there was no limit in the way, all are the same, damaged or not.)
    for at in (0..samples.len()).rev() {
        let near = |own: usize| 100 - own.abs_diff(at) as u64;
        let get = |at: usize| samples.get(at).copied().unwrap_or_default();
        // (Every other one where it was decoded.)
        let own = if at % 2 == 0 {
            other.picture_by(at, get, &go, near)
        } else {
            let still = other.still(at, get, &go, near, |_| {});
            still.and_then(|own| own.map(|own| own.picture()).transpose())
        };
        assert!(other.spent() <= limits.max_work && other.held() <= limits.max_pixels);
        if at % 4 == 3 {
            other.let_go_by(limits.max_pixels / 2, near);
            assert!(other.held() <= limits.max_pixels / 2);
        }
        if let (Ok(own), Ok(first)) = (&own, &pictures[at]) {
            assert!(own == first, "another picture in another order");
        }
    }
});
