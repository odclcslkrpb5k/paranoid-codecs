//! AV1 frames on arbitrary bytes, under small limits: as one picture, and as a film, whose times end where a unit that
//! begins one is. Never a panic; on threads the first is the same (tried with one input in 8, as beginning them takes long); the planes are as large as the picture says, and no sample has more bits than there are.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_av1::{
    Choice, Decoder, Limits, Picture, decode_choice_threads, decode_metered, probe,
};
use std::num::NonZeroUsize;

fn check(picture: &Picture) {
    let (width, height) = (picture.width as usize, picture.height as usize);
    let format = picture.format;
    assert_eq!(picture.planes.len(), if format.grey { 1 } else { 3 });
    for (number, plane) in picture.planes.iter().enumerate() {
        let half =
            |side: usize, halved: bool| if number > 0 && halved { side.div_ceil(2) } else { side };
        assert_eq!(
            (plane.width, plane.height),
            (half(width, format.halved.0), half(height, format.halved.1))
        );
        assert_eq!(plane.samples.len(), plane.width * plane.height);
        assert!(plane.samples.iter().all(|&v| v < 1 << format.depth));
    }
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 4096, max_pixels: 1 << 13, max_work: 1 << 21 };
    let info = probe(data, limits);
    let mut work = 0;
    let found = decode_metered(data, limits, &mut work);
    assert!(work <= limits.max_work);
    if data.len() % 8 == 0 {
        let mut own = 0;
        let threads = NonZeroUsize::new(3).unwrap();
        let other = decode_choice_threads(data, Choice::default(), limits, &mut own, threads);
        assert!(other == found && own == work, "threads give another picture, error or work");
    }
    if let Ok(picture) = found {
        // (Of more layers than one the last may be of another size.)
        assert!(info.is_ok());
        check(&picture);
    }
    let limits = Limits { max_pixels: 1 << 15, max_work: 1 << 23, ..limits };
    let mut decoder = Decoder::new(limits);
    let mut rest = data;
    for _ in 0..40 {
        let next = rest.windows(2).skip(1).position(|own| own == [0x12, 0]);
        let (now, after) = rest.split_at(next.map_or(rest.len(), |at| at + 1));
        if let Ok(Some(picture)) = decoder.picture(now) {
            check(&picture);
        }
        assert!(decoder.spent() <= limits.max_work);
        rest = after;
        if rest.is_empty() {
            break;
        }
    }
});
