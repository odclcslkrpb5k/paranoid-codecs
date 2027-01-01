//! Samples made here, of what no program at hand can make: pairs of pictures, fields, and what a sensor saw.
#![expect(clippy::arithmetic_side_effects, reason = "a test, of small numbers")]

use crate::tables::{Code, NEW};
use crate::unfold::Way;
use crate::{Decoder, Error, Info, Kind, Limits, Picture, Room};
use std::sync::atomic::AtomicBool;

/// The transform there (annex E): sums of two, and for each two how far they are from what those around them let one expect.
fn folded(all: &[i32]) -> (Vec<i32>, Vec<i32>) {
    let low: Vec<i32> = all.chunks(2).map(|own| own[0] + own[1]).collect();
    let last = low.len() - 1;
    let high = |own: usize| {
        let leaning = match own {
            0 => -3 * low[0] + 4 * low[1] - low[2],
            _ if own == last => 3 * low[own] - 4 * low[own - 1] + low[own - 2],
            _ => low[own + 1] - low[own - 1],
        };
        all[2 * own] - all[2 * own + 1] + ((leaning + 4) >> 3)
    };
    let high = (0..=last).map(high).collect();
    (low, high)
}

fn across(all: &[i32], width: usize) -> (Vec<i32>, Vec<i32>) {
    let (mut lows, mut highs) = (Vec::new(), Vec::new());
    for line in all.chunks(width) {
        let (low, high) = folded(line);
        lows.extend(low);
        highs.extend(high);
    }
    (lows, highs)
}

fn turned(all: &[i32], width: usize) -> Vec<i32> {
    (0..width).flat_map(|x| all.iter().skip(x).step_by(width).copied()).collect()
}

fn down(all: &[i32], width: usize) -> (Vec<i32>, Vec<i32>) {
    let height = all.len() / width;
    let (low, high) = across(&turned(all, width), height);
    (turned(&low, height / 2), turned(&high, height / 2))
}

/// The four bands of a picture.
pub(crate) fn folds(all: &[i32], width: usize, way: Way) -> [Vec<i32>; 4] {
    let (low, high) = across(all, width);
    let narrow = width / 2;
    if way == Way::Both {
        let ((a, c), (b, d)) = (down(&low, narrow), down(&high, narrow));
        return [a, b, c, d];
    }
    let two = |all: &[i32], sign: i32| -> Vec<i32> {
        let line = |own: &[i32]| -> Vec<i32> {
            (0..narrow).map(|x| own[x + narrow] + sign * own[x]).collect()
        };
        all.chunks(2 * narrow).flat_map(line).collect()
    };
    [two(&low, 1), two(&high, 1), two(&low, -1), two(&high, -1)]
}

/// How a sample is to be written.
#[derive(Clone, Copy)]
struct How {
    format: u16,
    way: Way,
    /// Numbers are how far they are from the one before them.
    is_beside: bool,
    /// Bands say how long they are.
    has_sizes: bool,
}

const PLAIN: How = How { format: 1, way: Way::Both, is_beside: false, has_sizes: true };

fn tag(to: &mut Vec<u8>, tag: i16, value: usize) {
    to.extend(tag.to_be_bytes());
    to.extend(u16::try_from(value).unwrap().to_be_bytes());
}

