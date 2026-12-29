//! AV1 frames on arbitrary bytes, under small limits: as one picture, and as a film, whose times end where a unit that
//! begins one is, forwards and in another order, on threads and read ahead, which changes no whole picture. Never a panic; on threads the first is the same (tried with one input in 8, as beginning them takes long); the planes are as large as the picture says, and no sample has more bits than there are.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_av1::{
    Choice, Decoder, Limits, Picture, Run, decode_choice_threads, decode_metered, probe,
};
use std::num::NonZeroUsize;
use std::sync::atomic::AtomicBool;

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
    // (As beginning threads takes long, one input in 4 has them.)
    let threads = NonZeroUsize::new(if data.len() % 4 == 1 { 3 } else { 1 }).unwrap();
    let mut run = Run::new(limits).on_threads(threads);
    run.read_ahead(data.len() % 3);
    let (mut all, mut pictures) = (Vec::new(), Vec::new());
    let mut rest = data;
    for _ in 0..40 {
        let next = rest.windows(2).skip(1).position(|own| own == [0x12, 0]);
        let (now, after) = rest.split_at(next.map_or(rest.len(), |at| at + 1));
        let picture = decoder.picture(now);
        if let Ok(Some(picture)) = &picture {
            check(picture);
        }
        let _said = run.push(now);
        assert!(run.spent() <= limits.max_work);
        all.push(now);
        pictures.push(picture);
        assert!(decoder.spent() <= limits.max_work);
        rest = after;
        if rest.is_empty() {
            break;
        }
    }
    // The last first; and then those between.
    let go = AtomicBool::new(false);
    let (count, mut spent) = (all.len(), 0);
    for which in (0..count).rev().step_by(3).chain(0..count) {
        // (Each may cost so much; all of them together are to cost no more than going forwards may.)
        if spent > limits.max_work {
            break;
        }
        let near = |own: usize| 100 - own.abs_diff(which) as u64;
        let own = if which % 2 == 0 {
            run.picture(which, |i| all[i], &go)
        } else {
            run.picture_by(which, |i| all[i], &go, near)
        };
        assert!(run.spent() <= limits.max_work);
        spent += run.spent();
        if let (Ok(Some(own)), Ok(Some(theirs))) = (own, &pictures[which]) {
            check(&own);
            let whole = own.complete && theirs.complete && theirs.more.is_none();
            assert!(!whole || own == *theirs, "another picture in another order");
        }
    }
});
