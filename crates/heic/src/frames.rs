//! HEVC's frames, as `paranoid-heif` asks for them.

use paranoid_heif::boxes::Bytes;
use paranoid_heif::{Codec, Colours, Error, Format, FrameInfo, Layer, Limits, Picture, Said};
use paranoid_hevc::Samples;

/// HEVC.
pub(crate) enum Hevc {}

impl Codec for Hevc {
    /// The second may have its settings with each frame; here either may.
    const FRAMES: &'static [[u8; 4]] = &[*b"hvc1", *b"hev1"];
    /// Said of a file that has items, and no such frame or grid among them.
    const NONE: &'static str = "no picture of HEVC frames";
    const PROBE_WORK: u64 = paranoid_hevc::PROBE_WORK;

    fn probe(data: &[u8], said: &Said<'_>, limits: Limits) -> Result<FrameInfo, Error> {
        let (units, _) = units(said.config, data)?;
        let own = paranoid_hevc::probe(&units, as_hevc(limits)).map_err(why)?;
        Ok(FrameInfo { width: own.width, height: own.height, format: format(own.format) })
    }

    fn decode(
        data: &[u8],
        said: &Said<'_>,
        limits: Limits,
        work: &mut u64,
        threads: usize,
    ) -> Result<Picture, Error> {
        let (units, whole) = units(said.config, data)?;
        let limits = as_hevc(limits);
        #[cfg(feature = "threads")]
        let own = match std::num::NonZeroUsize::new(threads) {
            Some(threads) => paranoid_hevc::decode_metered_threads(&units, limits, work, threads),
            None => paranoid_hevc::decode_metered(&units, limits, work),
        };
        #[cfg(not(feature = "threads"))]
        let own = {
            let _: usize = threads;
            paranoid_hevc::decode_metered(&units, limits, work)
        };
        picture(own.map_err(why)?, whole)
    }
}

/// The same picture, whose data was all there or not; its samples as `paranoid-heif` has them.
pub(crate) fn picture(own: paranoid_hevc::Picture, whole: bool) -> Result<Picture, Error> {
    let format = format(own.format);
    let depths = [own.format.depth, own.format.colour_depth, own.format.colour_depth];
    let mut planes = Vec::new();
    planes.try_reserve_exact(own.planes.len()).map_err(|_e| Error::OutOfMemory)?;
    for (own, depth) in own.planes.into_iter().zip(depths) {
        let paranoid_hevc::Layer { width, height, samples } = own;
        // (Colours may have more bits than light has, or fewer; for all else here they are as many.)
        let less = u32::from(format.depth.saturating_sub(depth));
        let samples = match samples {
            Samples::Narrow(own) => deeper(own.iter().map(|v| (*v).into()), less)?,
            Samples::Wide(own) if less > 0 => deeper(own.iter().copied(), less)?,
            Samples::Wide(own) => own,
        };
        planes.push(Layer { width, height, samples });
    }
    let (width, height, complete) = (own.width, own.height, own.complete && whole);
    Ok(Picture { width, height, format, planes, complete, more: None })
}

/// Samples of so many bits more.
fn deeper(own: impl ExactSizeIterator<Item = u16>, bits: u32) -> Result<Vec<u16>, Error> {
    let mut all = Vec::new();
    all.try_reserve_exact(own.len()).map_err(|_e| Error::OutOfMemory)?;
    all.extend(own.map(|v| v.wrapping_shl(bits)));
    Ok(all)
}

/// How long what is before the lists of units is, in what is said of a frame (ISO/IEC 14496-15, 8.3.2.1).
const CONFIG_HEAD: usize = 21;

/// The units of a frame: those said once for many frames, and then its own; and whether all of them are there.
fn units<'a>(config: Option<&'a [u8]>, data: &'a [u8]) -> Result<(Vec<&'a [u8]>, bool), Error> {
    let mut all = Vec::new();
    let mut put = |own: &'a [u8]| {
        if !own.is_empty() {
            all.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            all.push(own);
        }
        Ok(())
    };
    let mut from = Bytes(config.unwrap_or_default());
    let _head = from.take(CONFIG_HEAD);
    // (How many bytes there are before each unit; 4 where it is not said.)
    let long = from.small(1).map_or(4, |own| usize::try_from(own & 3).unwrap_or(3).wrapping_add(1));
    let mut whole = true;
    for _ in 0..from.small(1).unwrap_or(0) {
        let _kind = from.take(1);
        for _ in 0..from.small(2).unwrap_or(0) {
            let Some(len) = from.small(2) else { break };
            let (own, there) = part(&mut from, len);
            put(own)?;
            whole &= there;
        }
    }
    let mut from = Bytes(data);
    while let Some(len) = from.small(long) {
        let (own, there) = part(&mut from, len);
        put(own)?;
        whole &= there;
    }
    Ok((all, whole && from.0.is_empty()))
}

