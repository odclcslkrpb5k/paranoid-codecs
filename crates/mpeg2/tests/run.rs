//! Pictures of a film in any order, with parts of it lost, damaged or refused.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made films, where a failure is a test failure"
)]

mod made;

use made::{Asked, Lot, cut, film};
use paranoid_mpeg2::{Chroma, Error, Info, Limits, Needs, Picture, Run, Said};
use std::sync::atomic::{AtomicBool, Ordering};

/// Nobody says that a picture is wanted no more.
static GO: AtomicBool = AtomicBool::new(false);
const SOUND: Said = Said { shows: true, sound: true, begins: false };

/// All samples given, whatever is said of them.
fn given(samples: &[Vec<u8>], limits: Limits) -> Run {
    let mut run = Run::new(limits);
    for sample in samples {
        let _said = run.push(sample);
    }
    assert_eq!(run.len(), samples.len());
    run
}

fn get(run: &mut Run, samples: &[Vec<u8>], at: usize) -> Result<Option<Picture>, Error> {
    run.picture(at, |at| &samples[at], &GO)
}

fn all(samples: &[Vec<u8>]) -> Vec<Picture> {
    let mut run = given(samples, Limits::default());
    (0..samples.len()).map(|at| get(&mut run, samples, at).unwrap().unwrap()).collect()
}

/// What `sample` has after its first `code`.
fn after(sample: &[u8], code: [u8; 4]) -> usize {
    sample.windows(4).position(|own| own == code).unwrap() + 4
}

#[test]
fn any_order_gives_the_same() {
    for (seed, is_two) in [(1, true), (2, true), (3, false)] {
        let fields = if is_two { 2 } else { 0 };
        let kinds = "IPBBPBBIBBPBBPIP";
        let samples = film(Asked { seed, is_two, fields, kinds, ..Asked::default() });
        let whole = all(&samples);
        assert!(whole.iter().all(|own| own.complete));
        // Room for the three that one needs at most, and for more.
        for frames in [3, 5, 100] {
            let limits = Limits { max_pixels: 96 * 64 * frames, ..Limits::default() };
            let mut run = given(&samples, limits);
            let mut lot = Lot::new(seed);
            let back = (0..samples.len()).rev();
            let drawn: Vec<_> = (0..60).map(|_| lot.below(16)).collect();
            for at in back.chain(drawn.into_iter().map(|at| usize::try_from(at).unwrap())) {
                let own = get(&mut run, &samples, at).unwrap().unwrap();
                assert!(own == whole[at], "{at} with room for {frames}");
                assert!(run.held() <= limits.max_pixels);
            }
        }
        // And no room for them.
        let mut run = given(&samples, Limits { max_pixels: 96 * 64 * 2, ..Limits::default() });
        let own = get(&mut run, &samples, 2);
        assert_eq!(own, Err(Error::TooLarge { width: 96, height: 64 }));
        assert!(get(&mut run, &samples, 0).is_ok());
    }
}

#[test]
fn only_what_is_needed_is_decoded() {
    let samples = film(Asked { kinds: "IPBBPBBIBBP", ..Asked::default() });
    let mut run = given(&samples, Limits::default());
    let frame = 96 * 64;
    let needs = |run: &Run, at| run.needs(at).unwrap().unwrap();
    // (Each on those before it that others are made of.)
    let counts: Vec<_> = (0..11).map(|at| needs(&run, at).frames).collect();
    assert_eq!(counts, [1, 2, 3, 3, 3, 4, 4, 1, 5, 5, 2]);
    assert_eq!(needs(&run, 5), Needs { frames: 4, pixels: 4 * frame });
    get(&mut run, &samples, 5).unwrap();
    assert_eq!((needs(&run, 5).frames, needs(&run, 6).frames, run.held()), (0, 1, 4 * frame));
    run.let_go(2 * frame);
    assert_eq!(run.held(), 2 * frame);
    assert_eq!(run.needs(11), Ok(None));
    assert_eq!(get(&mut run, &samples, 11), Ok(None));
}

