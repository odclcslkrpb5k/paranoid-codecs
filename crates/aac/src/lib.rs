#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
//! A decoder of AAC sound, as of films, broadcasts and music files, held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics,
//! and no more work than the bytes pay for.

mod across;
mod apart;
mod bands;
mod banks;
mod bits;
mod books;
mod channel;
mod coder;
mod coder_numbers;
mod codes;
mod config;
mod coupling;
mod foretold;
mod foretold_numbers;
mod high;
mod lattice;
mod lines;
mod lots;
mod loud;
#[cfg(test)]
mod made;
mod numbers;
mod pulses;
mod setup;
mod shape;
mod sides;
mod sides_codes;
mod speech;
mod speech_numbers;
mod split;
mod stream;
mod stretch;
#[cfg(test)]
mod tests;
mod told;
mod transform;
mod unified;
mod upper;
mod voice;
mod window;

use bits::Bits;
use books::Books;
use channel::Info;
use config::{Config, Element, Layout, More, Sort};
use coupling::{Coupler, When};
use high::{FULL, High};
use numbers::Bands;
use shape::{Noise, Shared};
use std::fmt;
use unified::Unified;
use voice::Voice;
use window::{Ends, Windows};

pub use config::Place;
pub use loud::Loudness;
pub use stream::Stream;

/// Why there is no decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// The sound is of a kind that this decoder does not know, or what says so is not what it was.
    Unknown,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutOfMemory => "no memory for the sound",
            Self::Unknown => "sound of a kind that is not known",
        })
    }
}

impl std::error::Error for Error {}

/// There is no memory for what was given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfMemory;

impl fmt::Display for OutOfMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no memory for the sound")
    }
}

impl std::error::Error for OutOfMemory {}

impl From<OutOfMemory> for Error {
    fn from(_: OutOfMemory) -> Self {
        Self::OutOfMemory
    }
}

/// Makes a list as long as it is to be, once.
pub(crate) fn grow<T: Clone>(to: &mut Vec<T>, count: usize, own: T) -> Result<(), OutOfMemory> {
    let more = count.saturating_sub(to.len());
    to.try_reserve_exact(more).map_err(|_unavailable| OutOfMemory)?;
    to.resize(count, own);
    Ok(())
}

/// Some hundredths of a second of sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Where the frame begins: how many bytes were given before its first.
    pub at: u64,
    /// Samples a second, of each channel.
    pub rate: u32,
    /// Where the speakers of its channels are, in the order in which they have samples.
    pub places: &'a [Place],
    /// Those of all channels for a time, and then those for the next: from -1 to 1, or a little beyond.
    pub samples: &'a [f32],
    /// Bytes of it are not what they were: what was made of them is silent.
    pub is_damaged: bool,
}

/// Decodes frames that something else has cut, as a film's file does.
#[derive(Clone, Debug)]
pub struct Decoder {
    config: Config,
    books: Books,
    windows: Windows,
    bands: [Bands; 2],
    voices: Vec<Voice>,
    /// Channels that are added to others, by their numbers: of the few streams that have them.
    couplers: Vec<Coupler>,
    /// What makes high sounds of low ones, if the stream is known to have them.
    high: Option<High>,
    /// What reads frames of USAC, if it is that.
    unified: Option<Unified>,
    loudness: Option<Loudness>,
    sound: Vec<f32>,
    /// Whether all of the last frame was what it was.
    is_whole: bool,
    /// How many bytes were given.
    given: u64,
}

/// What a frame has besides sound, of those that can have a number of each.
#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    ones: usize,
    pairs: usize,
    lows: usize,
}

impl Decoder {
    /// How many frames before the one that is wanted have to be decoded for that to be as it is in the whole stream, where all of a frame is told
    /// anew: each sound is half made of the one before.
    pub const LEAD: usize = 1;

    /// A decoder of a stream that says of itself what `config` does: an `AudioSpecificConfig`, or all that a film's file has under the
    /// name `esds`, which is around one.
    ///
    /// # Errors
    /// If the sound is of a kind that is not known, or there is no memory.
    pub fn new(config: &[u8]) -> Result<Self, Error> {
        let config = config::inner(config).unwrap_or(config);
        let mut bits = Bits::new(config);
        if let Some((setup, config)) = Config::unified(&mut bits) {
            let mut own = Self::with(&config)?;
            own.loudness = loud::read(&mut bits);
            own.bands = [false, true].map(|own| Bands::unified(config.rate, config.samples, own));
            if let Some(high) = &mut own.high {
                high.split_all(&setup, &config)?;
            }
            own.unified =
                Some(Unified::new(&setup, own.voices.len(), (config.rate, config.samples))?);
            return Ok(own);
        }
        let config = Config::read(&mut Bits::new(config), true).ok_or(Error::Unknown)?;
        Ok(Self::with(&config)?)
    }

