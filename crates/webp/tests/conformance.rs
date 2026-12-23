//! Conformance with libwebp (docs/plan.md §4.4): its own test files, and pictures its encoder makes in
//! every way it has, read by it and by us. Every byte of every frame must be equal.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "a test: known files and their comparison, where a failure is a test failure"
)]

mod common;

use common::libwebp;
use paranoid_webp::{Blend, Channels, Dispose, Frames, Limits, decode, probe};

/// Our reading against libwebp's: what differs.
fn compare(data: &[u8]) -> Result<(), String> {
    let theirs = libwebp(data);
    let info = probe(data, Limits::default());
    let Some(theirs) = theirs else {
        let ours = decode(data, Limits::default());
        return match ours {
            Ok(image) if image.complete => Err("libwebp refuses it, and we do not".into()),
            _ => Ok(()),
        };
    };
    let info = info.map_err(|e| format!("{e}"))?;
    let animation = info.animation;
    // (Blue first, as libwebp has it.)
    let mut background = theirs.said[5].to_le_bytes();
    background.swap(0, 2);
    let said = [info.width, info.height, u32::from(info.alpha)];
    if said != theirs.said[..3] {
        return Err(format!("it says {said:?}, not {:?}", &theirs.said[..3]));
    }
    if let Some(animation) = animation {
        let own = (animation.frames, u32::from(animation.plays), animation.background);
        if own != (theirs.said[3], theirs.said[4], background) {
            return Err(format!("it says {animation:?}, not {:?}", theirs.said));
        }
    }
    let mut frames = Frames::new(data, Limits::default()).map_err(|e| format!("{e}"))?;
    for (i, shown) in theirs.frames.iter().enumerate() {
        let frame = frames.next_frame().map_err(|e| format!("frame {i}: {e}"))?;
        let frame = frame.ok_or_else(|| format!("no frame {i}"))?;
        let size = frame.image.raster.size();
        let said = [
            frame.x,
            frame.y,
            size.width(),
            size.height(),
            frame.duration,
            u32::from(frame.dispose == Dispose::Background),
            u32::from(frame.blend == Blend::Over),
        ];
        // (Of a still picture they say it is blended, and nothing is there to blend it with.)
        let count = if animation.is_some() { 7 } else { 5 };
        if said[..count] != shown.said[..count] {
            return Err(format!("frame {i} says {said:?}, not {:?}", shown.said));
        }
        if !frame.image.complete {
            return Err(format!("frame {i} is not whole"));
        }
        let ours = frame.image.raster.samples();
        if ours != shown.pixels {
            let differ = |(a, b): (&u8, &u8)| a != b;
            let count = ours.iter().zip(&shown.pixels).filter(|&pair| differ(pair)).count();
            let at = ours.iter().zip(&shown.pixels).position(differ).unwrap();
            let (x, y) = (at / 4 % size.width() as usize, at / 4 / size.width() as usize);
            return Err(format!(
                "frame {i}: {count} bytes differ, first at {x}, {y}, channel {}: {} not {}",
                at % 4,
                ours[at],
                shown.pixels[at]
            ));
        }
    }
    if frames.next_frame() != Ok(None) {
        return Err("more frames than libwebp has".into());
    }
    // The picture by itself, without alpha where there is none.
    if animation.is_none() {
        let image = decode(data, Limits::default()).map_err(|e| format!("{e}"))?;
        let each = if info.alpha { 4 } else { 3 };
        let channels = if info.alpha { Channels::RGBA } else { Channels::RGB };
        let theirs = theirs.frames[0].pixels.chunks(4).flat_map(|pixel| &pixel[..each]);
        if image.raster.channels() != channels || !image.raster.samples().iter().eq(theirs) {
            return Err("the picture by itself differs".into());
        }
    }
    Ok(())
}

#[test]
fn libwebps_own_files_are_read_as_it_reads_them() {
    let mut names: Vec<_> =
        std::fs::read_dir("/opt/webp-tests").unwrap().map(|entry| entry.unwrap().path()).collect();
    names.sort();
    let mut wrong = Vec::new();
    for name in &names {
        if let Err(what) = compare(&std::fs::read(name).unwrap()) {
            wrong.push(format!("{}: {what}", name.file_name().unwrap().display()));
        }
    }
    assert!(names.len() > 100, "{} files", names.len());
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), names.len(), wrong.join("\n"));
}