/// How many frames are decoded while a film goes back from its end, with room for so many, after it was played.
fn going_back(samples: &[Vec<u8>], whole: &[Picture], room: u64, is_told: bool) -> (usize, usize) {
    let frame = 96 * 64;
    let mut run = given(samples, Limits::default());
    for at in 0..samples.len() {
        get(&mut run, samples, at).unwrap();
    }
    // (What was passed is worth less than what comes.)
    let near = |now: usize| {
        move |own: usize| {
            let far = u64::try_from(now.abs_diff(own)).unwrap();
            if own <= now { 2000 - far } else { 1000 - far }
        }
    };
    run.set_max_pixels(room * frame);
    if is_told {
        run.let_go_by(room * frame, near(samples.len() - 1));
    } else {
        run.let_go(room * frame);
    }
    assert_eq!(run.held(), room * frame);
    let (mut all, mut most) = (0, 0);
    for at in (0..samples.len()).rev() {
        let frames = run.needs(at).unwrap().unwrap().frames;
        (all, most) = (all + frames, most.max(frames));
        let data = |at: usize| &samples[at][..];
        let own = if is_told {
            run.picture_by(at, data, &GO, near(at))
        } else {
            run.picture(at, data, &GO)
        };
        assert!(own.unwrap().unwrap() == whole[at], "{at}");
        assert!(run.held() <= room * frame);
    }
    (all, most)
}

/// Each frame is told of before it is made, with how many there are to make; and where that sets `stop`, those before it stay.
#[test]
fn each_frame_is_told_of_before_it_is_made() {
    let samples = film(Asked { kinds: "IPBBPBBPBBP", ..Asked::default() });
    let last = samples.len() - 1;
    let push = || {
        let mut run = Run::new(Limits::default());
        for own in &samples {
            run.push(own).unwrap();
        }
        run
    };
    let mut run = push();
    let all = run.needs(last).unwrap().unwrap().frames;
    assert!(all > 2);
    let told = std::cell::RefCell::new(Vec::new());
    let (stop, go) = (AtomicBool::new(false), AtomicBool::new(false));
    let data = |at: usize| &samples[at][..];
    let own = run.picture_told(
        last,
        data,
        &stop,
        |_| 0,
        |left| {
            told.borrow_mut().push(left);
            stop.store(told.borrow().len() == 3, Ordering::Relaxed);
        },
    );
    assert_eq!(own.unwrap_err(), Error::Stopped);
    assert_eq!(told.take(), [all, all - 1, all - 2]);
    assert_eq!(run.needs(last).unwrap().unwrap().frames, all - 2);
    let own = run.picture_told(last, data, &go, |_| 0, |left| told.borrow_mut().push(left));
    assert_eq!(own.unwrap(), push().picture(last, data, &go).unwrap());
    assert!(told.take().into_iter().eq((1..=all - 2).rev()));
}

/// A film that is played, and then goes back: the caller knows what comes next, and says so. What was of use longest ago comes first.
#[test]
fn what_is_kept_is_what_the_caller_wants() {
    let kinds = "IPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBBPBB";
    let samples = film(Asked { kinds, ..Asked::default() });
    let whole = all(&samples);
    for (room, gain) in [(6, 30), (10, 20), (20, 5), (40, 0)] {
        let used = going_back(&samples, &whole, room, false);
        let told = going_back(&samples, &whole, room, true);
        // (Once for a long way it may be one more.)
        let is_better = told.0 + gain <= used.0 && told.1 <= used.1 + 1;
        assert!(is_better, "{room}: {told:?} and {used:?}");
    }
}

