//! Streams made by lot, with every way in which waves are stored, compared with what `FFmpeg` makes of them; and streams that are cut,
//! damaged and begun anywhere.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    reason = "a test: small made streams, where a failure is a test failure"
)]

mod made;

use made::{Couple, ENHANCED, Form, Lot, PLAIN_FORM, Role, theirs};
use paranoid_ac3::{Decoder, Place};

/// A frame that is kept.
#[derive(Clone, Debug, PartialEq)]
struct Own {
    at: u64,
    rate: u32,
    places: Vec<Place>,
    samples: Vec<f32>,
    is_damaged: bool,
}

fn frames(decoder: &mut Decoder) -> Vec<Own> {
    let mut all = Vec::new();
    while let Some(own) = decoder.frame() {
        all.push(Own {
            at: own.at,
            rate: own.rate,
            places: own.places.to_vec(),
            samples: own.samples.to_vec(),
            is_damaged: own.is_damaged,
        });
    }
    all
}

/// All frames of a stream that is given in pieces of so many bytes.
fn read(stream: &[u8], piece: usize) -> Vec<Own> {
    let mut decoder = Decoder::new();
    let mut all = Vec::new();
    for own in stream.chunks(piece) {
        decoder.push(own).unwrap();
        all.extend(frames(&mut decoder));
    }
    decoder.finish();
    all.extend(frames(&mut decoder));
    all
}

fn stream(form: Form, count: usize, lot: &mut Lot) -> Vec<Vec<u8>> {
    (0..count).map(|at| Form { is_start: at == 0, ..form }.frame(lot)).collect()
}

fn sound(all: &[Own]) -> Vec<f32> {
    all.iter().flat_map(|own| own.samples.iter().copied()).collect()
}

fn near(ours: &[f32], theirs: &[f32], what: &str) {
    assert_eq!(ours.len(), theirs.len(), "{what}");
    let most = |all: &mut dyn Iterator<Item = f32>| all.fold(0.0, f32::max);
    let far = most(&mut ours.iter().zip(theirs).map(|(a, b)| (a - b).abs()));
    // (Waves by lot are some tens of times as loud as what is played. `FFmpeg` has six blocks' numbers from tables of 16 bits, which is
    // 1 of 65,536 of them.)
    let loud = most(&mut theirs.iter().map(|own| own.abs())).max(1.0);
    assert!(far / loud < 1.0 / 50_000.0, "{what}: {far} of {loud}");
}

#[test]
fn any_stream_is_as_ffmpeg_has_it() {
    let mut lot = Lot(1);
    for number in 0..200 {
        let form = Form::any(&mut lot);
        let own = stream(form, 4, &mut lot).concat();
        let all = read(&own, own.len());
        assert_eq!(all.len(), 4, "{form:?}");
        assert!(all.iter().all(|own| !own.is_damaged), "{form:?}");
        assert!(all.iter().all(|own| own.places.len() == form.channels()), "{form:?}");
        let theirs = theirs(&format!("any-{number}"), &own, form.is_enhanced);
        near(&sound(&all), &theirs, &format!("{number}: {form:?}"));
    }
}

/// The sound of two frames, and where the lot is after them: where forms that differ took the same ones, the frames have the same waves.
fn two(form: Form, seed: u64) -> (Vec<f32>, u64) {
    let mut lot = Lot(seed);
    let own = stream(form, 2, &mut lot).concat();
    (sound(&read(&own, 999)), lot.0)
}

/// How much more is stored than has to be can be told once a frame, once a block, and for each channel.
#[test]
fn offsets_can_be_told_in_three_ways() {
    let mut compared = 0;
    for seed in 0..30 {
        let of = |offsets| two(Form { mode: 7, has_low: true, offsets, ..ENHANCED }, seed);
        let once = of(0);
        assert!(once.0.iter().any(|own| *own != 0.0));
        for own in [of(1), of(2)].iter().filter(|own| own.1 == once.1) {
            assert_eq!(own.0, once.0, "{seed}");
            compared += 1;
        }
    }
    assert!(compared > 40, "{compared}");
}