    fn with(config: &Config) -> Result<Self, OutOfMemory> {
        let mut own = Self {
            books: Books::new(),
            windows: Windows::new(config.samples)?,
            bands: [false, true].map(|own| Bands::new(config.rate, config.samples, own)),
            config: *config,
            voices: Vec::new(),
            couplers: Vec::new(),
            high: None,
            unified: None,
            loudness: None,
            sound: Vec::new(),
            is_whole: true,
            given: 0,
        };
        own.set_layout(config.layout.as_ref())?;
        Ok(own)
    }

    fn set_layout(&mut self, layout: Option<&Layout>) -> Result<(), OutOfMemory> {
        self.config.layout = layout.copied();
        let count = layout.map_or(0, |own| own.count);
        self.voices.clear();
        self.voices.try_reserve_exact(count).map_err(|_unavailable| OutOfMemory)?;
        for _ in 0..count {
            self.voices.push(Voice::new(self.config.kind)?);
        }
        self.high = None;
        if self.config.high == More::Has { self.raise() } else { self.make_room() }
    }

    /// From now on there are high sounds.
    fn raise(&mut self) -> Result<(), OutOfMemory> {
        self.high = Some(High::new(&self.config, self.voices.len())?);
        self.make_room()
    }

    /// Samples of a frame, of each channel.
    fn samples(&self) -> usize {
        let own = &self.config;
        self.high.as_ref().map_or(own.samples, |high| {
            own.samples.checked_div(own.low).unwrap_or(0).saturating_mul(high.each)
        })
    }

    fn is_split(&self) -> bool {
        self.high.as_ref().is_some_and(High::is_split)
    }

    /// Channels that are heard.
    fn count(&self) -> usize {
        if self.is_split() { 2 } else { self.voices.len() }
    }

    fn make_room(&mut self) -> Result<(), OutOfMemory> {
        let all = self.count().saturating_mul(self.samples());
        grow(&mut self.sound, all, 0.0)
    }

    /// How loud all of the stream is, if it says so when it begins, as those of USAC do (xHE-AAC). Nothing is done about it here: its samples are
    /// as loud as they were stored.
    #[must_use]
    pub fn loudness(&self) -> Option<Loudness> {
        self.loudness
    }

    /// Forgets all sound: what comes next is from another place of the same stream.
    pub fn reset(&mut self) {
        for own in self.voices.iter_mut().chain(self.couplers.iter_mut().map(|own| &mut own.voice))
        {
            own.reset();
        }
        if let Some(high) = &mut self.high {
            high.reset();
        }
        if let Some(unified) = &mut self.unified {
            unified.reset();
        }
    }

    /// Whether decoding can begin with this frame. Always but for USAC (xHE-AAC), whose frames mostly go on from the one before: there the first bit
    /// says it. What is given before the first of these is silent. A film may have marks for them, but not all have.
    #[must_use]
    pub fn begins(&self, frame: &[u8]) -> bool {
        self.unified.is_none() || frame.first().is_some_and(|own| own & 0x80 != 0)
    }

