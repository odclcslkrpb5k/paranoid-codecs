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
//! `QDesign` Music, the sound of many `QuickTime` films around the year 2000, held to the Paranoid standard (docs/plan.md): no `unsafe` and no panics.
//!
//! [`Decoder::frame`] makes samples of packets that a film's reader has cut. It knows the second format, [`SECOND`].

mod bands;
mod bits;
mod first;
mod spectrum;
mod tables;
mod tones;

use bands::{BANDS, Lines, Side, TIMES};
use bits::Bits;
use first::First;
use paranoid_mpa::parts;
use spectrum::{Line, SIZE, Turns};
use std::fmt;
use tables::LEVELS;
use tones::{FIRST, STEPS, Swell, Tones};

/// The first format, of `QuickTime` 3.
pub const FIRST_FORMAT: [u8; 4] = *b"QDMC";
/// The second format, of `QuickTime` 4 and later.
pub const SECOND: [u8; 4] = *b"QDM2";

/// The most channels.
const MOST_CHANNELS: usize = 2;
/// The most lines of a spectrum, and samples of a step.
const MOST_LINES: usize = SIZE / 2;
/// Parts of a packet at the most.
const MOST_PARTS: usize = 16;
/// Bytes of a packet at the most: about 40 times as many as any known film has.
const LONGEST: usize = 1 << 16;
/// And at the least, so that few bytes can't become a lot of sound. Known films have 92 and more.
const SHORTEST: usize = 32;

/// There is no memory for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OutOfMemory;

/// Why there is no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// What is said of the sound is not what it was, or it is of a kind that is not known.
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

impl From<OutOfMemory> for Error {
    fn from(_: OutOfMemory) -> Self {
        Self::OutOfMemory
    }
}

/// What a film says of its sound. (It is in a box called `QDCA`, in one called `wave`.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head {
    pub channels: usize,
    /// Samples a second, of each channel.
    pub rate: u32,
    /// Bits a second. (It chooses some of the format's tables.)
    pub bits: u32,
    /// Samples of a packet, of each channel.
    pub samples: usize,
    /// Lines of a spectrum: 64, 128 or 256.
    lines: usize,
    /// Bytes of a packet.
    pub size: usize,
}

impl Head {
    /// Reads what is in that box; or finds it in anything that has it. None if it isn't there, or says what can't be.
    #[must_use]
    pub fn of(setup: &[u8]) -> Option<Self> {
        /// The box's name.
        const NAME: &[u8] = b"QDCA";
        let at = setup.windows(NAME.len()).position(|own| own == NAME);
        let inside = at.map_or(0, |at| at.saturating_add(NAME.len()));
        // A version, channels, rate, bits a second, samples and lines, bytes.
        let own = setup.get(inside..)?.first_chunk::<28>()?;
        let mut numbers = own.as_chunks::<4>().0.iter().map(|own| u32::from_be_bytes(*own)).skip(1);
        let mut next = || numbers.next();
        let (channels, rate, bits) = (next()?, next()?, next()?);
        let mut count = || next().and_then(|own| usize::try_from(own).ok());
        let own = Self {
            channels: usize::try_from(channels).ok()?,
            rate,
            bits,
            samples: count()?,
            lines: count()?,
            size: count()?,
        };
        let is_known = (1..=MOST_CHANNELS).contains(&own.channels)
            && matches!(own.lines, 64 | 128 | 256)
            // (The second format, or the first.)
            && [STEPS.into(), first::STEPS].map(|own_steps| own.lines.wrapping_mul(own_steps)).contains(&own.samples)
            && (SHORTEST..=LONGEST).contains(&own.size);
        is_known.then_some(own)
    }
}

/// The sound of some packets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Those of all channels for a time, and then those for the next: from -1 to 1.
    pub samples: &'a [f32],
    /// Some of a packet is not what it was: that is silent.
    pub is_damaged: bool,
}

/// All that is large, or the same for all packets.
#[derive(Clone, Debug)]
struct Inner {
    turns: Turns,
    swell: Swell,
    tables: bands::Tables,
    filter: parts::Bands,
    spectra: [[Line; SIZE]; MOST_CHANNELS],
    /// The second half of the last step's wave.
    last: [[f32; MOST_LINES]; MOST_CHANNELS],
}

/// Decodes packets.
#[derive(Clone, Debug)]
pub struct Decoder {
    head: Head,
    /// (There is one, or none if the sound is of the first format. It is large, and so not kept in here.)
    inner: Vec<Inner>,
    /// What decodes the first format: none or one.
    first: Vec<First>,
    /// One for each channel.
    sides: Vec<Side>,
    tones: Tones,
    lines: Lines,
    /// The bands have sound once a packet had some for them.
    has_bands: bool,
    samples: Vec<f32>,
}