/// `FFmpeg` has no enhanced coupling: with levels that are the same it is what plain coupling is.
#[test]
fn enhanced_coupling_is_plain_coupling_with_other_levels() {
    let mut compared = 0;
    for seed in 0..20 {
        for mode in [2, 3, 7] {
            let of = |couple| two(Form { mode, couple, has_more: false, ..ENHANCED }, seed);
            let (plain, fine) = (of(Couple::Plain), of(Couple::Fine));
            assert_ne!(plain.0, of(Couple::Never).0);
            if plain.1 == fine.1 {
                near(&fine.0, &plain.0, &format!("{seed} {mode}"));
                compared += 1;
            }
        }
    }
    assert!(compared > 40, "{compared}");
}

/// Half as many samples a second, which `FFmpeg` does not read.
#[test]
fn rates_can_be_half() {
    let mut lot = Lot(3);
    for (rate, samples) in [(0, 24_000), (1, 22_050), (2, 16_000)] {
        let form = Form { rate, is_half: true, mode: 7, ..ENHANCED };
        let all = read(&stream(form, 3, &mut lot).concat(), 100);
        assert_eq!(all.len(), 3);
        assert!(all.iter().all(|own| own.rate == samples && !own.is_damaged));
    }
}

const MAIN: Form = Form { mode: 7, has_low: true, has_ranges: false, ..ENHANCED };

/// Side and back for the surround of the first frame, as films with eight channels have them (Table E.1.7).
const SIDE_AND_BACK: usize = 0x1A00;

#[test]
fn eight_channels_are_two_frames() {
    let mut lot = Lot(4);
    let more = Form { role: Role::More(Some(SIDE_AND_BACK)), mode: 6, has_low: false, ..MAIN };
    let one = stream(MAIN, 3, &mut lot);
    let other = stream(more, 3, &mut lot);
    let whole: Vec<u8> = one.iter().zip(&other).flat_map(|(a, b)| [&a[..], b].concat()).collect();
    let all = read(&whole, 700);
    assert_eq!(all.len(), 3);
    let places = [
        Place::Left,
        Place::Right,
        Place::Center,
        Place::Low,
        Place::BackLeft,
        Place::BackRight,
        Place::SideLeft,
        Place::SideRight,
    ];
    assert!(all.iter().all(|own| own.places == places && !own.is_damaged));
    near(&sound(&all), &theirs("eight", &whole, true), "eight channels");
}

#[test]
fn another_programme_is_not_heard() {
    let mut lot = Lot(5);
    let one = stream(MAIN, 3, &mut lot);
    let other = stream(Form { role: Role::Other, mode: 2, ..MAIN }, 3, &mut lot);
    let whole: Vec<u8> = one.iter().zip(&other).flat_map(|(a, b)| [&a[..], b].concat()).collect();
    assert_eq!(sound(&read(&whole, 700)), sound(&read(&one.concat(), 700)));
}

/// Noise is by lot in `FFmpeg` as well: it has to be as loud.
#[test]
fn noise_is_as_loud_as_that_of_ffmpeg() {
    let loud = |own: &[f32]| own.iter().map(|own| f64::from(*own).powi(2)).sum::<f64>();
    let empty = Form { is_noisy: true, is_empty: true, has_ranges: false, ..PLAIN_FORM };
    for (name, form, most) in [
        // (Of frames in which no number is stored.)
        ("plain", empty, 0.06),
        ("enhanced", Form { is_enhanced: true, ..empty }, 0.06),
        // (And with high waves that are made of lower ones that are stored, which take turns at being loud.)
        ("extended", Form { is_empty: false, is_enhanced: true, has_more: true, ..empty }, 0.06),
    ] {
        let own = stream(form, 200, &mut Lot(6)).concat();
        let ours = sound(&read(&own, 5000));
        let theirs = theirs(&format!("noise-{name}"), &own, form.is_enhanced);
        assert_eq!(ours.len(), theirs.len());
        let ratio = loud(&ours) / loud(&theirs);
        assert!((ratio - 1.0).abs() < most, "{name}: {ratio}");
        assert_ne!(ours, theirs);
    }
}