/// The codes of a band, each line filled up to a multiple of 8, and what is too large for them.
fn coded(band: &[i32], width: usize, is_beside: bool) -> (Vec<u8>, Vec<u8>) {
    let (mut bits, mut large): (Vec<bool>, Vec<u8>) = (Vec::new(), Vec::new());
    let mut put = |own: &Code| bits.extend((0..own.0).rev().map(|bit| (own.1 >> bit) & 1 > 0));
    let sign = |is_less: bool| -> Code { (1, u32::from(is_less), 1, 0) };
    let mut noughts = 0usize;
    let runs = |left: usize| {
        let all = NEW.iter().filter(|own| own.3 == 0 && usize::from(own.2) <= left);
        all.max_by_key(|own| own.2).unwrap()
    };
    for line in band.chunks(width) {
        let mut before = 0;
        for x in 0..width.next_multiple_of(8) {
            let own = line.get(x).copied().unwrap_or(0);
            let value = if is_beside { own - before } else { own };
            before = own;
            if value == 0 {
                noughts += 1;
                continue;
            }
            while noughts > 0 {
                put(runs(noughts));
                noughts -= usize::from(runs(noughts).2);
            }
            let short = value.unsigned_abs().min(255);
            put(NEW.iter().find(|own| own.3 > 0 && u32::from(own.3) == short).unwrap());
            put(&sign(value < 0));
            if short == 255 {
                large.extend(i16::try_from(value).unwrap().to_le_bytes());
            }
        }
    }
    while noughts > 0 {
        put(runs(noughts));
        noughts -= usize::from(runs(noughts).2);
    }
    put(NEW.iter().find(|own| own.3 == 256).unwrap());
    bits.resize(bits.len().next_multiple_of(32), false);
    large.resize(large.len().next_multiple_of(4), 0);
    let bytes = bits.chunks(8).map(|own| own.iter().fold(0, |all, bit| all << 1 | u8::from(*bit)));
    (bytes.collect(), large)
}

/// Writes a band of this number.
fn band(to: &mut Vec<u8>, how: How, number: usize, (own, width): (&[i32], usize)) {
    let (codes, large) = coded(own, width, how.is_beside);
    let mut head = Vec::new();
    tag(&mut head, 51, number);
    tag(&mut head, 53, 1);
    tag(&mut head, 72, if how.is_beside { 18 } else { 2 });
    if !large.is_empty() {
        // (The large ones lie in what may be passed over.)
        tag(&mut head, 75, 12);
        tag(&mut head, 76, 0);
        tag(&mut head, 74, 254);
        tag(&mut head, 0x4000, large.len() / 4);
        head.extend(large);
    }
    tag(&mut head, 55, 0);
    if how.has_sizes {
        tag(to, -0x2000, (head.len() + codes.len()) / 4 + 1);
    }
    to.extend(head);
    to.extend(codes);
    tag(to, 56, 0);
    tag(to, 4, 0x0E0E);
}

/// A sample of 10 bits of one picture or two, each of channels with their width.
fn sample(pictures: &[&[(Vec<i32>, usize)]], how: How) -> Vec<u8> {
    let mut to = Vec::new();
    tag(&mut to, 1, 9);
    tag(&mut to, 10, if pictures.len() > 1 { 2 } else { 0 });
    tag(&mut to, 11, pictures.len());
    tag(&mut to, 12, pictures[0].len());
    if pictures.len() == 1 {
        let (own, width) = &pictures[0][0];
        tag(&mut to, 20, *width);
        tag(&mut to, 21, own.len() / width);
        tag(&mut to, 70, 10);
        tag(&mut to, 84, how.format.into());
    }
    tag(&mut to, 68, usize::from(how.way == Way::Both));
    let less = |own: &[i32]| -> Vec<i32> { own.iter().map(|own| (own + 2) >> 2).collect() };
    for number in 0..pictures[0].len() {
        let width = pictures[0][number].1;
        let first = |own: usize| folds(&pictures[own][number].0, width, how.way);
        let one = first(0);
        let mut bands: Vec<(usize, Vec<i32>, usize)> = Vec::new();
        let (half, quarter, eighth) = (width / 2, width / 4, width / 8);
        let low = if pictures.len() > 1 {
            let other = first(1);
            let two = |sign: i32| -> Vec<i32> {
                other[0].iter().zip(&one[0]).map(|own| own.0 + sign * own.1).collect()
            };
            let far = folds(&two(-1), half, Way::Both);
            let sum = two(1);
            bands.extend((7..).zip(far).map(|(number, own)| (number, own, quarter)));
            bands.extend((10..).zip(other).skip(1).map(|(number, own)| (number, own, half)));
            bands.extend((13..).zip(one).skip(1).map(|(number, own)| (number, own, half)));
            sum
        } else {
            let [low, high @ ..] = one;
            bands.extend((7..).zip(high).map(|(number, own)| (number, own, half)));
            low
        };
        let [low, high @ ..] = folds(&less(&low), half, Way::Both);
        bands.extend((4..).zip(high).map(|(number, own)| (number, own, quarter)));
        let [low, high @ ..] = folds(&low, quarter, Way::Both);
        bands.extend((1..).zip(high).map(|(number, own)| (number, own, eighth)));
        tag(&mut to, 62, number);
        tag(&mut to, 27, eighth);
        tag(&mut to, 28, low.len() / eighth);
        tag(&mut to, 35, 16);
        tag(&mut to, 4, 0x0F0F);
        to.extend(low.iter().flat_map(|own| u16::try_from(*own).unwrap().to_be_bytes()));
        to.resize(to.len().next_multiple_of(4), 0);
        for (number, own, width) in bands {
            band(&mut to, how, number, (&own, width));
        }
    }
    tag(&mut to, 24, 0);
    to
}

