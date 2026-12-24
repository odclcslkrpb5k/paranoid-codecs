//! What comparing with libjxl does not show: files cut short and damaged, smaller pictures, colours to be shown, and limits.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

mod enc;

use enc::Kind;
use paranoid_jxl::{
    Error, Frames, Image, Limits, Look, Missing, Raster, Way, count, decode, decode_light,
    decode_metered, probe, profile,
};
use proptest::prelude::*;

const DAMAGED: Missing = Missing { damaged: true, limited: false, left_out: false };

fn stored(data: &[u8]) -> Image {
    decode_metered(data, Way::Stored, None, Limits::default(), &mut 0).unwrap()
}

/// How far apart samples of two pictures are, on average.
fn apart(a: &Raster, b: &Raster) -> f64 {
    assert_eq!((a.size(), a.channels()), (b.size(), b.channels()));
    let all: u64 =
        a.samples().iter().zip(b.samples()).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
    f64::from(u32::try_from(all).unwrap()) / f64::from(u32::try_from(a.samples().len()).unwrap())
}

/// The first `part` hundredths of a file.
fn first(data: &[u8], part: usize) -> &[u8] {
    &data[..data.len() * part / 100]
}

#[test]
fn files_cut_short_show_what_they_have() {
    // Coarse first and then finer: all of the picture is there soon, and the more there is the better.
    for more in ["-d 1 -p", "-d 1 --progressive_dc=1"] {
        let data = enc::file(Kind::Rgb, (700, 500), more);
        let whole = stored(&data);
        assert!(whole.missing.is_nothing());
        let mut before = 40.0;
        for part in [25, 50, 75, 95] {
            let found = stored(first(&data, part));
            assert_eq!(found.missing, DAMAGED, "{more} {part}");
            let off = apart(&found.raster, &whole.raster);
            assert!(off <= before, "{more} {part}: {off}, and with less {before}");
            before = off;
        }
        assert!(before < 3.0, "{more}: {before}");
    }
    // From the top down, in squares of 256: those that are there are as they were. (But at their edges, which filters
    // make of what is on both sides.)
    let data = enc::file(Kind::Rgb, (700, 500), "-d 0 -e 3 -g 1");
    let (whole, found) = (stored(&data), stored(first(&data, 60)));
    assert_eq!(found.missing, DAMAGED);
    let square = |own: &Raster| -> Vec<u8> {
        own.samples().chunks(700 * 3).take(200).flat_map(|row| row[..200 * 3].to_vec()).collect()
    };
    assert_eq!(square(&found.raster), square(&whole.raster));
    // Nothing of any picture.
    assert_eq!(decode(first(&data, 0), None, Limits::default()), Err(Error::Truncated));
    assert_eq!(decode(&data[..20], None, Limits::default()), Err(Error::Truncated));
}

/// What a reader gives until it is at the end.
fn all(data: &[u8], limits: Limits) -> Vec<Result<Image, Error>> {
    let mut frames = Frames::new(data, Way::Stored, limits).unwrap();
    let mut out = Vec::new();
    while let Some(frame) = frames.next_frame().transpose() {
        out.push(frame.map(|frame| frame.image));
    }
    assert_eq!(frames.next_frame(), Ok(None));
    assert!(frames.spent() <= limits.max_work);
    out
}

