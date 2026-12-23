//! Conformance with icoutils: icons its `icotool` makes of pictures of many sizes and depths, each picture taken
//! out by it and by us.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

use paranoid_ico::{Limits, Raster, decode_entry, probe};
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn run(program: &str, words: &[&str], input: &[u8]) -> Vec<u8> {
    let command = &mut Command::new(program);
    let command = command.args(words).stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    // (Some read nothing.)
    let writer = std::thread::spawn(move || stdin.write_all(&input).is_ok());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.status.success(), "{program} {words:?}");
    output.stdout
}

/// A picture of few colours or many, some of it clear, as a PNG.
fn png(side: usize, few: bool) -> Vec<u8> {
    let head = format!(
        "P7\nWIDTH {side}\nHEIGHT {side}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"
    );
    let mut out = head.into_bytes();
    for i in 0..side * side {
        let (x, y) = (i % side, i / side);
        let clear = (x + y) % 7 == 0;
        out.extend(if few {
            let part = (x / 3 + y / 5) % 4;
            [(part * 85) as u8, 255 - (part * 60) as u8, 40, if clear { 0 } else { 255 }]
        } else {
            [
                (x * 5) as u8,
                (y * 9) as u8,
                (x * y) as u8,
                if clear { 0 } else { (x * 3 + 90) as u8 },
            ]
        });
    }
    run("pamtopng", &[], &out)
}

#[test]
fn icons_are_read_as_icotool_reads_them() {
    let folder: PathBuf = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("ico-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = |name: String| folder.join(name).to_str().unwrap().to_owned();
    let name = path("all.ico".to_owned());
    let taken = path("one.png".to_owned());
    let mut compared = 0;
    for kind in ["--icon", "--cursor"] {
        // Several sizes of each depth; and at the end some as PNGs.
        for bits in [4usize, 8, 24, 32, 0] {
            let mut words = vec!["-c".to_owned(), kind.to_owned(), format!("--output={name}")];
            if bits > 0 {
                words.push(format!("--bit-depth={bits}"));
            }
            for side in [1usize, 16, 33, 48, 255] {
                let picture = path(format!("{side}.png"));
                std::fs::write(&picture, png(side, bits < 32)).unwrap();
                words.push(if bits > 0 { picture } else { format!("--raw={picture}") });
            }
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            run("icotool", &words, &[]);
            let icon = std::fs::read(&name).unwrap();
            let info = probe(&icon, Limits::default()).unwrap();
            assert_eq!((info.cursor, info.entries.len()), (kind == "--cursor", 5));
            for (i, entry) in info.entries.iter().enumerate() {
                let (index, out) = (format!("--index={}", i + 1), format!("--output={taken}"));
                run("icotool", &["-x", &index, &out, &name], &[]);
                // (Taking them out it forgets the bytes that make a row of 24 bits a whole number of fours,
                // and of several PNGs always takes the first: those are to be what was put in.)
                let own = path(format!("{}.png", entry.width));
                let theirs = std::fs::read(if matches!(bits, 0 | 24) { &own } else { &taken });
                std::fs::remove_file(&taken).unwrap();
                let theirs = theirs.unwrap();
                let theirs = paranoid_png::decode(&theirs, paranoid_png::Limits::default());
                let theirs = theirs.unwrap().raster;
                let ours = decode_entry(&icon, entry, Limits::default(), &mut 0).unwrap();
                let what = format!("{kind}, {bits} bits, picture {i}: {entry:?}");
                assert!(ours.complete, "{what}");
                assert_eq!(ours.raster.size(), theirs.size(), "{what}");
                assert_eq!(theirs.channels().count(), 4, "{what}");
                // (What is clear has no colour, and is given none when it is put in.)
                let seen = |raster: &Raster| -> Vec<u8> {
                    let pixels = raster.samples().chunks(4);
                    pixels
                        .flat_map(|p| if p[3] == 0 && bits == 24 { &[0; 4] } else { p })
                        .copied()
                        .collect()
                };
                assert!(seen(&ours.raster) == seen(&theirs), "{what} differs");
                assert_eq!(usize::from(entry.bits), if bits > 0 { bits } else { 32 }, "{what}");
                compared += 1;
            }
        }
    }
    assert_eq!(compared, 50);
    std::fs::remove_dir_all(&folder).unwrap();
}