/// A channel with an edge that `by` moves, and some noise.
fn channel(width: usize, height: usize, by: usize) -> (Vec<i32>, usize) {
    let mut state = u32::try_from(by + width).unwrap();
    let all = (0..width * height).map(|own| {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let (x, y) = (own % width, own / width);
        let light = if (x + by * 5) % 37 > 20 { 850 } else { 90 + 3 * y };
        i32::try_from(light).unwrap() + i32::try_from(state >> 29).unwrap()
    });
    (all.collect(), width)
}

fn picture(sample: &[u8], which: usize) -> Picture {
    let own = Decoder::new(Limits::default());
    own.picture(sample, which, &AtomicBool::new(false)).unwrap()
}

/// Whether each channel, in the order of the sample, is what it was made of but for `most`.
#[track_caller]
fn is_near(own: &Picture, made: &[(Vec<i32>, usize)], order: [usize; 3], most: i32) {
    assert!(own.complete);
    for (plane, (made, width)) in order.iter().map(|number| &own.planes[*number]).zip(made) {
        assert_eq!((plane.width, plane.samples.len()), (*width, made.len()));
        let far = plane.samples.iter().zip(made).map(|own| (i32::from(*own.0) - own.1).abs());
        let far = far.max().unwrap();
        assert!(far <= most, "{far}");
    }
}

/// What is in the sample: light, red less it, and blue less it.
const LIGHT: [usize; 3] = [0, 2, 1];

fn colours(by: usize) -> Vec<(Vec<i32>, usize)> {
    vec![channel(64, 48, by), channel(32, 48, by + 1), channel(32, 48, by + 2)]
}

#[test]
fn a_picture_comes_back_however_it_is_written() {
    let made = colours(0);
    let plain = picture(&sample(&[&made], PLAIN), 0);
    is_near(&plain, &made, LIGHT, 3);
    let said = Info { pictures: 1, width: 64, height: 48, kind: Kind::Half, ..plain.info };
    assert_eq!(plain.info, said);
    for (is_beside, has_sizes) in [(true, true), (false, false), (true, false)] {
        let own = sample(&[&made], How { is_beside, has_sizes, ..PLAIN });
        assert_eq!(picture(&own, 0), plain);
    }
    let own = picture(&sample(&[&made], How { way: Way::Fields, ..PLAIN }), 0);
    assert!(!own.info.is_progressive);
    is_near(&own, &made, LIGHT, 3);
}

