//! What is kept of each channel from one frame to the next.

use crate::channel::Channel;
use crate::config::{Kind, Sort};
use crate::numbers::{Bands, SHORTS};
use crate::shape::{PASTS, Past};
use crate::transform::LONG;
use crate::window::{Ends, Windows};
use crate::{OutOfMemory, grow};

/// How loud the sound of some time before is, of each number (ISO/IEC 14496-3, Table 4.156).
const GAINS: [f32; 8] =
    [0.570_829, 0.696_616, 0.813_004, 0.911_304, 0.984_9, 1.067_894, 1.194_601, 1.369_533];

/// One channel.
#[derive(Clone, Debug)]
pub(crate) struct Voice {
    pub(crate) channel: Channel,
    /// The frame before ended with a steep window.
    pub(crate) was_steep: bool,
    /// What it has of the next frame's sound.
    pub(crate) rest: [f32; LONG],
    /// What waves are foretold from: of streams that do so.
    pub(crate) pasts: Vec<Past>,
    /// The sound of the last two frames: of streams that need it.
    before: Vec<f32>,
    /// The element whose waves it has in this frame: its number, and whether it is the second of it.
    pub(crate) name: Option<(Sort, u8, usize)>,
    /// The sound of this frame.
    pub(crate) sound: [f32; LONG],
}

impl Voice {
    pub(crate) fn new(kind: Kind) -> Result<Self, OutOfMemory> {
        let (mut pasts, mut before) = (Vec::new(), Vec::new());
        grow(&mut pasts, if kind == Kind::Main { PASTS } else { 0 }, Past::NEW)?;
        grow(&mut before, if kind == Kind::Later { 2 * LONG } else { 0 }, 0.0)?;
        Ok(Self {
            channel: Channel::new(),
            was_steep: false,
            rest: [0.0; LONG],
            pasts,
            before,
            name: None,
            sound: [0.0; LONG],
        })
    }

    /// Forgets all sound.
    pub(crate) fn reset(&mut self) {
        self.was_steep = false;
        self.rest.fill(0.0);
        self.pasts.fill(Past::NEW);
        self.before.fill(0.0);
        self.channel = Channel::new();
    }

    /// Adds to the waves of a frame what they have of the sound before (4.6.7), for the first or the second channel of an element.
    pub(crate) fn recall(&mut self, second: usize, bands: &[Bands; 2], windows: &Windows) {
        let [long, _] = bands;
        let info = self.channel.info;
        let Some(later) = info.later.get(second).copied().flatten() else { return };
        let gain = GAINS.get(later.gain).copied().unwrap_or(0.0);
        // (Of what comes only now there is what the frame before has of it.)
        let all = self.before.iter().chain(self.rest.iter().take(long.waves));
        let count = long.waves.saturating_mul(2);
        let mut sound = [0.0; 2 * LONG];
        for (to, own) in sound.iter_mut().zip(all.skip(count.saturating_sub(later.lag))).take(count)
        {
            *to = own * gain;
        }
        let mut waves = [0.0; LONG];
        windows.waves(&sound, &info, self.was_steep, &mut waves);
        if let Some(first) = self.channel.filters.first() {
            for own in first {
                own.apply(&mut waves, long, info.bands, true);
            }
        }
        for band in (0..info.bands).filter(|own| crate::channel::has(later.bands, *own)) {
            let own = long.of(band);
            let two = (self.channel.waves.get_mut(own.clone()), waves.get(own));
            let (Some(to), Some(own)) = two else { continue };
            for (to, own) in to.iter_mut().zip(own) {
                *to += own;
            }
        }
    }

    /// Shapes the noise of a frame (4.6.9).
    pub(crate) fn shape(&mut self, bands: &[Bands; 2]) {
        let own = *self.channel.bands(bands);
        let blocks = if self.channel.info.is_short() { SHORTS } else { 1 };
        let most = self.channel.info.bands;
        let waves = self.channel.waves.chunks_exact_mut(own.waves.max(1));
        for (waves, filters) in waves.zip(&self.channel.filters).take(blocks) {
            for filter in filters {
                filter.apply(waves, &own, most, false);
            }
        }
    }

    /// Makes no sound of a frame, as its waves were added to others.
    pub(crate) fn skip(&mut self) {
        self.was_steep = self.channel.info.is_steep;
    }

    /// Makes the sound of a frame.
    pub(crate) fn play(&mut self, windows: &Windows, samples: usize, ends: Ends<'_>) {
        let info = self.channel.info;
        let (rest, to) = (&mut self.rest, &mut self.sound);
        windows.sound(&self.channel.waves, &info, self.was_steep, rest, to, ends);
        self.was_steep = info.is_steep;
        if !self.before.is_empty() {
            let count = samples.saturating_mul(2);
            self.before.copy_within(samples.min(LONG)..count.min(2 * LONG), 0);
            let last = self.before.iter_mut().skip(samples);
            for (to, own) in last.zip(&self.sound).take(samples) {
                *to = *own;
            }
        }
    }
}
