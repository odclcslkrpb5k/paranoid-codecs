//! Films of AV1, read from the first picture on.

use crate::frames::{self, Av1, as_av1};
use paranoid_av1::Decoder;
use paranoid_heif::film::{Came, Place, Player, Track};
use paranoid_heif::{Error, Meter};

/// The same, on up to so many threads; without the feature on one.
fn on_threads(decoder: Decoder, threads: usize) -> Decoder {
    #[cfg(feature = "threads")]
    let decoder = match std::num::NonZeroUsize::new(threads) {
        Some(threads) => decoder.on_threads(threads),
        None => decoder,
    };
    #[cfg(not(feature = "threads"))]
    let _: usize = threads;
    decoder
}

/// What reads the pictures of one track.
#[derive(Debug)]
pub(crate) struct Own {
    place: Place,
    decoder: Decoder,
}

impl Player for Av1 {
    type Own = Own;
    /// What is said of a file that has nothing this crate reads.
    const NEITHER: &'static str = "neither a picture nor a film of AV1 frames";

    fn begin(meter: &Meter<'_>) -> Own {
        let decoder = Decoder::new(as_av1(meter.frame_limits()));
        Own { place: Place::default(), decoder: on_threads(decoder, meter.threads()) }
    }

    #[cfg(feature = "threads")]
    fn on_threads(own: Own, threads: usize) -> Own {
        Own { decoder: on_threads(own.decoder, threads), ..own }
    }

    fn next(
        own: &mut Own,
        whole: &[u8],
        track: &Track<'_>,
        meter: &mut Meter<'_>,
    ) -> Result<Option<Came>, Error> {
        let Some(sample) = own.place.next(track, meter)? else { return Ok(None) };
        let Some((data, whole)) = sample.data(whole) else { return Ok(None) };
        let before = own.decoder.spent();
        own.decoder.allow(meter.frame_limits().max_work);
        let picture = own.decoder.picture(data);
        meter.spend(own.decoder.spent().saturating_sub(before))?;
        let picture = match picture {
            Ok(own) => own
                .ok_or(Error::Corrupt("a time at which nothing is shown"))
                .and_then(frames::picture),
            Err(why) => Err(frames::why(why)),
        };
        Ok(Some(Came { picture, ticks: sample.ticks, whole }))
    }
}

#[cfg(all(test, feature = "threads"))]
mod tests {
    use crate::frames::Av1;
    use paranoid_heif::film::Player as _;
    use paranoid_heif::{Limits, Meter};

    #[test]
    fn threads_reach_what_reads_a_film() {
        // (Did they not, no picture would tell: only how long it takes.)
        let mut spent = 0;
        let own = Av1::begin(&Meter::new(&mut spent, Limits::default(), 2));
        for (own, wanted) in [
            (format!("{own:?}"), "threads: 2,"),
            (format!("{:?}", Av1::on_threads(own, 3)), "threads: 3,"),
        ] {
            assert_eq!(own.matches(wanted).count(), 1, "{own}");
        }
    }
}