/// Where a film is entered in the middle, and what is said of what comes then.
#[test]
fn it_begins_at_any_key() {
    let samples = film(Asked { kinds: "IPBBPBBIBBPB", fields: 0, ..Asked::default() });
    let whole = all(&samples);
    let mut run = Run::new(Limits::default());
    assert!(run.is_empty());
    // (Nothing is known of the film yet.)
    let no_header = Error::Corrupt("a picture of a film nothing is said of");
    let bare = |at: usize| samples[at][after(&samples[at], [0, 0, 1, 0]) - 4..].to_vec();
    assert_eq!(run.push(&bare(1)), Err(no_header));
    let first = after(&samples[0], [0, 0, 1, 0]) - 4;
    run.setup(&samples[0][..first]).unwrap();
    assert_eq!((run.len(), run.info(0)), (1, None));
    // The key and what follows it: two that are shown before it need one that was never there.
    let says: Vec<_> = (7..12).map(|at| run.push(&samples[at]).unwrap()).collect();
    let unsound = Said { sound: false, ..SOUND };
    assert_eq!(says, [Said { begins: true, ..SOUND }, unsound, unsound, SOUND, SOUND]);
    // (The weights of the key's film may be others than those of the first one's: they come with each.)
    for (at, is_whole) in [(7, true), (8, false), (9, false), (10, true), (11, true)] {
        let own = run.picture(at - 6, |at| &samples[at + 6], &GO).unwrap().unwrap();
        assert_eq!(own.complete, is_whole, "{at}");
        if is_whole && samples[7].starts_with(&[0, 0, 1, 0xB3]) {
            assert!(own == whole[at], "{at}");
        }
    }
}

/// Pictures between two that are said to need only the later one: they do, or not.
#[test]
fn a_closed_group_that_is_not() {
    let mut samples = film(Asked { kinds: "IPIBBP", fields: 0, seed: 2, ..Asked::default() });
    let whole = all(&samples);
    // A header of a group before the second key, which says that it is closed.
    samples[2].splice(0..0, [0, 0, 1, 0xB8, 0, 8, 0, 0x40]);
    let mut run = given(&samples, Limits::default());
    assert_eq!(run.needs(3).unwrap().unwrap().frames, 2);
    // It is made of the one before all the same, and that is there.
    let own = get(&mut run, &samples, 3).unwrap().unwrap();
    assert_eq!(own, whole[3]);
    assert_eq!(run.held(), 4 * 96 * 64);
}

#[test]
fn a_lost_sample_leaves_doubt_until_the_next_key() {
    let samples = film(Asked { kinds: "IPPBPIPB", fields: 0, ..Asked::default() });
    let mut lost = samples.clone();
    lost[1].clear();
    let mut run = Run::new(Limits::default());
    let says: Vec<_> = lost.iter().map(|own| run.push(own).unwrap()).collect();
    let unsound = Said { sound: false, ..SOUND };
    let key = Said { begins: true, ..SOUND };
    let after = [key, Said::default(), unsound, unsound, unsound, key, SOUND, SOUND];
    assert_eq!(says, after);
    let whole = all(&samples);
    for at in [0, 2, 3, 4, 5, 6, 7] {
        let own = get(&mut run, &lost, at).unwrap().unwrap();
        assert_eq!(own.complete, says[at].sound, "{at}");
        assert!(!own.complete || own == whole[at], "{at}");
    }
}

/// A slice that is cut off is filled up from the picture before; those after it are as they were.
#[test]
fn damage_stays_where_it_is() {
    let asked = Asked { is_progressive: true, fields: 0, kinds: "IPPI", ..Asked::default() };
    let mut samples = film(asked);
    let whole = all(&samples);
    // The third row's slices are taken for some of no picture.
    for at in 0..samples[1].len() - 4 {
        if samples[1][at..at + 4] == [0, 0, 1, 3] {
            samples[1][at + 3] = 0xB2;
        }
    }
    let found = all(&samples);
    let is_whole: Vec<_> = found.iter().map(|own| own.complete).collect();
    assert_eq!(is_whole, [true, false, false, true]);
    let part = |own: &Picture, rows: std::ops::Range<usize>| {
        own.planes[0].samples[96 * rows.start..96 * rows.end].to_vec()
    };
    for rows in [0..32, 48..64] {
        assert_eq!(part(&found[1], rows.clone()), part(&whole[1], rows));
    }
    assert_eq!(part(&found[1], 32..48), part(&found[0], 32..48));
    assert_ne!(part(&whole[1], 32..48), part(&whole[0], 32..48));
}

