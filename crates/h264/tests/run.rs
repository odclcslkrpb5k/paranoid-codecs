//! Pictures of a film in any order, with parts of it lost, damaged or refused.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made films, where a failure is a test failure"
)]

mod films;

use films::{Digest, Lot, films, one};
use paranoid_h264::{Error, Heads, Limits, Lines, Needs, Picture, Run, Said, Samples, Unit, cut};
use std::sync::atomic::{AtomicBool, Ordering};

/// Nobody says that a picture is wanted no more.
static GO: AtomicBool = AtomicBool::new(false);
/// The pixels of a frame of these films.
const FRAME: u64 = 96 * 64;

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

/// To the last bit what the reference decoder (JM 19.1) makes of them: see README.md.
#[test]
fn films_are_as_the_reference_has_them() {
    let films = films("");
    assert_eq!(films.len(), 58);
    for film in films {
        let run = given(&film.samples, Limits::default());
        let mut shown: Vec<_> = (0..run.len()).map(|at| (run.said(at).turn, at)).collect();
        shown.sort_unstable();
        let pictures = all(&film.samples);
        let mut digest = Digest::new();
        for (_, at) in shown {
            assert!(pictures[at].complete, "{} {at}", film.name);
            digest.add(&pictures[at]);
        }
        assert_eq!(digest.0, film.digest, "{}", film.name);
    }
}

#[test]
fn any_order_gives_the_same() {
    for (film, seed) in films("usual-420-8").into_iter().zip(0..) {
        let samples = &film.samples;
        let whole = all(samples);
        // Room for the five that one needs at the most, and for more.
        for frames in [5, 6, 100] {
            let limits = Limits { max_pixels: FRAME * frames, ..Limits::default() };
            let mut run = given(samples, limits);
            let mut lot = Lot(seed);
            let back = (0..samples.len()).rev();
            let drawn: Vec<_> = (0..60).map(|_| lot.below(samples.len())).collect();
            for at in back.chain(drawn) {
                run.read_ahead(lot.below(4));
                let own = get(&mut run, samples, at).unwrap().unwrap();
                assert!(own == whole[at], "{} {at} with room for {frames}", film.name);
                assert!(run.held() <= limits.max_pixels);
            }
        }
        // And no room for them.
        let mut run = given(samples, Limits { max_pixels: FRAME, ..Limits::default() });
        assert!(get(&mut run, samples, 0).is_ok());
        let most = (0..samples.len()).max_by_key(|at| run.needs(*at).unwrap().unwrap().frames);
        let most = most.unwrap();
        let refused = Some(Error::TooLarge { width: 96, height: 64 });
        let is_alone = run.needs(most).unwrap().unwrap().frames == 1;
        let own = get(&mut run, samples, most).err();
        assert_eq!(own, refused.filter(|_| !is_alone), "{}", film.name);
    }
}

#[test]
fn only_what_is_needed_is_decoded() {
    let samples = one("usual-420-8-cavlc-kbppk").samples;
    let mut run = given(&samples, Limits::default());
    let needs = |run: &Run, at| run.needs(at).unwrap().unwrap();
    // (The last begins anew.)
    assert_eq!(needs(&run, 4), Needs { frames: 1, pixels: FRAME });
    assert_eq!(needs(&run, 0).frames, 1);
    let most = needs(&run, 3).frames;
    assert!((2..=4).contains(&most), "{most}");
    get(&mut run, &samples, 3).unwrap();
    assert_eq!((needs(&run, 3).frames, run.held()), (0, u64::try_from(most).unwrap() * FRAME));
    run.let_go(FRAME);
    assert_eq!(run.held(), FRAME);
    assert_eq!(run.needs(5), Ok(None));
    assert_eq!(get(&mut run, &samples, 5), Ok(None));
}

