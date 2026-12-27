//! Streams made by lot, with every tool, compared with what `FFmpeg` makes of them; and streams that are cut, damaged and begun anywhere.

use crate::made::{Form, Maker, PLAIN, theirs};
use crate::{Decoder, Error, Stream};

/// Where a frame is, its sound, and whether it is damaged.
type Own = (u64, Vec<f32>, bool);

fn frames(from: &mut Stream) -> Vec<Own> {
    let mut all = Vec::new();
    while let Some(own) = from.frame().unwrap() {
        all.push((own.at, own.samples.to_vec(), own.is_damaged));
    }
    all
}

/// All frames of a stream that is given in pieces of so many bytes.
fn read(stream: &[u8], piece: usize) -> Vec<Own> {
    let mut own = Stream::new();
    let mut all = Vec::new();
    for piece in stream.chunks(piece) {
        own.push(piece).unwrap();
        all.extend(frames(&mut own));
    }
    own.finish();
    all.extend(frames(&mut own));
    all
}

/// How far two may be apart, next to the loudest sample of a frame (and of 0.01): `FFmpeg` reckons with other roundings,
/// which the levels of high sounds make louder. Seen: 1.2e-6 without them and 5e-4 with them.
const FAR: f32 = 2e-5;
const FAR_IF_HIGH: f32 = 1e-3;

fn loudest(all: impl Iterator<Item = f32>) -> f32 {
    all.map(f32::abs).fold(0.0, f32::max)
}

/// Blocks of a stream made by lot, each wrapped as it is in a stream of the format that is named.
fn stream(form: Form, seed: u64, count: usize) -> Vec<Vec<u8>> {
    let mut maker = Maker::new(form, seed);
    let mut all = Vec::new();
    while all.len() < count {
        let before = maker.clone();
        let block = maker.block();
        let own =
            if form.is_wrapped { maker.wrapped(&[block], true) } else { maker.head(&[block]) };
        // (`FFmpeg` cuts streams of broadcasts at whatever looks like a beginning.)
        if form.is_wrapped && own.windows(2).skip(1).any(|own| own[0] == 0x56 && own[1] >= 0xE0) {
            let lot = maker.lot;
            maker = before;
            maker.lot = lot;
        } else {
            all.push(own);
        }
    }
    all
}

/// Holds a stream made by lot against what `FFmpeg` makes of it, frame by frame; returns where it is too far off.
fn compare(form: Form, seed: u64) -> Vec<String> {
    let own = stream(form, seed, 6).concat();
    let all = read(&own, own.len());
    assert_eq!(all.len(), 6, "{form:?} {seed}");
    let name = format!("{seed}-{}", format!("{form:?}").len());
    let mut theirs = theirs(&name, if form.is_wrapped { "loas" } else { "aac" }, &own);
    if form.has_high && !form.has_sides && form.channels == 1 {
        // (It has two sides for any that could still come to have them.)
        theirs = theirs.as_chunks::<2>().0.iter().map(|own| own[0]).collect();
    }
    assert_eq!(all.iter().map(|own| own.1.len()).sum::<usize>(), theirs.len(), "{form:?} {seed}");
    // (Its two sides begin from silence, ours and the standard's from the sound itself.)
    let first = if form.has_sides { 2 } else { 0 };
    let most = if form.has_high { FAR_IF_HIGH } else { FAR };
    let mut bad = Vec::new();
    for (at, (ours, theirs)) in all.iter().zip(theirs.chunks(all[0].1.len())).enumerate() {
        let far = loudest(ours.1.iter().zip(theirs).map(|(a, b)| a - b));
        let far = far / loudest(theirs.iter().copied()).max(0.01);
        if ours.2 || (at >= first && far > most) {
            bad.push(format!("{form:?} seed {seed} frame {at}: {far} {}", ours.2));
        }
    }
    bad
}

const HIGH: Form = Form { rate: 6, channels: 2, has_high: true, ..PLAIN };
const SIDES: Form = Form { channels: 1, has_sides: true, ..HIGH };

