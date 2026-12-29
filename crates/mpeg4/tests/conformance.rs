//! Films as `FFmpeg` encodes them, with every tool it has, each picture compared to the last bit with what it reads itself.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made films and a program known to be good, where a failure is a test failure"
)]

mod made;

use made::real::Real;
use made::{Asked, film as drawn};
use paranoid_mpeg4::{Limits, Picture, Run};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn ffmpeg(before: &str, input: &[u8], after: &str) -> Vec<u8> {
    with_words(before, input, after).0
}

/// With what it says besides.
fn with_words(before: &str, input: &[u8], after: &str) -> (Vec<u8>, String) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let at = |end| format!("{}/m4-{}-{own}.{end}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    let (from, to) = (at("in"), at("out"));
    std::fs::write(&from, input).unwrap();
    let before = before.replace("INPUT", &from);
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(before.split_whitespace())
        .args(after.split_whitespace())
        .arg(&to)
        .output()
        .unwrap();
    let out = std::fs::read(&to).unwrap_or_default();
    let _gone = std::fs::remove_file(&from);
    let _gone = std::fs::remove_file(&to);
    let words = String::from_utf8_lossy(&ended.stderr).into_owned();
    assert!(ended.status.success(), "{after}: {words}");
    (out, words)
}

/// The pictures of a film as it reads them, one after the other. Without the machine's special instructions: with them `FFmpeg` 8.0.1 makes nonsense
/// of some pictures that are turned.
fn theirs(film: &[u8], name: &str) -> (Vec<u8>, String) {
    let before = format!("-cpuflags 0 -flags +bitexact -idct simple -f {name} -i INPUT");
    with_words(&before, film, "-fps_mode passthrough -pix_fmt yuv420p -f rawvideo")
}

/// Cuts a film after each picture.
fn samples(film: &[u8]) -> Vec<Vec<u8>> {
    let mut all = Vec::new();
    let mut from = 0;
    let mut has = false;
    let is_short_film = film.starts_with(&[0, 0]) && film[2] & 0xFC == 0x80;
    for at in 0..film.len().saturating_sub(3) {
        let is_start = film[at..].starts_with(&[0, 0, 1]);
        let is_short =
            is_short_film && film[at..].starts_with(&[0, 0]) && film[at + 2] & 0xFC == 0x80;
        if (is_start || is_short) && has {
            all.push(film[from..at].to_vec());
            (from, has) = (at, false);
        }
        has |= is_short || is_start && film[at + 3] == 0xB6;
    }
    all.push(film[from..].to_vec());
    all
}

/// All pictures, in the order in which they are seen.
fn ours(samples: &[Vec<u8>], name: &str) -> Vec<Picture> {
    let limits = Limits::default();
    let mut run = if name == "flv" { Run::flash(limits) } else { Run::new(limits) };
    for (number, own) in samples.iter().enumerate() {
        let said = run.push(own).unwrap();
        assert!(said.sound || number < 3, "{number}");
    }
    let mut all = vec![None; samples.len()];
    for number in 0..samples.len() {
        let own = run.picture(number, |own| &samples[own], &AtomicBool::new(false)).unwrap();
        let place = run.place(number).unwrap_or(samples.len() - 1);
        all[place] = own;
    }
    all.into_iter().flatten().collect()
}

fn check(film: &[u8], name: &str, what: &str) {
    assert!(check_of(film, name, what, &samples(film)), "{what}: not read");
}

/// The samples of an AVI file, as `ffprobe` finds them.
fn packets(film: &[u8]) -> Vec<Vec<u8>> {
    let path =
        format!("{}/m4-{}-p{}.avi", env!("CARGO_TARGET_TMPDIR"), std::process::id(), film.len());
    std::fs::write(&path, film).unwrap();
    let ended = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v",
            "-show_entries",
            "packet=size,pos",
            "-of",
            "csv=p=0",
        ])
        .arg(&path)
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    let own = String::from_utf8(ended.stdout).unwrap();
    let mut all = Vec::new();
    for line in own.lines() {
        let numbers: Vec<usize> = line.split(',').filter_map(|own| own.parse().ok()).collect();
        let [size, at] = numbers[..] else { continue };
        all.push(film[at..at + size].to_vec());
    }
    all
}