/// Where the parts of a packet are: their kinds, and from which byte to which.
#[derive(Clone, Copy, Debug)]
struct Parts<'a> {
    packet: &'a [u8],
    all: [(u8, usize, usize); MOST_PARTS],
}

/// A byte of a packet.
fn byte(packet: &[u8], at: usize) -> u8 {
    packet.get(at).copied().unwrap_or(0)
}

/// The kind and size of a packet or part, and where its bytes begin. The first bit of the kind says that the size has two bytes.
fn begin(packet: &[u8], at: usize) -> (u8, usize, usize) {
    /// That bit.
    const IS_LONG: u8 = 0x80;
    let (kind, one, two) =
        (byte(packet, at), byte(packet, at.saturating_add(1)), byte(packet, at.saturating_add(2)));
    if kind & IS_LONG == 0 {
        (kind, one.into(), at.saturating_add(2))
    } else {
        (kind & !IS_LONG, u16::from_be_bytes([one, two]).into(), at.saturating_add(3))
    }
}

impl<'a> Parts<'a> {
    /// Cuts a packet. None if it is not what it was, or of a kind that nobody knows.
    fn of(packet: &'a [u8]) -> Option<Self> {
        let (kind, size, mut at) = begin(packet, 0);
        let end = at.saturating_add(size).min(packet.len());
        match kind {
            // With a sum of all bytes.
            2 => {
                let sum = packet.iter().fold(0u16, |sum, own| sum.wrapping_add((*own).into()));
                let (high, low) =
                    (u16::from(byte(packet, at)), u16::from(byte(packet, at.saturating_add(1))));
                // (The two bytes of the sum are in it themselves.)
                if high.wrapping_mul(257).wrapping_add(low.wrapping_mul(2)) != sum {
                    return None;
                }
                at = at.saturating_add(2);
            }
            3 => {}
            _ => return None,
        }
        let mut all = [(0, 0, 0); MOST_PARTS];
        for to in &mut all {
            if at >= end {
                break;
            }
            let (kind, size, from) = begin(packet, at);
            let is_whole = from.saturating_add(size) <= packet.len();
            // (Only the parts of bands may be cut off by the packet's end.)
            if kind == 0 || !is_whole && !matches!(kind, 10..=12) {
                break;
            }
            at = from.saturating_add(size).min(packet.len());
            *to = (kind, from.min(at), at);
        }
        Some(Self { packet, all })
    }

    /// The first part of a kind.
    fn part(&self, kind: u8) -> Option<Bits<'a>> {
        let (_, from, to) = self.all.iter().find(|own| own.0 == kind)?;
        Some(Bits::new(self.packet, *from, *to))
    }
}

/// Samples of 16 bits as numbers from -1 to 1: those that are nearly as loud as can be are made a little less loud, so that none is cut off.
fn soft(own: f32) -> f32 {
    /// Up to here all is as it is.
    const PLAIN: f32 = 27600.0;
    /// What is left above.
    const ROOM: f32 = 32767.0 - PLAIN;
    let past = ((own.abs() - PLAIN) / ROOM).min(std::f32::consts::FRAC_PI_2);
    let own = if past > 0.0 { (PLAIN + past.sin() * ROOM).copysign(own) } else { own };
    own / 32768.0
}

impl Decoder {
    /// Packets that a decoder must be given before those that are to be heard, where it does not begin at the start: so long the longest tones go on.
    pub const LEAD: usize = 2;

    /// Decodes what a film's setup tells of, for which see [`Head::of`].
    ///
    /// # Errors
    /// If the format is not known, or there is no memory.
    pub fn new(codec: [u8; 4], setup: &[u8]) -> Result<Self, Error> {
        let head = Head::of(setup).ok_or(Error::Unknown)?;
        let mut own = Self {
            head,
            inner: Vec::new(),
            first: Vec::new(),
            sides: Vec::new(),
            tones: Tones::default(),
            lines: Lines::NEW,
            has_bands: false,
            samples: Vec::new(),
        };
        let is_second = head.samples == head.lines.wrapping_mul(STEPS.into());
        match (codec, is_second) {
            (FIRST_FORMAT, false) => {
                let first = First::new(&head)?;
                own.first.try_reserve_exact(1).map_err(|_unavailable| Error::OutOfMemory)?;
                own.first.push(first);
                return Ok(own);
            }
            (SECOND, true) => {}
            _ => return Err(Error::Unknown),
        }
        let bands = head.bands();
        let Self { inner, sides, .. } = &mut own;
        inner.try_reserve_exact(1).map_err(|_unavailable| Error::OutOfMemory)?;
        inner.push(Inner {
            turns: Turns::new(),
            swell: Swell::new(),
            tables: bands::Tables::new(head.bits, bands, head.channels),
            filter: parts::Bands::new(),
            spectra: [[(0.0, 0.0); SIZE]; MOST_CHANNELS],
            last: [[0.0; MOST_LINES]; MOST_CHANNELS],
        });
        sides.try_reserve_exact(head.channels).map_err(|_unavailable| Error::OutOfMemory)?;
        sides.resize(head.channels, Side::NEW);
        Ok(own)
    }