#[test]
fn any_stream_is_as_ffmpeg_has_it() {
    let wrapped = Form { is_wrapped: true, ..PLAIN };
    let shorter = Form { is_shorter: true, ..wrapped };
    let forms = [
        PLAIN,
        wrapped,
        Form { object: 1, ..PLAIN },
        Form { object: 4, ..PLAIN },
        Form { channels: 1, ..PLAIN },
        Form { channels: 0, ..PLAIN },
        HIGH,
        Form { channels: 1, ..HIGH },
        SIDES,
        shorter,
        // (Shorter ones with high sounds are not there: `FFmpeg` leaves the high sounds out.)
        Form { is_wrapped: true, ..SIDES },
    ];
    let mut bad = Vec::new();
    for form in forms {
        let own: Vec<_> = (0..SEEDS).flat_map(|seed| compare(form, seed)).collect();
        bad.extend(own);
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Streams of each form.
const SEEDS: u64 = 20;

/// How strong all of it is.
fn power(all: &[f32]) -> f64 {
    all.iter().map(|own| f64::from(*own) * f64::from(*own)).sum()
}

#[test]
fn noise_is_as_loud_as_that_of_ffmpeg() {
    let form = Form { has_noise: true, ..PLAIN };
    // (Of each stream a few loud bands decide, and by lot they are a little louder or softer. Of many streams that is no more.)
    let mut all = 0.0;
    for seed in 0..32 {
        let own = stream(form, seed, 10).concat();
        let ours: Vec<f32> = read(&own, own.len()).into_iter().flat_map(|own| own.1).collect();
        let theirs = theirs(&format!("noise-{seed}"), "aac", &own);
        assert_eq!(ours.len(), theirs.len());
        let far = loudest(ours.iter().zip(&theirs).map(|(a, b)| a - b));
        assert!(far > 1e-3, "seed {seed}: there is no noise");
        let by = (power(&ours) / power(&theirs)).log10() * 10.0;
        assert!(by.abs() < 3.0, "seed {seed}: {by} dB");
        all += by;
    }
    assert!((all / 32.0).abs() < 0.2, "{} dB", all / 32.0);
}

/// All that a frame has, however it is wrapped.
fn sounds(all: &[Own]) -> Vec<&[f32]> {
    all.iter().map(|own| &own.1[..]).collect()
}

#[test]
fn the_wrapping_makes_no_difference() {
    for form in [PLAIN, Form { has_noise: true, ..PLAIN }, HIGH, SIDES] {
        // (No bytes of a frame depend on where it is.)
        let form = Form { is_wrapped: true, ..form };
        let mut maker = Maker::new(form, 1);
        let blocks: Vec<_> = (0..8).map(|_| maker.block()).collect();
        let plain: Vec<u8> =
            blocks.iter().flat_map(|own| maker.head(std::slice::from_ref(own))).collect();
        let plain = read(&plain, plain.len());
        assert!(plain.len() == 8 && plain.iter().all(|own| !own.2), "{form:?}");
        // Two in each frame, and in those of broadcasts what they are only in the first.
        let two: Vec<u8> = blocks.chunks(2).flat_map(|own| maker.head(own)).collect();
        let one: Vec<u8> = (blocks.chunks(2).enumerate())
            .flat_map(|(at, own)| maker.wrapped(own, at == 0))
            .collect();
        for all in [two, one] {
            let all = read(&all, all.len());
            assert_eq!(sounds(&all), sounds(&plain), "{form:?}");
            assert!(all.chunks(2).all(|own| own[0].0 == own[1].0));
        }
        // As a film has them.
        let mut decoder = Decoder::new(&maker.config().bytes()).unwrap();
        for (block, own) in blocks.iter().zip(&plain) {
            assert_eq!(decoder.frame(&block.clone().bytes()).samples, own.1, "{form:?}");
        }
    }
}

#[test]
fn pieces_make_no_difference() {
    for form in [PLAIN, Form { is_wrapped: true, ..HIGH }] {
        let own = stream(form, 3, 5).concat();
        let whole = read(&own, own.len());
        assert_eq!(whole.len(), 5);
        for piece in [1, 7, 188, 1000] {
            assert_eq!(read(&own, piece), whole, "{piece}");
        }
    }
}

#[test]
fn it_can_begin_anywhere() {
    let lead = Decoder::LEAD;
    for form in [PLAIN, Form { has_noise: true, ..PLAIN }] {
        let own = stream(form, 5, 12);
        let whole = read(&own.concat(), 1 << 20);
        for from in 1..8 {
            // (From the midst of a frame before.)
            let before = &own[from - 1][own[from - 1].len() / 2..];
            let rest = [before, &own[from..].concat()].concat();
            let all = read(&rest, rest.len());
            assert_eq!(sounds(&all[lead..]), sounds(&whole[from + lead..]), "{form:?} {from}");
        }
        // And a decoder that has played something else is as good as a new one.
        let mut decoder = Stream::new();
        decoder.push(&own.concat()).unwrap();
        assert!(decoder.frame().unwrap().is_some());
        decoder.reset();
        decoder.push(&own[6..].concat()).unwrap();
        decoder.finish();
        assert_eq!(frames(&mut decoder), read(&own[6..].concat(), 1 << 20));
    }
}

#[test]
fn it_goes_on_after_what_is_lost() {
    for form in [PLAIN, Form { is_wrapped: true, ..PLAIN }] {
        let own = stream(form, 7, 10);
        let whole = read(&own.concat(), 1 << 20);
        // Part of a frame is not there, and there is something else between two others.
        let cut = &own[2][..own[2].len() / 3];
        let rest = [&own[..2].concat(), cut, &own[3..6].concat(), &[7; 300], &own[6..].concat()];
        let all = read(&rest.concat(), 1 << 20);
        let sounds = sounds(&all);
        assert_eq!(sounds.last(), Some(&&whole[9].1[..]), "{form:?}");
        let found = whole.iter().filter(|own| sounds.contains(&&own.1[..])).count();
        // (That one, and the one after each gap, which has half of the one before.)
        assert!(found >= 6, "{form:?}: {found}");
    }
}

#[test]
fn damage_is_silent_and_says_so() {
    let mut maker = Maker::new(PLAIN, 9);
    let blocks: Vec<_> = (0..12).map(|_| maker.block().bytes()).collect();
    let mut decoder = Decoder::new(&maker.config().bytes()).unwrap();
    let mut damaged = 0u32;
    for (at, block) in blocks.iter().enumerate() {
        // Every third has only its first half.
        let is_cut = at % 3 == 1;
        let own = if is_cut { &block[..block.len() / 2] } else { &block[..] };
        let frame = decoder.frame(own);
        assert_eq!(frame.samples.len(), 2048);
        assert_eq!(frame.is_damaged, is_cut, "{at}");
        damaged += u32::from(is_cut);
        // (No louder than what the others can be.)
        assert!(loudest(frame.samples.iter().copied()) < 4.0);
    }
    assert_eq!(damaged, 4);
    assert!(decoder.frame(&[]).is_damaged);
}

#[test]
fn what_is_not_known_is_refused() {
    // (`ALS`, a rate that is not there, no channels, and nothing.)
    for own in [&[0xF8, 0x9C, 0x12, 0x00][..], &[0x16, 0x90], &[0x12, 0x78], &[]] {
        assert_eq!(Decoder::new(own).unwrap_err(), Error::Unknown, "{own:x?}");
    }
    // As films have it: `esds`, with a thing around another one around another.
    let around = [
        &[0u8, 0, 0, 0, 3, 25, 0, 1, 0, 4, 17, 0x40, 0x15, 0, 0, 0][..],
        &[0; 8],
        &[5, 2, 0x12, 0x10, 6, 1, 2],
    ];
    let mut own = Decoder::new(&around.concat()).unwrap();
    let frame = own.frame(&[]);
    assert_eq!((frame.rate, frame.places.len(), frame.samples.len()), (44_100, 2, 2048));
}
