//! The work meter against the clock (docs/plan.md §3), as for PNG and GIF: every class of input,
//! ordinary, damaged and hostile, timed in a release build (the gate runs this file with
//! `--release`); none may cost more than 6 nanoseconds a unit. (There is no lower bound: a JPEG's
//! blocks are charged for the most they can take, and damaged ones mostly take less.)
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
use clock::Clock;
use paranoid_jpeg::{Error, Limits, Scale, Transform, decode_metered};
use std::io::Write as _;
use std::process::{Command, Stdio};

/// The last three bytes of a scan header (Ss, Se, Ah and Al): a sequential scan; a progressive
/// image's first DC scan, a first scan of all its AC coefficients, and a refinement of them.
const SEQUENTIAL: &[u8; 3] = &[0, 63, 0];
const FIRST_DC: &[u8; 3] = &[0, 0, 0];
const BAND: &[u8; 3] = &[1, 63, 0];
const REFINED: &[u8; 3] = &[1, 63, 0x10];

/// A 1024-square noisy image, as `cjpeg` writes it.
fn noise(args: &[&str]) -> Vec<u8> {
    let mut ppm = b"P6\n1024 1024\n255\n".to_vec();
    let mut state = 1u32;
    ppm.extend((0..3 << 20).map(|_| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as u8
    }));
    let mut child = Command::new("cjpeg")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("cjpeg (the build container has it)");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(&ppm));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    out.stdout
}

fn segment(marker: u8, payload: &[u8]) -> Vec<u8> {
    let len = u16::try_from(payload.len() + 2).unwrap().to_be_bytes();
    [&[0xFF, marker], &len[..], payload].concat()
}

/// A grey JPEG of `side` square: tables whose one code is "0" (so a 1 bit begins no code), a
/// restart interval, and `scans`, each a header's last three bytes and its data.
fn grey(sof: u8, side: u16, interval: u16, scans: &[(&[u8; 3], &[u8])]) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    out.extend(segment(0xDB, &[&[0][..], &[1; 64]].concat()));
    let side = side.to_be_bytes();
    out.extend(segment(sof, &[&[8][..], &side, &side, &[1, 1, 0x11, 0]].concat()));
    let mut counts = [0u8; 16];
    counts[0] = 1;
    out.extend(segment(0xC4, &[&[0x00][..], &counts, &[0]].concat()));
    out.extend(segment(0xC4, &[&[0x10][..], &counts, &[0]].concat()));
    out.extend(segment(0xDD, &interval.to_be_bytes()));
    for (params, data) in scans {
        out.extend(segment(0xDA, &[&[1, 1, 0][..], &params[..]].concat()));
        out.extend_from_slice(data);
    }
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

/// The best of five decodes: nanoseconds a unit, and the units.
fn per_unit(data: &[u8], scale: Scale) -> (f64, u64) {
    let (mut best, mut units) = (f64::MAX, 0);
    for _ in 0..5 {
        units = 0;
        let start = Clock::now();
        let result =
            decode_metered(data, scale, Transform::Auto, false, Limits::default(), &mut units);
        best = best.min(start.elapsed().as_nanos() as f64);
        assert!(!matches!(result, Err(Error::WorkLimit | Error::OutOfMemory)), "{result:?}");
    }
    (best / units as f64, units)
}

#[test]
fn no_class_of_input_costs_more_than_it_is_charged() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    // 16 384 blocks of 1024 square, one to an interval.
    let intervals = |data: &[u8], step: usize| -> Vec<u8> {
        (0..16_384usize)
            .flat_map(|n| [data, &[0xFF, 0xD0 + (n * step % 8) as u8]].concat())
            .collect()
    };
    let bad = vec![0xFE; 1 << 20];
    let tiny = [0u8];
    let scans = |params: &'static [u8; 3], n: usize| vec![(params, &tiny[..]); n];
    let mut refinements = vec![(FIRST_DC, &tiny[..])];
    refinements.extend(scans(REFINED, 200));
    let mut bands = vec![(FIRST_DC, &tiny[..])];
    bands.extend(scans(BAND, 200));
    let mut stray = grey(0xC2, 64, 0, &scans(FIRST_DC, 1));
    let end = stray.len() - 2;
    stray.splice(end..end, [0xFF, 0x00].repeat(1 << 20));
    let mut lengths = grey(0xC2, 64, 0, &scans(FIRST_DC, 1));
    let end = lengths.len() - 2;
    lengths.splice(end..end, [0xFF, 0xC4, 0x00, 0x00].repeat(1 << 19));
    let mut tables = grey(0xC2, 64, 0, &scans(FIRST_DC, 1));
    let end = tables.len() - 2;
    let table = segment(0xC4, &[&[0x00, 1][..], &[0; 15], &[0]].concat());
    tables.splice(end..end, table.repeat(20_000));
    let classes: Vec<(&str, Vec<u8>)> = vec![
        ("noise", noise(&["-quality", "100"])),
        ("noise, progressive", noise(&["-quality", "100", "-progressive"])),
        ("noise, restarts", noise(&["-quality", "100", "-restart", "1b"])),
        ("only bad codes", grey(0xC0, 1024, 0, &[(SEQUENTIAL, &bad)])),
        (
            "bad codes and restarts",
            grey(0xC0, 1024, 1, &[(SEQUENTIAL, &intervals(&[0xFE; 60], 1))]),
        ),
        ("only restart markers", grey(0xC0, 1024, 1, &[(SEQUENTIAL, &intervals(&[], 1))])),
        ("restart markers in disorder", grey(0xC0, 1024, 1, &[(SEQUENTIAL, &intervals(&[1], 7))])),
        (
            "markers no JPEG has",
            grey(0xC0, 1024, 1, &[(SEQUENTIAL, &[0xFF, 0x02].repeat(1 << 19))]),
        ),
        ("0xFF alone", grey(0xC0, 1024, 1, &[(SEQUENTIAL, &vec![0xFF; 1 << 20])])),
        ("0xFF alone, progressive", grey(0xC2, 1024, 1, &[(FIRST_DC, &vec![0xFF; 1 << 20])])),
        ("0xFF, then a marker ahead", {
            let mut data = vec![0xFF; 1 << 20];
            data.push(0xD2);
            grey(0xC0, 1024, 1, &[(SEQUENTIAL, &data)])
        }),
        ("no data, 8192 square", grey(0xC0, 8192, 0, &scans(SEQUENTIAL, 1))),
        ("no data, restarts due", grey(0xC0, 8192, 1, &scans(SEQUENTIAL, 1))),
        ("no data, progressive", grey(0xC2, 4096, 1, &scans(FIRST_DC, 1))),
        ("200 empty bands", grey(0xC2, 1024, 1, &bands)),
        ("200 empty refinements", grey(0xC2, 1024, 1, &refinements)),
        ("stray bytes after the scan", stray),
        ("segments of no length", lengths),
        ("20 000 Huffman tables", tables),
    ];
    let mut dearest = (0.0, "");
    for (name, data) in &classes {
        for scale in [Scale::Full, Scale::Eighth] {
            let (ns, units) = per_unit(data, scale);
            eprintln!("{name:32} {scale:?} {units:>12} units {ns:>8.3} ns/unit");
            if ns > dearest.0 {
                dearest = (ns, name);
            }
        }
    }
    // Pure noise at 1/8 scale, all entropy decoding, costs the most (3.0): nothing hostile may
    // cost much more than an honest image can.
    assert!(dearest.0 <= 6.0, "{}: {:.3} ns/unit", dearest.1, dearest.0);
}
