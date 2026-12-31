//! Films of the first codecs on arbitrary bytes, under small limits: the first two bytes say which codec and what sides, and after them are samples, each with its
//! length. Pictures forwards, and in another order, which changes none. Never a panic.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_oldvideo::{Codec, Limits, Run, Setup, repaint};
use std::sync::atomic::AtomicBool;

/// Samples, each with its length in two bytes before it.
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
const MOST: usize = 6;
/// All codecs with all numbers of bits that they have.
const FORMS: [(Codec, u8); 17] = [
    (Codec::Cinepak, 24),
    (Codec::Cinepak, 8),
    (Codec::Video1, 8),
    (Codec::Video1, 16),
    (Codec::Rle, 4),
    (Codec::Rle, 8),
    (Codec::Animation, 1),
    (Codec::Animation, 2),
    (Codec::Animation, 4),
    (Codec::Animation, 8),
    (Codec::Animation, 16),
    (Codec::Animation, 24),
    (Codec::Animation, 32),
    (Codec::Video, 16),
    (Codec::Graphics, 8),
    (Codec::Screen, 24),
    (Codec::Screen2, 24),
];

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 256, max_pixels: 1 << 13, max_work: 1 << 21 };
    // (Descriptions may be anything too.)
    for setup in
        [Setup::of_windows(data), Setup::of_quicktime(data, 0), Setup::of_quicktime(data, 1)]
    {
        if let Some(Ok(mut run)) = setup.map(|own| Run::new(limits, &own)) {
            let _said = run.push(data);
        }
    }
    let Some((&[which, sides], data)) = data.split_first_chunk() else { return };
    let (codec, bits) = FORMS[usize::from(which) % FORMS.len()];
    let (width, height) = (u32::from(sides >> 4) * 4 + 1, u32::from(sides & 15) * 3 + 2);
    let mut palette = [[7; 3]; 256];
    repaint(&mut palette, data);
    let palette = (bits <= 8).then_some(palette);
    let mut samples = pieces(data);
    samples.truncate(MOST);
    let mut setup = Setup { codec, width, height, bits, palette };
    if matches!(codec, Codec::Screen | Codec::Screen2) {
        // (Each sample says how large it is, and those of another size are not read.)
        let own = samples.first().and_then(|own| Setup::of_screen(own, codec == Codec::Screen2));
        setup = own.unwrap_or(setup);
    }
    let (width, height) = (setup.width, setup.height);

    let (Ok(mut run), Ok(mut other)) = (Run::new(limits, &setup), Run::new(limits, &setup)) else {
        return;
    };

    for (sample, number) in samples.iter().zip(0u8..) {
        // (Films may call any sample a key picture.)
        let is_key = (which & 0x80 > 0).then_some(sides >> number & 1 > 0);
        let said = run.push_told(sample, is_key);
        assert!(run.spent() <= limits.max_work);
        assert!(said == other.push_told(sample, is_key));
    }
    let go = AtomicBool::new(false);
    let mut pictures = Vec::new();
    for at in 0..samples.len() {
        let own = run.picture(at, |at| samples[at], &go);
        assert!(run.spent() <= limits.max_work && run.held() <= limits.max_pixels);
        if let Ok(Some(own)) = &own {
            assert_eq!(own.pixels.len(), width as usize * height as usize * 4);
            // (What is wrong within a square of Flash Screen Video shows only when it is unpacked.)
            let is_screen = matches!(codec, Codec::Screen | Codec::Screen2);
            assert!(own.complete == run.said(at).sound || is_screen && !own.complete);
        }
        pictures.push(own);
    }
    // The last first, and those near it kept. (Where there was no limit in the way, all are the same, damaged or not.)
    for at in (0..samples.len()).rev() {
        let near = |own: usize| 100 - own.abs_diff(at) as u64;
        let own = other.picture_by(at, |at| samples[at], &go, near);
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
