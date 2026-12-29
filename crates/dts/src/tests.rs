//! Streams that the tests make, against what `FFmpeg` hears in them.
#![expect(clippy::arithmetic_side_effects, reason = "tests stop where a number does not fit")]

use crate::filter::{BANDS, Filter};
use crate::made::{Lot, any, quiet};
use crate::made_exact::{Exact, substream};
use crate::made_more::{behind, finer, higher, two};
use crate::{Decoder, Frame, vectors};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What `FFmpeg` hears: samples of 24 bits, those of all channels for a time and then those for the next.
fn heard(stream: &[u8]) -> Vec<i32> {
    play(stream, &["-flags", "+bitexact"])
}

pub(crate) fn play(stream: &[u8], how: &[&str]) -> Vec<i32> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!("paranoid-dts-{}-{own}.dts", std::process::id());
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, stream).unwrap();
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin"])
        .args(how)
        .args(["-f", "dts", "-i"])
        .arg(&path)
        .args(["-f", "s32le", "-c:a", "pcm_s32le", "-"])
        .output()
        .unwrap();
    let _gone = std::fs::remove_file(&path);
    assert!(ended.stderr.is_empty(), "{}", String::from_utf8_lossy(&ended.stderr));
    ended.stdout.as_chunks::<4>().0.iter().map(|own| i32::from_le_bytes(*own) >> 8).collect()
}