/// False if the other does not read it.
fn check_of(film: &[u8], name: &str, what: &str, samples: &[Vec<u8>]) -> bool {
    let ours = ours(samples, name);
    let (theirs, words) = theirs(film, name);
    if words.contains("rror at MB") {
        return false;
    }
    let first = ours.first().unwrap();
    let sizes = first.planes.each_ref().map(|own| own.samples.len());
    let one: usize = sizes.iter().sum();
    assert_eq!(theirs.len(), ours.len() * one, "{what}");
    for (number, (own, wanted)) in ours.iter().zip(theirs.chunks(one)).enumerate() {
        assert!(own.complete, "{what}: {number}");
        let mut wanted = wanted;
        for (plane, own) in own.planes.iter().enumerate() {
            let (these, more) = wanted.split_at(own.samples.len());
            wanted = more;
            let off = own.samples.iter().zip(these).position(|(one, two)| one != two);
            let off = off.map(|own_off| (own_off % own.width, own_off / own.width));
            assert_eq!(off, None, "{what}: picture {number}, plane {plane}");
        }
    }
    true
}

/// Something that moves, with noise, and larger than what is made of it, so that motions leave the picture.
const SOURCE: &str = "-f lavfi -i testsrc2=s=208x160:r=25:d=2,noise=alls=12:allf=t,rotate=a=0.4*t:c=gray,crop=178:138";

fn film(how: &str) {
    let own = ffmpeg(SOURCE, &[], &format!("-c:v mpeg4 {how} -f m4v"));
    check(&own, "m4v", how);
}

/// The same of whole macroblocks: with quarters of samples `FFmpeg` keeps blocks near the part that is shown, and the standard near the
/// whole macroblocks.
fn whole(how: &str) {
    let source = SOURCE.replace("178:138", "176:144");
    let own = ffmpeg(&source, &[], &format!("-c:v mpeg4 {how} -f m4v"));
    check(&own, "m4v", how);
}

/// With fields, and pictures between others. `FFmpeg` 8.0 loses the motions of fields when it makes a macroblock of those that the
/// later picture has (§7.6.2.2), and with quarters of samples foretells the second motion of fields from twice the last: what that touches must be nearer to what was encoded than its own.
fn fields_between(how: &str) {
    let film = ffmpeg(SOURCE, &[], &format!("-c:v mpeg4 {how} -f m4v"));
    let source = ffmpeg(SOURCE, &[], "-pix_fmt yuv420p -f rawvideo");
    let (theirs, ours) = (theirs(&film, "m4v").0, ours(&samples(&film), "m4v"));
    let one = source.len() / ours.len();
    let (mut own_error, mut their_error, mut same) = (0u64, 0u64, 0);
    let all = ours.iter().zip(theirs.chunks(one)).zip(source.chunks(one));
    for ((own, theirs), source) in all {
        assert!(own.complete, "{how}");
        let own: Vec<u8> = own.planes.iter().flat_map(|own| own.samples.clone()).collect();
        same += usize::from(own == theirs);
        let error = |of: &[u8]| -> u64 {
            of.iter().zip(source).map(|(a, b)| u64::from(a.abs_diff(*b)).pow(2)).sum()
        };
        own_error += error(&own);
        their_error += error(theirs);
    }
    // (All that others are made of, at the least.)
    assert!(same >= 17, "{how}: {same}");
    assert!(own_error < their_error, "{how}: {own_error} {their_error}");
}

#[test]
fn the_simplest() {
    film("-g 1 -q:v 3");
    film("-g 1 -q:v 14");
    film("-g 1 -q:v 31");
    film("-g 12 -q:v 2");
    film("-g 12 -q:v 9");
}

