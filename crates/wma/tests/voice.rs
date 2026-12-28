//! Streams of WMA Voice by lot, against what `FFmpeg` hears in them. (How they are written is in `made/speech.rs`.)
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made sound, where a failure is a test failure"
)]

mod made;
#[expect(dead_code, reason = "its packets are those of other kinds")]
#[path = "made/packed.rs"]
mod packed;
#[path = "made/speech.rs"]
mod speech;

use made::{Lot, Stream, heard};
use paranoid_wma::{Decoder, Error, Format};
use speech::{Speech, drawn};

/// Without what makes it smooth: `FFmpeg` 8 does not do that as it did before.
fn plan() -> Speech {
    Speech {
        rate: 8000,
        flags: 0,
        align: 700,
        is_joint: false,
        kinds: (0..17).collect(),
        count: 200,
        has_more: false,
        music: None,
    }
}

/// The sound of each packet, how much of it is of before, and the sound of the end.
fn packets(stream: &Stream) -> Vec<(Vec<f32>, usize)> {
    let mut decoder = Decoder::new(&stream.format()).unwrap();
    assert_eq!((decoder.channels(), decoder.speakers(), decoder.lead()), (1, 0, 0));
    let mut all = Vec::new();
    for (at, own) in stream.packets().enumerate() {
        assert!(decoder.begins(own));
        let own = decoder.frame(own).unwrap();
        assert!(!own.is_damaged && !own.is_partial, "{at}");
        all.push((own.samples.to_vec(), own.early));
    }
    let own = decoder.finish().unwrap();
    assert!(!own.is_damaged && !own.is_partial, "at the end");
    all.push((own.samples.to_vec(), own.early));
    all
}

fn sound(stream: &Stream) -> Vec<f32> {
    packets(stream).into_iter().flat_map(|own| own.0).collect()
}

/// Writes a stream, and hears it as `FFmpeg` does.
fn same(name: &str, lot: u32, plan: &Speech) {
    let stream = drawn(&mut Lot(lot), plan);
    let own = sound(&stream);
    let wanted = heard(name, &stream);
    if !plan.has_more {
        assert_eq!(own.len(), plan.count * 480);
    }
    // (What it makes of the last three frames is not what they are.)
    assert!(own.len().abs_diff(wanted.len()) <= 480, "{name}: {} of {}", own.len(), wanted.len());
    let least = own.len().min(wanted.len()) - 480;
    assert!(least > plan.count * 240);
    let (mut now, mut most, mut howls) = (0.0f32, 0.0f32, 0);
    for (at, (own, wanted)) in own[..least].chunks(480).zip(wanted[..least].chunks(480)).enumerate()
    {
        // (What was before rings on.)
        let before = std::mem::take(&mut now);
        now = wanted.iter().fold(0.0f32, |all, own| all.max(own.abs()));
        let loud = now.max(before);
        let off = own.iter().zip(wanted).fold(0.0f32, |all, (own, two)| all.max((own - two).abs()));
        // (What filters near to howling make of the last digit is more.)
        howls += usize::from(off > loud * 1e-3 + 1e-6);
        assert!(off <= loud * 2e-2 + 1e-6, "{name}: {at} is {off} off, of {loud}");
        most = most.max(loud);
    }
    assert!(howls <= plan.count / 50, "{name}: {howls} of them");
    assert!(most > 1e-3, "{name} is silent");
}

#[test]
fn each_kind_of_frame() {
    for (rate, flags) in [(8000, 0), (11_025, 0x4000), (16_000, 0x1000), (22_050, 0x5000)] {
        for kind in 0..17u32 {
            let own = usize::try_from(kind).unwrap();
            let plan = Speech { rate, flags, kinds: vec![1, 0, own, own], count: 60, ..plan() };
            same(&format!("kind-{rate}-{kind}"), 40 + kind, &plan);
        }
    }
}

/// Now and then a frame has no place for a pulse, and the next takes one that is from before it.
#[test]
fn pulses_that_come_again() {
    for lot in 1..5 {
        let plan = Speech { kinds: vec![2, 2, 0], count: 400, ..plan() };
        same(&format!("again-{lot}"), lot, &plan);
    }
}

#[test]
fn all_of_them() {
    for (at, flags) in (0..).zip([0, 0x1000, 0x2000, 0x3000, 0x4000, 0x7000]) {
        for is_joint in [false, true] {
            let rate = if flags & 0x1000 == 0 { 8000 } else { 16_000 };
            let plan = Speech { rate, flags, is_joint, ..plan() };
            same(&format!("all-{flags}-{is_joint}"), 100 + at, &plan);
        }
    }
}

/// Fewer samples than three frames have, bits that nobody knows, and more in a packet than its first six bits can say.
#[test]
fn what_three_frames_can_say() {
    for align in [500, 4000, 16_000] {
        for is_joint in [false, true] {
            let plan = Speech { align, is_joint, count: 400, has_more: true, ..plan() };
            same(&format!("says-{align}-{is_joint}"), 7, &plan);
        }
    }
}

/// What makes a voice smooth does little where there is only noise that no bits tell of: that is as in `FFmpeg` still, with the filter for the
/// lowest sounds, which no real file has.
#[test]
fn smooth_where_it_is_still() {
    // (Of sixteen levels, from the ninth on.)
    for flags in [0x01, 0x401, 0x481, 0x1781] {
        let plan = Speech { flags, kinds: vec![0], ..plan() };
        same(&format!("still-{flags}"), 9, &plan);
    }
}