/// All frames of a stream, by what is to be done with each.
fn each(stream: &[u8], mut how: impl FnMut(Frame<'_>)) {
    let mut decoder = Decoder::new().unwrap();
    decoder.push(stream).unwrap();
    decoder.finish();
    while let Some(own) = decoder.frame().unwrap() {
        how(own);
    }
}

fn ours(frames: &[Vec<u8>]) -> Vec<i32> {
    let mut all = Vec::new();
    each(&frames.concat(), |own| {
        assert!(!own.is_damaged && own.depth == 24, "{}", own.at);
        all.extend_from_slice(own.samples);
    });
    all
}

/// Where the first difference is, if there is one.
fn differ(one: &[i32], two: &[i32]) -> Option<(usize, i32, i32)> {
    let mut both = one.iter().zip(two).enumerate();
    let own = both.find(|own| own.1.0 != own.1.1).map(|(at, (one, two))| (at, *one, *two));
    own.or_else(|| (one.len() != two.len()).then_some((one.len().min(two.len()), 0, 0)))
}

#[test]
fn anything_sounds_as_it_does_elsewhere() {
    for seed in 1..=40u32 {
        let mut lot = Lot(seed * 7919);
        let mode = usize::try_from(seed % 10).unwrap();
        let low = if lot.one_of(2) { 2 } else { 0 };
        // (All of them as long as the first: `FFmpeg` forgets what came before if one is longer than all before it. No stream has that. And of
        // frames of eight numbers it mixes up those of the low channel that it keeps.)
        let eights = [2, 3, 4, 16][usize::try_from(lot.up_to(3)).unwrap()];
        let frames: Vec<Vec<u8>> =
            (0..6).map(|_| any(&mut lot, mode, low, eights).frame()).collect();
        let (own, theirs) = (ours(&frames), heard(&frames.concat()));
        let first = differ(&own, &theirs);
        assert_eq!(first, None, "{seed}: mode {mode}, low {low}, {} {}", own.len(), theirs.len());
    }
}

/// All that a core can have more: in it, after it, and several of them at once.
#[test]
fn what_a_core_has_more_sounds_as_elsewhere() {
    let mut kinds = [0; 6];
    for seed in 1..=80u32 {
        let mut lot = Lot(seed * 15_485_863);
        // (With the modes that let one more channel behind be there.)
        let mode = [0, 2, 3, 5, 8, 9][usize::try_from(lot.up_to(5)).unwrap()];
        let low = if lot.one_of(2) { 2 } else { 0 };
        let kind = usize::try_from(seed % 6).unwrap();
        let layout = (lot.one_of(3), lot.one_of(2));
        let frames: Vec<Vec<u8>> = (0..4)
            .map(|_| {
                let mut wish = any(&mut lot, mode, low, 2);
                let wish_ = wish.clone();
                let mut parts = Vec::new();
                match kind {
                    0 => wish.after = Some((0, behind(&mut lot, &wish_))),
                    1 => wish.after = Some((6, two(&mut lot, &wish_, layout))),
                    2 => wish.after = Some((2, higher(&mut lot, &wish_, false))),
                    3 => parts.push((0x40, two(&mut lot, &wish_, layout))),
                    _ => {}
                }
                if kind == 4 || kind < 2 && lot.one_of(2) {
                    parts.push((0x20, finer(&mut lot, &wish_)));
                }
                if kind == 5 {
                    parts.push((0x80, higher(&mut lot, &wish_, true)));
                }
                let mut own = wish.frame();
                if !parts.is_empty() {
                    let count = wish.channels.len();
                    own.resize(own.len().next_multiple_of(4), 0);
                    own.extend(substream(&parts, count, (24, 12)));
                    own.resize(own.len().next_multiple_of(4), 0);
                }
                own
            })
            .collect();
        let (mut own, mut count, mut rate) = (Vec::new(), 0, 0);
        each(&frames.concat(), |frame| {
            assert!(!frame.is_damaged);
            own.extend_from_slice(frame.samples);
            (count, rate) = (frame.places.len(), frame.rate);
        });
        let usual = crate::core::speakers(mode).len() + usize::from(low > 0);
        assert_eq!(count > usual, [0, 1, 3].contains(&kind), "{seed} {kind}");
        assert_eq!(rate, if kind == 2 || kind == 5 { 96_000 } else { 48_000 }, "{seed}");
        let theirs = heard(&frames.concat());
        let first = differ(&own, &theirs);
        assert_eq!(first, None, "{seed}: {kind} {mode} {low} {} {}", own.len(), theirs.len());
        kinds[kind] += 1;
    }
    assert!(kinds.iter().all(|own| *own > 10), "{kinds:?}");
}

/// A low channel of half as many samples, which `FFmpeg` only makes in numbers with a point.
#[test]
fn a_slow_low_channel_sounds_nearly_as_elsewhere() {
    let mut lot = Lot(4242);
    let frames: Vec<Vec<u8>> = (0..6)
        .map(|_| {
            let mut own = quiet(0, 1, &[2, 2]);
            own.low_scale = 90;
            own.lows.iter_mut().flatten().for_each(|own| *own = small(lot.up_to(120)) - 60);
            own.frame()
        })
        .collect();
    let own = ours(&frames);
    let theirs = play(&frames.concat(), &["-cpuflags", "0"]);
    assert_eq!(own.len(), theirs.len());
    let far = own.iter().zip(&theirs).map(|(one, two)| (one - two).abs()).max().unwrap();
    let loud = own.iter().map(|own| own.abs()).max().unwrap();
    let at = own.iter().zip(&theirs).position(|(one, two)| (one - two).abs() > 3);
    assert!(far < 4 && loud > 1 << 17, "{far} {loud} {at:?}");
}

fn small(own: u32) -> i32 {
    i32::try_from(own).unwrap()
}

/// What a frame without loss is to be: with a core of a kind, or without.
fn exact(lot: &mut Lot, mode: Option<usize>, low: u32, samples: u32) -> Exact {
    let all: &[&[u32]] =
        &[&[0, 1, 2, 3, 4, 5], &[1, 2], &[0], &[1, 2, 5], &[0, 1, 2, 7, 8, 5, 9, 10]];
    let mut sets = vec![all[usize::try_from(lot.up_to(4)).unwrap()].to_vec()];
    let mut core = Vec::new();
    let has_halves = mode.is_none() && lot.one_of(3);
    if let Some(mode) = mode {
        core = crate::core::speakers(mode).to_vec();
        core.extend((low > 0).then_some(5));
        core.sort_unstable();
        sets = vec![core.clone()];
    }
    if !sets[0].contains(&7) && lot.one_of(2) {
        sets.push(vec![7, 8]);
        if lot.one_of(2) {
            sets.extend((!sets[0].contains(&6)).then(|| vec![6]));
        }
    }
    let piece = if lot.one_of(2) { 8 } else { 5 + lot.up_to(2) };
    let rate = if has_halves {
        14
    } else if mode.is_none() && lot.one_of(2) {
        13
    } else {
        12
    };
    let room = [16, 20, 24][usize::try_from(lot.up_to(2)).unwrap()];
    Exact { sets, core, has_halves, piece, pieces: samples >> piece, rate, room }
}

/// Sound without loss, of any kind: with a core and without.
#[test]
fn what_is_exact_is_as_elsewhere() {
    let mut whole = 0;
    for seed in 1..=60u32 {
        let mut lot = Lot(seed * 104_729);
        let mode = (seed % 3 > 0).then(|| usize::try_from(lot.up_to(9)).unwrap());
        let low = if lot.one_of(2) { 2 } else { 0 };
        let samples = if mode.is_some() || lot.one_of(2) { 512 } else { 1024 };
        let kind = exact(&mut lot, mode, low, samples);
        let mut frames = Vec::new();
        for _ in 0..4 {
            let mut own = Vec::new();
            if let Some(mode) = mode {
                own = any(&mut lot, mode, low, 2).frame();
            }
            own.extend(kind.substream(&mut lot));
            own.resize(own.len().next_multiple_of(4), 0);
            frames.push(own);
        }
        let theirs = heard(&frames.concat());
        let mut own = Vec::new();
        each(&frames.concat(), |frame| {
            assert!(!frame.is_damaged, "{seed} {} {kind:?}", frame.at);
            whole += u32::from(frame.is_lossless);
            own.extend(frame.samples.iter().map(|own| own << (24 - frame.depth)));
        });
        let first = differ(&own, &theirs);
        assert_eq!(first, None, "{seed}: {} {} {kind:?}", own.len(), theirs.len());
    }
    assert!(whole > 200, "{whole}");
}

/// The samples that a number of 2^20 in a band makes, one time after the other.
fn wave(band: usize) -> Vec<f64> {
    let mut filter = Filter::new();
    let mut now = [0; BANDS];
    now[band] = 1 << 20;
    let mut all = filter.sound(&now, true).to_vec();
    for _ in 0..16 {
        all.extend(filter.sound(&[0; BANDS], true));
    }
    all.into_iter().map(f64::from).collect()
}

/// What numbers each of some bands had, by the sound of one channel. What the first look finds is taken out of the sound, and what is left
/// is looked at again: bands that are not told apart wholly do no harm then.
fn numbers(sound: &[i32], waves: &[&[f64]]) -> Vec<Vec<f64>> {
    let mut left: Vec<f64> = sound.iter().copied().map(f64::from).collect();
    let mut all = vec![vec![0.0; sound.len() / BANDS]; waves.len()];
    for _ in 0..3 {
        let mut next = left.clone();
        for (wave, all) in waves.iter().zip(&mut all) {
            let whole: f64 = wave.iter().map(|own| own * own).sum();
            for (time, to) in all.iter_mut().enumerate() {
                let own = left[time * BANDS..].iter().zip(*wave);
                let own = own.map(|(one, two)| one * two).sum::<f64>() / whole;
                *to += own * f64::from(1 << 20);
                for (to, wave) in next[time * BANDS..].iter_mut().zip(*wave) {
                    *to -= wave * own;
                }
            }
        }
        left = next;
    }
    all
}

fn whole(own: f64) -> i32 {
    format!("{own:.0}").parse().unwrap()
}

/// The numbers that the specification leaves out are those that `FFmpeg` plays: the tables are made by this, and each is read out of the
/// sound of a stream that has nothing else.
#[test]
fn numbers_that_no_one_printed_are_those_that_are_played() {
    let waves: Vec<Vec<f64>> = (0..BANDS).map(wave).collect();
    let silence = || quiet(0, 0, &[2]);
    let end = || vec![silence().frame(); 2];

    // Bands made of vectors: 30 at a time, each with a vector of its own. (Two parts, as 32 numbers are one part of four times eight.)
    let mut frames = Vec::new();
    for first in (0..1024u32).step_by(30) {
        let mut own = quiet(0, 0, &[4]);
        own.channels[0].bands = BANDS;
        own.channels[0].vectors = 2;
        for (band, to) in own.channels[0].parts[0].iter_mut().enumerate().skip(2) {
            to.vector = (first + u32::try_from(band - 2).unwrap()).min(1023);
            // 131826.
            to.scales[0] = 91;
        }
        frames.push(own.frame());
    }
    let count = frames.len();
    frames.extend(end());
    let sound = heard(&frames.concat());
    let mut same = vec![differ(&ours(&frames), &sound)];
    let scale = f64::from(crate::numbers::SCALES_SEVEN[91]);
    let loud: Vec<&[f64]> = waves.iter().skip(2).map(|own| &own[..]).collect();
    let found = numbers(&sound, &loud);
    let mut high = Vec::new();
    for at in 0..1024 {
        let own = &found[at % 30][at / 30 * 32..][..32];
        let own = own.iter().map(|own| own * 16.0 / scale);
        high.extend(own.map(|own| {
            assert!((own - own.round()).abs() < 0.02, "{at} {own}");
            whole(own)
        }));
    }
    assert!(count > 34);

    // What is foretold: a number of 2^20 or so, and then nothing but what follows of it.
    let mut frames = Vec::new();
    for first in (0..4096u32).step_by(2) {
        let mut own = quiet(0, 0, &[1, 1]);
        let channel = &mut own.channels[0];
        (channel.bands, channel.vectors) = (BANDS, BANDS);
        for to in channel.parts[0].iter_mut().step_by(16) {
            // About 220000: two at once are not so loud that the filter leaves out bits, however much what follows grows.
            (to.size, to.scales[0], to.levels) = (18, 75, vec![0; 8]);
            to.levels[7] = 16_000;
        }
        for (at, to) in (first..).zip(channel.parts[1].iter_mut().step_by(16)) {
            to.foretold = Some(at);
        }
        frames.push(own.frame());
    }
    frames.extend(end());
    let sound = heard(&frames.concat());
    same.push(differ(&ours(&frames), &sound));
    // (Nothing was cut off.)
    assert!(sound.iter().all(|own| own.unsigned_abs() < 1 << 23));
    let loud: Vec<&[f64]> = waves.iter().step_by(16).map(|own| &own[..]).collect();
    let found = numbers(&sound, &loud);
    let mut past = Vec::new();
    for at in 0..4096 {
        // (They were whole.)
        let own = found[at % 2][at / 2 * 16..][..16].iter().map(|own| own.round());
        let own: Vec<f64> = own.collect();
        let first = own[7];
        let mut by = [0.0; 4];
        for next in 0..4 {
            // (Those before it that are foretold themselves.)
            let known: f64 = (0..next).map(|own_| by[own_] * own[7 + next - own_]).sum();
            let by_ = (own[8 + next] * 8192.0 - known) / first;
            assert!((by_ - by_.round()).abs() < 0.25, "{at} {next} {by_} {own:.1?}");
            by[next] = by_.round();
        }
        past.extend(by.map(whole));
    }

    // The low channel: one number as large as there can be.
    let mut own = quiet(0, 2, &[2]);
    own.lows[0][0] = 127;
    let mut frames = vec![own.frame()];
    frames.extend(vec![quiet(0, 2, &[2]).frame(); 2]);
    let sound = heard(&frames.concat());
    same.push(differ(&ours(&frames), &sound));
    let low: Vec<i32> = sound.as_chunks::<2>().0.iter().take(512).map(|own| own[1]).collect();
    // (It is 1 less than 2^23, so that large ones lost 1.)
    let low: Vec<i32> = low.iter().map(|own| own + i32::from(*own > 1 << 22)).collect();

    if let Some(to) = option_env!("PARANOID_DTS_TABLES") {
        let all = [&high, &past, &low].map(|own| format!("{own:?}\n"));
        std::fs::write(to, all.concat()).unwrap();
    }
    for (at, own) in high.as_chunks::<32>().0.iter().enumerate() {
        assert_eq!(vectors::high(at).unwrap().map(i32::from), *own, "{at}");
    }
    for (at, own) in past.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(vectors::past(at).unwrap().map(i32::from), *own, "{at}");
    }
    assert_eq!(vectors::LOW_WINDOW, low[..]);
    // (What was read out of the sound could be a little wrong: this could not.)
    assert_eq!(same, [None; 3]);
}

