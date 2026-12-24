//! Raw files of seven cameras, from the archive of public samples at raw.pixls.us: which previews they have was
//! found by going through each for JPEGs, by other means than this crate's; and each is to be what `djpeg`
//! makes of those bytes.
#![expect(
    clippy::unwrap_used,
    clippy::disallowed_methods,
    reason = "a test: real files and a reference, where a failure is a test failure"
)]

use paranoid_raw::{Error, Limits, decode, probe};
use std::io::Write as _;
use std::process::{Command, Stdio};

/// Where in a file a preview begins, and its size.
type Place = (usize, u32, u32);

fn file(kind: &str) -> Vec<u8> {
    std::fs::read(format!("/opt/raw/{kind}")).unwrap()
}

/// `djpeg`'s pixels, after the header of a PPM.
fn djpeg(jpeg: &[u8]) -> Vec<u8> {
    let mut child =
        Command::new("djpeg").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let (mut stdin, jpeg) = (child.stdin.take().unwrap(), jpeg.to_vec());
    // (It may stop before what comes after the picture.)
    let writer = std::thread::spawn(move || stdin.write_all(&jpeg).is_ok());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    let mut rest = &output.stdout[..];
    for _ in 0..3 {
        let end = rest.iter().position(|&b| b == b'\n').unwrap();
        rest = rest.split_at(end.checked_add(1).unwrap()).1;
    }
    rest.to_vec()
}

#[test]
fn cameras_own_pictures_are_found_and_shown() {
    // Where in the file each begins, and its size.
    let cases: [(&str, &[Place]); 6] = [
        ("arw", &[(144_034, 1616, 1080), (38_516, 160, 120)]),
        ("cr2", &[(42_426, 1936, 1288), (34_072, 160, 120)]),
        ("cr3", &[(540_160, 4320, 2880), (114_768, 1620, 1080), (27_504, 160, 120)]),
        ("crw", &[(2_257_380, 640, 480)]),
        ("raf", &[(148, 1280, 960)]),
        ("rw2", &[(1536, 1920, 1920)]),
    ];
    for (kind, expected) in cases {
        let data = file(kind);
        let info = probe(&data, Limits::default()).unwrap();
        assert_eq!(info.orientation, 1, "{kind}");
        let found = info.previews.iter().map(|one| {
            let from = data.windows(2048).position(|part| one.jpeg(&data).starts_with(part));
            (from.unwrap(), one.width, one.height)
        });
        assert_eq!(found.collect::<Vec<_>>(), expected, "{kind}");
        // The second largest where the largest would take long to compare.
        let (_, width, height) = expected.iter().find(|one| one.1 < 4000).unwrap();
        let wanted = Some((*width, *height));
        let image = decode(&data, wanted, Limits::default()).unwrap();
        assert!(image.complete, "{kind}");
        assert_eq!((image.raster.size().width(), image.raster.size().height()), (*width, *height));
        let theirs = djpeg(info.best(wanted).unwrap().jpeg(&data));
        assert!(image.raster.samples() == theirs, "{kind}: not djpeg's pixels");
    }
    // One that has none.
    assert_eq!(probe(&file("dng"), Limits::default()), Err(Error::NoPreview));
}