/// What of a picture that is made of nothing else is lost is as the line above it.
#[test]
fn a_key_is_filled_up_from_itself() {
    let samples = film(Asked { is_progressive: true, fields: 0, kinds: "I", ..Asked::default() });
    let whole = &all(&samples)[0];
    let mut sample = samples[0].clone();
    let second = after(&sample, [0, 0, 1, 2]) - 4;
    sample.truncate(second);
    let found = &all(&[sample])[0];
    assert!(!found.complete);
    for (plane, high) in [(0, 16), (1, 8), (2, 8)] {
        let (own, whole) = (&found.planes[plane], &whole.planes[plane]);
        let rows: Vec<_> = own.samples.chunks(own.width).collect();
        assert_eq!(own.samples[..high * own.width], whole.samples[..high * own.width]);
        assert!(rows[high..].iter().all(|row| *row == rows[high - 1]));
    }
}

/// The slices of a row come once more, with other blocks: those that are done stay, and it is not whole.
#[test]
fn what_comes_twice_is_read_once() {
    let asked = Asked { is_progressive: true, fields: 0, kinds: "I", ..Asked::default() };
    let sample = film(asked).remove(0);
    let other = film(Asked { seed: 2, ..asked }).remove(0);
    let begins = |own: &[u8], row| after(own, [0, 0, 1, row]) - 4;
    let whole = &all(std::slice::from_ref(&sample))[0];
    let twice = [&sample[..], &other[begins(&other, 2)..begins(&other, 3)]].concat();
    let found = &all(&[twice])[0];
    assert!(whole.complete && !found.complete);
    assert_eq!(found.planes, whole.planes);
}

/// Whatever is changed: no panic, no work above the limit, and the same result however it is asked for.
#[test]
fn changed_films_are_read_as_far_as_they_go() {
    let mut lot = Lot::new(7);
    let mut damaged = 0;
    for seed in 0..40 {
        let is_two = seed % 3 != 0;
        let fields = if is_two { 2 } else { 0 };
        let asked = Asked { seed, is_two, fields, kinds: "IPBPIB", ..Asked::default() };
        let mut samples = film(asked);
        for _ in 0..4 {
            let at = usize::try_from(lot.below(6)).unwrap();
            let long = u32::try_from(samples[at].len()).unwrap();
            let place = usize::try_from(lot.below(long)).unwrap();
            samples[at][place] ^= 1 << lot.below(8);
        }
        let limits = Limits { max_side: 512, max_pixels: 1 << 18, max_work: 1 << 26 };
        let mut run = given(&samples, limits);
        let first: Vec<_> = (0..6).map(|at| get(&mut run, &samples, at)).collect();
        assert!(run.spent() <= limits.max_work);
        let mut other = given(&samples, limits);
        for at in (0..6).rev() {
            assert!(get(&mut other, &samples, at) == first[at], "{seed} {at}");
        }
        damaged += first.iter().flatten().flatten().filter(|own| !own.complete).count();
    }
    assert!(damaged > 40, "{damaged}");
}

#[test]
fn limits_hold() {
    let samples = film(Asked { size: (96, 64), kinds: "IP", ..Asked::default() });
    let plain = Limits::default();
    let refused = |limits| Run::new(limits).push(&samples[0]);
    let large = Err(Error::TooLarge { width: 96, height: 64 });
    assert_eq!(refused(Limits { max_side: 95, ..plain }), large);
    assert!(refused(Limits { max_side: 96, ..plain }).is_ok());
    assert_eq!(refused(Limits { max_pixels: 96 * 64 - 1, ..plain }), large);
    let mut run = given(&samples, plain);
    get(&mut run, &samples, 1).unwrap();
    let work = run.spent();
    let mut run = given(&samples, Limits { max_work: work, ..plain });
    assert!(get(&mut run, &samples, 1).is_ok());
    let mut run = given(&samples, Limits { max_work: work - 1, ..plain });
    assert_eq!(get(&mut run, &samples, 1), Err(Error::WorkLimit));
    // (The first is kept, and the rest is within the limit.)
    assert!(get(&mut run, &samples, 1).is_ok());
    let headers = Limits { max_work: 10, ..plain };
    let mut run = Run::new(headers);
    assert_eq!(run.push(&samples[0]), Err(Error::WorkLimit));
    assert_eq!((run.len(), run.setup(&samples[0])), (1, Err(Error::WorkLimit)));
}