    /// The sound of the next frame, all bytes of which these are.
    pub fn frame(&mut self, bytes: &[u8]) -> Frame<'_> {
        let at = self.given;
        self.given = at.saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        self.block(&mut Bits::new(bytes));
        self.mix(at)
    }

    /// Puts the channels' samples next to each other.
    fn mix(&mut self, at: u64) -> Frame<'_> {
        let count = self.count();
        let samples = self.samples();
        let all = count.saturating_mul(samples);
        let mut full = [0.0; FULL];
        if let Some(high) = &mut self.high {
            high.hear(&self.voices, self.config.samples);
        }
        for (slot, own) in self.voices.iter().enumerate() {
            let mut sound: &[f32] = &own.sound;
            if let (Some(high), Some(to)) = (&mut self.high, full.get_mut(..samples)) {
                high.speak(slot, to);
                sound = to;
            }
            let to = self.sound.chunks_exact_mut(count.max(1));
            for (to, own) in to.zip(sound).take(samples) {
                if let Some(to) = to.get_mut(slot) {
                    *to = *own;
                }
            }
        }
        if let (Some(high), Some(full)) = (&mut self.high, full.get_mut(..samples))
            && high.is_split()
        {
            high.play_other(full);
            for (to, own) in self.sound.as_chunks_mut::<2>().0.iter_mut().zip(full) {
                to[1] = *own;
            }
        }
        Frame {
            at,
            rate: match &self.high {
                Some(high) if samples > self.config.samples => high.pitch.rate,
                _ => self.config.rate,
            },
            places: if self.is_split() {
                &[Place::Left, Place::Right]
            } else {
                self.config.layout.as_ref().map(Layout::places).unwrap_or_default()
            },
            samples: self.sound.get(..all).unwrap_or_default(),
            is_damaged: !self.is_whole,
        }
    }

    /// Reads a frame's waves, and returns whether all of it is what it was.
    fn block(&mut self, bits: &mut Bits<'_>) -> bool {
        for own in self.voices.iter_mut().chain(self.couplers.iter_mut().map(|own| &mut own.voice))
        {
            own.name = None;
        }
        if let Some(high) = &mut self.high {
            high.begin();
        }
        if let Some(unified) = &self.unified {
            for mut own in unified.before(bits).into_iter().flatten() {
                self.unified(&mut own);
                // (High sounds are made of what was heard before.)
                if self.high.is_some() {
                    self.mix(0);
                }
            }
            return self.unified(bits);
        }
        let read = self.elements(bits);
        for own in self.voices.iter_mut().filter(|own| own.name.is_none()) {
            own.channel.silence();
        }
        let samples = self.config.samples;
        for own in self.couplers.iter_mut().filter(|own| own.voice.name.is_some()) {
            own.voice.shape(&self.bands);
            if own.when == When::Sound {
                own.voice.play(&self.windows, samples, Ends::default());
            } else {
                own.voice.skip();
            }
        }
        for voice in &mut self.voices {
            let couplers = || self.couplers.iter().filter(|own| own.voice.name.is_some());
            for own in couplers().filter(|own| own.when == When::First) {
                own.add(voice, &self.bands);
            }
            voice.shape(&self.bands);
            for own in couplers().filter(|own| own.when == When::Shaped) {
                own.add(voice, &self.bands);
            }
            voice.play(&self.windows, samples, Ends::default());
            for own in couplers().filter(|own| own.when == When::Sound) {
                own.add_sound(voice);
            }
        }
        self.is_whole = read.is_some() && self.voices.iter().all(|own| own.name.is_some());
        self.is_whole
    }

    /// The same of a frame of USAC.
    fn unified(&mut self, bits: &mut Bits<'_>) -> bool {
        let read = self.unified.as_mut().zip(self.config.layout.as_ref()).and_then(|two| {
            let all = (&mut *self.voices, self.high.as_mut());
            two.0.frame(bits, two.1, all, &self.books, &self.bands)
        });
        let mut is_whole = read.is_some();
        if let Some(own) = &mut self.unified {
            is_whole &= own.play(&mut self.voices, &self.windows, self.config.samples);
        }
        self.is_whole = is_whole;
        is_whole
    }

    /// Reads the elements of a frame.
    fn elements(&mut self, bits: &mut Bits<'_>) -> Option<()> {
        let start = bits.at;
        // (Those of a frame are the same wherever decoding began.)
        let mut noise = Noise(bits.next());
        let mut seen = Seen::default();
        // (The element before, whose high sounds may follow.)
        let mut last = None;
        let mut is_whole = true;
        loop {
            let sort = bits.read(3);
            if sort == 7 {
                return (is_whole && !bits.is_over()).then_some(());
            }
            let tag = bits.small(4);
            match sort {
                0 => {
                    let own = self.find(Sort::One, tag, seen.ones)?;
                    seen.ones = seen.ones.saturating_add(1);
                    self.one(own.1, tag, bits, &mut noise)?;
                    last = Some(own);
                }
                1 => {
                    let own = self.find(Sort::Pair, tag, seen.pairs)?;
                    seen.pairs = seen.pairs.saturating_add(1);
                    self.pair(own.1, tag, bits, &mut noise)?;
                    last = Some(own);
                }
                2 => {
                    self.coupler(tag, bits, &mut noise)?;
                    last = None;
                }
                3 => {
                    let own = self.find(Sort::Low, tag, seen.lows)?;
                    seen.lows = seen.lows.saturating_add(1);
                    self.one(own.1, tag, bits, &mut noise)?;
                    last = None;
                }
                4 => {
                    // (Bytes that are for something else than sound.)
                    let is_aligned = bits.flag();
                    let mut count = bits.count(8);
                    if count == 255 {
                        count = count.saturating_add(bits.count(8));
                    }
                    if is_aligned {
                        let far = bits.at.saturating_sub(start);
                        bits.skip(far.wrapping_neg() & 7);
                    }
                    bits.skip(count.saturating_mul(8));
                }
                5 => {
                    bits.at = bits.at.saturating_sub(4);
                    let layout = Layout::read(bits, start)?;
                    if self.config.layout != Some(layout) {
                        self.set_layout(Some(&layout)).ok()?;
                    }
                }
                6 => {
                    let mut count = usize::from(tag);
                    if count == 15 {
                        count = count.saturating_add(bits.count(8)).saturating_sub(1);
                    }
                    let own = bits.part(count.saturating_mul(8));
                    if let Some(last) = last {
                        is_whole &= self.more(own, last).is_some();
                    }
                }
                _ => return None,
            }
            if bits.is_over() {
                return None;
            }
        }
    }

    fn find(&self, sort: Sort, tag: u8, before: usize) -> Option<(usize, Element)> {
        self.config.layout?.find(sort, tag, before)
    }

    /// Reads what follows an element: its high sounds, or something that is of no matter.
    fn more(&mut self, mut bits: Bits<'_>, last: (usize, Element)) -> Option<()> {
        match bits.read(4) {
            // (Of an element without a byte, what was read is not its own.)
            _ if bits.is_over() => return Some(()),
            13 => {}
            // (What follows is a sum of it all, which other decoders do not look at either.)
            14 => bits.skip(10),
            _ => return Some(()),
        }
        if self.config.high == More::Untold {
            self.config.high = More::Has;
            self.raise().ok()?;
        }
        let was_split = self.is_split();
        let read = self
            .high
            .as_mut()
            .map_or(Some(()), |own| own.read(&mut bits, last, self.config.samples));
        if self.is_split() != was_split {
            self.make_room().ok()?;
        }
        read
    }

    /// Reads a channel that is added to others.
    fn coupler(&mut self, tag: u8, bits: &mut Bits<'_>, noise: &mut Noise) -> Option<()> {
        let at = usize::from(tag);
        while self.couplers.len() <= at {
            self.couplers.try_reserve(1).ok()?;
            self.couplers.push(Coupler::new(self.config.kind).ok()?);
        }
        let own = self.couplers.get_mut(at).filter(|own| own.voice.name.is_none())?;
        own.read(bits, &self.books, self.config.kind, &self.bands, noise)?;
        own.voice.name = Some((Sort::One, tag, 0));
        Some(())
    }

    /// Reads one channel.
    fn one(&mut self, own: Element, tag: u8, bits: &mut Bits<'_>, noise: &mut Noise) -> Option<()> {
        let [slot, _] = own.slots;
        // (None is there twice.)
        let voice = self.voices.get_mut(slot).filter(|own| own.name.is_none())?;
        let channel = &mut voice.channel;
        channel.read(bits, &self.books, self.config.kind, &self.bands, None)?;
        shape::fill(channel, None, &Shared::default(), &self.bands, noise);
        if !voice.pasts.is_empty() {
            shape::foretell(channel, &mut voice.pasts, &self.bands);
        }
        voice.recall(0, &self.bands, &self.windows);
        voice.name = Some((own.sort, tag, 0));
        Some(())
    }

    /// Reads two channels.
    fn pair(
        &mut self,
        own: Element,
        tag: u8,
        bits: &mut Bits<'_>,
        noise: &mut Noise,
    ) -> Option<()> {
        let [left, right] = own.slots;
        let (low, high) = self.voices.split_at_mut_checked(right.max(left))?;
        let (one, two) = (low.get_mut(right.min(left))?, high.first_mut()?);
        let (left, right) = if left < right { (one, two) } else { (two, one) };
        if left.name.is_some() || right.name.is_some() {
            return None;
        }
        let kind = self.config.kind;
        let is_common = bits.flag();
        let mut common = None;
        let mut shared = Shared::default();
        if is_common {
            let info = Info::read(bits, kind, &self.bands, true)?;
            match bits.read(2) {
                0 => {}
                1 => {
                    for ((_, _, _), own) in info.groups().zip(&mut shared) {
                        *own = (0..info.bands).fold(0, |all, at| {
                            let one = u64::from(bits.flag());
                            all | one.wrapping_shl(u32::try_from(at).unwrap_or(0))
                        });
                    }
                }
                2 => shared = [u64::MAX; 8],
                _ => return None,
            }
            common = Some(info);
        }
        left.channel.read(bits, &self.books, kind, &self.bands, common)?;
        right.channel.read(bits, &self.books, kind, &self.bands, common)?;
        shape::fill(&mut left.channel, Some(&mut right.channel), &shared, &self.bands, noise);
        if is_common {
            shape::middle(&mut left.channel, &mut right.channel, &shared, &self.bands);
        }
        for own in [&mut *left, &mut *right] {
            if !own.pasts.is_empty() {
                shape::foretell(&mut own.channel, &mut own.pasts, &self.bands);
            }
        }
        shape::side(&left.channel, &mut right.channel, &shared, &self.bands);
        left.recall(0, &self.bands, &self.windows);
        right.recall(usize::from(is_common), &self.bands, &self.windows);
        left.name = Some((own.sort, tag, 0));
        right.name = Some((own.sort, tag, 1));
        Some(())
    }
}