/// Where a film is entered in the middle: at the second key, all is there that comes from then on.
#[test]
fn it_begins_at_any_key() {
    let samples = one("usual-420-8-cavlc-kbppk").samples;
    let whole = all(&samples);
    let mut run = Run::new(Limits::default());
    assert!(run.is_empty());
    // (Nothing is known of the film yet.)
    assert!(run.push(&samples[4]).is_err());
    let first = samples[0].windows(4).position(|own| own[..3] == [0, 0, 1] && own[3] & 31 == 5);
    run.setup(&samples[0][..first.unwrap()]).unwrap();
    assert_eq!((run.len(), run.info(0)), (1, None));
    let said = run.push(&samples[4]).unwrap();
    assert!(said.shows && said.sound && said.begins);
    let own = run.picture(1, |_| &samples[4], &GO).unwrap().unwrap();
    assert!(own.complete && own == whole[4]);
}

/// After a picture is lost, what is made of it is not said to be sound; and from the next key on all is.
#[test]
fn a_lost_sample_leaves_doubt_until_the_next_key() {
    let samples = one("usual-420-8-cavlc-kbppk").samples;
    let whole = all(&samples);
    let mut lost = samples.clone();
    lost[1].clear();
    lost[2].clear();
    let mut run = Run::new(Limits::default());
    let says: Vec<_> = lost.iter().map(|own| run.push(own).unwrap()).collect();
    assert_eq!(says[1], Said::default());
    let sound: Vec<_> = says.iter().map(|own| own.sound).collect();
    assert_eq!(sound, [true, false, false, false, true]);
    for at in [0, 3, 4] {
        let own = get(&mut run, &lost, at).unwrap().unwrap();
        assert_eq!(own.complete, sound[at], "{at}");
        assert!(!own.complete || own == whole[at], "{at}");
    }
}

/// A slice that breaks off: its picture is not whole, nor is any that is made of it; the others are.
#[test]
fn damage_is_handed_on() {
    let samples = one("usual-420-8-cabac-kbppk").samples;
    let whole = all(&samples);
    let mut cut_off = samples.clone();
    let long = cut_off[0].len() * 3 / 4;
    cut_off[0].truncate(long);
    let mut run = Run::new(Limits::default());
    // (Headers are all there: nothing is known of it yet.)
    assert!(cut_off.iter().all(|own| run.push(own).unwrap().sound));
    // (Those that need no other, 3 and 4 here, are whole. A `Run` for each, so that nothing is held yet.)
    let is_alone = [1, 2, 3, 4]
        .map(|at| given(&samples, Limits::default()).needs(at).unwrap().unwrap().frames == 1);
    assert_eq!(is_alone, [false, false, true, true]);
    for at in (0..5).rev() {
        let own = get(&mut run, &cut_off, at).unwrap().unwrap();
        assert_eq!(own.complete, at > 2, "{at}");
        // (Of 1 and 2, what was lost may not have been used.)
        if at == 0 || at > 2 {
            assert_eq!(own == whole[at], at > 2, "{at}");
        }
    }
}

/// What is missing in the second field of a frame that is made of its first is as it is there, and not as what was in memory before.
#[test]
fn a_field_that_breaks_off_is_as_the_other() {
    let mut count = 0;
    for film in films("-fields") {
        let samples = &film.samples;
        for at in 0..samples.len() {
            let mut run = given(samples, Limits::default());
            let fields = run.coded(at, &samples[at]).unwrap();
            let slices = fields.get(1).map_or(&[][..], |own| &own.slices[..]);
            // What is missing is as in the first picture that any slice chooses from: here the other field.
            let first = slices.iter().flat_map(|own| &own.lists).flatten().next();
            let (Some(first), Some(last)) = (first, slices.last()) else { continue };
            if first.sample != at {
                continue;
            }
            // (Its header stays, or nothing is known of what it chooses from.)
            let cut_off = &samples[at][..last.at.start + last.skip.div_ceil(8) + 3];
            let data = |which: usize| if which == at { cut_off } else { &samples[which][..] };
            let own = run.picture(at, data, &GO).unwrap().unwrap();
            assert!(!own.complete);
            let light = &own.planes[0];
            let bits: Vec<u32> = match &light.samples {
                Samples::Narrow(own) => own.iter().map(|own| (*own).into()).collect(),
                Samples::Wide(own) => own.iter().map(|own| (*own).into()).collect(),
            };
            // (Its last corner: far from other blocks, whose edges are smoothed.)
            for y in (56..64).step_by(2) {
                let line = |y: usize| &bits[y * light.width + 90..][..6];
                assert_eq!(line(y), line(y + 1), "{} {at} {y}", film.name);
            }
            count += 1;
        }
    }
    assert!(count > 3, "{count}");
}

