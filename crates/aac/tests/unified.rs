//! Streams of USAC (xHE-AAC) against what the reference decoder makes of them, and streams that are damaged or begun anywhere.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: small streams that are known, where a failure is a test failure"
)]

use paranoid_aac::Decoder;

/// How far a sample may be from the reference's, which is rounded to 16 bits: that rounding and a little more. Seen: 0.52 of a step.
const FAR: f32 = 0.75;
/// The same for streams whose two channels are made of one: they are quiet, and the reference makes their low sounds of whole numbers,
/// which is as much again. Seen: 1.09.
const FAR_OF_SIDES: f32 = 1.25;
/// How loud a stream is at least, in those steps, for it to show anything; and one of those.
const LOUD: f32 = 3000.0;
const LOUD_OF_SIDES: f32 = 1500.0;
/// What a sample of 1 is there.
const FULL: f32 = 32_768.0;

/// A stream: what it says of itself, and its frames. Before each of these is its size, of one byte and of two.
struct Told<'a> {
    setup: &'a [u8],
    frames: Vec<&'a [u8]>,
}

fn told(all: &[u8]) -> Told<'_> {
    let (size, rest) = all.split_first().unwrap();
    let (setup, mut rest) = rest.split_at(usize::from(*size));
    let mut frames = Vec::new();
    while let Some((size, more)) = rest.split_first_chunk::<2>() {
        let (own, more) = more.split_at(usize::from(u16::from_le_bytes(*size)));
        frames.push(own);
        rest = more;
    }
    Told { setup, frames }
}

/// Every stream there is, with its sound.
const ALL: [(&str, &[u8], &[u8]); 16] = [
    ("768", include_bytes!("speech-768.bin"), include_bytes!("speech-768-sound.bin")),
    ("1024", include_bytes!("speech-1024.bin"), include_bytes!("speech-1024-sound.bin")),
    ("two", include_bytes!("speech-two.bin"), include_bytes!("speech-two-sound.bin")),
    ("across", include_bytes!("across.bin"), include_bytes!("across-sound.bin")),
    // High sounds by lot: levels foretold; low ones stretched, for bands that change; the same of two channels; of a
    // quarter of the rate; and foretold and stretched.
    ("told", include_bytes!("high-told.bin"), include_bytes!("high-told-sound.bin")),
    ("far", include_bytes!("high-far.bin"), include_bytes!("high-far-sound.bin")),
    ("high two", include_bytes!("high-two.bin"), include_bytes!("high-two-sound.bin")),
    ("deep", include_bytes!("high-deep.bin"), include_bytes!("high-deep-sound.bin")),
    ("both", include_bytes!("high-both.bin"), include_bytes!("high-both-sound.bin")),
    // Two channels made of one, or of one and what it lacks, by lot: noise that follows the sound; sides as loud as told;
    // the second channel for low bands; no noise where something is sudden; that at a quarter of the rate; and before
    // the high sounds are made.
    ("sides one", include_bytes!("sides-one.bin"), include_bytes!("sides-one-sound.bin")),
    ("sides told", include_bytes!("sides-told.bin"), include_bytes!("sides-told-sound.bin")),
    ("sides low", include_bytes!("sides-low.bin"), include_bytes!("sides-low-sound.bin")),
    ("sides sudden", include_bytes!("sides-sudden.bin"), include_bytes!("sides-sudden-sound.bin")),
    ("sides deep", include_bytes!("sides-deep.bin"), include_bytes!("sides-deep-sound.bin")),
    ("sides before", include_bytes!("sides-before.bin"), include_bytes!("sides-before-sound.bin")),
    ("sides rich", include_bytes!("sides-rich.bin"), include_bytes!("sides-rich-sound.bin")),
];

/// The sound of some frames.
fn play(decoder: &mut Decoder, frames: &[&[u8]]) -> Vec<f32> {
    let mut all = Vec::new();
    for own in frames {
        let own = decoder.frame(own);
        assert!(!own.is_damaged);
        all.extend_from_slice(own.samples);
    }
    all
}

#[test]
fn sound_is_that_of_the_reference() {
    for (name, stream, sound) in ALL {
        let own = told(stream);
        let ours = play(&mut Decoder::new(own.setup).unwrap(), &own.frames);
        let theirs = sound.as_chunks::<2>().0;
        assert_eq!(ours.len(), theirs.len(), "{name}");
        let mut far = 0.0f32;
        let mut loud = 0.0f32;
        for (ours, theirs) in ours.iter().zip(theirs) {
            let theirs = f32::from(i16::from_le_bytes(*theirs));
            far = far.max((ours * FULL - theirs).abs());
            loud = loud.max(theirs.abs());
        }
        let is_sides = name.starts_with("sides");
        let (most, least) = if is_sides { (FAR_OF_SIDES, LOUD_OF_SIDES) } else { (FAR, LOUD) };
        assert!(loud > least, "{name}: only {loud}");
        assert!(far < most, "{name}: {far}");
    }
}

#[test]
fn a_decoder_that_was_reset_is_as_new() {
    for (name, stream, _) in ALL {
        let own = told(stream);
        let mut decoder = Decoder::new(own.setup).unwrap();
        let first = play(&mut decoder, &own.frames);
        decoder.reset();
        assert!(play(&mut decoder, &own.frames) == first, "{name}");
    }
}

