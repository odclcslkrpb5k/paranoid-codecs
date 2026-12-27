//! Streams that the tests make, against what `FFmpeg` hears in them.
#![expect(clippy::arithmetic_side_effects, reason = "tests stop where a number does not fit")]

use crate::made::{Lot, Part, Whole};
use crate::{Decoder, Frame};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

/// How `FFmpeg` is run, with a file that it is given, and what it writes.
fn run(input: &[u8], before: &[&str], after: &[&str]) -> Vec<u8> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = format!("dhd-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, input).unwrap();
    let own = Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin"])
        .args(before)
        .arg("-i")
        .arg(&path)
        .args(after)
        .arg("-")
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    let said = String::from_utf8_lossy(&own.stderr);
    // (It says so if it stops reading a substream that it does not need.)
    let is_well = said.is_empty() || !before.contains(&"error");
    assert!(own.status.success() && is_well, "{said}");
    own.stdout
}

fn numbers(own: &[u8]) -> Vec<i32> {
    own.as_chunks::<4>().0.iter().map(|own| i32::from_le_bytes(*own)).collect()
}

/// Its sound, in 32 bits.
fn heard(stream: &[u8], is_old: bool, level: &str) -> Vec<i32> {
    let kind = if is_old { "mlp" } else { "truehd" };
    numbers(&run(stream, &["-loglevel", level, "-f", kind], &["-f", "s32le", "-c:a", "pcm_s32le"]))
}

