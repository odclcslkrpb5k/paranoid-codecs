//! Streams made by lot, with every way in which bands are stored, compared with what `FFmpeg` makes of them; and streams that are
//! cut, damaged and begun anywhere.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    reason = "a test: small made streams, where a failure is a test failure"
)]

mod made;

use made::{Form, Lot, theirs};
use paranoid_mpa::Decoder;

/// Where a frame is, its sound, and whether it is damaged.
type Own = (u64, Vec<f32>, bool);

fn frames(decoder: &mut Decoder) -> Vec<Own> {
    let mut all = Vec::new();
    while let Some(own) = decoder.frame() {
        all.push((own.at, own.samples.to_vec(), own.is_damaged));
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

/// The first frames of a kind, some of which are damaged by `Form::sum`.
fn stream(form: Form, count: usize, lot: &mut Lot) -> Vec<Vec<u8>> {
    (0..count).map(|_| form.frame(lot)).collect()
}

fn near(ours: &[f32], theirs: &[f32], what: &str) {
    assert_eq!(ours.len(), theirs.len(), "{what}");
    let most = |all: &mut dyn Iterator<Item = f32>| all.fold(0.0, f32::max);
    let far = most(&mut ours.iter().zip(theirs).map(|(a, b)| (a - b).abs()));
    // (32 bands of any sound are some tens of times as loud as what is played. Half a step of 16 bits: `FFmpeg` rounds the bands to
    // 23 bits, and the standard allows for four times as much. From the ISO's own streams this decoder is a hundredth of a step away.)
    let loud = most(&mut theirs.iter().map(|own| own.abs())).max(1.0);
    assert!(far / loud < 1.0 / 2.0 / 32768.0, "{what}: {far} of {loud}");
}

const LAYER_TWO: Form = Form { layer: 2, is_one: true, speed: 10, rate: 1, mode: 0, sum: 1 };

#[test]
fn any_stream_is_as_ffmpeg_has_it() {
    let mut lot = Lot(1);
    for number in 0..80 {
        let form = Form::any(&mut lot);
        let own = stream(form, 5, &mut lot).concat();
        let all = read(&own, own.len());
        assert_eq!(all.len(), 5, "{form:?}");
        assert!(all.iter().all(|own| !own.2), "{form:?}");
        let ours: Vec<f32> = all.into_iter().flat_map(|own| own.1).collect();
        near(&ours, &theirs(&format!("any-{number}"), &own, form.layer), &format!("{form:?}"));
    }
}

/// Every table, with every speed that has it.
#[test]
fn every_speed_and_rate_of_layer_two() {
    let mut lot = Lot(2);
    for (is_one, rate, mode) in
        [(true, 0, 3), (true, 1, 3), (true, 2, 3), (false, 1, 1), (true, 2, 1)]
    {
        for speed in 1..=if is_one && mode == 3 { 10 } else { 14 } {
            let form = Form { layer: 2, is_one, speed, rate, mode, sum: 0 };
            if is_one && mode != 3 && (speed < 4 || speed == 5) {
                continue;
            }
            let own = stream(form, 3, &mut lot).concat();
            let ours: Vec<f32> = read(&own, 100).into_iter().flat_map(|own| own.1).collect();
            let name = format!("speed-{is_one}-{rate}-{mode}-{speed}");
            near(&ours, &theirs(&name, &own, 2), &format!("{form:?}"));
        }
    }
}

#[test]
fn pieces_make_no_difference() {
    let mut lot = Lot(3);
    for _ in 0..10 {
        let form = Form::any(&mut lot);
        let own = stream(form, 4, &mut lot);
        let whole = own.concat();
        let all = read(&whole, whole.len());
        let mut at = 0;
        let places: Vec<u64> = own.iter().map(|own| (at, at += own.len() as u64).0).collect();
        assert_eq!(all.iter().map(|own| own.0).collect::<Vec<_>>(), places);
        for piece in [1, 2, 3, 100, 1000] {
            assert!(read(&whole, piece) == all, "{form:?} {piece}");
        }
    }
}

/// Bytes that are none of a stream, before, in and after it; and some that are lost.
#[test]
fn it_goes_on_after_what_is_lost() {
    let mut lot = Lot(4);
    let own = stream(LAYER_TWO, 7, &mut lot);
    let noise = [vec![0xFF; 50], vec![0xFF, 0xFD, 0xA4, 0], (0..90).collect()].concat();
    let whole =
        [&noise[..], &own[0], &own[1], &noise, &own[2], &own[3], &own[4][40..], &own[5], &own[6]]
            .concat();
    let all = read(&whole, 333);
    let long = |own: &[Vec<u8>]| own.iter().map(|own| own.len() as u64).sum::<u64>();
    let from = 2 * noise.len() as u64;
    let first = noise.len() as u64;
    let places = [first, first + long(&own[..1]), from + long(&own[..2]), from + long(&own[..3])];
    assert_eq!(all[..4].iter().map(|own| own.0).collect::<Vec<_>>(), places);
    // (The first bytes of the fifth are lost: the others are none. What comes before is not made of it.)
    assert_eq!(all[all.len() - 1].0, whole.len() as u64 - long(&own[6..]));
    assert_eq!(all.len(), 6);
    let last = read(&own[5..].concat(), 1 << 20);
    assert_eq!(all[5].1, last[1].1);
}

/// Of a frame whose sum is wrong nothing is heard, unless it was never right.
#[test]
fn a_wrong_sum_is_silent() {
    let mut lot = Lot(5);
    let mut own = stream(LAYER_TWO, 4, &mut lot);
    own[2][8] ^= 1;
    let all = read(&own.concat(), 500);
    assert_eq!(all.iter().map(|own| own.2).collect::<Vec<_>>(), [false, false, true, false]);
    // (The filter has some 500 samples of the frame before.)
    assert!(all[2].1[2 * 512..].iter().all(|own| *own == 0.0));
    assert!(all[1].1[2 * 512..].iter().any(|own| *own != 0.0));
    let wrong = stream(Form { sum: 2, ..LAYER_TWO }, 3, &mut lot);
    assert!(
        read(&wrong.concat(), 500).iter().all(|own| !own.2 && own.1.iter().any(|own| *own != 0.0))
    );
}

/// From anywhere on a stream is what it is in the whole after as many frames as it says.
#[test]
fn it_can_begin_anywhere() {
    let mut lot = Lot(6);
    for layer in [1, 2] {
        let own = stream(Form { layer, ..LAYER_TWO }, 8, &mut lot);
        let all = read(&own.concat(), 700);
        let mut decoder = Decoder::new();
        decoder.push(&own.concat()).unwrap();
        frames(&mut decoder);
        decoder.reset();
        decoder.push(&own[3..].concat()).unwrap();
        decoder.finish();
        let late = frames(&mut decoder);
        assert_eq!((late.len(), late[0].0), (5, 0));
        assert_ne!(late[0].1, all[3].1);
        assert_eq!(late[Decoder::LEAD].1, all[3 + Decoder::LEAD].1);
    }
}

#[test]
fn one_frame_is_enough_if_no_more_come() {
    let own = LAYER_TWO.frame(&mut Lot(7));
    let mut decoder = Decoder::default();
    decoder.push(&own).unwrap();
    assert!(decoder.frame().is_none());
    decoder.finish();
    assert_eq!(decoder.frame().map(|own| (own.rate, own.channels)), Some((48_000, 2)));
    assert!(decoder.frame().is_none());
    // Without its last byte it is none.
    decoder.reset();
    decoder.push(&own[..own.len() - 1]).unwrap();
    decoder.finish();
    assert!(decoder.frame().is_none());
    // MP3 is not read, but told.
    let third = [vec![0xFF, 0xFB, 0x90, 0], vec![0; 413]].concat();
    decoder.push(&third.repeat(3)).unwrap();
    decoder.finish();
    assert_eq!((decoder.frame().is_none(), decoder.skipped()), (true, 3));
}
