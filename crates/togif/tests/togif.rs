//! What is written is read again, by our own reader and by `FFmpeg`.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic,
    reason = "tests panic"
)]

use paranoid_gif::{Dispose, Frames, Limits};
use paranoid_togif::{Error, Picture, Ways, Writer, encode};
use std::process::Command;

/// Numbers by lot (xorshift64).
struct Lot(u64);

impl Lot {
    fn next(&mut self, below: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        u32::try_from((self.0 >> 9) % u64::from(below.max(1))).unwrap()
    }

    fn byte(&mut self) -> u8 {
        u8::try_from(self.next(256)).unwrap()
    }
}

fn long(own: u32) -> usize {
    usize::try_from(own).unwrap()
}

/// What is seen of a file, by our own reader: each picture with how long it is shown. All have to be whole.
fn read(file: &[u8]) -> Vec<(Vec<[u8; 4]>, u16)> {
    let mut frames = Frames::new(file, Limits::default()).unwrap();
    let info = frames.info().clone();
    let wide = usize::from(info.width);
    let mut seen = vec![[0u8; 4]; wide * usize::from(info.height)];
    let mut all = Vec::new();
    while let Some(frame) = frames.next_frame().unwrap() {
        assert!(frame.complete());
        let rect = frame.rect;
        let place = |at: usize| {
            let (x, y) = (at % usize::from(rect.width), at / usize::from(rect.width));
            (y + usize::from(rect.top)) * wide + x + usize::from(rect.left)
        };
        for (at, number) in frame.indices.iter().enumerate() {
            if Some(*number) != frame.transparent {
                let [r, g, b] = frame.palette[usize::from(*number)];
                seen[place(at)] = [r, g, b, 255];
            }
        }
        all.push((seen.clone(), frame.delay));
        match frame.dispose {
            Dispose::Background => {
                (0..frame.indices.len()).for_each(|at| seen[place(at)] = [0; 4]);
            }
            Dispose::Previous => panic!("never written"),
            Dispose::Unspecified | Dispose::Keep | Dispose::Reserved(_) => {}
        }
    }
    all
}