#[test]
fn pieces_make_no_difference() {
    let mut lot = Lot(7);
    for _ in 0..10 {
        let form = Form { is_noisy: true, ..Form::any(&mut lot) };
        let own = stream(form, 4, &mut lot);
        let whole = own.concat();
        let all = read(&whole, whole.len());
        let mut at = 0;
        let places: Vec<u64> = own.iter().map(|own| (at, at += own.len() as u64).0).collect();
        assert_eq!(all.iter().map(|own| own.at).collect::<Vec<_>>(), places);
        for piece in [1, 2, 3, 100, 1000] {
            assert!(read(&whole, piece) == all, "{form:?} {piece}");
        }
    }
}

/// From anywhere on a stream is what it is in the whole after as many frames as it says, its noise too.
#[test]
fn it_can_begin_anywhere() {
    let mut lot = Lot(8);
    for form in [PLAIN_FORM, ENHANCED] {
        let own = stream(Form { is_noisy: true, ..form }, 6, &mut lot);
        let all = read(&own.concat(), 4000);
        for from in 1..5 {
            let late = read(&own[from..].concat(), 4000);
            let lead = Decoder::LEAD;
            assert_eq!(late[lead].samples, all[from + lead].samples);
            assert_ne!(late[0].samples, all[from].samples);
        }
        let mut decoder = Decoder::new();
        decoder.push(&own[..3].concat()).unwrap();
        while decoder.frame().is_some() {}
        decoder.reset();
        decoder.push(&own[2..].concat()).unwrap();
        decoder.finish();
        assert_eq!(frames(&mut decoder), read(&own[2..].concat(), 4000));
    }
}

/// Bytes that are none of a stream, before, in and after it; and some that are lost.
#[test]
fn it_goes_on_after_what_is_lost() {
    let mut lot = Lot(9);
    let own = stream(PLAIN_FORM, 6, &mut lot);
    let noise = [vec![0x0B; 50], vec![0x0B, 0x77, 0, 0], (0..90).collect()].concat();
    let whole =
        [&noise[..], &own[0], &own[1], &noise, &own[2], &own[3], &own[4][40..], &own[5]].concat();
    let all = read(&whole, 333);
    let long = |own: &[Vec<u8>]| own.iter().map(|own| own.len() as u64).sum::<u64>();
    let first = noise.len() as u64;
    let places = [
        first,
        first + long(&own[..1]),
        2 * first + long(&own[..2]),
        2 * first + long(&own[..3]),
        whole.len() as u64 - long(&own[5..]),
    ];
    assert_eq!(all.iter().map(|own| own.at).collect::<Vec<_>>(), places);
}

/// Of a frame whose sum is wrong nothing is heard, unless none was ever right.
#[test]
fn a_wrong_sum_is_silent() {
    let mut lot = Lot(10);
    for form in [PLAIN_FORM, ENHANCED] {
        let mut own = stream(form, 4, &mut lot);
        own[2][60] ^= 1;
        let all = read(&own.concat(), 500);
        let damaged: Vec<bool> = all.iter().map(|own| own.is_damaged).collect();
        assert_eq!(damaged, [false, false, true, false]);
        // (The first block still has what is left of the one before.)
        assert!(all[2].samples[2 * 256..].iter().all(|own| *own == 0.0));
        assert!(all[1].samples[2 * 256..].iter().any(|own| *own != 0.0));
        let wrong = stream(Form { is_sum_right: false, ..form }, 3, &mut lot);
        let heard = |own: &Own| !own.is_damaged && own.samples.iter().any(|own| *own != 0.0);
        assert!(read(&wrong.concat(), 500).iter().all(heard));
    }
}

/// Blocks are as loud as the stream asks for, or as they were made.
#[test]
fn loudness_can_be_left_as_it_is() {
    let of = |has_ranges, is_full| {
        let own = stream(Form { has_ranges, ..PLAIN_FORM }, 3, &mut Lot(11)).concat();
        let mut decoder = Decoder::new();
        decoder.set_full_range(is_full);
        decoder.push(&own).unwrap();
        decoder.finish();
        sound(&frames(&mut decoder))
    };
    assert_ne!(of(true, false), of(true, true));
    assert_eq!(of(false, false), of(false, true));
}