    /// What the film says of the sound.
    #[must_use]
    pub fn head(&self) -> &Head {
        &self.head
    }

    /// Forgets all sound: what comes next is from another place.
    pub fn reset(&mut self) {
        self.tones.reset();
        self.lines = Lines::NEW;
        self.has_bands = false;
        for inner in &mut self.inner {
            inner.filter.reset();
            inner.last = [[0.0; MOST_LINES]; MOST_CHANNELS];
        }
        self.sides.fill(Side::NEW);
        for own in &mut self.first {
            own.reset();
        }
    }

    /// Makes the sound of packets that follow each other, as a film's samples have some of them: always as many samples as each has. One that is cut off at
    /// the end is damaged.
    ///
    /// # Errors
    /// If there is no memory. What is damaged is no error.
    pub fn frame(&mut self, packets: &[u8]) -> Result<Frame<'_>, Error> {
        let mut is_damaged = false;
        self.samples.clear();
        for packet in packets.chunks(self.head.size.max(1)) {
            is_damaged |= self.packet(packet)?;
        }
        for own in &mut self.samples {
            *own =
                if self.first.is_empty() { soft(*own) } else { (*own / 32768.0).clamp(-1.0, 1.0) };
        }
        Ok(Frame { samples: &self.samples, is_damaged })
    }

    /// Adds the sound of a packet, before it is made a little less loud, and tells whether it is damaged.
    fn packet(&mut self, packet: &[u8]) -> Result<bool, Error> {
        let Head { channels, lines, size, samples, .. } = self.head;
        let before = self.samples.len();
        let more = samples.saturating_mul(channels);
        self.samples.try_reserve(more).map_err(|_unavailable| Error::OutOfMemory)?;
        self.samples.resize(before.saturating_add(more), 0.0);
        if let Some(first) = self.first.first_mut() {
            let to = self.samples.get_mut(before..).unwrap_or_default();
            return first.packet(packet, &self.head, to);
        }
        let Some(inner) = self.inner.first_mut() else { return Err(Error::Unknown) };
        let parts = packet.get(..size).and_then(Parts::of);
        let mut is_damaged = parts.is_none();
        if let Some(parts) = parts {
            is_damaged |= !read_tones(&mut self.tones, &parts, &self.head)?;
            let own =
                Bands { tables: &inner.tables, lines: &mut self.lines, count: self.head.bands() };
            is_damaged |= !own.read(&parts, &mut self.sides, &mut self.has_bands);
        } else {
            // (What sounded before is not heard over silence.)
            self.tones.reset();
        }
        // (Without them, the filter has nothing to do.)
        let sides = if self.has_bands && parts.is_some() { self.sides.as_slice() } else { &[] };
        let long = lines.saturating_mul(channels).max(1);
        let all = self.samples.get_mut(before..).unwrap_or_default();
        for (to, step) in all.chunks_exact_mut(long).zip(0..STEPS) {
            inner.spectra = [[(0.0, 0.0); SIZE]; MOST_CHANNELS];
            let apart = MOST_LINES.checked_div(lines).unwrap_or(1);
            self.tones.step(step, (&inner.turns, &inner.swell), &mut inner.spectra, apart)?;
            for side in 0..channels.min(MOST_CHANNELS) {
                let to = to.iter_mut().skip(side).step_by(channels.max(1));
                inner.step(side, step, lines, sides.get(side), to);
            }
        }
        self.tones.next();
        Ok(is_damaged)
    }
}

impl Head {
    /// How many bands have sound.
    fn bands(&self) -> usize {
        match self.lines {
            64 => 8,
            128 => 16,
            _ => BANDS,
        }
    }
}