/// The second picture's finest bands come before the first one's.
#[test]
fn of_two_pictures_each_is_itself() {
    let (one, two) = (colours(0), colours(1));
    for way in [Way::Both, Way::Fields] {
        let own = sample(&[&one, &two], How { way, ..PLAIN });
        is_near(&picture(&own, 0), &one, LIGHT, 3);
        is_near(&picture(&own, 1), &two, LIGHT, 3);
        assert_eq!(picture(&own, 0).info.pictures, 2);
    }
    // The sample after it has none.
    let mut own = Vec::new();
    for (own_tag, value) in [(1, 1), (19, 2), (20, 64), (21, 48), (23, 1)] {
        tag(&mut own, own_tag, value);
    }
    assert_eq!(Decoder::new(Limits::default()).info(&own), Err(Error::Second));
}

#[test]
fn what_a_sensor_saw_becomes_its_four_pixels() {
    // The green ones together, red and blue less that, by half, and the green ones' difference.
    let made = [500, 512 + 25, 512 - 15, 512 + 7].map(|own| (vec![own; 32 * 24], 32));
    let own = picture(&sample(&[&made], How { format: 2, ..PLAIN }), 0);
    assert_eq!((own.info.width, own.info.height, own.info.kind), (64, 48, Kind::Sensor));
    for (plane, want) in own.planes.iter().zip([550, 507, 493, 470]) {
        assert!(plane.samples.iter().all(|own| *own == want), "{want} {:?}", plane.samples[0]);
    }
}

/// Of a picture with four planes nothing is left in the next one, which has three and its memory.
#[test]
fn memory_used_again_has_nothing_of_before() {
    let mut room = Room::default();
    room.take(picture(
        &sample(&[&[500; 4].map(|own| (vec![own; 32 * 24], 32))], How { format: 2, ..PLAIN }),
        0,
    ));
    let data = sample(&[&colours(0)], PLAIN);
    let (decoder, go) = (Decoder::new(Limits::default()), AtomicBool::new(false));
    assert_eq!(decoder.picture_in(&data, 0, &go, &mut room).unwrap(), picture(&data, 0));
}

#[test]
fn what_is_damaged_says_so() {
    let made = colours(0);
    let whole = sample(&[&made], PLAIN);
    // Cut anywhere, or changed by lot: less of a picture, which says so if it is cut; or none.
    let all = Decoder::new(Limits::default());
    let go = AtomicBool::new(false);
    for end in (0..whole.len() - 12).step_by(97) {
        if let Ok(own) = all.picture(&whole[..end], 0, &go) {
            assert!(!own.complete, "{end}");
        }
    }
    let mut state = 1u64;
    let mut room = Room::default();
    for _ in 0..600 {
        let mut own = whole.clone();
        for _ in 0..3 {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            own[usize::try_from(state >> 33).unwrap() % whole.len()] = state.to_be_bytes()[1];
        }
        // (In memory that was used before it is the same.)
        let one = all.picture(&own, 0, &go);
        let other = all.picture_in(&own, 0, &go, &mut room);
        assert_eq!(one, other);
        if let Ok(own) = other {
            room.take(own);
        }
    }
}

#[test]
fn limits_hold() {
    let own = sample(&[&colours(0)], PLAIN);
    let plain = Limits::default();
    let go = AtomicBool::new(false);
    let of = |limits| Decoder::new(limits).picture(&own, 0, &go).err();
    let large = Some(Error::TooLarge { width: 64, height: 48 });
    assert_eq!(of(Limits { max_side: 63, ..plain }), large);
    assert_eq!(of(Limits { max_pixels: 64 * 48 - 1, ..plain }), large);
    let work = Decoder::new(plain).work(&own).unwrap();
    assert_eq!(of(Limits { max_side: 64, max_pixels: 64 * 48, max_work: work }), None);
    assert_eq!(of(Limits { max_work: work - 1, ..plain }), Some(Error::WorkLimit));
    let stopped = Decoder::new(plain).picture(&own, 0, &AtomicBool::new(true));
    assert_eq!(stopped, Err(Error::Stopped));
    assert_eq!(Decoder::new(plain).info(&own[..20]), Err(Error::Truncated));
}