/// Whether a frame can be read without those before it.
fn is_alone(frame: &[u8]) -> bool {
    frame[0] & 0x80 != 0
}

#[test]
fn it_goes_on_where_a_frame_stands_alone() {
    for (name, stream, _) in ALL {
        let own = told(stream);
        let mut decoder = Decoder::new(own.setup).unwrap();
        play(&mut decoder, &own.frames[..2]);
        // Part of the third is not there.
        let cut = &own.frames[2][..own.frames[2].len() / 2];
        assert!(decoder.frame(cut).is_damaged, "{name}");
        let next = (3..own.frames.len()).find(|at| is_alone(own.frames[*at]));
        for (at, frame) in own.frames.iter().enumerate().skip(3) {
            let is_lost = next.is_none_or(|next| at < next);
            let frame = decoder.frame(frame);
            assert_eq!(frame.is_damaged, is_lost, "{name} {at}");
            // (Echoes of two sides become less by and by: they are 100 dB down.)
            let most = if name.starts_with("sides") { 1e-5 } else { 1e-9 };
            assert!(!is_lost || at < 5 || frame.samples.iter().all(|own| own.abs() < most));
        }
    }
}

/// Bits of bytes, the highest first.
fn bits(all: &[u8]) -> impl Iterator<Item = bool> {
    all.iter().flat_map(|own| (0..8).rev().map(move |at| own >> at & 1 == 1))
}

fn bytes(all: &[bool]) -> Vec<u8> {
    all.chunks(8)
        .map(|own| (0..8).fold(0, |all, at| all << 1 | u8::from(own.get(at) == Some(&true))))
        .collect()
}

/// A number in so many bits.
fn number(own: usize, size: usize) -> impl Iterator<Item = bool> {
    (0..size).rev().map(move |at| own >> at & 1 == 1)
}

/// A frame that brings others with it (`AudioPreRoll`), as the first part of these streams' frames is for.
fn with(before: &[&[u8]], frame: &[u8]) -> Vec<u8> {
    // No setup, and how many there are: under 3.
    let mut part: Vec<bool> = number(0, 6).chain(number(before.len(), 2)).collect();
    for own in before {
        part.extend(number(own.len(), 16).chain(bits(own)));
    }
    let part = bytes(&part);
    let mut all = vec![true, true, false];
    if part.len() < 255 {
        all.extend(number(part.len(), 8));
    } else {
        all.extend(number(255, 8).chain(number(part.len() - 253, 16)));
    }
    // (The first two bits were that it stands alone, and brings nothing.)
    all.extend(bits(&part).chain(bits(frame).skip(2)));
    bytes(&all)
}

#[test]
fn a_frame_can_bring_those_before_it() {
    let mut count = 0u32;
    for (name, stream, _) in ALL {
        let own = told(stream);
        let alone: Vec<usize> =
            (0..own.frames.len()).filter(|at| is_alone(own.frames[*at])).collect();
        for two in alone.windows(2).filter(|own| own[1] - own[0] < 3) {
            let before = &own.frames[two[0]..two[1]];
            let frame = own.frames[two[1]];
            let mut plain = Decoder::new(own.setup).unwrap();
            play(&mut plain, before);
            let plain = play(&mut plain, &[frame]);
            let with = with(before, frame);
            let mut other = Decoder::new(own.setup).unwrap();
            assert!(play(&mut other, &[&with]) == plain, "{name} {two:?}");
            // To one that has read those before it, they are nothing new.
            let mut other = Decoder::new(own.setup).unwrap();
            play(&mut other, before);
            assert!(play(&mut other, &[&with]) == plain, "{name} {two:?}");
            count += 1;
        }
    }
    assert!(count > 2, "{count}");
}

#[test]
fn what_no_sound_can_be_is_damage() {
    // (Found by fuzzing: a filter that makes ever more of what it has.)
    let all = include_bytes!("loud.bin");
    let own = told(all);
    let mut decoder = Decoder::new(own.setup).unwrap();
    let last = own.frames.len() - 1;
    for (at, frame) in own.frames.iter().enumerate() {
        let frame = decoder.frame(frame);
        assert_eq!(frame.is_damaged, at == last, "{at}");
        assert!(frame.samples.iter().all(|own| own.is_finite()), "{at}");
        assert!(at != last || frame.samples.iter().all(|own| own.to_bits() == 0));
    }
}

/// Whether a frame can be begun with: it says so, and then it can.
#[test]
fn sound_can_begin_where_it_is_said() {
    let mut later = 0u32;
    for (name, stream, _) in ALL {
        let own = told(stream);
        let mut whole = Decoder::new(own.setup).unwrap();
        for (at, frame) in own.frames.iter().enumerate() {
            whole.frame(frame);
            let mut decoder = Decoder::new(own.setup).unwrap();
            let begins = decoder.begins(frame);
            assert_eq!(begins, is_alone(frame), "{name} {at}");
            assert_eq!(decoder.frame(frame).is_damaged, !begins, "{name} {at}");
            later += u32::from(begins && at > 0);
        }
        assert!(!whole.begins(&[]));
    }
    assert!(later > 5, "{later}");
    // Other AAC can be begun with anywhere.
    assert!(Decoder::new(&[0x12, 0x10]).unwrap().begins(&[0]));
}