/// Reads all tones of a packet, and tells whether all was well.
fn read_tones(tones: &mut Tones, parts: &Parts<'_>, head: &Head) -> Result<bool, OutOfMemory> {
    let mut is_whole = true;
    // The levels of parts of the spectrum go down from packet to packet, until some are told: as they are, or by a code.
    for own in &mut tones.levels {
        *own = own.saturating_sub(1);
    }
    let plain =
        |bits: &mut Bits<'_>| core::array::from_fn(|_| u8::try_from(bits.read(6)).unwrap_or(0));
    if let Some(mut bits) = parts.part(13) {
        tones.levels = plain(&mut bits);
    }
    if let Some(mut bits) = parts.part(14) {
        tones.levels = core::array::from_fn(|_| bits.code(LEVELS));
    }
    let count = u16::try_from(head.lines).unwrap_or(0);
    // The longest tones that a kind can have.
    let longest = match head.lines {
        64 => 5u8,
        128 => 6,
        _ => 7,
    };
    for kind in (16u8..48).rev() {
        let Some(mut bits) = parts.part(kind) else { continue };
        let is_plain = kind >= 32;
        let kinds = match kind {
            17..=23 | 33..=39 => match longest.checked_sub(kind & 15) {
                Some(own) => own..own.saturating_add(1),
                None => continue,
            },
            31 => 0..4,
            46 => {
                tones.levels = plain(&mut bits);
                0..4
            }
            _ => continue,
        };
        for kind in kinds {
            is_whole &= tones.read(&mut bits, kind, head.channels, count, is_plain)?;
        }
    }
    Ok(is_whole)
}

/// What the bands of a packet are read with.
struct Bands<'a> {
    tables: &'a bands::Tables,
    lines: &'a mut Lines,
    count: usize,
}

impl Bands<'_> {
    /// Reads what a packet has for the bands, and tells whether all was well.
    fn read(self, parts: &Parts<'_>, sides: &mut [Side], has_bands: &mut bool) -> bool {
        /// The first band of the second part.
        const HIGH: usize = 8;
        let Self { tables, lines, count } = self;
        for own in sides.iter_mut() {
            own.begin(tables);
        }
        let [nine, ten, low, high] = [9, 10, 11, 12].map(|kind| parts.part(kind));
        *has_bands |= nine.is_some() || ten.is_some() || low.is_some() || high.is_some();
        if !*has_bands {
            return true;
        }
        let has_both = nine.is_some() && ten.is_some();
        let mut is_whole = true;
        if let Some(mut bits) = nine {
            is_whole = bands::entries(tables, sides, &mut bits) && !bits.is_over();
        }
        if let Some(mut bits) = ten {
            bands::finer(tables, sides, &mut bits);
        }
        for own in sides.iter_mut() {
            own.told(tables);
        }
        let is_some = |own: &Bits<'_>| has_both && own.left() > 0;
        let one = lines.read(tables, low.filter(is_some), 0..HIGH, sides);
        let two = lines.read(tables, high.filter(is_some), HIGH..count, sides);
        is_whole && one.is_ok() && two.is_ok()
    }
}

impl Inner {
    /// The sound of a channel in one step.
    fn step<'a>(
        &mut self,
        side: usize,
        step: u8,
        lines: usize,
        bands: Option<&Side>,
        to: impl Iterator<Item = &'a mut f32>,
    ) {
        /// Times that a step has of each band.
        const TIMES_OF_STEP: usize = TIMES / 16;
        let mut own = [0.0f32; MOST_LINES];
        let (Some(spectrum), Some(last)) = (self.spectra.get_mut(side), self.last.get_mut(side))
        else {
            return;
        };
        self.turns.wave(spectrum);
        for ((to, wave), last) in own.iter_mut().zip(&*spectrum).zip(&*last) {
            *to = wave.0 + last;
        }
        for (to, wave) in last.iter_mut().zip(spectrum.iter().skip(lines)).take(lines) {
            *to = wave.0;
        }
        if let Some(side_bands) = bands {
            // (With fewer bands than all, only every other sample is kept, or one of four.)
            let apart = MOST_LINES.checked_div(lines).unwrap_or(1).max(1);
            let from = usize::from(step).wrapping_mul(TIMES_OF_STEP);
            let mut kept = own.iter_mut();
            for time in from..from.saturating_add(TIMES_OF_STEP) {
                let mut bands = [0.0; parts::BANDS];
                for (to, own) in bands.iter_mut().zip(&side_bands.sound) {
                    *to = own.get(time).copied().unwrap_or(0.0);
                }
                let sound = self.filter.sound(side, &bands);
                for (own, to) in sound.iter().step_by(apart).zip(kept.by_ref()) {
                    *to += own;
                }
            }
        }
        for (to, own) in to.zip(&own) {
            *to = *own;
        }
    }
}

/// The steps before the first of a packet's tones belong to the packet before: it has two.
const _: () = assert!(FIRST == 2, "tones begin at the third step");