#[test]
fn it_stops_when_told() {
    let samples = film(Asked::default());
    let mut run = given(&samples, Limits::default());
    let stop = AtomicBool::new(true);
    assert_eq!(run.picture(2, |at| &samples[at], &stop), Err(Error::Stopped));
    assert_eq!(run.held(), 0);
    // Told while the second is read.
    let stop = AtomicBool::new(false);
    let data = |at: usize| {
        stop.store(at == 1, std::sync::atomic::Ordering::Relaxed);
        samples[at].as_slice()
    };
    assert_eq!(run.picture(2, data, &stop), Err(Error::Stopped));
    assert_eq!(run.held(), 96 * 64);
    assert_eq!(get(&mut run, &samples, 2).unwrap().unwrap(), all(&samples)[2]);
}

/// A film whose size changes: nothing is made of what was before.
#[test]
fn sizes_change() {
    let mut samples = film(Asked { kinds: "IPB", ..Asked::default() });
    samples.extend(film(Asked { kinds: "IPB", size: (64, 96), chroma: 2, ..Asked::default() }));
    let mut run = given(&samples, Limits::default());
    let own = get(&mut run, &samples, 5).unwrap().unwrap();
    assert!(own.complete);
    let infos = [2, 3].map(|at| run.info(at).unwrap());
    assert_eq!(
        [infos[0].width, infos[0].height, infos[1].width, infos[1].height],
        [96, 64, 64, 96]
    );
    assert_eq!((infos[0].chroma, own.info.chroma), (Chroma::Quarter, Chroma::Half));
    assert_eq!((own.planes[1].width, own.planes[1].height), (32, 96));
}

/// The pictures of MPEG-1 for a quick look: one value for each block, which is what is told of its mean.
#[test]
fn rough_pictures() {
    let asked = Asked { is_two: false, fields: 0, kinds: "DD", ..Asked::default() };
    let found = all(&film(asked));
    for own in &found {
        assert!(own.complete);
        for plane in &own.planes {
            for rows in plane.samples.chunks(plane.width * 8) {
                for row in rows.chunks(plane.width) {
                    assert_eq!(row, &rows[..plane.width]);
                    assert!(row.chunks(8).all(|own| own.iter().all(|v| *v == own[0])));
                }
            }
        }
    }
    assert_ne!(found[0], found[1]);
}

/// Bits, written out.
fn bits(text: &str) -> Vec<u8> {
    let own: Vec<u8> = text.bytes().filter(|own| *own != b' ').map(|own| own - b'0').collect();
    own.chunks(8).map(|own| (0..8).fold(0, |v, i| v << 1 | own.get(i).unwrap_or(&0))).collect()
}

/// A film of MPEG-1, three macroblocks wide and one high: each number of them a picture's start, its kind and its slice.
fn tiny(pictures: &[(&str, &str)]) -> Vec<Vec<u8>> {
    let mut all = Vec::new();
    for (number, (head, slice)) in pictures.iter().enumerate() {
        let mut own = Vec::new();
        if number == 0 {
            own.extend([0, 0, 1, 0xB3, 3, 0, 16, 0x13, 0xFF, 0xFF, 0xE0, 0xA0]);
        }
        own.extend([0, 0, 1, 0]);
        own.extend(bits(&format!("0000000000 {head} 0")));
        own.extend([0, 0, 1, 1]);
        own.extend(bits(slice));
        all.push(own);
    }
    all
}

/// The end of a block, and five more, all of the same value as the last.
const FLAT: &str = "10 100 10 100 10 100 10 00 10 00 10";