#[test]
fn pictures_that_move_are_read_as_far_as_they_go() {
    let limits = Limits::default();
    // A still one is a film of one picture, shown for no time.
    let still = enc::file(Kind::Rgba, (90, 70), "-d 1");
    let mut frames = Frames::new(still.as_slice(), Way::Stored, limits).unwrap();
    let only = frames.next_frame().unwrap().unwrap();
    assert_eq!((only.duration, only.image), (0, stored(&still)));
    assert_eq!((frames.next_frame(), count(&still, limits)), (Ok(None), Ok(1)));

    let data = std::fs::read("/opt/jxl-tests/animation_newtons_cradle/input.jxl").unwrap();
    let whole = all(&data, limits);
    assert_eq!(whole.first(), Some(&Ok(stored(&data))));
    // Cut short, those that are all there are as they were, and one more is there in part or not at all.
    let cut = first(&data, 50);
    let found = all(cut, limits);
    let (last, sound) = found.split_last().unwrap();
    assert!(sound.len() > 1 && sound == &whole[..sound.len()], "{} are whole", sound.len());
    assert!(
        last.as_ref().map_or_else(|why| *why == Error::Truncated, |own| own.missing == DAMAGED)
    );
    let told = usize::try_from(count(cut, limits).unwrap()).unwrap();
    assert!(told == found.len() || told == sound.len(), "{told} of {}", found.len());
    // The limit of work is for all together, and there is nothing after it.
    let mut work = 0;
    decode_metered(&data, Way::Stored, None, limits, &mut work).unwrap();
    let found = all(&data, Limits { max_work: work * 3, ..limits });
    let (last, sound) = found.split_last().unwrap();
    assert!(!sound.is_empty() && sound == &whole[..sound.len()]);
    assert_eq!(*last, Err(Error::WorkLimit));
    // One for each picture as well: as much as the dearest takes is enough for all, and less is not.
    let mut frames = Frames::new(data.as_slice(), Way::Stored, limits).unwrap();
    let mut costs = vec![frames.spent()];
    while frames.next_frame().unwrap().is_some() {
        costs.push(frames.spent());
    }
    let most = costs.windows(2).map(|two| two[1] - two[0]).max().unwrap();
    for (allowed, enough) in [(most, true), (most - 1, false)] {
        let mut frames =
            Frames::new(data.as_slice(), Way::Stored, limits).unwrap().each_within(allowed);
        let found = (0..whole.len()).find_map(|_| frames.next_frame().err());
        assert_eq!(found, if enough { None } else { Some(Error::WorkLimit) });
        assert!(frames.spent() <= limits.max_work);
    }
}

#[test]
fn what_is_missing_of_a_film_is_not_the_picture_before() {
    // The smaller picture that comes before each is kept, but is of that one alone.
    let gif = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fuzz/seeds/gif/animated.gif");
    let data = enc::made(std::path::Path::new(gif), "-d 1 --progressive_dc=1 --container=0");
    let limits = Limits::default();
    let one = |end: &usize| stored(&data[..*end]).missing.is_nothing();
    let ends = (40..data.len()).find(|end| decode(&data[..*end], None, limits).is_ok() && one(end));
    let found = all(&data[..=ends.unwrap()], limits);
    assert_eq!(found, [Ok(stored(&data)), Err(Error::Truncated)]);
    // However it is cut, as many are told of as there are, but for an error where one should begin.
    for end in 0..data.len() {
        let Ok(told) = count(&data[..end], limits) else { continue };
        let (told, found) = (usize::try_from(told).unwrap(), all(&data[..end], limits));
        let sound = if found.last().unwrap().is_err() { found.len() - 1 } else { found.len() };
        assert!(told > 0 && (told == sound || told == found.len()), "{end}: {told} {found:?}");
    }
}

#[test]
fn damage_anywhere_is_survived() {
    let limits = Limits::default();
    for (kind, more) in [
        (Kind::Rgb, "-d 3"),
        (Kind::Rgba, "-d 2 -p"),
        (Kind::Few, "-d 0"),
        (Kind::Rgb, "-d 3 --photon_noise_iso=6400"),
        (Kind::GreyAlpha, "-d 0 -e 3"),
        // (Without what the JPEG file is made again from, which is not looked at.)
        (Kind::Jpeg("-quality 30"), "-j 1 --allow_jpeg_reconstruction=0"),
    ] {
        let data = enc::file(kind, (90, 60), more);
        let (mut shown, mut said) = (0u32, 0u32);
        let step = data.len().div_ceil(200);
        for at in (0..data.len()).step_by(step) {
            let mut data = data.clone();
            data[at] ^= 0x55;
            if let Ok(found) = decode(&data, None, limits) {
                shown += 1;
                said += u32::from(!found.missing.is_nothing());
                let info = probe(&data, limits).unwrap();
                let size = found.raster.size();
                assert_eq!((size.width(), size.height()), (info.width, info.height));
            }
            let _cut = decode(&data[..at], None, limits);
        }
        assert!(shown > 50 && said > shown / 2, "{kind:?} {more}: {shown} shown, {said} said");
    }
}