#[test]
fn with_more_motions() {
    film("-flags +mv4+aic -mbd rd -q:v 4 -g 25");
    film("-flags +mv4 -mbd rd -me_range 300 -q:v 12 -g 25");
}

#[test]
fn with_pictures_between() {
    film("-bf 2 -q:v 5 -g 20");
    film("-bf 3 -flags +mv4+aic -mbd rd -q:v 3 -g 20");
}

#[test]
fn with_quarters() {
    whole("-flags +qpel -q:v 5 -g 20");
    whole("-flags +qpel+mv4+aic -mbd rd -bf 2 -q:v 5 -g 20");
}

#[test]
fn with_weights() {
    film("-mpeg_quant 1 -q:v 4 -g 20 -bf 2");
    film("-mpeg_quant 1 -flags +aic+mv4 -mbd rd -q:v 2 -g 3");
}

#[test]
fn with_fields() {
    film("-flags +ildct+ilme -top 1 -q:v 4 -g 20");
    film("-flags +ildct+ilme -alternate_scan 1 -q:v 4 -g 20");
    fields_between("-flags +ildct+ilme+aic -mbd rd -top 0 -q:v 4 -g 20 -bf 2");
    fields_between("-flags +ildct+ilme -top 1 -q:v 4 -g 20 -bf 1");
    fields_between("-flags +ildct+ilme+qpel -top 1 -q:v 3 -g 20 -bf 2");
}

#[test]
fn in_packets() {
    film("-ps 300 -q:v 6 -g 20 -bf 2");
    film("-ps 200 -flags +aic+mv4 -mbd rd -data_partitioning 1 -q:v 6 -g 20");
}

#[test]
fn with_changing_scales() {
    film("-b:v 300k -mbd rd -qmin 1 -lumi_mask 0.4 -dark_mask 0.3 -g 20 -bf 2 -flags +mv4+aic");
    film("-b:v 200k -trellis 2 -cmp rd -g 10");
}

#[test]
fn of_telephones() {
    let of = |how: &str| {
        let source = SOURCE.replace("178:138", "176:144");
        let own = ffmpeg(&source, &[], &format!("-c:v h263 {how} -f h263"));
        check(&own, "h263", how);
    };
    of("-g 12 -q:v 4");
    of("-g 12 -q:v 20");
    of("-g 12 -q:v 8 -ps 200");
}

/// The pictures of a Flash film: tags of 11 bytes, with their length after the first, and 4 bytes after each. The first of a picture's own says what it is.
fn tags(film: &[u8]) -> Vec<Vec<u8>> {
    let mut all = Vec::new();
    let mut rest = &film[13..];
    while let Some((head, own)) = rest.split_first_chunk::<11>() {
        let size = u32::from_be_bytes([0, head[1], head[2], head[3]]).try_into().unwrap();
        if head[0] == 9 {
            all.push(own[1..size].to_vec());
        }
        rest = &own[size + 4..];
    }
    all
}

#[test]
fn of_flash() {
    let of = |size: &str, how: &str| {
        let source = SOURCE.replace("178:138", size);
        let own = ffmpeg(&source, &[], &format!("-c:v flv {how} -f flv"));
        assert!(check_of(&own, "flv", how, &tags(&own)), "{how}: not read");
    };
    of("176:144", "-g 12 -q:v 4");
    of("160:120", "-g 12 -q:v 20");
    of("178:138", "-g 12 -q:v 1");
    of("178:138", "-g 25 -q:v 6 -flags +mv4 -mbd rd -me_range 300");
    of("32:138", "-g 1 -q:v 2");
}