/// A macroblock that is left out in a picture made of two has the motions of the last, whole samples too.
#[test]
fn what_is_left_out_moves_as_the_last_did() {
    // Three macroblocks, of 128, of 128 - 64 and of 128 again; with codes of 7 bits for 64 (1111 10).
    let key =
        format!("00001 0 1 1 100 {FLAT} 1 1 111110 0111111 {FLAT} 1 1 111110 1000000 {FLAT} 0000");
    // One whole sample to the right, for the first; the second as it; and the third not at all.
    // (Kind B: forward only and nothing more is 0010; a motion of +1 is 01 0 and of 0 is 1.)
    let both = "00001 0 1 0010 01 0 1 011 0010 01 1 1 0000";
    let samples = tiny(&[
        ("001 1111111111111111", &key),
        ("010 1111111111111111 0 001", "00001 0 1 001 1 1 011 001 1 1 0000"),
        ("011 1111111111111111 1 001 0 001", both),
    ]);
    let found = all(&samples);
    assert!(found.iter().all(|own| own.complete), "{found:?}");
    let row = &found[2].planes[0].samples[..48];
    let still = &found[0].planes[0].samples[..48];
    assert_eq!([still[0], still[16], still[32]], [128, 64, 128]);
    assert_eq!(found[1].planes, found[0].planes);
    assert_eq!(row[..15], [128; 15]);
    assert_eq!(row[15..31], [64; 16]);
    assert_eq!(row[31..], [128; 17]);
}

/// Numbers above 2047 are cut off there, as the standard has it (§7.4.3).
#[test]
fn numbers_are_cut_off() {
    // The second number of the first block, whose weight is 16, with a scale of twice 31: so 62 times as much.
    let picture = |level: &str| {
        let own = format!(
            "11111 0 1 1 100 000001 000000 {level} {FLAT} 1 1 100 {FLAT} 1 1 100 {FLAT} 0000"
        );
        let found = all(&tiny(&[("001 1111111111111111", &own)]));
        assert!(found[0].complete);
        found[0].planes[0].samples[..8].to_vec()
    };
    // 255, 34 and 25.
    let far = picture("00000000 11111111");
    assert_eq!(far, picture("00100010"));
    assert_ne!(far, picture("00011001"));
}

#[test]
fn what_a_film_says_of_itself() {
    let info = |data: &[u8]| {
        let mut sample = data.to_vec();
        let asked = Asked { is_two: false, fields: 0, kinds: "I", ..Asked::default() };
        let picture = &film(asked)[0];
        sample.extend(&picture[after(picture, [0, 0, 1, 0]) - 4..]);
        let mut run = Run::new(Limits::default());
        run.push(&sample).map(|_| run.info(0).unwrap())
    };
    // MPEG-1: 352 by 240, pixels of 1.0950 (code 12), 30000/1001; and square ones at 24.
    let one = [0, 0, 1, 0xB3, 0x16, 0, 0xF0, 0xC4, 0xFF, 0xFF, 0xE0, 0xA0];
    let plain = Info {
        width: 352,
        height: 240,
        chroma: Chroma::Quarter,
        pixel: Some((200, 219)),
        rate: Some((30000, 1001)),
        colour: None,
        is_mpeg2: false,
        is_progressive: true,
    };
    assert_eq!(info(&one), Ok(plain));
    let mut other = one;
    other[7] = 0x12;
    let square = Info { pixel: Some((1, 1)), rate: Some((24, 1)), ..plain };
    assert_eq!(info(&other).map(|own| (own.pixel, own.rate)), Ok((square.pixel, square.rate)));
    other[7] = 0;
    assert_eq!(info(&other).map(|own| (own.pixel, own.rate)), Ok((None, None)));
    // No width.
    other[4] = 0;
    other[5] = 0;
    assert!(matches!(info(&other), Err(Error::Corrupt(_))));
}

/// A film in one piece, as an encoder writes it, is cut as the tests cut it.
#[test]
fn samples_are_cut_where_headers_begin() {
    let samples = film(Asked { fields: 0, ..Asked::default() });
    assert_eq!(cut(&samples.concat()), samples);
}