fn each(stream: &[u8], piece: usize, mut how: impl FnMut(Frame<'_>)) {
    let mut decoder = Decoder::new().unwrap();
    for own in stream.chunks(piece) {
        decoder.push(own).unwrap();
        while let Some(own) = decoder.frame() {
            how(own);
        }
    }
    decoder.finish();
    while let Some(own) = decoder.frame() {
        how(own);
    }
}

fn ours(stream: &[u8]) -> Vec<i32> {
    let mut all = Vec::new();
    each(stream, stream.len(), |own| {
        assert!(!own.is_damaged, "{}", own.at);
        all.extend(own.samples.iter().map(|one| one << (32 - own.depth)));
    });
    all
}

fn differ(one: &[i32], two: &[i32]) -> Option<(usize, Option<i32>, Option<i32>)> {
    let long = one.len().max(two.len());
    (0..long).map(|at| (at, one.get(at).copied(), two.get(at).copied())).find(|own| own.1 != own.2)
}

/// Which channels a substream has, and how many it makes.
type Span = ((usize, usize), usize);

/// A stream of any kind.
fn any(lot: &mut Lot, seed: u32) -> (Whole, Vec<Vec<u8>>) {
    let is_old = lot.one_of(3);
    let rate = [0, 1, 2, 8, 9][usize::try_from(lot.up_to(4)).unwrap()];
    let depth = lot.up_to(2);
    let more = (!is_old && lot.one_of(3)).then(|| lot.up_to(3));
    let mut whole = Whole { is_old, rate, channels: 1, depth, which: 0, more };
    let (channels, spans): (u32, &[Span]) = if is_old {
        match lot.up_to(5) {
            0 => (1, &[((0, 1), 2)]),
            1 => (12, &[((0, 5), 6)]),
            2 => (20, &[((0, 1), 2), ((2, 5), 6)]),
            3 => (18, &[((0, 1), 2), ((2, 4), 5)]),
            4 => (19, &[((0, 1), 2), ((0, 4), 5)]),
            _ => (3, &[((0, 3), 4)]),
        }
    } else {
        match lot.up_to(9) {
            0 => (1, &[((0, 1), 2)]),
            1 => (2, &[((0, 0), 1)]),
            2 => (0b1111, &[((0, 1), 2), ((2, 5), 6)]),
            3 => (0b1011, &[((0, 1), 2), ((0, 4), 5)]),
            4 => (0b100_1111, &[((0, 1), 2), ((2, 5), 6), ((6, 7), 8)]),
            5 => (0b1_1111, &[((0, 1), 2), ((0, 5), 6), ((6, 7), 8)]),
            6 => (0b10_1111, &[((0, 1), 2), ((0, 5), 6), ((2, 7), 8)]),
            7 => (0b1111, &[((0, 1), 2), ((2, 5), 6), ((0, 5), 6)]),
            // (The second has no channels of its own.)
            8 => (2, &[((0, 1), 2), ((2, 1), 1)]),
            _ => (0b1000_0101, &[((0, 1), 2), ((2, 3), 4)]),
        }
    };
    whole.channels = channels;
    // (Of substreams that it does not need `FFmpeg` says something, as it stops within them: those that share channels.)
    let meets = |one: (usize, usize), two: (usize, usize)| one.0 <= two.1 && two.0 <= one.1;
    let has_others =
        (1..spans.len()).any(|at| spans[..at].iter().any(|own| meets(own.0, spans[at].0)));
    whole.which = if has_others { 0b1000_0000 | lot.up_to(127) } else { 0 };
    let mut parts = Vec::new();
    for (span, count) in spans {
        let mut own = Part::new(*span, *count, *count > 6 || !is_old && lot.one_of(2));
        for at in (1..own.order.len()).rev() {
            own.order.swap(at, usize::try_from(lot.up_to(u32::try_from(at).unwrap())).unwrap());
        }
        parts.push(own);
    }
    let has_sums = lot.one_of(2);
    let has_fourth = parts.len() == 3 && lot.one_of(2);
    let mut units = Vec::new();
    for at in 0..12 {
        let is_start = at % 5 == 0;
        let mut own: Vec<(Vec<u8>, bool)> = parts
            .iter_mut()
            .map(|own| (own.unit(lot, whole.samples(), is_start), has_sums))
            .collect();
        if has_fourth {
            own.push(((0..20).map(|_| u8::try_from(lot.up_to(255)).unwrap()).collect(), false));
        }
        units.push(whole.unit(&own, is_start, !is_old && seed.is_multiple_of(7)));
    }
    (whole, units)
}

/// All that can be in a stream, as no encoder makes it.
#[test]
fn anything_sounds_as_it_does_elsewhere() {
    let mut loud = 0;
    for seed in 1..=150u32 {
        let mut lot = Lot(seed * 7_368_787);
        let (whole, units) = any(&mut lot, seed);
        let own = ours(&units.concat());
        let theirs =
            heard(&units.concat(), whole.is_old, if whole.which == 0 { "error" } else { "fatal" });
        // (Of the first access unit `FFmpeg` does not know yet which channels the last substream has, and the second, which is not needed,
        // gets in the way of the first.)
        let from = if whole.channels == 0b10_1111 { own.len() / units.len() } else { 0 };
        assert_eq!(
            differ(&own[from..], &theirs[from..]),
            None,
            "{seed}: {whole:?} {} {}",
            own.len(),
            theirs.len()
        );
        loud += u32::from(own.iter().any(|own| own.unsigned_abs() > 1 << 20));
    }
    assert!(loud > 100, "{loud}");
}

/// The noise is that which `FFmpeg` plays: the table was made by this. A stream has nothing but noise, and begins with another place of the
/// table each time.
#[test]
fn noise_is_what_is_played() {
    let whole = Whole { is_old: false, rate: 0, channels: 1, depth: 0, which: 0, more: None };
    let mut lot = Lot(1);
    let mut all = Vec::new();
    for first in 0..256u32 {
        let mut part = Part::new((0, 1), 2, true);
        // (The first sample has the second number: the seed is turned so that this one is the one that is looked for.)
        part.noise_only = Some((seed_for(first), 7));
        all.extend(whole.unit(&[(part.unit(&mut lot, 40, true), false)], true, false));
    }
    let theirs = heard(&all, false, "error");
    // (Times 2^7 and 2^7, and less by 2^14.)
    let found: Vec<i32> = theirs.chunks(80).map(|own| own[0] >> 8).collect();
    if let Some(to) = option_env!("PARANOID_NOISE") {
        std::fs::write(to, format!("{found:?}")).unwrap();
    }
    assert_eq!(found.len(), 256);
    assert_eq!(differ(&ours(&all), &theirs), None);
}

/// A seed with which the second number of the noise is one of the table's.
fn seed_for(at: u32) -> u32 {
    let next = |seed: u32| {
        let own = seed >> 15 & 0xFF;
        seed << 8 ^ own ^ own << 5
    };
    (0..256).map(|own| own << 7).find(|own| next(*own) >> 15 & 0xFF == at).unwrap()
}

/// What `FFmpeg`'s encoder makes of tones that change and of noise: so many channels, a rate, and 16 or 24 bits.
fn encoded(kind: &str, layout: &str, rate: u32, format: &str) -> (Vec<u8>, Vec<i32>) {
    let channels = "sin(t*900+t*t*200)*0.4*sin(t*7)+(random(0)-0.5)*0.01|sin(t*330)*0.6|(random(1)-0.5)*0.3|0|\
                    sin(t*2000)*0.1|sin(t*100)*0.9";
    let count = match layout {
        "mono" => 1,
        "stereo" => 2,
        "quad(side)" => 4,
        "5.0(side)" => 5,
        _ => 6,
    };
    let own: Vec<_> = channels.split('|').take(count).collect();
    let source = format!("aevalsrc={}:s={rate}:c={layout}:d=0.7", own.join("|"));
    let source = ["-f", "lavfi", "-i", &source, "-c:a", &format!("pcm_{format}"), "-f", "wav", "-"];
    let made = Command::new("ffmpeg").args(["-loglevel", "error"]).args(source).output().unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    let sound = numbers(&run(&made.stdout, &["-loglevel", "error"], &["-f", "s32le"]));
    let how = ["-c:a", kind, "-strict", "-2", "-f", kind];
    (run(&made.stdout, &["-loglevel", "error"], &how), sound)
}

/// Sound that was stored comes back as it was, and the stream's own sums say so too.
#[test]
fn sound_comes_back_as_it_was() {
    let mut sums = 0;
    for (kind, layout, rate, format) in [
        ("mlp", "stereo", 48_000, "s16le"),
        ("mlp", "mono", 96_000, "s24le"),
        ("mlp", "5.1(side)", 44_100, "s24le"),
        ("mlp", "quad(side)", 192_000, "s16le"),
        ("truehd", "stereo", 48_000, "s24le"),
        ("truehd", "5.1(side)", 96_000, "s24le"),
        ("truehd", "5.0(side)", 48_000, "s16le"),
    ] {
        let (stream, sound) = encoded(kind, layout, rate, format);
        each(&stream, 777, |own| {
            assert_eq!((own.rate, own.is_damaged), (rate, false));
            assert_ne!(own.was_right, Some(false));
            sums += u32::from(own.was_right == Some(true));
        });
        let own = ours(&stream);
        let long = sound.len().min(own.len());
        assert!(long > 10_000 && own.len() + 2000 >= sound.len(), "{} {}", own.len(), sound.len());
        assert_eq!(differ(&own[..long], &sound[..long]), None, "{kind} {layout}");
    }
    assert!(sums > 20, "{sums}");
}

/// However a stream is cut, its frames are the same, and they say where they begin; from any start on the sound is right.
#[test]
fn a_stream_can_be_cut_and_begun_anywhere() {
    let (stream, _) = encoded("truehd", "5.1(side)", 48_000, "s24le");
    let whole = |stream: &[u8], piece| {
        let mut all = Vec::new();
        each(stream, piece, |own| {
            all.push((own.at, own.is_start, own.is_damaged, own.samples.to_vec()));
        });
        all
    };
    let all = whole(&stream, stream.len());
    for piece in [1, 7, 4096] {
        assert!(whole(&stream, piece) == all, "{piece}");
    }
    let mut starts = 0;
    for (at, own) in all.iter().enumerate().filter(|own| own.1.1) {
        // (Bytes before it that are none of a frame are passed over.)
        let from = usize::try_from(own.0).unwrap();
        let rest = whole(&[&[0xF8, 0x72, 0x6F][..], &stream[from..]].concat(), 1000);
        assert_eq!(rest.len(), all.len() - at);
        assert!(rest.iter().zip(&all[at..]).all(|own| own.0.3 == own.1.3), "{at}");
        starts += 1;
    }
    assert!(starts > 3, "{starts}");
    // What is cut off is no frame.
    assert_eq!(whole(&stream[..stream.len() - 1], 5000).len(), all.len() - 1);
}

/// Bytes that are not what they were are told, and no sound is made of them until all begins anew.
#[test]
fn damage_is_told() {
    let mut told = 0;
    for seed in 1..=60u32 {
        let mut lot = Lot(seed * 1_234_577);
        let mut parts = [Part::new((0, 1), 2, false), Part::new((2, 5), 6, false)];
        for own in &mut parts {
            own.is_open = true;
        }
        let whole = Whole {
            is_old: seed.is_multiple_of(2),
            rate: 0,
            channels: 0,
            depth: 2,
            which: 0,
            more: None,
        };
        let whole = Whole { channels: if whole.is_old { 20 } else { 15 }, ..whole };
        let mut units = Vec::new();
        for at in 0..8 {
            let own: Vec<_> =
                parts.iter_mut().map(|own| (own.unit(&mut lot, 40, at % 4 == 0), true)).collect();
            units.push(whole.unit(&own, at % 4 == 0, false));
        }
        let right = ours(&units.concat());
        // (Not its first four bytes, which say how long it is.)
        let at =
            usize::try_from(lot.up_to(u32::try_from(units[1].len() - 5).unwrap())).unwrap() + 4;
        units[1][at] ^= 1 << lot.up_to(7);
        let before = u64::try_from(units[0].len()).unwrap();
        let next = before + u64::try_from(units[1..4].concat().len()).unwrap();
        let mut all = Vec::new();
        each(&units.concat(), 333, |own| {
            assert!(own.is_damaged || own.at < before || own.at >= next, "{seed} {}", own.at);
            assert!(!own.is_damaged || own.samples.iter().all(|own| *own == 0));
            told += u32::from(own.is_damaged);
            if !own.is_damaged {
                all.extend(own.samples.iter().map(|one| one << 8));
            }
        });
        let wanted = [&right[..240], &right[960..]].concat();
        assert_eq!(differ(&all, &wanted), None, "{seed}");
    }
    assert!(told > 60, "{told}");
}

/// The end of a stream is told, and that not all of the last samples are any.
#[test]
fn an_end_can_be_within_a_unit() {
    let whole = Whole { is_old: false, rate: 0, channels: 1, depth: 0, which: 0, more: None };
    let mut lot = Lot(99);
    let mut part = Part::new((0, 1), 2, false);
    let mut all = Vec::new();
    let mut own = |is_start, end: &[u8]| {
        let own = [&part.unit(&mut lot, 40, is_start), end].concat();
        all.extend(whole.unit(&[(own, true)], is_start, false));
    };
    own(true, &[]);
    own(false, &[0xD2, 0x34, 0x20, 0x0B]);
    // (It cannot go on without a start.)
    own(false, &[]);
    own(true, &[]);
    let mut counts = Vec::new();
    each(&all, 100, |own| counts.push((own.samples.len(), own.is_damaged)));
    assert_eq!(counts, [(80, false), (58, false), (80, false)]);
    assert_eq!(differ(&ours(&all)[..138], &heard(&all, false, "fatal")[..138]), None);
}