#[test]
fn what_is_damaged_is_silent_and_as_long() {
    let mut lot = Lot(77);
    let frames: Vec<Vec<u8>> = (0..3).map(|_| any(&mut lot, 9, 2, 6).frame()).collect();
    let mut decoder = Decoder::new().unwrap();
    for own in &frames {
        for cut in (20..own.len() - 8).step_by(97) {
            assert_eq!(decoder.whole(&own[..cut]), Ok(None));
            assert!(decoder.own.iter().all(|own| *own == 0));
            let long = (usize::from(own[4] & 1) << 6 | usize::from(own[5] >> 2)) + 1;
            assert_eq!(decoder.own.len(), long * 32 * 6);
        }
    }
    assert_eq!(decoder.whole(&frames[0][..9]), Ok(None));
    assert!(decoder.own.is_empty() && decoder.places.is_empty());
    // (What came before does not matter after it.)
    decoder.whole(&frames[0]).unwrap().unwrap();
    assert_eq!(decoder.own, ours(&frames[..1]));
}

/// Streams are the same in all forms, and wherever they are cut.
#[test]
fn forms_and_cuts_change_nothing() {
    let mut lot = Lot(123);
    let frames: Vec<Vec<u8>> = (0..4).map(|_| any(&mut lot, 9, 2, 2).frame()).collect();
    let whole = ours(&frames);
    let mut forms: [Vec<u8>; 4] = Default::default();
    forms[0] = frames.concat();
    forms[1] = forms[0].as_chunks::<2>().0.iter().flat_map(|own| [own[1], own[0]]).collect();
    for own in &frames {
        let mut bits = crate::bits::Bits::new(own);
        while bits.at < own.len() * 8 {
            // (As numbers of 16 bits are that are less than 0 or not.)
            let own = i16::try_from(bits.signed(14)).unwrap();
            forms[2].extend(own.to_be_bytes());
            forms[3].extend(own.to_le_bytes());
        }
    }
    for (form, own) in forms.iter().enumerate() {
        for long in [1, 7, 100, 5000] {
            let mut decoder = Decoder::new().unwrap();
            let (mut all, mut places) = (Vec::new(), Vec::new());
            let mut parts = own.chunks(long);
            loop {
                while let Some(own) = decoder.frame().unwrap() {
                    all.extend_from_slice(own.samples);
                    places.push(own.at);
                }
                let Some(own) = parts.next() else { break };
                decoder.push(own).unwrap();
                if parts.len() == 0 {
                    decoder.finish();
                }
            }
            assert!(all == whole, "{form} {long} {} {}", all.len(), whole.len());
            assert_eq!((places.len(), places[0]), (4, 0));
        }
    }
}

/// One of three packets is spoiled: that one says so and is silent, and the others are heard.
#[test]
fn a_damaged_packet_says_so() {
    let mut lot = Lot(78);
    let mut frames: Vec<Vec<u8>> = (0..3).map(|_| any(&mut lot, 2, 0, 2).frame()).collect();
    frames[1].iter_mut().skip(40).for_each(|own| *own = 0);
    let mut all = Vec::new();
    each(&frames.concat(), |frame| {
        let is_silent = frame.samples.iter().all(|own| *own == 0);
        all.push((frame.is_damaged, is_silent, frame.places.len(), frame.samples.is_empty()));
    });
    assert_eq!(all, [(false, false, 2, false), (true, true, 2, false), (false, false, 2, false)]);
}
