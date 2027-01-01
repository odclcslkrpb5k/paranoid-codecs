//! Films of arbitrary pixels: what is written is read, and if there are few colours it is the same. The first four bytes say how large it is, how many colours and how.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_gif::{Dispose, Frames, Limits};
use paranoid_togif::{Picture, Ways, Writer};

fuzz_target!(|data: &[u8]| {
    let Some((&[width, height, mask, pick], input)) = data.split_first_chunk::<4>() else { return };
    let (width, height) = (usize::from(width % 64) + 1, usize::from(height % 64) + 1);
    let ways = Ways { colours: u16::from(pick) * 2, is_dithered: pick & 1 == 1 };
    let (wide, high) = (u32::try_from(width).unwrap(), u32::try_from(height).unwrap());
    let mut writer = Writer::new(wide, high, Some(1), ways).unwrap();
    let (mut file, mut wanted) = (Vec::new(), Vec::<Vec<[u8; 4]>>::new());
    for own in input.chunks_exact(width * height).take(20) {
        // (A byte is a colour, and the highest two bits say whether it is clear.)
        let pixels: Vec<[u8; 4]> = own
            .iter()
            .map(|own| own & mask)
            .map(|own| if own >= 0xC0 { [0; 4] } else { [own, own.wrapping_mul(7), 9, 255] })
            .collect();
        let samples = pixels.as_flattened();
        let picture = Picture { width: wide, height: high, channels: 4, samples };
        writer.picture(&picture, 1, &mut file).unwrap();
        if wanted.last() != Some(&pixels) {
            wanted.push(pixels);
        }
    }
    if wanted.is_empty() {
        return;
    }
    writer.finish(&mut file).unwrap();
    let mut frames = Frames::new(&file, Limits::default()).unwrap();
    let mut seen = vec![[0u8; 4]; width * height];
    for wanted in wanted {
        let frame = frames.next_frame().unwrap().unwrap();
        assert!(frame.complete());
        let (left, top) = (usize::from(frame.rect.left), usize::from(frame.rect.top));
        let place = |at: usize| {
            let wide = usize::from(frame.rect.width);
            (at / wide + top) * width + at % wide + left
        };
        for (at, own) in frame.indices.iter().enumerate() {
            if Some(*own) != frame.transparent {
                let [r, g, b] = frame.palette[usize::from(*own)];
                seen[place(at)] = [r, g, b, 255];
            }
        }
        if ways.colours > 200 {
            assert!(seen == wanted);
        } else {
            assert!(seen.iter().zip(&wanted).all(|(one, two)| one[3] == two[3]));
        }
        if frame.dispose == Dispose::Background {
            (0..frame.indices.len()).for_each(|at| seen[place(at)] = [0; 4]);
        }
    }
    assert!(frames.next_frame().unwrap().is_none());
});
