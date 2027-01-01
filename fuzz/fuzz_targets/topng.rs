//! Pictures of arbitrary samples: what is written has all of them. The first four bytes say how large it is, its samples and the effort.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_png::Limits;
use paranoid_topng::{Effort, Facts, Picture, Samples, encode};

fuzz_target!(|data: &[u8]| {
    let Some((&[width, pick, mask, _], input)) = data.split_first_chunk::<4>() else { return };
    let (width, channels) = (usize::from(width) + 1, usize::from(pick % 4) + 1);
    let effort = [Effort::Fast, Effort::Normal, Effort::Small][usize::from(pick / 4 % 3)];
    let height = input.len() / (width * channels);
    if height == 0 {
        return;
    }
    // (With a mask there are fewer colours.)
    let own: Vec<u8> = input[..width * channels * height].iter().map(|own| own & mask).collect();
    let wide: Vec<u16> = own.iter().map(|own| u16::from(*own) * 257).collect();
    let samples = if pick & 64 == 0 { Samples::Eight(&own) } else { Samples::Sixteen(&wide) };
    let picture = Picture {
        width: u32::try_from(width).unwrap(),
        height: u32::try_from(height).unwrap(),
        channels: u8::try_from(channels).unwrap(),
        samples,
    };
    let file = encode(&picture, &Facts::default(), effort).unwrap();
    let back = paranoid_png::decode(&file, Limits::default()).unwrap();
    assert!(back.complete);
    let count = back.raster.channels().count();
    let full = |own: &[u8]| match *own {
        [grey] => [grey, grey, grey, 255],
        [grey, clear] => [grey, grey, grey, clear],
        [r, g, b] => [r, g, b, 255],
        [r, g, b, clear] => [r, g, b, clear],
        _ => panic!("no pixel"),
    };
    let given = own.chunks(channels).map(full);
    assert!(given.eq(back.raster.samples().chunks(count).map(full)));
});