/// All else of it is as in the sound that `FFmpeg`'s own tests hold it to, from before it changed: that is in the README. Here are some
/// samples of what was made when it was.
#[test]
fn smooth() {
    for (flags, wanted) in WANTED {
        let plan = Speech { flags, kinds: (1..17).collect(), ..plan() };
        let own = sound(&drawn(&mut Lot(3), &plan));
        let own: Vec<f32> = own.iter().skip(5000).step_by(9973).take(8).copied().collect();
        for (one, two) in own.iter().zip(wanted) {
            assert!((one - two).abs() < 2e-5, "{flags:#x}: {own:?}");
        }
    }
}

/// After two packets all is nearly as it is from the start, and `early` says when it is to be heard.
#[test]
fn from_any_packet_on() {
    let stream =
        drawn(&mut Lot(5), &Speech { flags: 0x4D, align: 300, kinds: (1..17).collect(), ..plan() });
    let all = packets(&stream);
    let own: Vec<&[u8]> = stream.packets().collect();
    // When the first three frames begin that begin in each packet.
    let mut done = 0;
    let begins: Vec<usize> = all
        .iter()
        .map(|(own, early)| {
            let begin = done + early;
            done += own.len();
            begin
        })
        .collect();
    let whole: Vec<f32> = all.iter().flat_map(|own| own.0.clone()).collect();
    let mut decoder = Decoder::new(&stream.format()).unwrap();
    for from in 1..own.len() - 4 {
        decoder.reset();
        for at in from..from + 4 {
            let own = decoder.frame(own[at]).unwrap();
            assert!(!own.is_damaged);
            let begin = begins[at] - own.early;
            let wanted = &whole[begin..begin + own.samples.len()];
            if at >= from + 2 {
                let square = |own: f32| f64::from(own) * f64::from(own);
                let off: f64 = own.samples.iter().zip(wanted).map(|(a, b)| square(a - b)).sum();
                let loud: f64 = wanted.iter().map(|own| square(*own)).sum();
                assert!(off < loud * 0.05, "from {from} at {at}: {off} of {loud}");
            }
        }
    }
}

#[test]
fn what_is_missing_is_silent() {
    let stream = drawn(&mut Lot(6), &Speech { flags: 0x4D, ..plan() });
    let all = packets(&stream);
    let own: Vec<&[u8]> = stream.packets().collect();
    let mut decoder = Decoder::new(&stream.format()).unwrap();
    for (at, own) in own.iter().enumerate().filter(|own| own.0 != 7) {
        let own = decoder.frame(own).unwrap();
        assert_eq!(own.is_damaged, at == 8, "{at}");
        if at == 8 {
            // Of what began in the packet that is not there, this one has the end.
            assert_eq!((own.samples.len(), own.early), (all[8].0.len(), 480));
            assert!(own.samples[..480].iter().all(|own| own.to_bits() == 0));
            assert!(own.samples[480..].iter().any(|own| own.abs() > 1e-3));
        }
    }
    // One that is empty was lost, and one that is cut has not all of it.
    decoder.reset();
    assert!(!decoder.frame(own[0]).unwrap().is_damaged);
    assert!(decoder.frame(&[]).unwrap().is_damaged);
    decoder.reset();
    assert!(decoder.frame(&own[0][..200]).unwrap().is_damaged);
}

/// Nobody has published how music is stored in it.
#[test]
fn music_is_silent_and_said() {
    let stream = drawn(&mut Lot(8), &Speech { music: Some(50), ..plan() });
    let mut decoder = Decoder::new(&stream.format()).unwrap();
    let (mut count, mut parts) = (0, 0);
    for own in stream.packets() {
        let own = decoder.frame(own).unwrap();
        assert!(!own.is_damaged);
        parts += usize::from(own.is_partial);
        count += own.samples.len();
    }
    let own = decoder.finish().unwrap();
    parts += usize::from(own.is_partial);
    assert_eq!((count + own.samples.len(), parts), (200 * 480, 4));
}

#[test]
fn what_is_not_known_is_refused() {
    let stream = drawn(&mut Lot(1), &plan());
    let good = stream.format();
    let is_refused = |own: &Format<'_>| Decoder::new(own).err() == Some(Error::Unknown);
    assert!(!is_refused(&good));
    assert!(is_refused(&Format { channels: 2, ..good }));
    assert!(is_refused(&Format { rate: 7999, ..good }));
    assert!(is_refused(&Format { rate: 44_100, ..good }));
    assert!(is_refused(&Format { align: 0, ..good }));
    assert!(is_refused(&Format { extra: &good.extra[..45], ..good }));
    let with = |at: usize, own: u8| {
        let mut extra = good.extra.to_vec();
        extra[at] = own;
        is_refused(&Format { extra: &extra, ..good })
    };
    // It can be made smooth in twelve strengths.
    assert!(!with(18, 0x2D) && with(18, 0x31));
    // Of the kinds of frames too many have codes of the same length.
    assert!(with(22, 0) && with(23, 0xFF));
}

/// Samples of 5,000 on, and of each 9,973rd after it.
const WANTED: [(u32, [f32; 8]); 4] = [
    (
        0x000D,
        [
            0.020_181, -0.002_573, -0.010_211, -0.015_976, -0.013_590, 0.040_697, 0.002_266,
            -0.002_380,
        ],
    ),
    (
        0x004D,
        [
            0.021_040, -0.002_144, -0.008_600, -0.013_613, -0.011_954, 0.044_238, 0.000_945,
            -0.002_291,
        ],
    ),
    (
        0x006D,
        [
            0.015_912, -0.001_855, -0.013_863, -0.007_387, -0.010_591, 0.028_420, 0.000_832,
            -0.003_230,
        ],
    ),
    (
        0x100D,
        [0.030_638, -0.002_485, -0.022_028, 0.017_299, -0.178_359, 0.006_888, 0.020_335, 0.081_629],
    ),
];
