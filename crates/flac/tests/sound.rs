//! Sound that `FFmpeg` writes with every tool it has: what comes out is what went in, to the last bit.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made sound, where a failure is a test failure"
)]

mod made;

use made::{Heard, file, frames, sound};
use paranoid_flac::{Decoder, Place};

/// All of a file, each frame of which has to be right; and how long each is.
fn read(file: &[u8], channels: usize, depth: u32) -> (Vec<i32>, Vec<usize>) {
    let mut decoder = Decoder::new(file).unwrap();
    let info = *decoder.info().unwrap();
    assert_eq!((info.channels, info.depth, info.rate), (channels, depth, 48_000));
    let (mut all, mut longs) = (Vec::new(), Vec::new());
    let mut at = frames(file);
    while at < file.len() {
        let own = decoder.frame(&file[at..]).unwrap();
        assert!(!own.is_damaged && own.bytes > 0, "at {at} of {}", file.len());
        assert_eq!((own.places.len(), own.depth, own.rate), (channels, depth, 48_000));
        assert_eq!(own.first, Some(u64::try_from(all.len() / channels).unwrap()));
        all.extend_from_slice(own.samples);
        longs.push(own.samples.len() / channels);
        at += own.bytes;
    }
    assert_eq!(info.samples, Some(u64::try_from(all.len() / channels).unwrap()));
    (all, longs)
}

fn same(heard: Heard, channels: usize, depth: u32, more: &str) {
    let own = sound(heard, channels, depth, 10_000);
    let file = file(&own, channels, depth, more);
    let (all, _) = read(&file, channels, depth);
    // (Not all at once: that would be long to read.)
    let wrong = all.iter().zip(&own).position(|(own, wanted)| own != wanted);
    assert_eq!((wrong, all.len()), (None, own.len()), "{heard:?} {channels} {depth} {more}");
}

const ALL: [Heard; 4] = [Heard::Notes, Heard::Rough, Heard::Noise, Heard::Nothing];

#[test]
fn all_depths_and_channels() {
    for depth in [16, 24, 32] {
        for channels in 1..=8 {
            same(Heard::Notes, channels, depth, "");
        }
        for heard in ALL {
            same(heard, 2, depth, "");
        }
    }
}

#[test]
fn all_ways_to_store_two_channels() {
    for way in ["indep", "left_side", "right_side", "mid_side"] {
        for depth in [16, 24, 32] {
            for heard in ALL {
                same(heard, 2, depth, &format!("-ch_mode {way}"));
            }
        }
    }
}

#[test]
fn all_predictions() {
    for depth in [16, 24, 32] {
        for order in [1, 2, 4, 5, 8, 9, 12, 13, 16, 17, 31, 32] {
            for precision in [1, 7, 15] {
                let more = format!(
                    "-lpc_type levinson -min_prediction_order {order} -max_prediction_order {order} -lpc_coeff_precision {precision}"
                );
                same(Heard::Notes, 1, depth, &more);
            }
        }
        for order in 0..=4 {
            let more = format!(
                "-lpc_type fixed -min_prediction_order {order} -max_prediction_order {order}"
            );
            same(Heard::Notes, 2, depth, &more);
        }
        same(Heard::Notes, 2, depth, "-lpc_type none");
    }
}

#[test]
fn all_sizes_and_parts() {
    for size in [16, 192, 255, 576, 1000, 4096, 4608, 16_384, 65_535] {
        same(Heard::Notes, 2, 16, &format!("-frame_size {size}"));
    }
    for parts in [0, 3, 8] {
        let more = format!("-min_partition_order {parts} -max_partition_order {parts}");
        same(Heard::Notes, 2, 24, &more);
    }
    same(Heard::Rough, 2, 16, "-compression_level 12 -exact_rice_parameters 1");
}

#[test]
fn a_frame_needs_no_other() {
    let own = sound(Heard::Notes, 2, 16, 20_000);
    let file = file(&own, 2, 16, "");
    let begin = frames(&file);
    let mut decoder = Decoder::new(&file).unwrap();
    let (mut at, mut all) = (begin, Vec::new());
    while at < file.len() {
        let long = decoder.frame(&file[at..]).unwrap().bytes;
        all.push(at..at + long);
        at += long;
    }
    // Backwards, by another that is told nothing: the frames say all but where they are.
    let mut other = Decoder::plain();
    assert!(other.info().is_none());
    for own in all.into_iter().rev() {
        let one = other.frame(&file[own.clone()]).unwrap();
        assert!(
            !one.is_damaged && one.first.is_none() && one.places == [Place::Left, Place::Right]
        );
        let samples = one.samples.to_vec();
        assert_eq!(decoder.frame(&file[own]).unwrap().samples, samples);
    }
}

#[test]
fn what_is_damaged_is_silent() {
    let own = sound(Heard::Notes, 2, 16, 8192);
    let file = file(&own, 2, 16, "-frame_size 4096");
    let mut decoder = Decoder::new(&file).unwrap();
    let begin = frames(&file);
    let frame = {
        let long = decoder.frame(&file[begin..]).unwrap().bytes;
        &file[begin..begin + long]
    };
    // Every bit of the first bytes, and one of each later byte; and every kind of end.
    let bits = (0..20 * 8).chain((20 * 8..frame.len() * 8).step_by(13));
    let mut changed = frame.to_vec();
    for bit in bits {
        changed[bit / 8] ^= 1 << (bit % 8);
        let own = decoder.frame(&changed).unwrap();
        assert!(own.is_damaged && own.bytes == 0 && own.first.is_none(), "bit {bit}");
        assert!(own.samples.iter().all(|own| *own == 0));
        // (It is as long as it says, where that can be read, or as the one before it: here that may have been one that was changed.)
        assert!(own.samples.len() > 1);
        changed[bit / 8] ^= 1 << (bit % 8);
        assert!(!decoder.frame(&changed).unwrap().is_damaged);
    }
    for end in (0..frame.len()).step_by(7) {
        let own = decoder.frame(&frame[..end]).unwrap();
        assert!(own.is_damaged && own.samples.len() == 8192, "end {end}");
    }
    let none = Decoder::plain().frame(&[]).unwrap().samples.len();
    assert_eq!(none, 0);
}

#[test]
fn what_a_file_says_of_itself() {
    let own = sound(Heard::Nothing, 1, 16, 5000);
    let file = file(&own, 1, 16, "-frame_size 1152");
    let whole = *Decoder::new(&file).unwrap().info().unwrap();
    assert_eq!((whole.sizes, whole.samples), ((1152, 1152), Some(5000)));
    // As MP4 has it, and alone; and after a block that should not be there.
    let block = &file[4..42];
    let of = |own: &[u8]| Decoder::new(own).ok().and_then(|own| own.info().copied());
    assert_eq!(of(&[&[0; 4], block].concat()), Some(whole));
    assert_eq!(of(&block[4..]), Some(whole));
    assert_eq!(of(&[b"fLaC", &[4, 0, 0, 3, 1, 2, 3][..], block].concat()), Some(whole));
    for bad in [&file[..41], &[][..], b"fLaC", b"RIFF", &[b"fLaC", &[4, 0, 0, 200][..]].concat()] {
        assert!(of(bad).is_none());
    }
}
