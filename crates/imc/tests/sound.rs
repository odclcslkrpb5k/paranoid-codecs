//! Sound of Intel Music Coder and Indeo Audio, against what `FFmpeg` hears in it, and a tone of which is known how it sounds.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made sound and a program known to be good, where a failure is a test failure"
)]

use paranoid_imc::{BLOCK, Decoder, Error, Kind, SAMPLES};
use std::f64::consts::TAU;
use std::process::Command;

/// A second of 1000 Hz, a quarter as loud as can be: Intel Music Coder with one channel and 11,025 samples a second, and Indeo Audio with two (their sum
/// and their difference) and 22,050. Made for this by a program that quantises the lines of the tone; `FFmpeg` hears the same in them.
const TONES: [(Kind, u32, u16, &[u8]); 2] = [
    (Kind::Music, 11_025, 1, include_bytes!("data/music.bin")),
    (Kind::Indeo, 22_050, 2, include_bytes!("data/indeo.bin")),
];

/// What `FFmpeg` hears in these packets, as WAV.
fn heard((kind, rate, channels): (Kind, u32, u16), packets: &[u8], name: &str) -> Vec<f32> {
    let (number, more): (u16, &[u8]) = match kind {
        Kind::Music => (0x0401, &[0; 2]),
        Kind::Indeo => (0x0402, &[2, 0, 2, 0]),
    };
    let block = channels * 64;
    let mut own = b"WAVEfmt ".to_vec();
    own.extend(u32::try_from(16 + more.len()).unwrap().to_le_bytes());
    own.extend([number, channels].iter().flat_map(|own| own.to_le_bytes()));
    own.extend([rate, rate * u32::from(block) / 256].iter().flat_map(|own| own.to_le_bytes()));
    own.extend([block, 2].iter().flat_map(|own| own.to_le_bytes()));
    own.extend(more);
    own.extend(b"data");
    own.extend(u32::try_from(packets.len()).unwrap().to_le_bytes());
    own.extend(packets);
    let mut file = b"RIFF".to_vec();
    file.extend(u32::try_from(own.len()).unwrap().to_le_bytes());
    file.extend(own);
    let path = format!("{}/imc-{}-{name}.wav", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::write(&path, file).unwrap();
    let ended = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i", &path, "-f", "f32le", "-"])
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(
        ended.status.success() && ended.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&ended.stderr)
    );
    ended.stdout.as_chunks::<4>().0.iter().map(|own| f32::from_le_bytes(*own)).collect()
}

fn ours((kind, rate, channels): (Kind, u32, u16), packets: &[u8]) -> Vec<f32> {
    let mut decoder = Decoder::new(kind, rate, channels).unwrap();
    let own = decoder.frame(packets).unwrap();
    assert!(!own.is_damaged);
    own.samples.to_vec()
}

/// How much louder the sound is than what two hear differently in it, in decibels.
fn apart(own: &[f32], other: &[f32]) -> f64 {
    assert_eq!(own.len(), other.len());
    let sum = |all: &mut dyn Iterator<Item = f64>| all.map(|own| own * own).sum::<f64>();
    let loud = sum(&mut other.iter().map(|own| f64::from(*own)));
    let off = sum(&mut own.iter().zip(other).map(|(a, b)| f64::from(*a) - f64::from(*b)));
    10.0 * (loud.max(1e-30) / off.max(1e-30)).log10()
}

#[test]
fn a_tone_is_as_high_and_as_loud_as_it_was() {
    for (kind, rate, channels, packets) in TONES {
        let all = ours((kind, rate, channels), packets);
        let apart =
            apart(&all, &heard((kind, rate, channels), packets, &format!("tone{channels}")));
        assert!(apart > 40.0, "{apart}");
        for channel in 0..usize::from(channels) {
            // (The first two blocks are not whole: nothing was there before.)
            let own = all
                .iter()
                .skip(channel)
                .step_by(channels.into())
                .skip(512)
                .take(usize::try_from(rate / 2).unwrap());
            let own: Vec<f64> = own.map(|own| f64::from(*own)).collect();
            let count = f64::from(rate / 2);
            let turn = |at: u32| f64::from(at) * 1000.0 * TAU / f64::from(rate);
            let (mut sine, mut cosine) = (0.0, 0.0);
            for (own, at) in own.iter().zip(0u32..) {
                (sine, cosine) = (sine + own * turn(at).sin(), cosine + own * turn(at).cos());
            }
            let tone = sine.hypot(cosine) * 2.0 / count;
            let whole = (own.iter().map(|own| own * own).sum::<f64>() * 2.0 / count).sqrt();
            assert!((tone - 0.25).abs() < 0.005 && (whole - 0.25).abs() < 0.005, "{tone} {whole}");
        }
    }
}

fn lot(seed: u32) -> impl FnMut() -> u8 {
    let mut own = seed;
    move || {
        own = own.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        own.to_be_bytes()[0]
    }
}

/// Bits of a block, by where they are in the file.
fn write(block: &mut [u8], at: usize, bits: usize, own: usize) {
    for bit in 0..bits {
        let (byte, mask) = (((at + bit) / 8) ^ 1, 0x80 >> ((at + bit) % 8));
        let is_set = own >> (bits - 1 - bit) & 1 == 1;
        block[byte] = block[byte] & !mask | if is_set { mask } else { 0 };
    }
}

