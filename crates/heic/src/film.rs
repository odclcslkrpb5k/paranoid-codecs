//! Films of HEVC. Pictures are stored in the order in which they are made of each other, and shown in another.

use crate::frames::{Hevc, as_hevc, picture, why};
use paranoid_heif::film::{Came, Place, Player, Sample, Track};
use paranoid_heif::{Error, Meter};
use paranoid_hevc::Run;
use std::sync::atomic::AtomicBool;

/// The most samples of a film that are looked at: some five hours of 60 pictures a second. Each takes some 50 bytes here, and a table
/// of a few bytes can say that there are four billion.
const MOST_SAMPLES: usize = 1 << 20;
/// So many pixels of pictures that others may be made of are held, beside the one that is shown: 16 pictures of 1920 by 1088, which is as
/// many as there may be of that size, and nearly so for larger ones (6 of 35 million pixels at the most, §A.4.2: they are then
/// decoded again if they are needed).
const HELD_PIXELS: u64 = 1 << 25;

/// When a sample is shown: in ticks, and by its number.
type Turn = (i64, usize);

/// What reads the pictures of one track.
#[derive(Debug)]
pub(crate) struct Own {
    run: Run,
    /// All samples as they are stored, and in the order in which they are shown; once these were looked for.
    samples: Vec<Sample>,
    turns: Vec<Turn>,
    is_begun: bool,
    /// How many were shown, or left out.
    shown: usize,
}

fn on_threads(run: Run, threads: usize) -> Run {
    #[cfg(feature = "threads")]
    let run = match std::num::NonZeroUsize::new(threads) {
        Some(threads) => run.on_threads(threads),
        None => run,
    };
    #[cfg(not(feature = "threads"))]
    let _: usize = threads;
    run
}

impl Own {
    /// Reads where samples are and when they are shown, of which there is some data.
    fn look(
        &mut self,
        whole: &[u8],
        track: &Track<'_>,
        meter: &mut Meter<'_>,
    ) -> Result<(), Error> {
        let mut place = Place::default();
        let mut now = 0i64;
        while let Some(own) = place.next(track, meter)? {
            if own.data(whole).is_none() {
                break;
            }
            if self.samples.len() >= MOST_SAMPLES {
                return Err(Error::Unsupported("films of so many pictures"));
            }
            self.samples.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            self.turns.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            self.turns.push((now.saturating_add(own.later.into()), self.samples.len()));
            self.samples.push(own);
            now = now.saturating_add(own.ticks.into());
        }
        self.turns.sort_unstable();
        let work = self.run.setup(track.said.config.unwrap_or(&NO_CONFIG));
        meter.spend(self.run.spent())?;
        // (If it is wrong, so is each picture that needs it, and that is said then.)
        work.map_err(why).or_else(|own| if own.is_limit() { Err(own) } else { Ok(()) })
    }

    /// Reads the headers of all samples up to one.
    fn learn(&mut self, last: usize, whole: &[u8], meter: &mut Meter<'_>) -> Result<(), Error> {
        while self.run.len() <= last {
            let own = self.samples.get(self.run.len()).and_then(|own| own.data(whole));
            self.run.set_max_work(meter.frame_limits().max_work);
            let said = self.run.push(own.unwrap_or_default().0).map_err(why);
            meter.spend(self.run.spent())?;
            // (What is wrong with a picture is said when it is to be shown.)
            if let Err(own) = said
                && own.is_limit()
            {
                return Err(own);
            }
        }
        Ok(())
    }
}

/// What is said of all pictures where nothing is: that units have their length before them in 4 bytes (ISO/IEC 14496-15, 8.3.2.1).
const NO_CONFIG: [u8; 23] = {
    let mut own = [0; 23];
    own[21] = 3;
    own
};

/// Nobody says that a picture is wanted no more.
static GO: AtomicBool = AtomicBool::new(false);

impl Player for Hevc {
    type Own = Own;
    /// What is said of a file that has nothing this crate reads.
    const NEITHER: &'static str = "neither a picture nor a film of HEVC frames";

    fn begin(meter: &Meter<'_>) -> Own {
        let run = on_threads(Run::new(as_hevc(meter.frame_limits())), meter.threads());
        Own { run, samples: Vec::new(), turns: Vec::new(), is_begun: false, shown: 0 }
    }

    #[cfg(feature = "threads")]
    fn on_threads(own: Own, threads: usize) -> Own {
        Own { run: on_threads(own.run, threads), ..own }
    }

    fn next(
        own: &mut Own,
        whole: &[u8],
        track: &Track<'_>,
        meter: &mut Meter<'_>,
    ) -> Result<Option<Came>, Error> {
        if !own.is_begun {
            own.is_begun = true;
            own.look(whole, track, meter)?;
        }
        loop {
            let Some(&(turn, number)) = own.turns.get(own.shown) else { return Ok(None) };
            own.shown = own.shown.saturating_add(1);
            own.learn(number, whole, meter)?;
            let said = own.run.said(number);
            // (Those that the film says are not to be shown; and those before the first one, that are made of what is not there, §8.1.3.)
            let is_early = !said.sound && said.turn < own.run.said(0).turn;
            if own.run.info(number).is_some() && (!said.shows || is_early) {
                continue;
            }
            let sample = own.samples.get(number).ok_or(Error::Truncated)?;
            let next = own.turns.get(own.shown).map(|own| own.0.saturating_sub(turn));
            let ticks = next.and_then(|own| u32::try_from(own).ok()).unwrap_or(sample.ticks);
            let is_whole = sample.data(whole).is_some_and(|own| own.1);
            let samples = &own.samples;
            let data =
                |own: usize| samples.get(own).and_then(|own| own.data(whole)).unwrap_or_default().0;
            own.run.set_max_work(meter.frame_limits().max_work);
            let found = own.run.picture(number, data, &GO);
            meter.spend(own.run.spent())?;
            own.run.let_go(HELD_PIXELS);
            let picture = match found {
                Ok(own) => own.ok_or(Error::Corrupt("a time at which nothing is shown")),
                Err(own) => Err(why(own)),
            };
            return Ok(Some(Came {
                picture: picture.and_then(picture_of),
                ticks,
                whole: is_whole,
            }));
        }
    }
}

/// The same picture, as `paranoid-heif` has it.
fn picture_of(own: paranoid_hevc::Picture) -> Result<paranoid_heif::Picture, Error> {
    picture(own, true)
}
