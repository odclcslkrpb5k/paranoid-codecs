//! What a PNM file may be besides right: cut short, with too much in it, too large, or none at all.
#![expect(clippy::unwrap_used, reason = "a test: a failure is a test failure")]

use paranoid_pnm::{Channels, Error, Image, Limits, decode, decode_metered, probe};

fn read(data: &[u8]) -> Image {
    decode(data, Limits::default()).unwrap()
}

#[test]
fn a_file_cut_short_is_shown_as_far_as_it_goes() {
    for (data, known) in [
        (&b"P2 2 2 255 10 20 30"[..], &[10, 20, 30, 0][..]),
        (b"P2 2 2 255 10 20 x 30", &[10, 20, 0, 0]),
        (b"P1 3 2 1 0 1 1", &[0, 255, 0, 0, 0, 0]),
        (b"P1 3 2 10121", &[0, 255, 0, 0, 0, 0]),
        (b"P5 2 2 255 abc", b"abc\0"),
        (b"P5 2 2 65535 aabbc", b"ab\0\0"),
        (
            b"P4 9 2 \xF0\x00\x0F",
            &[0, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0],
        ),
        (b"P7\nWIDTH 1\nHEIGHT 2\nDEPTH 2\nMAXVAL 255\nENDHDR\nabc", b"abc\0"),
        (b"P5 2 2 255\n", &[0; 4]),
        (b"P3 1 1 255", &[0; 3]),
    ] {
        let image = read(data);
        assert_eq!((image.raster.samples(), image.complete), (known, false));
    }
}

#[test]
fn what_is_past_the_picture_or_its_levels_does_no_harm() {
    let image = read(b"P5 2 1 100 \xFF\x32more");
    assert!(image.complete && image.raster.samples() == [255, 128]);
    let image = read(b"P2 2 1 100 99999999999999999999 0 7 7 7");
    assert!(image.complete && image.raster.samples() == [255, 0]);
    // Digits of a bit each need no space; remarks may stand anywhere among them.
    let image = read(b"P1#here\n2#there\r2\n#\n0#1\n1 10#");
    assert!(image.complete && image.raster.samples() == [255, 0, 0, 255]);
    // A remark after the last number of a header takes its line; one after white space is samples.
    assert_eq!(read(b"P5 1 1 255#so\na").raster.samples(), b"a");
    assert_eq!(read(b"P5 1 1 255 #so\na").raster.samples(), b"#");
}

#[test]
fn what_is_none_is_refused() {
    let is = |data: &[u8]| probe(data, Limits::default());
    let info =
        is(b"P7\nDEPTH 4\nHEIGHT 3\nTUPLTYPE A\nTUPLTYPE B\nWIDTH 2\nMAXVAL 9\nENDHDR\n").unwrap();
    assert_eq!((info.width, info.height, info.channels, info.most), (2, 3, Channels::RGBA, 9));
    for wrong in [
        &b"P8 1 1 1 "[..],
        b"P0 1 1 1 ",
        b"Q5 1 1 1 ",
        b"P51 1 1 ",
        b"x",
        b"P5 1 x 1 ",
        b"P5 1 1 255x",
        b"P5 0 1 255 ",
        b"P5 1 0 255 ",
        b"P5 1 1 0 ",
        b"P5 1 1 65536 ",
        b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 5\nMAXVAL 1\nENDHDR\n",
        b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 0\nMAXVAL 1\nENDHDR\n",
        b"P7\nWIDTH 1\nHEIGHT 1\nMAXVAL 1\nENDHDR\n",
        b"P7\nWIDTH 1\nLENGTH 1\nHEIGHT 1\nDEPTH 1\nMAXVAL 1\nENDHDR\n",
    ] {
        assert!(matches!(is(wrong), Err(Error::Corrupt(_))), "{}", wrong.escape_ascii());
    }
    for short in [&b""[..], b"P", b"P5", b"P5 1", b"P5 1 1 255", b"P7\nWIDTH 1\n", b"P5 1 1 255#"] {
        assert_eq!(is(short), Err(Error::Truncated), "{}", short.escape_ascii());
    }
}

#[test]
fn limits_are_applied_before_anything_is_made() {
    let data = b"P5 20 10 255\n";
    let with = |max_side, max_pixels, max_work| {
        decode(data, Limits { max_side, max_pixels, max_work }).map(|_| ())
    };
    let mut work = 0;
    decode_metered(data, Limits::default(), &mut work).unwrap();
    assert!(work >= 200);
    let large = Err(Error::TooLarge { width: 20, height: 10 });
    assert_eq!(with(20, 200, work), Ok(()));
    assert_eq!((with(19, 200, work), with(20, 199, work)), (large, large));
    assert_eq!(with(20, 200, work.wrapping_sub(1)), Err(Error::WorkLimit));
}

#[test]
fn errors_say_what_they_are() {
    let large = Error::TooLarge { width: 71, height: 72 }.to_string();
    assert!(large.contains("71") && large.contains("72"), "{large}");
    assert!(Error::Corrupt("this").to_string().ends_with("this"));
    assert_ne!(Error::Truncated.to_string(), Error::WorkLimit.to_string());
}
