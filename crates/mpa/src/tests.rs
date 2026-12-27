//! Streams of layer III made by lot, with every tool, compared with what `FFmpeg` makes of them; and streams that are cut, damaged and
//! begun anywhere.

use crate::made::{Form, Maker, forms, theirs};
use crate::{Decoder, Frame};

/// A frame's place, its sound, and whether it is damaged.
type Own = (u64, Vec<f32>, bool);

/// All frames of a stream that is given in pieces of so many bytes.
fn read(stream: &[u8], piece: usize) -> Vec<Own> {
    let one = |own: Frame<'_>| (own.at, own.samples.to_vec(), own.is_damaged);
    let mut decoder = Decoder::new();
    let mut all = Vec::new();
    for own in stream.chunks(piece) {
        decoder.push(own).unwrap();
        while let Some(own) = decoder.frame() {
            all.push(one(own));
        }
    }
    decoder.finish();
    while let Some(own) = decoder.frame() {
        all.push(one(own));
    }
    all
}

fn loudest(all: impl Iterator<Item = f32>) -> f32 {
    all.map(f32::abs).fold(0.0, f32::max)
}

/// How far two may be apart, next to the loudest sample of the stream: both have 24 bits, and `FFmpeg` rounds the loudest lines to
/// whole numbers. (Seen: 5.4e-6.)
const FAR: f32 = 1e-5;
/// Streams of each form: enough for each tool with each rate.
const SEEDS: u64 = 6;
/// Frames of each: enough for waves that begin some frames before.
const FRAMES: usize = 12;

fn compare(form: Form, seed: u64) {
    let own = Maker::new(form, seed).frames(FRAMES).concat();
    let all = read(&own, own.len());
    assert_eq!(all.len(), FRAMES, "{form:?} {seed}");
    let theirs = theirs(&format!("{}-{}-{}-{seed}", form.version, form.rate, form.mode), &own);
    assert_eq!(all.iter().map(|own| own.1.len()).sum::<usize>(), theirs.len(), "{form:?} {seed}");
    let loud = loudest(theirs.iter().copied());
    for (at, (ours, theirs)) in all.iter().zip(theirs.chunks(all[0].1.len())).enumerate() {
        let far = loudest(ours.1.iter().zip(theirs).map(|(a, b)| a - b)) / loud;
        assert!(!ours.2 && far <= FAR, "{form:?} seed {seed} frame {at}: {far} of {loud}");
    }
}

fn compare_all(version: usize) {
    for form in forms().filter(|own| own.version == version) {
        (0..SEEDS).for_each(|seed| compare(form, seed));
    }
}

#[test]
fn any_mp3_of_mpeg_1_is_as_ffmpeg_has_it() {
    compare_all(3);
}

#[test]
fn any_mp3_of_mpeg_2_is_as_ffmpeg_has_it() {
    compare_all(2);
}

/// What is called MPEG-2.5.
#[test]
fn any_mp3_of_the_lowest_rates_is_as_ffmpeg_has_it() {
    compare_all(0);
}

/// MPEG-1 at 44.1 kHz, with two channels that can be stored as one, and sums.
const JOINT: Form = Form { version: 3, rate: 0, mode: 1, has_sum: true };

#[test]
fn pieces_of_mp3_make_no_difference() {
    for (form, seed) in forms().zip(100..) {
        let own = Maker::new(form, seed).frames(5);
        let whole = own.concat();
        let all = read(&whole, whole.len());
        let mut at = 0;
        for (frame, own) in all.iter().zip(&own) {
            assert_eq!(frame.0, at, "{form:?}");
            at += u64::try_from(own.len()).unwrap();
        }
        for piece in [1, 7, 1000] {
            assert!(read(&whole, piece) == all, "{form:?} {piece}");
        }
    }
}

/// Begun in the midst, a stream is silent until all of a frame's bytes are there, says so, and is what it was from the second after that on.
#[test]
fn mp3_can_begin_anywhere() {
    let mut damaged = 0;
    for seed in 0..40 {
        let own = Maker::new(JOINT, seed).frames(20);
        let all = read(&own.concat(), 700);
        let late = read(&own[6..].concat(), 700);
        assert_eq!(late.len(), 14);
        let first = late.iter().position(|own| !own.2).unwrap();
        damaged += first;
        // (After damage the filter still has some of the sound before it: here there was none.)
        assert!(late[..first].iter().all(|own| own.1.iter().all(|own| *own == 0.0)));
        assert!(late[first..].iter().all(|own| !own.2));
        for (late, whole) in late[first..].iter().zip(&all[6 + first..]).skip(Decoder::LEAD) {
            assert!(late.1 == whole.1, "{seed}");
        }
    }
    assert!(damaged > 10, "{damaged}");
}

/// Of a frame whose sum is wrong nothing is heard, neither in it nor in the one after it; and the others have their sound.
#[test]
fn a_wrong_sum_of_mp3_is_silent() {
    let mut own = Maker::new(JOINT, 3).frames(8);
    let mut worse = own.clone();
    let all = read(&own.concat(), 500);
    // (A bit that means nothing, but which the sum is of: after the header, the sum, and 9 bits.)
    own[4][7] ^= 0x40;
    let hurt = read(&own.concat(), 500);
    let told: Vec<_> = hurt.iter().map(|own| own.2).collect();
    assert_eq!(told, [false, false, false, false, true, false, false, false]);
    assert!(hurt[..4].iter().zip(&all).all(|(a, b)| a.1 == b.1));
    // (More lines than there are, so that nothing is read of the frame but the bytes for the next one.)
    worse[4][10..12].fill(0xFF);
    assert_eq!(hurt[5], read(&worse.concat(), 500)[5]);
    // (The filter has some 500 samples of the frame before.)
    assert!(hurt[4].1[2 * 512..].iter().all(|own| *own == 0.0));
    assert_eq!(hurt[4 + Decoder::LEAD].1, all[4 + Decoder::LEAD].1);
}

/// Bytes that no encoder made are read to their end, and what comes of them is a number.
#[test]
fn damaged_mp3_ends() {
    let mut lot = crate::made::Lot(9);
    for (form, seed) in forms().zip(200..) {
        let mut own = Maker::new(form, seed).frames(6).concat();
        for _ in 0..20 {
            let at = lot.below(own.len());
            own[at] ^= 1 << lot.below(8);
        }
        let all = read(&own, 999);
        assert!(all.iter().flat_map(|own| &own.1).all(|own| own.is_finite()), "{form:?}");
    }
}

/// (By hand: the first inputs of the fuzz target.)
#[test]
#[ignore = "writes fuzz/seeds/mpa"]
fn write_seeds() {
    for (form, seed) in forms().step_by(2).zip(1..) {
        let own = Maker::new(form, seed).frames(3).concat();
        let to = format!("{}/../../fuzz/seeds/mpa", env!("CARGO_MANIFEST_DIR"));
        let Form { version, rate, mode, .. } = form;
        std::fs::write(format!("{to}/3-{version}-{rate}-{mode}"), own).unwrap();
    }
}