/// A picture as a PAM: shades, noise, flat parts and edges, and alpha of a kind.
fn pam(width: usize, height: usize, kind: usize) -> Vec<u8> {
    let mut out = format!(
        "P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"
    )
    .into_bytes();
    let mut noise = 0x2545_F491u32.wrapping_add(kind as u32);
    for y in 0..height {
        for x in 0..width {
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            let shade = |by: usize| (x * by + y * 3) as u8;
            let pixel = match (kind % 4, (x / 9 + y / 7) % 3) {
                (0, _) => [shade(2), shade(5), shade(1).wrapping_add(90)],
                (1, 0) | (2, 1) => [200, 30, 60],
                (1, _) => [(noise >> 8) as u8, shade(3), (noise >> 16) as u8],
                (2, _) => [if x % 5 < 2 { 0 } else { 255 }, 128, shade(1)],
                _ => [(noise >> 3) as u8 & 0x70, 9, 250],
            };
            let alpha = match kind % 5 {
                0 => 255,
                1 => shade(4),
                2 => (noise >> 24) as u8,
                3 => {
                    if (x / 4 + y / 4) % 2 == 0 {
                        255
                    } else {
                        0
                    }
                }
                _ => 128 + (x % 3) as u8 * 40,
            };
            out.extend(pixel);
            out.push(alpha);
        }
    }
    out
}

/// What libwebp's encoder makes of a picture, told these things.
fn encoded(picture: &[u8], how: &str) -> Vec<u8> {
    let mut command = std::process::Command::new("cwebp");
    command.args(["-quiet", "-metadata", "none"]).args(how.split_whitespace());
    common::run(command.args(["-o", "-", "--", "-"]), picture)
        .unwrap_or_else(|| panic!("cwebp {how}"))
}

const SIZES: [(usize, usize); 12] = [
    (1, 1),
    (2, 3),
    (3, 1),
    (15, 17),
    (16, 16),
    (17, 15),
    (33, 7),
    (64, 48),
    (47, 65),
    (1, 90),
    (130, 2),
    (101, 77),
];

#[test]
fn pictures_made_in_every_way_are_read_as_libwebp_reads_them() {
    let mut ways: Vec<String> = Vec::new();
    for q in [0, 20, 50, 75, 90, 100] {
        for (m, more) in [
            (0, ""),
            (1, "-nostrong -f 0"),
            (2, "-nostrong -f 30 -sharpness 3"),
            (3, "-strong -f 60 -sharpness 7"),
            (4, "-segments 1 -f 100"),
            (4, "-segments 4 -sns 100 -strong -f 45 -sharpness 5"),
            (5, "-partition_limit 100 -pre 2 -alpha_filter none"),
            (6, "-alpha_method 0 -alpha_filter best"),
            (4, "-alpha_method 1 -alpha_filter best -alpha_q 40"),
            (3, "-low_memory -nostrong -f 80 -exact"),
        ] {
            ways.push(format!("-q {q} -m {m} {more}"));
        }
    }
    for z in 0..10 {
        ways.push(format!("-z {z}"));
        ways.push(format!("-lossless -m {} -q {} -exact", z % 7, z * 11));
    }
    ways.extend(["-near_lossless 40".to_owned(), "-near_lossless 0 -m 6".to_owned()]);
    let mut wrong = Vec::new();
    let mut compared = 0;
    for (i, how) in ways.iter().enumerate() {
        for k in 0..3 {
            let (width, height) = SIZES[(i * 5 + k * 7) % SIZES.len()];
            let data = encoded(&pam(width, height, i + k), how);
            if let Err(what) = compare(&data) {
                wrong.push(format!("{how}, {width} by {height}: {what}"));
            }
            compared += 1;
        }
    }
    assert_eq!(compared, 246);
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn animations_are_read_as_libwebp_reads_them() {
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("webp-frames-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    for (n, plays) in [(2usize, 0), (3, 1), (6, 7)] {
        let mut command = std::process::Command::new("webpmux");
        for i in 0..n {
            // The first as large as all, the others within it.
            let size = if i == 0 { (64, 48) } else { (10 + i * 7, 9 + i * 5) };
            let how = if i % 2 == 0 { "-lossless" } else { "-q 60" };
            let name = folder.join(format!("{n}-{i}.webp"));
            std::fs::write(&name, encoded(&pam(size.0, size.1, i), how)).unwrap();
            let blend = if i % 3 == 1 { "-b" } else { "+b" };
            command.arg("-frame").arg(name);
            command.arg(format!("+{}+{}+{}+{}{blend}", i * 40, i * 2, i * 4, i % 2));
        }
        command.args(["-loop", &plays.to_string(), "-bgcolor", "200,10,20,30", "-o", "-"]);
        let data = common::run(&mut command, &[]).unwrap();
        compare(&data).unwrap();
        assert!(probe(&data, Limits::default()).unwrap().animation.is_some());
        // By itself, the first frame, and clear around it.
        let image = decode(&data, Limits::default()).unwrap().raster;
        let first = Frames::new(&data, Limits::default()).unwrap().next_frame().unwrap().unwrap();
        for y in 0..image.size().height() {
            let own = first.image.raster.row(y).unwrap_or_default();
            let (frame, beside) = image.row(y).unwrap().split_at(own.len());
            assert!(frame == own && beside.iter().all(|&v| v == 0), "row {y}");
        }
    }
    std::fs::remove_dir_all(&folder).unwrap();
}