#[test]
fn a_smaller_picture_is_an_eighth_and_the_same() {
    for (kind, more) in [
        (Kind::Rgb, "-d 1"),
        // Of a JPEG, colours may have a half or a quarter of the samples.
        (Kind::Jpeg("-sample 1x1"), ""),
        (Kind::Jpeg("-sample 2x1"), ""),
        (Kind::Jpeg("-sample 2x2"), ""),
        (Kind::Jpeg("-sample 1x2 -progressive"), ""),
    ] {
        an_eighth(kind, more);
    }
}

fn an_eighth(kind: Kind, more: &str) {
    let data = enc::file(kind, (203, 117), more);
    let limits = Limits::default();
    let mut work = [0; 2];
    let whole = decode_metered(&data, Way::Stored, None, limits, &mut work[0]).unwrap();
    let small = decode_metered(&data, Way::Stored, Some((26, 15)), limits, &mut work[1]).unwrap();
    assert!(small.missing.is_nothing() && work[1] * 3 < work[0], "{kind:?} {work:?}");
    let size = small.raster.size();
    assert_eq!((size.width(), size.height()), (26, 15));
    // Each pixel is about the mean of those it stands for. (Of light, not of what is stored: near by that is the same.)
    let (mut colours, mut light) = (0.0, 0.0);
    for (y, row) in small.raster.samples().chunks(26 * 3).take(14).enumerate() {
        for (x, pixel) in row.chunks(3).take(25).enumerate() {
            let off = [0, 1, 2].map(|c| {
                let all = (0..64).map(|i| {
                    let at = ((y * 8 + i / 8) * 203 + x * 8 + i % 8) * 3 + c;
                    f64::from(whole.raster.samples()[at])
                });
                all.sum::<f64>() / 64.0 - f64::from(pixel[c])
            });
            colours += off.iter().map(|v| v.abs()).sum::<f64>() / 3.0;
            light += (0.299 * off[0] + 0.587 * off[1] + 0.114 * off[2]).abs();
        }
    }
    // (How bright it is, is stored whole always. A colour stored with fewer samples has a mean only of 128 or 256 pixels.)
    let most = if matches!(kind, Kind::Jpeg(told) if told != "-sample 1x1") { 4.5 } else { 1.0 };
    let (light, colours) = (light / 350.0, colours / 350.0);
    assert!(light < 0.5 && colours < most, "{kind:?}: {light} and {colours} off");
    // Not where more is wanted, nor where there is none.
    for (data, wanted) in
        [(&data, (27, 15)), (&enc::file(Kind::Grey, (203, 117), "-d 0"), (10, 10))]
    {
        let found = decode(data, Some(wanted), limits).unwrap().raster.size();
        assert_eq!((found.width(), found.height()), (203, 117));
    }
}

#[test]
fn boxes_may_be_in_parts() {
    let bare = enc::file(Kind::Rgb, (90, 60), "-d 1 --container=0");
    let boxed = |kind: &[u8; 4], own: &[u8]| {
        [&u32::try_from(own.len() + 8).unwrap().to_be_bytes()[..], kind, own].concat()
    };
    let head = b"\0\0\0\x0CJXL \r\n\x87\n".to_vec();
    let whole = stored(&bare);
    let one = [head.clone(), boxed(b"Exif", &[0; 30]), boxed(b"jxlc", &bare)].concat();
    assert_eq!(stored(&one), whole);
    let mut parts = head;
    for (i, part) in (0u32..).zip(bare.chunks(37)) {
        parts.extend(boxed(b"jxlp", &[&i.to_be_bytes()[..], part].concat()));
        parts.extend(boxed(b"free", b"nothing"));
    }
    assert_eq!(stored(&parts), whole);
    assert_eq!(probe(&parts, Limits::default()), probe(&bare, Limits::default()));
    parts.truncate(parts.len() * 9 / 10);
    assert_eq!(stored(&parts).missing, DAMAGED);
}