/// The first kind of it, which no encoder at hand writes, has the same data as telephones have after another head.
#[test]
fn of_the_first_flash() {
    let source = SOURCE.replace("178:138", "176:144");
    let own = ffmpeg(&source, &[], "-c:v h263 -g 12 -q:v 3 -f h263");
    let phone = samples(&own);
    let flash: Vec<Vec<u8>> = phone.iter().map(|own| as_flash(own, false)).collect();
    assert!(
        ours(&flash, "flv")
            .iter()
            .map(|own| &own.planes)
            .eq(ours(&phone, "h263").iter().map(|own| &own.planes))
    );
    // A picture that nothing is made of: the next is as if it were not there.
    let mut spare = flash.clone();
    spare[5] = as_flash(&phone[5], true);
    let mut without = flash.clone();
    without.remove(5);
    let (spare, without) = (ours(&spare, "flv"), ours(&without, "flv"));
    assert!(
        spare[6..].iter().map(|own| &own.planes).eq(without[5..].iter().map(|own| &own.planes))
    );
}

/// A picture of 176 by 144 of telephones, with the head that Flash has: that is a byte shorter.
fn as_flash(own: &[u8], is_spare: bool) -> Vec<u8> {
    let first = u64::from_be_bytes(*own.first_chunk().unwrap());
    let part = |from: u32, long: u32| first << from >> (64 - long);
    // (22 bits of a start, 8 of time, 5 that are always the same, 3 of size, the kind, 4 that are 0, 5 of scale, and one that is 0.)
    let kind = if is_spare { 2 } else { part(38, 1) };
    let head = 1 << 47 | part(22, 8) << 34 | 3 << 31 | kind << 29 | part(43, 5) << 23;
    // (The rest from its 50th bit on, which is the 42nd here: the head ends with that, and 6 bits of the rest.)
    let head = head | part(49, 7) << 16;
    [&head.to_be_bytes()[..6], &own[7..]].concat()
}

/// As the encoder of most films in AVI files does it: two pictures in one sample, and then one that is empty; and the whole picture turned
/// and stretched.
#[test]
fn of_xvid() {
    let of = |how: &str| {
        let source = SOURCE.replace("178:138", "176:144");
        let own = ffmpeg(&source, &[], &format!("-c:v libxvid {how} -f avi"));
        assert!(check_of(&own, "avi", how, &packets(&own)), "{how}: not read");
    };
    of("-gmc 1 -q:v 4 -g 20");
    of("-gmc 1 -mpeg_quant 1 -flags +aic -q:v 8 -g 25");
    of("-bf 2 -flags +mv4 -q:v 4 -g 20");
    of("-gmc 1 -bf 2 -flags +mv4+qpel -me_quality 6 -q:v 4 -g 20");
}

/// Films drawn by lot, so many of each kind: more if `MANY` says so.
fn lots(asked: Asked) {
    let many = std::env::var("MANY").map_or(12, |own| own.parse().unwrap());
    let mut read = 0;
    for seed in 1..=many {
        let own = Asked { seed, ..asked };
        let samples = drawn(own);
        read += u32::from(check_of(&samples.concat(), "m4v", &format!("{own:?}"), &samples));
    }
    // (Lots make first numbers below nothing now and then, which no film has: `FFmpeg` gives such a macroblock up without a word of why.)
    assert!(u64::from(read) * 10 >= many * 8, "{asked:?}: {read}");
}

const PLAIN: Asked = Asked {
    seed: 1,
    size: (96, 64),
    kinds: "IPBBPBPP",
    has_fields: false,
    is_quarter: false,
    warp: (1, 0),
    weights: 0,
    has_packets: false,
    is_apart: false,
    is_two_way: false,
    skips: 6,
};

#[test]
fn drawn_by_lot() {
    lots(PLAIN);
    lots(Asked { is_quarter: true, ..PLAIN });
    lots(Asked { skips: 2, has_packets: true, ..PLAIN });
}

#[test]
fn drawn_with_fields() {
    lots(Asked { has_fields: true, ..PLAIN });
    lots(Asked { has_fields: true, is_quarter: true, has_packets: true, ..PLAIN });
}

#[test]
fn drawn_with_weights() {
    lots(Asked { weights: 1, ..PLAIN });
    lots(Asked { weights: 2, has_packets: true, ..PLAIN });
}