/// The same by `FFmpeg`, which is not to say anything of it.
fn read_by_another(file: &[u8], name: &str) -> Vec<[u8; 4]> {
    let path = format!("{}/{name}-{}.gif", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::write(&path, file).unwrap();
    let own = Command::new("ffmpeg")
        .args(["-v", "warning", "-i", &path, "-fps_mode", "passthrough", "-enc_time_base", "1/100"])
        .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-"])
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(
        own.status.success() && own.stderr.is_empty(),
        "{name}: {}",
        String::from_utf8_lossy(&own.stderr)
    );
    own.stdout.as_chunks::<4>().0.to_vec()
}

/// A pixel that is clear has no colour.
fn seen(own: &[[u8; 4]]) -> Vec<[u8; 4]> {
    own.iter()
        .map(|own| if own[3] < 128 { [0; 4] } else { [own[0], own[1], own[2], 255] })
        .collect()
}

/// Pictures that change here and there, grow and lose pixels, of no more colours than there can be: nothing is lost.
#[test]
fn films_of_few_colours() {
    let mut lot = Lot(5);
    for turn in 0..120u32 {
        let (width, height) = (1 + lot.next(50), 1 + lot.next(40));
        let count = [1, 2, 3, 5, 16, 17, 100, 255][long(turn % 8)];
        // (All different, and some may be clear.)
        let colours: Vec<[u8; 4]> = (0..count)
            .map(|at| {
                let clear = if turn % 3 == 0 && lot.next(4) == 0 { lot.byte() / 2 } else { 255 };
                [u8::try_from(at).unwrap(), lot.byte(), lot.byte(), clear]
            })
            .collect();
        let mut pixels = vec![colours[0]; long(width * height)];
        let mut writer = Writer::new(width, height, Some(0), Ways::default()).unwrap();
        let (mut file, mut wanted) = (Vec::new(), Vec::<(Vec<[u8; 4]>, u16)>::new());
        for number in 0..8u16 {
            // A box of something new; now and then nothing.
            let (left, top) = (lot.next(width), lot.next(height));
            let (right, bottom) =
                (left + lot.next(width - left + 1), top + lot.next(height - top + 1));
            let is_noise = lot.next(2) == 0;
            let one = colours[long(lot.next(count))];
            for (y, x) in (top..bottom).flat_map(|y| (left..right).map(move |x| (y, x))) {
                let own = if is_noise { colours[long(lot.next(count))] } else { one };
                pixels[long(y * width + x)] = own;
            }
            let samples = pixels.as_flattened();
            let picture = Picture { width, height, channels: 4, samples };
            writer.picture(&picture, number + 2, &mut file).unwrap();
            let own = seen(&pixels);
            match wanted.last_mut() {
                Some(last) if last.0 == own => last.1 += number + 2,
                _ => wanted.push((own, number + 2)),
            }
        }
        writer.finish(&mut file).unwrap();
        assert!(read(&file) == wanted, "{turn}");
        let mut frames = Frames::new(&file, Limits::default()).unwrap();
        frames.next_frame().unwrap();
        assert_eq!(frames.loops(), Some(0));
        if turn % 10 == 0 {
            let all: Vec<_> = wanted.iter().flat_map(|own| own.0.iter().copied()).collect();
            let other = seen(&read_by_another(&file, "films"));
            assert!(other == all, "{turn}");
        }
    }
}

/// Codes of each length, tables that are full, and pictures that are all the same.
#[test]
fn many_numbers() {
    let mut lot = Lot(6);
    for count in [1u32, 2, 3, 4, 5, 9, 255, 256] {
        let samples: Vec<u8> = (0..300 * 200)
            .map(|at| {
                u8::try_from(if at % 7 < 3 { at / 900 } else { lot.next(256) } % count).unwrap()
            })
            .collect();
        let picture = Picture { width: 300, height: 200, channels: 1, samples: &samples };
        let file = encode(&picture, Ways::default()).unwrap();
        let wanted: Vec<_> = samples.iter().map(|own| [*own, *own, *own, 255]).collect();
        assert!(read(&file) == [(wanted.clone(), 0)], "{count}");
        assert!(read_by_another(&file, "numbers") == wanted, "{count}");
    }
}

/// A slope of many colours.
fn slope(width: u32, height: u32) -> Vec<u8> {
    let own = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
    own.flat_map(|(x, y)| {
        [x * 255 / width, y * 255 / height, (x + y) * 255 / (width + height)]
            .map(|own| u8::try_from(own).unwrap())
    })
    .collect()
}

/// The square of how far a picture is from another on average, each as the eye has it from afar: every 4 by 4 pixels together.
fn far(one: &[[u8; 4]], two: &[u8], wide: usize) -> f64 {
    let two: Vec<[u8; 3]> = two.as_chunks::<3>().0.to_vec();
    let (mut sum, mut count) = (0.0, 0.0);
    for y in (0..two.len() / wide - 3).step_by(4) {
        for x in (0..wide - 3).step_by(4) {
            for colour in 0..3 {
                let places = (0..16).map(|at| (y + at / 4) * wide + x + at % 4);
                let less: i32 =
                    places.map(|at| i32::from(one[at][colour]) - i32::from(two[at][colour])).sum();
                sum += (f64::from(less) / 16.0).powi(2);
                count += 1.0;
            }
        }
    }
    sum / count
}

/// With dots a slope is nearer to what it was, and as near as `FFmpeg` comes; and each picture has as many colours as are allowed.
#[test]
fn more_colours_than_there_are() {
    let (width, height) = (256, 192);
    let samples = slope(width, height);
    let picture = Picture { width, height, channels: 3, samples: &samples };
    for colours in [16u16, 64, 256] {
        let [plain, dots] = [false, true].map(|is_dithered| {
            let file = encode(&picture, Ways { colours, is_dithered }).unwrap();
            let own = read(&file).remove(0).0;
            let mut all = own.clone();
            all.sort_unstable();
            all.dedup();
            assert!(
                all.len() <= usize::from(colours) && all.len() * 10 >= usize::from(colours) * 9
            );
            far(&own, &samples, 256)
        });
        assert!(dots * 3.0 < plain, "{colours} {dots} {plain}");
        if colours == 256 {
            assert!(dots < 1.5 && plain < 10.0, "{dots} {plain}");
        }
    }
}

/// What is clear keeps its place if colours are chosen, and has none of its own.
#[test]
fn clear_pixels_among_many_colours() {
    let samples: Vec<u8> = slope(100, 100)
        .as_chunks::<3>()
        .0
        .iter()
        .enumerate()
        .flat_map(|(at, own)| [own[0], own[1], own[2], if at % 100 < 30 { 127 } else { 128 }])
        .collect();
    let picture = Picture { width: 100, height: 100, channels: 4, samples: &samples };
    for is_dithered in [false, true] {
        let file = encode(&picture, Ways { colours: 64, is_dithered }).unwrap();
        let own = read(&file).remove(0).0;
        for (at, own) in own.iter().enumerate() {
            assert_eq!(own[3] == 0, at % 100 < 30, "{at}");
        }
    }
}

/// Grey with and without what is clear; and what is not to be.
#[test]
fn what_there_is_not() {
    let grey = Picture { width: 2, height: 1, channels: 2, samples: &[7, 255, 9, 0] };
    let file = encode(&grey, Ways::default()).unwrap();
    assert_eq!(read(&file), [(vec![[7, 7, 7, 255], [0; 4]], 0)]);
    // (Shown once: nothing says how often.)
    let mut frames = Frames::new(&file, Limits::default()).unwrap();
    frames.next_frame().unwrap();
    assert_eq!(frames.loops(), None);
    for (width, height) in [(0, 1), (1, 0), (65_536, 1), (1, 65_536)] {
        let own = Writer::new(width, height, None, Ways::default());
        assert_eq!(own.err(), Some(Error::BadSize));
    }
    let mut file = Vec::new();
    let mut writer = Writer::new(2, 2, None, Ways::default()).unwrap();
    for (width, height, channels, count) in
        [(2, 2, 3, 11), (2, 2, 0, 0), (2, 2, 5, 20), (4, 1, 1, 4), (1, 2, 2, 4)]
    {
        let samples = vec![1; count];
        let picture = Picture { width, height, channels, samples: &samples };
        assert_eq!(writer.picture(&picture, 1, &mut file), Err(Error::BadSamples));
    }
    assert_eq!(writer.finish(&mut file), Err(Error::Empty));
    // The same again adds to how long it is shown, as long as that can be told.
    let mut writer = Writer::new(2, 1, Some(3), Ways::default()).unwrap();
    for time in [65_000, 535, 1, 2] {
        writer.picture(&grey, time, &mut file).unwrap();
    }
    writer.finish(&mut file).unwrap();
    let own = read(&file);
    assert_eq!(own.iter().map(|own| own.1).collect::<Vec<_>>(), [65_535, 3]);
    assert_eq!(own[0].0, own[1].0);
}