#[test]
fn light_brighter_than_white_is_shown() {
    let limits = Limits::default();
    let shown = |data: &[u8], exposure: f32, soft: bool| {
        let way = Way::Shown(Look { exposure, soft });
        decode_metered(data, way, None, limits, &mut 0).unwrap().raster
    };
    let mean = |own: &Raster| {
        let all: u64 = own.samples().iter().map(|v| u64::from(*v)).sum();
        all / u64::try_from(own.samples().len()).unwrap()
    };
    for (space, most) in [("RGB_D65_202_Rel_PeQ", 10.0), ("RGB_D65_202_Rel_HLG", 2.0)] {
        let data = enc::file(Kind::Deep, (90, 60), &format!("-d 1 -x color_space={space}"));
        assert!(probe(&data, limits).unwrap().bright, "{space}");
        let (light, _) = decode_light(&data, limits).unwrap();
        let own = light.samples().iter().fold(0f32, |a, b| a.max(*b));
        assert!(own > most, "{space}: {own}");
        // Darker, and with what is too bright made to fit, there is less white.
        let (dark, usual, hard) =
            (shown(&data, -2.0, true), shown(&data, 0.0, true), shown(&data, 0.0, false));
        assert!(mean(&dark) < mean(&usual) && mean(&usual) < mean(&hard), "{space}");
    }
    // A look is for those only.
    let data = enc::file(Kind::Rgb, (90, 60), "-d 1");
    assert!(!probe(&data, limits).unwrap().bright);
    assert_eq!(shown(&data, 3.0, false), stored(&data).raster);
}

#[test]
fn colours_are_made_srgb_unless_there_is_a_profile() {
    // The same picture stored for other colours looks the same.
    let limits = Limits::default();
    let plain = enc::file(Kind::Deep, (90, 60), "-d 0.5");
    let suite = std::fs::read("/opt/jxl-tests/cafe/input.jxl").unwrap();
    assert!(profile(&plain, limits).unwrap().is_none());
    let icc = profile(&suite, limits).unwrap().unwrap();
    assert_eq!(&icc[36..40], b"acsp");
    // With one, colours are as they are stored, for whoever knows what to do with it.
    assert_eq!(decode(&suite, None, limits).unwrap(), stored(&suite));
    let wide = enc::file(Kind::Deep, (90, 60), "-d 0.5 -x color_space=RGB_D65_DCI_Rel_SRG");
    let (shown, own) = (decode(&wide, None, limits).unwrap().raster, stored(&wide).raster);
    // (sRGB's red is less of a red for P3.)
    let red = |own: &Raster| -> i64 {
        own.samples().chunks(3).map(|p| (i64::from(p[0]) - i64::from(p[1])).abs()).sum()
    };
    assert!(red(&shown) > red(&own));
}

#[test]
fn limits_are_kept() {
    let data = enc::file(Kind::Rgba, (90, 60), "-d 1");
    let large = Err(Error::TooLarge { width: 90, height: 60 });
    let with = |max_side, max_pixels, max_work| Limits { max_side, max_pixels, max_work };
    let usual = Limits::default();
    for limits in [with(89, usual.max_pixels, usual.max_work), with(90, 5399, usual.max_work)] {
        assert_eq!(probe(&data, limits).map(|_| ()), large.clone().map(|_: Image| ()));
        assert_eq!(decode(&data, None, limits), large);
    }
    let mut all = 0;
    decode_metered(&data, Way::default(), None, with(90, 5400, usual.max_work), &mut all).unwrap();
    for part in 0..50 {
        let (limits, mut work) = (with(90, 5400, all * part / 50), 0);
        let found = decode_metered(&data, Way::default(), None, limits, &mut work);
        assert_eq!(found, Err(Error::WorkLimit), "{part}");
        assert!(work <= limits.max_work);
    }
    let found = decode_metered(&data, Way::default(), None, with(90, 5400, all), &mut 0);
    assert!(found.unwrap().missing.is_nothing());
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn any_bytes_are_read_or_refused(own in proptest::collection::vec(any::<u8>(), 0..300)) {
        let limits = Limits { max_side: 4096, max_pixels: 1 << 16, max_work: 1 << 24 };
        let data = [&[0xFF, 0x0A][..], &own].concat();
        for data in [&data, &own] {
            let _picture = decode(data, None, limits);
            let _light = decode_light(data, limits);
            let _profile = profile(data, limits);
        }
    }
}