#[test]
fn drawn_apart() {
    lots(Asked { is_apart: true, has_packets: true, ..PLAIN });
    lots(Asked { is_apart: true, has_packets: true, is_two_way: true, ..PLAIN });
    lots(Asked { is_apart: true, is_two_way: true, is_quarter: true, weights: 1, ..PLAIN });
}

#[test]
fn drawn_and_turned() {
    for points in 1..4 {
        for finer in 0..4 {
            let kinds = "ISBBSPSB";
            lots(Asked { warp: (points, finer), kinds, has_packets: finer > 1, ..PLAIN });
        }
    }
    lots(Asked { warp: (2, 1), kinds: "ISSBS", is_quarter: true, ..PLAIN });
}

/// Films of `RealVideo` drawn by lot, each picture compared to the last bit.
fn real(asked: Real) {
    let (setup, samples) = made::real::film(asked);
    let name = if asked.version >> 28 == 1 { "rv10" } else { "rv20" };
    let film = made::real::avi(asked, &setup, &samples);
    let before = format!("-cpuflags 0 -flags +bitexact -idct simple -f avi -c:v {name} -i INPUT");
    let (theirs, words) = with_words(
        &before,
        &film,
        "-noautoscale -fps_mode passthrough -pix_fmt yuv420p -f rawvideo",
    );
    assert_eq!(words, "", "{asked:?}");
    let mut run = Run::real(Limits::default(), &setup).unwrap();
    for own in &samples {
        assert!(run.push(own).unwrap().sound, "{asked:?}");
    }
    let mut all = vec![None; samples.len()];
    for number in 0..samples.len() {
        let own = run.picture(number, |own| &samples[own], &AtomicBool::new(false)).unwrap();
        all[run.place(number).unwrap_or(samples.len() - 1)] = own;
    }
    let all: Vec<_> = all.into_iter().flatten().collect();
    let is_later = asked.version >> 20 & 255 >= 2;
    let mut rest = &theirs[..];
    for (number, own) in all.iter().enumerate() {
        // (`FFmpeg` 8.0.1 does not give the last picture of each size, where there can be some between others.)
        if is_later && all.get(number + 1).is_none_or(|next| next.info.width != own.info.width) {
            continue;
        }
        assert!(own.complete, "{asked:?}: {number}");
        let own: Vec<u8> = own.planes.iter().flat_map(|own| own.samples.clone()).collect();
        let theirs = rest.split_off(..own.len()).unwrap();
        let off = own.iter().zip(theirs).position(|(one, two)| one != two);
        assert_eq!(off, None, "{asked:?}: picture {number}");
    }
    assert!(rest.is_empty(), "{asked:?}");
}

#[test]
fn of_real_video_1() {
    for seed in 1..=12 {
        let version = if seed % 3 == 0 { 0x1000_1000 } else { 0x1000_3001 };
        let version = if seed % 3 == 1 { 0x1000_0000 } else { version };
        let size = if seed % 2 == 0 { (96, 80) } else { (176, 144) };
        real(Real { seed, size, kinds: "IPPPPIPP", version, has_long: seed % 4 < 2, other: None });
    }
}

#[test]
fn of_real_video_2() {
    for seed in 1..=12 {
        let version = if seed % 3 == 0 { 0x2010_0001 } else { 0x2020_1002 };
        let kinds = if seed % 3 == 0 { "IPPPIPP" } else { "IPBBPBIBBPP" };
        let size = if seed % 2 == 0 { (96, 80) } else { (176, 144) };
        real(Real { seed, size, kinds, version, has_long: seed % 4 < 2, other: None });
    }
}

/// Pictures of two sizes in one film.
#[test]
fn of_real_video_that_changes_its_size() {
    for (seed, version) in [(1, 0x2010_0001), (2, 0x2020_1002)] {
        let other = Some((64, 48));
        let kinds = "IPPIPIPPIPP";
        real(Real { seed, size: (176, 144), kinds, version, has_long: true, other });
    }
}