/// So many bytes, or as many as there are; and whether that is all.
fn part<'a>(from: &mut Bytes<'a>, len: u32) -> (&'a [u8], bool) {
    let rest = from.0;
    if let Some(own) = from.take(usize::try_from(len).unwrap_or(usize::MAX)) {
        return (own, true);
    }
    from.0 = &[];
    (rest, false)
}

pub(crate) fn as_hevc(own: Limits) -> paranoid_hevc::Limits {
    let Limits { max_side, max_pixels, max_work } = own;
    paranoid_hevc::Limits { max_side, max_pixels, max_work }
}

pub(crate) fn why(own: paranoid_hevc::Error) -> Error {
    use paranoid_hevc::Error as Own;
    match own {
        Own::Truncated => Error::Truncated,
        Own::Unsupported(what) => Error::Unsupported(what),
        Own::Corrupt(what) => Error::Corrupt(what),
        Own::TooLarge { width, height } => Error::TooLarge { width, height },
        Own::WorkLimit => Error::WorkLimit,
        Own::OutOfMemory => Error::OutOfMemory,
        // (No one can stop it: nothing is given that says so.)
        Own::Stopped => Error::Corrupt("a picture that was stopped"),
    }
}

fn format(own: paranoid_hevc::Format) -> Format {
    let paranoid_hevc::Format { depth, colour_depth, grey, halved, .. } = own;
    let paranoid_hevc::Format { primaries, transfer, matrix, full, .. } = own;
    let depth = if grey { depth } else { depth.max(colour_depth) };
    Format { depth, grey, halved, colours: Colours { primaries, transfer, matrix, full } }
}

#[cfg(test)]
mod tests {
    use super::{CONFIG_HEAD, Hevc, units};
    use paranoid_heif::{Codec as _, Limits, Said};

    #[test]
    fn units_cut_short_are_not_all_there() {
        // Before each unit how long it is, in 2 bytes; one unit that is said once (of 3 bytes), and two of a frame.
        let config = [&[0; CONFIG_HEAD][..], &[1, 1, 32, 0, 1, 0, 3, 7, 8, 9]].concat();
        let data = [0, 2, 1, 2, 0, 1, 5];
        let (all, whole) = units(Some(&config), &data).unwrap();
        assert!(whole);
        assert_eq!(all, [&[7, 8, 9][..], &[1, 2], &[5]]);
        // Of what is said once a byte is missing, and all else is there.
        let (all, whole) = units(Some(&config[..config.len() - 1]), &data).unwrap();
        assert!(!whole);
        assert_eq!(all, [&[7, 8][..], &[1, 2], &[5]]);
        // Of the first of the frame's units, with none after it; and of how long the next is.
        let (all, whole) = units(Some(&config), &data[..3]).unwrap();
        assert!(!whole);
        assert_eq!(all, [&[7, 8, 9][..], &[1]]);
        let (all, whole) = units(Some(&config), &data[..5]).unwrap();
        assert!(!whole);
        assert_eq!(all, [&[7, 8, 9][..], &[1, 2]]);
    }

    #[test]
    fn colours_with_fewer_bits_than_light_are_given_as_many() {
        // (Light of 9 bits, and colours of 8: no encoder at hand makes such.)
        let stream = include_bytes!("../../../fuzz/seeds/hevc/range-2757");
        let units: Vec<&[u8]> = paranoid_hevc::units(stream).collect();
        let limits = paranoid_hevc::Limits::default();
        let wanted = paranoid_hevc::decode(&units, limits).unwrap();
        assert_eq!((wanted.format.depth, wanted.format.colour_depth), (9, 8));
        let mut data = Vec::new();
        for own in units {
            data.extend(u32::try_from(own.len()).unwrap().to_be_bytes());
            data.extend(own);
        }
        let found = Hevc::decode(&data, &Said::default(), Limits::default(), &mut 0, 1).unwrap();
        assert_eq!((found.format.depth, found.planes.len(), found.complete), (9, 3, true));
        for ((own, wanted), by) in found.planes.iter().zip(&wanted.planes).zip([0, 1, 1]) {
            let paranoid_hevc::Samples::Wide(wanted) = &wanted.samples else { panic!("of 8 bits") };
            assert!(own.samples.iter().zip(wanted).all(|(a, b)| *a == *b << by));
        }
        let info = Hevc::probe(&data, &Said::default(), Limits::default()).unwrap();
        assert_eq!(info.format, found.format);
    }
}
