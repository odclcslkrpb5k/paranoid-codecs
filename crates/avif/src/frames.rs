//! AV1's frames, as `paranoid-heif` asks for them.

use paranoid_av1::Choice;
use paranoid_heif::{Codec, Colours, Error, Format, FrameInfo, Layer, Limits, Picture, Said};

/// AV1.
pub(crate) enum Av1 {}

/// The kind of item, and of a film's track, that has them.
pub(crate) const FRAME: [u8; 4] = *b"av01";

impl Codec for Av1 {
    const FRAMES: &'static [[u8; 4]] = &[FRAME];
    /// Said of a file that has items, and no such frame or grid among them.
    const NONE: &'static str = "no picture of AV1 frames";
    const PROBE_WORK: u64 = paranoid_av1::PROBE_WORK;

    fn probe(data: &[u8], said: &Said<'_>, limits: Limits) -> Result<FrameInfo, Error> {
        let own = paranoid_av1::probe_choice(data, choice(said), as_av1(limits)).map_err(why)?;
        Ok(info(own))
    }

    fn decode(
        data: &[u8],
        said: &Said<'_>,
        limits: Limits,
        work: &mut u64,
        threads: usize,
    ) -> Result<Picture, Error> {
        let (choice, limits) = (choice(said), as_av1(limits));
        #[cfg(feature = "threads")]
        let own = match std::num::NonZeroUsize::new(threads) {
            Some(threads) => {
                paranoid_av1::decode_choice_threads(data, choice, limits, work, threads)
            }
            None => paranoid_av1::decode_choice(data, choice, limits, work),
        };
        #[cfg(not(feature = "threads"))]
        let own = {
            let _: usize = threads;
            paranoid_av1::decode_choice(data, choice, limits, work)
        };
        picture(own.map_err(why)?)
    }
}

fn choice(said: &Said<'_>) -> Choice {
    Choice { point: said.point, layer: said.layer }
}

pub(crate) fn as_av1(own: Limits) -> paranoid_av1::Limits {
    let Limits { max_side, max_pixels, max_work } = own;
    paranoid_av1::Limits { max_side, max_pixels, max_work }
}

pub(crate) fn why(own: paranoid_av1::Error) -> Error {
    use paranoid_av1::Error as Own;
    match own {
        Own::Truncated => Error::Truncated,
        Own::Unsupported(what) => Error::Unsupported(what),
        Own::Corrupt(what) => Error::Corrupt(what),
        Own::TooLarge { width, height } => Error::TooLarge { width, height },
        Own::WorkLimit => Error::WorkLimit,
        Own::OutOfMemory => Error::OutOfMemory,
        // (None is told to stop.)
        Own::Stopped => Error::Corrupt("a frame that was not finished"),
    }
}

fn format(own: paranoid_av1::Format) -> Format {
    let paranoid_av1::Format { depth, grey, halved, primaries, transfer, matrix, full, .. } = own;
    Format { depth, grey, halved, colours: Colours { primaries, transfer, matrix, full } }
}

pub(crate) fn info(own: paranoid_av1::Info) -> FrameInfo {
    FrameInfo { width: own.width, height: own.height, format: format(own.format) }
}

/// The same picture; its samples stay where they are.
pub(crate) fn picture(own: paranoid_av1::Picture) -> Result<Picture, Error> {
    let mut planes = Vec::new();
    planes.try_reserve_exact(own.planes.len()).map_err(|_e| Error::OutOfMemory)?;
    for paranoid_av1::Layer { width, height, samples } in own.planes {
        planes.push(Layer { width, height, samples });
    }
    Ok(Picture {
        width: own.width,
        height: own.height,
        format: format(own.format),
        planes,
        complete: own.complete,
        more: own.more.map(why),
    })
}
