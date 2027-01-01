//! What a film's pictures are, as `FFmpeg` was told to make them.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::disallowed_methods,
    reason = "a test: small made films, where a failure is a test failure"
)]

use paranoid_film::{Chroma, Coding, Film, Layout, Level, Limits, Reader};
use std::process::Command;

/// A film that `FFmpeg` writes, of 16 pictures of 64 by 64.
fn made(name: &str, how: &str) -> Vec<u8> {
    let path = format!("{}/facts-{}-{name}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    let from = "-v error -y -f lavfi -i testsrc2=s=128x128:r=25:d=0.6";
    let all: Vec<&str> = from.split(' ').chain(how.split(' ')).chain([path.as_str()]).collect();
    assert!(
        Command::new("ffmpeg").env("SVT_LOG", "1").args(all).status().unwrap().success(),
        "{name} {how}"
    );
    let data = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    data
}

/// The film, and the bytes of its first sample.
fn read(data: &[u8]) -> (Reader, Vec<u8>) {
    let mut reader = Reader::new(data.len() as u64, Limits::default());
    while let Some(own) = reader.wants() {
        reader.give(&data[own.start as usize..own.end as usize]).unwrap();
    }
    let film: &Film = reader.film();
    let mut first = Vec::new();
    if let Some(own) = film.sample(0, 0) {
        let bytes = &data[own.at as usize..][..own.size as usize];
        film.unpack(0, 0, bytes, &mut first).unwrap();
    }
    (reader, first)
}

fn told(own: Coding) -> String {
    let level = own.level.map_or(String::from("-"), |own| own.to_string());
    let tier = if own.is_high_tier { " high" } else { "" };
    format!("{} {level}{tier} {} {}", own.profile.unwrap_or("-"), own.depth, own.chroma)
}

#[test]
fn how_pictures_are_coded_is_told() {
    let x264 = "-c:v libx264 -preset ultrafast";
    let x265 = "-c:v libx265 -preset ultrafast -x265-params log-level=error";
    let av1 = "-c:v libsvtav1 -preset 12 -svtav1-params tune=1";
    let vp9 = "-c:v libvpx-vp9 -deadline realtime -cpu-used 8";
    for (names, how, wanted) in [
        (
            "mp4 mkv",
            format!("{x264} -profile:v baseline -level 3.0 -pix_fmt yuv420p"),
            "Constrained Baseline 3 8 4:2:0",
        ),
        (
            "mp4 mkv",
            format!("{x264} -profile:v baseline -level 1b -pix_fmt yuv420p"),
            "Constrained Baseline 1b 8 4:2:0",
        ),
        (
            "mp4 mkv",
            format!("{x264} -preset medium -profile:v high -level 4.1 -pix_fmt yuv420p"),
            "High 4.1 8 4:2:0",
        ),
        ("mp4 mkv", format!("{x264} -level 5.2 -pix_fmt yuv420p10le"), "High 10 5.2 10 4:2:0"),
        ("mp4 mkv", format!("{x264} -level 4 -pix_fmt yuv422p10le"), "High 4:2:2 4 10 4:2:2"),
        ("mp4 mkv", format!("{x264} -level 4 -pix_fmt yuv444p"), "High 4:4:4 Predictive 4 8 4:4:4"),
        (
            "mp4 mkv",
            format!("{x265}:level-idc=5.1:high-tier=0 -pix_fmt yuv420p10le"),
            "Main 10 5.1 10 4:2:0",
        ),
        (
            "mp4 mkv",
            format!(
                "{x265}:level-idc=4.0:high-tier=1:vbv-maxrate=20000:vbv-bufsize=20000 -pix_fmt yuv420p"
            ),
            "Main 4 high 8 4:2:0",
        ),
        (
            "mp4 mkv",
            format!("{x265}:level-idc=3.1 -pix_fmt yuv444p12le"),
            "Range Extensions 3.1 12 4:4:4",
        ),
        ("mp4 mkv webm", format!("{av1} -pix_fmt yuv420p10le"), "Main 2 10 4:2:0"),
        ("mp4", format!("{vp9} -pix_fmt yuv420p"), "Profile 0 1 8 4:2:0"),
        ("mp4", format!("{vp9} -pix_fmt yuv422p10le"), "Profile 3 1 10 4:2:2"),
        ("webm mkv", format!("{vp9} -pix_fmt yuv420p"), "Profile 0 - 8 4:2:0"),
        ("webm mkv", format!("{vp9} -pix_fmt yuv420p12le"), "Profile 2 - 12 4:2:0"),
        ("webm mkv", format!("{vp9} -pix_fmt yuv440p"), "Profile 1 - 8 4:4:0"),
        ("webm mkv", format!("{vp9} -pix_fmt gbrp"), "Profile 1 - 8 4:4:4"),
        ("ts mpg", "-c:v mpeg2video -pix_fmt yuv420p".into(), "Main Main 8 4:2:0"),
        ("ts mkv", "-c:v mpeg2video -pix_fmt yuv422p".into(), "4:2:2 Main 8 4:2:2"),
    ] {
        for name in names.split(' ') {
            let data = made(&format!("a.{name}"), &how);
            let (reader, first) = read(&data);
            let own = reader.film().tracks()[0].coding(&first).unwrap();
            assert_eq!(told(own), wanted, "{name} {how}");
            // (Bytes that are cut off anywhere are no harm.)
            for end in 0..first.len().min(60) {
                let _own = reader.film().tracks()[0].coding(&first[..end]);
            }
        }
    }
    let data = made("a.mpg", "-c:v mpeg1video");
    let (reader, first) = read(&data);
    let own = reader.film().tracks()[0].coding(&first).unwrap();
    assert_eq!((own.level, own.depth, own.chroma), (None, 8, Chroma::Quarter));
    assert_eq!(Level::Number(4, 0).to_string(), "4");
}

#[test]
fn what_editors_work_with_is_told() {
    let dnxhr = "-c:v dnxhd -profile:v dnxhr";
    for (name, how, wanted, is_interlaced) in [
        (
            "a.mov",
            format!("{dnxhr}_hqx -s 256x120 -pix_fmt yuv422p10le"),
            "DNxHR HQX - 10 4:2:2",
            false,
        ),
        ("a.avi", format!("{dnxhr}_lb -s 256x120 -pix_fmt yuv422p"), "DNxHR LB - 8 4:2:2", false),
        (
            "a.mkv",
            format!("{dnxhr}_444 -s 256x120 -pix_fmt yuv444p10le"),
            "DNxHR 444 - 10 4:4:4",
            false,
        ),
        (
            "b.mov",
            "-c:v dnxhd -b:v 185M -flags +ildct -s 1920x1080 -pix_fmt yuv422p10le".into(),
            "DNxHD - 10 4:2:2",
            true,
        ),
    ] {
        let data = made(name, &format!("{how} -frames:v 1"));
        let (reader, first) = read(&data);
        let own = reader.film().tracks()[0].coding(&first).unwrap();
        assert_eq!(told(own), wanted, "{name}");
        assert_eq!(own.is_interlaced, Some(is_interlaced), "{name}");
        assert_eq!(own.colour.unwrap().primaries, 1, "{name}");
    }
    for (name, pixels, wanted) in [
        ("d.mov", "yuv422p10le", "422 - 10 4:2:2"),
        ("d.avi", "gbrp12le", "444 - 12 4:4:4"),
        ("d.mkv", "gbrap12le", "4444 - 12 4:4:4"),
    ] {
        let data = made(name, &format!("-c:v cfhd -s 64x48 -pix_fmt {pixels} -frames:v 1"));
        let (reader, first) = read(&data);
        let track = &reader.film().tracks()[0];
        let own = track.coding(&first).unwrap();
        assert_eq!(told(own), wanted, "{name}");
        assert_eq!(own.is_interlaced, Some(false), "{name}");
        assert!(track.coding(&first[..40]).is_none(), "{name}");
    }
    // RGB of all of the range has no other mark than this.
    for (format, is_full) in [("gbrp10le", true), ("yuv444p10le", false)] {
        let how = format!("{dnxhr}_444 -s 256x120 -pix_fmt {format} -frames:v 1");
        let (reader, _) = read(&made("c.mov", &how));
        let own = reader.film().tracks()[0].colour.unwrap();
        assert_eq!(own.is_full, Some(is_full), "{format}");
    }
}

#[cfg(all(feature = "h264", feature = "hevc"))]
#[test]
fn a_film_in_packets_says_it_too() {
    for (how, wanted) in [
        ("-c:v libx264 -preset ultrafast -level 4.2 -pix_fmt yuv420p10le", "High 10 4.2 10 4:2:0"),
        (
            "-c:v libx265 -preset ultrafast -x265-params log-level=error:level-idc=4.1:high-tier=0 -pix_fmt yuv422p10le",
            "Range Extensions 4.1 10 4:2:2",
        ),
    ] {
        let data = made("b.ts", how);
        let (reader, first) = read(&data);
        assert_eq!(told(reader.film().tracks()[0].coding(&first).unwrap()), wanted);
        let encoder = reader.film().tracks()[0].encoder(&first).unwrap().unwrap();
        assert!(encoder.starts_with("x26") && encoder.contains("options: "), "{encoder}");
    }
}

#[test]
fn the_encoder_says_how_it_was_set() {
    for name in ["mp4", "mkv"] {
        for how in ["-c:v libx264 -crf 27", "-c:v libx265 -x265-params log-level=error:crf=27"] {
            let data = made(&format!("c.{name}"), how);
            let (reader, first) = read(&data);
            let track = &reader.film().tracks()[0];
            let own = track.encoder(&first).unwrap().unwrap();
            assert!(own.starts_with("x26") && own.contains("crf=27.0"), "{own}");
            assert!(own.is_ascii());
        }
    }
    let (reader, first) = read(&made("c.webm", "-c:v libvpx-vp9 -deadline realtime"));
    assert_eq!(reader.film().tracks()[0].encoder(&first), Ok(None));
}

/// How light it is: as `FFmpeg` writes it in MP4 and Matroska, and within the pictures' own headers, where nothing else says it.
#[test]
fn how_light_a_film_is_is_told() {
    let said = "master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1):max-cll=1000,400";
    let how = format!(
        "-c:v libx265 -preset ultrafast -pix_fmt yuv420p10le -x265-params log-level=error:hdr10=1:repeat-headers=1:{said}"
    );
    let mut kinds = vec!["mp4", "mkv"];
    if cfg!(feature = "hevc") {
        kinds.push("ts");
    }
    for name in kinds {
        let (reader, first) = read(&made(&format!("d.{name}"), &how));
        let track = &reader.film().tracks()[0];
        // (Without the sample only what the film says itself.)
        for first in [&first[..], &[]] {
            let Some(own) = track.light(first) else {
                assert!(name == "ts" && first.is_empty(), "{name} {}", first.len());
                continue;
            };
            assert_eq!((own.most, own.mean), (Some(1000), Some(400)), "{name}");
            let own = own.screen.unwrap();
            assert_eq!((own.red, own.green), ((34000, 16000), (13250, 34500)), "{name}");
            assert_eq!((own.blue, own.white), ((7500, 3000), (15635, 16450)), "{name}");
            assert_eq!((own.most, own.least), (10_000_000, 1), "{name}");
        }
    }
    let (reader, first) = read(&made("e.mp4", "-c:v libx264"));
    assert_eq!(reader.film().tracks()[0].light(&first), None);
}

/// Colours as the codec's own headers have them, whatever the film says; with all that may come before them in a header.
#[test]
fn colours_are_told_by_the_codec_too() {
    let hdr = (9, 16, 9, Some(false));
    let odd = (6, 1, 6, Some(false));
    let x265 = "libx265 -x265-params log-level=error";
    for (names, codec, format, wanted) in [
        ("mp4 mkv", "libx264", "yuv420p10le", Some(hdr)),
        ("mp4", "libx264", "yuv420p10le", Some((9, 16, 9, Some(true)))),
        (
            "mkv",
            "libx264 -x264-params cqm=jvt:interlaced=1:sar=5/7:overscan=show",
            "yuv420p10le",
            Some(odd),
        ),
        ("mkv", "libx264 -x264-params cqm4=9,9,9,9,9,9,9,9,9,9,9,9,9,9,9,9", "yuv444p", Some(odd)),
        ("mkv", "libx264 -profile:v baseline -bf 0", "yuv420p", Some(odd)),
        ("mp4 mkv", x265, "yuv420p10le", Some(hdr)),
        (
            "mkv",
            "libx265 -x265-params log-level=error:scaling-list=default:temporal-layers=3:bframes=8:ref=5",
            "yuv420p",
            Some(odd),
        ),
        ("mkv", x265, "yuv422p10le", Some(hdr)),
        ("mp4 mkv webm", "libsvtav1 -preset 12", "yuv420p10le", Some(hdr)),
        ("mkv", "libaom-av1 -cpu-used 8", "yuv420p", Some(odd)),
        ("mp4", "libvpx-vp9 -deadline realtime", "yuv420p", Some(odd)),
        ("mkv", "libvpx-vp9 -deadline realtime", "yuv420p10le", Some((9, 2, 9, Some(false)))),
        ("mkv", "libvpx-vp9 -deadline realtime", "gbrp", Some((1, 13, 0, Some(true)))),
        ("ts mkv", "mpeg2video", "yuv420p", Some((6, 1, 6, None))),
        ("ts", "mpeg1video", "yuv420p", None),
    ] {
        // (The pictures say it: `FFmpeg` 8 goes by them, and not by what it is told of the film.)
        let (light, matrix) = match wanted {
            Some((9, ..)) => ("bt2020:color_trc=smpte2084", "bt2020nc"),
            Some((1, ..)) => ("bt709:color_trc=iec61966-2-1", "gbr"),
            _ => ("smpte170m:color_trc=bt709", "smpte170m"),
        };
        let range = if matches!(wanted, Some((.., Some(true)))) { "pc" } else { "tv" };
        let set = format!("setparams=color_primaries={light}:colorspace={matrix}:range={range}");
        let how = format!("-vf format={format},{set} -c:v {codec}");
        for name in names.split(' ') {
            let (reader, first) = read(&made(&format!("f.{name}"), &how));
            let own = reader.film().tracks()[0].coding(&first).unwrap().colour;
            let own = own.map(|own| (own.primaries, own.transfer, own.matrix, own.is_full));
            assert_eq!(own, wanted, "{name} {how}");
        }
    }
}

/// Whether pictures may be of two fields, and how many others are kept to make one of.
#[test]
fn fields_and_pictures_that_are_kept_are_told() {
    let x265 = "-c:v libx265 -x265-params log-level=error";
    // (Of fields `x265` keeps two for each picture.)
    for (name, how, wanted) in [
        ("mp4", "-c:v libx264 -x264-params ref=3:bframes=0".into(), (Some(false), Some(3))),
        (
            "mkv",
            "-c:v libx264 -x264-params ref=2:bframes=0:interlaced=1".into(),
            (Some(true), Some(2)),
        ),
        ("mkv", format!("{x265}:ref=3:bframes=0"), (Some(false), Some(3))),
        ("mkv", format!("{x265}:ref=1:bframes=0:interlace=tff"), (Some(true), Some(2))),
        ("ts", "-c:v mpeg2video".into(), (Some(false), None)),
        ("ts", "-c:v mpeg2video -flags +ildct+ilme".into(), (Some(true), None)),
        ("mpg", "-c:v mpeg1video".into(), (Some(false), None)),
        ("webm", "-c:v libvpx-vp9 -deadline realtime".into(), (Some(false), None)),
    ] {
        let (reader, first) = read(&made(&format!("f.{name}"), &how));
        let own = reader.film().tracks()[0].coding(&first).unwrap();
        assert_eq!((own.is_interlaced, own.references), wanted, "{name} {how}");
    }
}

/// What sound is said to be, as `FFmpeg` was told to make it.
#[test]
fn how_sound_is_coded_is_told() {
    const STEREO: u32 = 3;
    let six = "-af pan=5.1|c0=c0|c1=c0|c2=c0|c3=c0|c4=c0|c5=c0";
    let six_beside = "-af pan=5.1(side)|c0=c0|c1=c0|c2=c0|c3=c0|c4=c0|c5=c0";
    let eight = "-af pan=7.1|c0=c0|c1=c0|c2=c0|c3=c0|c4=c0|c5=c0|c6=c0|c7=c0";
    for (names, how, wanted) in [
        ("mkv ts aac", "-c:a aac -ac 2 -b:a 96k".into(), (Some("LC"), STEREO, None)),
        ("mkv ts", format!("{six} -c:a aac"), (Some("LC"), 0x3F, None)),
        (
            "mp4 mkv ts ac3",
            format!("{six_beside} -c:a ac3 -b:a 448k"),
            (None, 0x60F, Some(448_000)),
        ),
        ("mkv ac3", "-ar 44100 -ac 1 -c:a ac3 -b:a 96k".into(), (None, 4, Some(96_000))),
        (
            "mp4 mkv ts eac3",
            format!("{six_beside} -c:a eac3 -b:a 384k"),
            (None, 0x60F, Some(384_000)),
        ),
        (
            "mkv ts dts",
            format!("{six_beside} -c:a dca -strict -2 -b:a 768k"),
            (None, 0x60F, Some(768_000)),
        ),
        ("mkv", format!("{six_beside} -c:a truehd -strict -2"), (None, 0x60F, None)),
        (
            "mp4 mkv ts mp2",
            "-ac 2 -ar 44100 -c:a mp2 -b:a 192k".into(),
            (Some("Layer II"), STEREO, Some(192_000)),
        ),
        ("mkv mp3", "-ac 2 -c:a libmp3lame -b:a 128k".into(), (Some("Layer III"), STEREO, None)),
        (
            "mkv ogg",
            "-ac 2 -ar 44100 -c:a libvorbis -b:a 128k".into(),
            (None, STEREO, Some(128_000)),
        ),
        ("mp4 mkv ogg", format!("{six} -c:a libopus"), (None, 0x3F, None)),
        ("mkv flac mp4", format!("{eight} -c:a flac"), (None, 0x63F, None)),
        ("wma avi mkv", "-ac 2 -ar 44100 -c:a wmav2 -b:a 128k".into(), (None, 0, Some(128_000))),
        ("wav avi", format!("{six} -c:a pcm_s16le -ar 48000"), (None, 0x3F, Some(4_608_000))),
    ] {
        for name in names.split(' ') {
            let path =
                format!("{}/heard-{}-a.{name}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
            let from = "-v error -y -f lavfi -i sine=r=48000:d=0.5";
            let all = from.split(' ').chain(how.split(' ')).chain([path.as_str()]);
            assert!(Command::new("ffmpeg").args(all).status().unwrap().success(), "{name} {how}");
            let data = std::fs::read(&path).unwrap();
            std::fs::remove_file(&path).unwrap();
            let (reader, first) = read(&data);
            let track = &reader.film().tracks()[0];
            let own =
                track.sound_coding(&first).unwrap_or_else(|| panic!("{name} {how} {track:?}"));
            let (profile, speakers, mut speed) = wanted;
            // (MP4 says how many bits came of it; and FLAC none that `FFmpeg` tells of.)
            let is_said = name == "mp4";
            if is_said {
                assert!(own.speed.is_some() || speed.is_none(), "{name} {how}");
                speed = own.speed;
            }
            assert_eq!(
                (own.profile, own.speakers, own.speed),
                (profile, speakers, speed),
                "{name} {how}"
            );
        }
    }
    let (reader, _) = read(&made("g.mp4", "-c:v libx264"));
    assert_eq!(reader.film().tracks()[0].sound_coding(&[]), None);
}

#[test]
fn where_the_index_is_is_told() {
    for (name, how, wanted) in [
        ("mp4", "", Some(Layout::IndexLast)),
        ("mov", " -movflags +faststart", Some(Layout::IndexFirst)),
        ("mp4", " -movflags +frag_keyframe+empty_moov", Some(Layout::Fragments)),
        ("mkv", "", None),
    ] {
        let (reader, _) = read(&made(&format!("h.{name}"), &format!("-c:v libx264{how}")));
        assert_eq!(reader.film().layout(), wanted, "{name}{how}");
    }
    assert_eq!(Reader::new(9, Limits::default()).film().layout(), None);
}