/// Of frames that are held those stay that the caller wants to keep; or else those that were of use last.
#[test]
fn what_is_kept_is_what_the_caller_wants() {
    let samples = one("usual-420-8-cavlc-kpbbpbibp").samples;
    let first_most = |own: usize| 100 - u64::try_from(own).unwrap();
    let is_first_held = |run: &Run| run.needs(0).unwrap().unwrap().frames == 0;
    let mut run = given(&samples, Limits::default());
    for at in 0..samples.len() {
        get(&mut run, &samples, at).unwrap();
    }
    run.let_go_by(FRAME, first_most);
    assert!(is_first_held(&run) && run.held() == FRAME);
    for (is_told, room) in [(true, 6), (false, 6)] {
        let limits = Limits { max_pixels: room * FRAME, ..Limits::default() };
        let mut run = given(&samples, limits);
        for at in 0..samples.len() {
            let data = |at: usize| &samples[at][..];
            let own = if is_told {
                run.picture_by(at, data, &GO, first_most)
            } else {
                run.picture(at, data, &GO)
            };
            assert!(own.unwrap().is_some());
        }
        assert_eq!(is_first_held(&run), is_told);
    }
}

/// Each frame is told of before it is made, with how many there are to make; and where that sets `stop`, those before it stay.
#[test]
fn each_frame_is_told_of_before_it_is_made() {
    let samples = one("usual-420-8-cavlc-kpbbpbibp").samples;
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

/// Whatever is changed: no panic, no work above the limit, and the same result however it is asked for.
#[test]
fn changed_films_are_read_as_far_as_they_go() {
    let mut lot = Lot(7);
    let mut damaged = 0;
    let limits = Limits { max_side: 512, max_pixels: 1 << 18, max_work: 1 << 26 };
    for mut film in films("") {
        let samples = &mut film.samples;
        for _ in 0..3 {
            let at = lot.below(samples.len());
            let place = lot.below(samples[at].len());
            samples[at][place] ^= 1 << lot.below(8);
        }
        let mut run = given(samples, limits);
        let count = samples.len();
        let first: Vec<_> = (0..count).map(|at| get(&mut run, samples, at)).collect();
        assert!(run.spent() <= limits.max_work);
        let mut other = given(samples, limits);
        for at in (0..count).rev() {
            assert!(get(&mut other, samples, at) == first[at], "{} {at}", film.name);
        }
        damaged += first.iter().flatten().flatten().filter(|own| !own.complete).count();
    }
    assert!(damaged > 60, "{damaged}");
}

#[test]
fn limits_hold() {
    let samples = one("usual-420-8-cavlc-kbppk").samples;
    let plain = Limits::default();
    let refused = |limits| Run::new(limits).push(&samples[0]);
    let large = Err(Error::TooLarge { width: 96, height: 64 });
    assert_eq!(refused(Limits { max_side: 95, ..plain }), large);
    assert!(refused(Limits { max_side: 96, ..plain }).is_ok());
    assert_eq!(refused(Limits { max_pixels: FRAME - 1, ..plain }), large);
    let mut run = given(&samples, plain);
    get(&mut run, &samples, 3).unwrap();
    let work = run.spent();
    let mut run = given(&samples, Limits { max_work: work, ..plain });
    assert!(get(&mut run, &samples, 3).is_ok());
    let mut run = given(&samples, Limits { max_work: work - 1, ..plain });
    assert_eq!(get(&mut run, &samples, 3), Err(Error::WorkLimit));
    // (What was decoded is kept, and the rest is within the limit.)
    assert!(get(&mut run, &samples, 3).is_ok());
    assert_eq!(Run::new(Limits { max_work: 10, ..plain }).push(&samples[0]), Err(Error::WorkLimit));
}

#[test]
fn it_stops_when_told() {
    let samples = one("usual-420-8-cavlc-kbppk").samples;
    let mut run = given(&samples, Limits::default());
    let stop = AtomicBool::new(true);
    assert_eq!(run.picture(3, |at| &samples[at], &stop), Err(Error::Stopped));
    assert_eq!(run.held(), 0);
    // Told while the last is read.
    let stop = AtomicBool::new(false);
    let data = |at: usize| {
        stop.store(at == 3, Ordering::Relaxed);
        samples[at].as_slice()
    };
    assert_eq!(run.picture(3, data, &stop), Err(Error::Stopped));
    assert!(run.held() >= FRAME);
    assert_eq!(get(&mut run, &samples, 3).unwrap().unwrap(), all(&samples)[3]);
}

/// A film whose colours and depth change: nothing is made of what was before.
#[test]
fn a_film_after_another() {
    let mut samples = one("usual-420-8-cavlc-kbppk").samples;
    let count = samples.len();
    let next = one("usual-444-14-cavlc").samples;
    let whole = all(&next);
    samples.extend(next);
    let mut run = given(&samples, Limits::default());
    for at in (0..whole.len()).rev() {
        assert!(get(&mut run, &samples, count + at).unwrap().unwrap() == whole[at], "{at}");
    }
    let infos = [0, count].map(|at| run.info(at).unwrap());
    assert_eq!(infos.map(|own| (own.chroma, own.depths)), [(1, [8, 8]), (3, [14, 14])]);
}

/// The units of a film without start codes, as MP4 has them: with their length before each, and its parameters apart (`avcC`).
#[test]
fn units_with_their_length() {
    let samples = one("usual-420-8-cavlc-fields-kbppk").samples;
    let units = |sample: &[u8]| {
        let mut begins: Vec<_> =
            (0..sample.len() - 3).filter(|at| sample[*at..at + 3] == [0, 0, 1]).collect();
        begins.push(sample.len());
        let each = begins.windows(2).map(|own| {
            let mut own = sample[own[0] + 3..own[1]].to_vec();
            while own.last() == Some(&0) {
                own.pop();
            }
            own
        });
        each.collect::<Vec<_>>()
    };
    let is = |own: &Vec<u8>, kind: u8| own[0] & 31 == kind;
    let first = units(&samples[0]);
    let (sequences, others): (Vec<_>, Vec<_>) =
        first.iter().filter(|own| is(own, 7) || is(own, 8)).partition(|own| is(own, 7));
    for long in [2usize, 4] {
        // Version, profile, level, and by how many bytes lengths are told.
        let mut head = vec![1, 77, 0, 40, 0xFC | u8::try_from(long - 1).unwrap()];
        for (own, more) in [(&sequences, 0xE0), (&others, 0)] {
            head.push(more | u8::try_from(own.len()).unwrap());
            for own in own {
                head.extend(u16::try_from(own.len()).unwrap().to_be_bytes());
                head.extend(*own);
            }
        }
        let boxed: Vec<Vec<u8>> = samples
            .iter()
            .map(|sample| {
                let mut all = Vec::new();
                for own in units(sample).iter().filter(|own| !is(own, 7) && !is(own, 8)) {
                    let size = u32::try_from(own.len()).unwrap().to_be_bytes();
                    all.extend(&size[4 - long..]);
                    all.extend(own);
                }
                all
            })
            .collect();
        let mut run = Run::new(Limits::default());
        run.setup(&head).unwrap();
        for own in &boxed {
            assert!(run.push(own).unwrap().sound);
        }
        for (at, whole) in all(&samples).iter().enumerate() {
            assert!(get(&mut run, &boxed, at).unwrap().unwrap() == *whole, "{at}, {long} bytes");
        }
    }
}

/// What headers say, for hardware that decodes: its slices are where units are, and what they are made of was given before.
#[test]
fn what_headers_say() {
    let mut fields = 0;
    for film in films("") {
        let samples = &film.samples;
        let mut run = given(samples, Limits::default());
        for (at, sample) in samples.iter().enumerate() {
            let needs = run.needs(at).unwrap().unwrap().frames;
            let all = run.coded(at, sample).unwrap();
            let name = &film.name;
            assert!(all.iter().all(|own| own.is_whole), "{name}");
            let is_fields = all[0].lines != Lines::All;
            assert_eq!(all.len(), 1 + usize::from(is_fields), "{name}");
            fields += usize::from(is_fields);
            let count = sample.windows(4).filter(|own| own[..3] == [0, 0, 1]);
            let count = count.filter(|own| [1, 5].contains(&(own[3] & 31))).count();
            assert_eq!(all.iter().map(|own| own.slices.len()).sum::<usize>(), count, "{name}");
            let mut is_alone = true;
            for own in &all {
                assert_eq!((own.sequence.across, own.sequence.down), (6, 4));
                for slice in &own.slices {
                    assert_eq!(sample[slice.at.start - 3..slice.at.start], [0, 0, 1], "{name}");
                    assert!((8..8 * slice.at.len()).contains(&slice.skip), "{name}");
                    assert_eq!(slice.parameters.id, slice.header.parameters);
                    for (list, count) in slice.lists.iter().zip(slice.header.counts) {
                        assert_eq!(list.len(), usize::from(count), "{name}");
                        for one in list {
                            let is_held = own.held.iter().any(|own| own.sample == Some(one.sample));
                            assert!(is_held && one.sample <= at, "{name}");
                            assert!(one.sample < at || own.lines != Lines::All, "{name}");
                            is_alone &= one.sample == at;
                        }
                    }
                }
            }
            assert_eq!(is_alone, needs == 1, "{name} {at}");
        }
        assert_eq!(run.held(), 0);
        assert_eq!(run.coded(samples.len(), &[]).unwrap().len(), 0);
    }
    assert!(fields > 20, "{fields}");
}

/// A film in one piece is cut where its frames begin, whether something says so before each or not.
#[test]
fn samples_are_cut_where_frames_begin() {
    for film in films("usual-420-8") {
        let whole = film.samples.concat();
        // (The unit that says that one begins: a start code, 9 and a byte. A zero before a start code may be of the one before.)
        let told = |own: &[u8]| own.windows(4).position(|own| own == [0, 0, 1, 9]).unwrap() + 5;
        assert!(film.samples.iter().all(|own| told(own) <= 6));
        let bare: Vec<_> = film.samples.iter().map(|own| own[told(own)..].to_vec()).collect();
        let found = |data: &[u8]| -> Vec<_> {
            cut(data).unwrap().into_iter().map(|own| data[own].to_vec()).collect()
        };
        assert_eq!(found(&whole), film.samples, "{}", film.name);
        let (found, whole) = (found(&bare.concat()), bare.concat());
        assert_eq!((found.len(), found.concat()), (bare.len(), whole), "{}", film.name);
    }
}

/// What a container is told of the pictures of a stream, unit by unit: the same as a decoder says of them.
#[test]
fn heads_say_what_a_run_says() {
    for film in films("") {
        let run = given(&film.samples, Limits::default());
        let whole = film.samples.concat();
        let mut heads = Heads::new();
        let (mut all, mut keys) = (Vec::new(), 0);
        let mut begins: Vec<_> =
            (3..whole.len()).filter(|at| whole[at - 3..*at] == [0, 0, 1]).collect();
        begins.push(whole.len() + 3);
        for own in begins.windows(2) {
            let unit = &whole[own[0]..own[1] - 3];
            // (No more than a slice's header, as a container has it.)
            let few = &unit[..unit.len().min(400)];
            if heads.unit(few, few.len() < unit.len()).unwrap() == Unit::Begins {
                all.extend(heads.ended());
            }
        }
        heads.end();
        all.extend(heads.ended());
        assert_eq!(all.len(), run.len(), "{}", film.name);
        for (at, own) in all.iter().enumerate() {
            let said = run.said(at);
            assert_eq!((own.turn, Some(own.info)), (said.turn, run.info(at)), "{} {at}", film.name);
            assert!(!own.begins || said.begins, "{} {at}", film.name);
            assert!(!own.is_field);
            keys += usize::from(own.begins);
        }
        assert!(all[0].begins && keys >= 1);
        // Another one, that knows the parameters alone: they are told before the first picture only.
        let mut again = heads.again().unwrap();
        let slice = begins.windows(2).rev().find(|own| matches!(whole[own[0]] & 31, 1 | 5));
        let slice = slice.unwrap();
        assert_eq!(again.unit(&whole[slice[0]..slice[1] - 3], false).unwrap(), Unit::Begins);
        assert_eq!(Heads::new().unit(&whole[slice[0]..slice[1] - 3], false), Ok(Unit::Within));
    }
}

/// In AVI nothing else tells when a picture is shown.
#[test]
fn places_are_those_in_which_pictures_are_shown() {
    let mut early = 0;
    for film in films("") {
        let samples = &film.samples;
        let mut run = Run::new(Limits::default());
        let mut told = Vec::new();
        for (sample, at) in samples.iter().zip(0..) {
            run.push(sample).unwrap();
            told.push((0..=at).map(|own| run.place(own)).collect::<Vec<_>>());
        }
        let mut shown: Vec<_> = (0..samples.len()).map(|at| (run.said(at).turn, at)).collect();
        shown.sort_unstable();
        run.end();
        for ((_, at), place) in shown.into_iter().zip(0..) {
            assert_eq!(run.place(at), Some(place), "{} {at}", film.name);
            // What was told before was right.
            let mut before = told.iter().filter_map(|own| *own.get(at)?);
            assert!(before.all(|own| own == place), "{} {at}", film.name);
        }
        early += told.last().unwrap().iter().flatten().count();
    }
    assert!(early > 100, "{early}");
}

/// What begins anew is shown after all before it.
#[test]
fn places_are_known_from_the_next_key_on() {
    let film = one("usual-420-8-cavlc-kbppk");
    let mut run = Run::new(Limits::default());
    for sample in &film.samples {
        run.push(sample).unwrap();
    }
    // (All before the second key, and nothing of it.)
    let known: Vec<_> = (0..5).map(|at| run.place(at).is_some()).collect();
    assert_eq!(known, [true, true, true, true, false]);
}

/// What a picture is made of, by the samples: also if each field is one of its own.
#[test]
fn what_a_picture_uses_is_said() {
    let (mut pairs, mut used) = (0, 0);
    for film in films("") {
        let (name, samples) = (&film.name, &film.samples);
        let mut run = given(samples, Limits::default());
        // Which samples each is cut into.
        let (mut parts, mut places) = (Vec::new(), Vec::new());
        for (sample, at) in samples.iter().zip(0..) {
            let from = parts.len();
            let fields = run.coded(at, sample).unwrap();
            if let Some(second) = fields.get(1) {
                // (Behind the start code.)
                let at = second.slices[0].at.start - 3;
                parts.push(sample[..at].to_vec());
                parts.push(sample[at..].to_vec());
                pairs += 1;
            } else {
                parts.push(sample.clone());
            }
            places.push(from..parts.len());
        }
        let sorted = |own: &mut dyn Iterator<Item = usize>| {
            let mut own: Vec<_> = own.collect();
            own.sort_unstable();
            own
        };
        let other = given(&parts, Limits::default());
        for (place, at) in places.iter().zip(0..) {
            let whole = sorted(&mut run.uses(at));
            used += whole.len();
            let mut wanted = sorted(&mut whole.iter().flat_map(|own| places[*own].clone()));
            for own in place.clone() {
                assert_eq!(sorted(&mut other.uses(own)), wanted, "{name} {own}");
                // (And the second of the first.)
                wanted.push(own);
                wanted.sort_unstable();
            }
        }
    }
    assert!(pairs > 20 && used > 100, "{pairs} {used}");
}

/// Played forwards, with little room after each picture and headers read only as they are needed, no frame is made twice: what may still be asked for of
/// those before stays, however long ago it was shown.
#[test]
fn films_that_are_played_are_made_once() {
    /// As many as others can be made of after any one, in these films.
    const KEPT: u64 = 4;
    for film in films("") {
        let samples = &film.samples;
        let mut run = Run::new(Limits::default());
        let mut made = 0;
        for (at, sample) in samples.iter().enumerate() {
            let _said = run.push(sample);
            made += run.needs(at).unwrap().unwrap().frames;
            let worth = |own: usize| if own > at { u64::MAX } else { u64::try_from(own).unwrap() };
            let own = run.picture_by(at, |at| samples[at].as_slice(), &GO, worth);
            assert!(own.unwrap().is_some(), "{} {at}", film.name);
            run.let_go_by(KEPT * FRAME, worth);
        }
        assert_eq!(made, samples.len(), "{}", film.name);
    }
}