/// Blocks by lot: every fourth has its levels whole, and softly enough that no band grows too loud for `FFmpeg`. `flags`: the second set, and the last bit
/// of the head. Few bands have lines left out: too many, and a block needs more bits than it has, after which each reads something else.
fn blocks(kind: Kind, flags: usize, count: usize, seed: u32) -> Vec<u8> {
    let mut lot = lot(seed);
    let mut all: Vec<u8> = (0..count * BLOCK).map(|_| lot()).collect();
    for (own, at) in all.chunks_mut(BLOCK).zip(0usize..) {
        write(own, 0, 9, if kind == Kind::Music { 33 } else { 34 });
        write(own, 9, 4, usize::from(at % 4 == 0) << 3 | (flags & 2) << 1 | flags & 1);
        write(own, 80, 62, 0);
        if at % 4 == 0 {
            write(own, 13, 7, 100 + usize::from(lot() & 15));
        }
    }
    all
}

/// All but a few blocks: where two bands want a bit as much as each other but for how a number is rounded, it goes the other way; and some blocks by lot
/// need more bits than they have, those of Intel Music Coder more often.
#[test]
fn blocks_by_lot_sound_the_same() {
    for (kind, rate) in [(Kind::Music, 8000), (Kind::Indeo, 22_050), (Kind::Indeo, 44_100)] {
        for flags in 0..4 {
            let count = 400;
            let all = blocks(kind, flags, count, 5 + rate);
            let (own, other) = (
                ours((kind, rate, 1), &all),
                heard((kind, rate, 1), &all, &format!("{rate}-{flags}")),
            );
            assert_eq!(own.len(), count * SAMPLES);
            let alike = own
                .chunks(SAMPLES)
                .zip(other.chunks(SAMPLES))
                .filter(|(own, other)| apart(own, other) > 30.0);
            let alike = alike.count();
            let least = if kind == Kind::Music { 94 } else { 98 };
            assert!(alike >= count * least / 100, "{kind:?} {rate} {flags}: {alike} of {count}");
        }
    }
}

/// `FFmpeg` takes a first level of 16 for a band with nothing in it, and all after that is noise. As the codes of such blocks in films show, it is none.
#[test]
fn a_first_level_of_16_is_like_any_other() {
    let (_, _, _, packets) = TONES[0];
    let mut own = packets[BLOCK * 20..BLOCK * 21].to_vec();
    let mut loud = |level| {
        write(&mut own, 13, 7, level);
        let all = ours((Kind::Music, 11_025, 1), &own);
        all.iter().map(|own| f64::from(*own).powi(2)).sum::<f64>().sqrt()
    };
    // (Each level is the same much softer than the one before, and so is all that is counted from it.)
    let (before, own, after) = (loud(15), loud(16), loud(17));
    assert!((own / before - after / own).abs() < 1e-3 && own < before, "{before} {own} {after}");
}

#[test]
fn packets_can_be_cut_and_joined() {
    let (kind, rate, channels, all) = TONES[1];
    let whole = ours((kind, rate, channels), all);
    assert_eq!(whole.len(), all.len() / BLOCK * SAMPLES);
    let mut decoder = Decoder::new(kind, rate, channels).unwrap();
    decoder.frame(&all[..BLOCK * 6]).unwrap();
    decoder.reset();
    let mut parts = Vec::new();
    for own in all.chunks(BLOCK * 2) {
        parts.extend_from_slice(decoder.frame(own).unwrap().samples);
    }
    assert_eq!(parts, whole);
    // What is left of a packet after its last whole blocks is told, and a block of only one channel too.
    for more in [1, BLOCK] {
        let own = decoder.frame(&all[..BLOCK * 2 + more]).unwrap();
        assert!(own.is_damaged && own.samples.len() == SAMPLES * 2);
    }
}

#[test]
fn a_block_that_goes_by_the_one_before_needs_it() {
    let all = blocks(Kind::Indeo, 0, 8, 9);
    let (first, second) = (&all[..BLOCK], &all[BLOCK..BLOCK * 2]);
    let mut decoder = Decoder::new(Kind::Indeo, 22_050, 1).unwrap();
    assert!(decoder.starts(first) && !decoder.starts(second) && !decoder.starts(&[]));
    let own = decoder.frame(second).unwrap();
    assert!(own.is_damaged && own.samples.iter().all(|own| *own == 0.0));
    assert!(!decoder.frame(first).unwrap().is_damaged);
    assert!(!decoder.frame(second).unwrap().is_damaged);
    // One of the other format is none of this, and the next ones are silent until levels are told again.
    let mut other = first.to_vec();
    write(&mut other, 0, 9, 33);
    assert!(!decoder.starts(&other) && decoder.frame(&other).unwrap().is_damaged);
    assert!(decoder.frame(second).unwrap().is_damaged);
    assert!(!decoder.frame(&all[BLOCK * 4..]).unwrap().is_damaged);
}

#[test]
fn there_are_one_or_two_channels() {
    for channels in [0, 3, u16::MAX] {
        assert_eq!(Decoder::new(Kind::Music, 8000, channels).unwrap_err(), Error::Channels);
    }
}
