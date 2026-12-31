//! Frames of USAC, the sound of xHE-AAC (ISO/IEC 23003-3, 5.3 and 7).

use crate::OutOfMemory;
use crate::across::{Across, Told};
use crate::bits::Bits;
use crate::books::Books;
use crate::channel::{Channel, FACTOR, FILTERS, Info, Sequence, quarters};
use crate::coder::{Coder, Two};
use crate::config::{ELEMENTS, Layout, Sort};
use crate::high::High;
use crate::numbers::{Bands, SHORT_BANDS, SHORTS};
use crate::setup::{Part, Setup, long};
use crate::shape::{self, Filter, Shared};
use crate::sides::Way;
use crate::speech::{self, Speech, Tables, Told as Said};
use crate::transform::LONG;
use crate::voice::Voice;
use crate::window::{Ends, Windows};

/// Where a channel's lot begins: that of the first of an element, and that of the second (7.2.4).
const LOTS: [u32; 2] = [0x3039, 0x1_0932];
/// The part of a frame's waves below which no noise is filled in: 160 of 1024.
const QUIET: (usize, usize) = (5, 32);

/// The loudest there can be, a sample of 1 being the loudest that is meant to be heard: 120 dB more than that.
const MOST: f32 = 1_048_576.0;

/// What is kept of a channel from one frame to the next, besides its sound.
#[derive(Clone, Debug)]
struct Past {
    coder: Coder,
    lot: Lot,
    /// The last frame ended with a short window.
    was_short: bool,
    speech: Speech,
    /// What the last frame has of the next one before its slope, and how many samples half of that would have if speech followed.
    bare: [f32; LONG],
    half: usize,
    now: Now,
}

/// What a channel's sound is made of in this frame.
#[derive(Clone, Copy, Debug)]
enum Now {
    /// Its waves; after speech, if so: whether nothing is heard of them before the middle of the seam.
    Waves(Option<bool>),
    /// It is speech, and there already.
    Speech,
}

/// The signs of noise.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lot(u32);

impl Lot {
    #[inline]
    pub(crate) fn sign(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(69_069).wrapping_add(5);
        if self.0 & 0x1_0000 == 0 { 1.0 } else { -1.0 }
    }
}

impl Past {
    /// Before any frame.
    const NEW: Self = Self {
        coder: Coder::NEW,
        lot: Lot(0),
        was_short: false,
        speech: Speech::NEW,
        bare: [0.0; LONG],
        half: 0,
        now: Now::Waves(None),
    };

    /// Begins a frame: with one that stands alone the lot begins anew, so that noise is the same wherever decoding began.
    fn begin(&mut self, is_alone: bool, second: usize) {
        if is_alone || self.lot.0 == 0 {
            self.lot = Lot(LOTS.get(second).copied().unwrap_or(0));
        }
    }
}

/// What a channel of a pair has in common with the other.
#[derive(Clone, Copy, Debug, Default)]
struct Common {
    info: Option<Info>,
    /// Whether filters follow, if that is known.
    has_filters: Option<bool>,
    filters: Option<[Filter; FILTERS * SHORTS]>,
}

/// What is known of a stream's frames.
#[derive(Clone, Debug)]
pub(crate) struct Unified {
    setup: Setup,
    pasts: Vec<Past>,
    pairs: Vec<Across>,
    tables: Tables,
    /// The next frame can only be read if it stands alone.
    is_lost: bool,
}

impl Unified {
    pub(crate) fn new(
        setup: &Setup,
        channels: usize,
        (rate, samples): (u32, usize),
    ) -> Result<Self, OutOfMemory> {
        let mut own = Self {
            setup: *setup,
            pasts: Vec::new(),
            pairs: Vec::new(),
            tables: Tables::new(samples, rate)?,
            is_lost: true,
        };
        crate::grow(&mut own.pasts, channels, Past::NEW)?;
        let sound = |own: &Part| matches!(own, Part::Sound { sort: Sort::Pair, .. });
        let pairs = setup.parts().filter(sound).fold(0usize, |all, _| all.saturating_add(1));
        crate::grow(&mut own.pairs, pairs, Across::NEW)?;
        own.reset();
        Ok(own)
    }

    /// Forgets all that was.
    pub(crate) fn reset(&mut self) {
        self.is_lost = true;
        for own in &mut self.pasts {
            *own = Past { half: self.tables.samples.wrapping_shr(3), ..Past::NEW };
        }
        self.pairs.fill(Across::NEW);
    }

    /// The frames that have to be read before one, if it brings any and those before it are not known.
    pub(crate) fn before<'a>(&self, frame: &Bits<'a>) -> Option<Before<'a>> {
        let mut bits = *frame;
        if !self.is_lost || !bits.flag() {
            return None;
        }
        for part in self.setup.parts() {
            let Part::Other { usual, is_cut, is_before } = part else { return None };
            let Some(mut bits) = other(&mut bits, usual, is_cut).filter(|_| is_before) else {
                continue;
            };
            // (The setup is there once more: it is that of the stream.)
            let setup = long(&mut bits, [4, 4, 8]);
            bits.skip(setup.saturating_mul(8).saturating_add(2));
            let left = long(&mut bits, [2, 4, 0]);
            return Some(Before { bits, left });
        }
        None
    }

    /// Reads a frame's waves: `voices` that have none of their own afterwards have no name.
    pub(crate) fn frame(
        &mut self,
        bits: &mut Bits<'_>,
        layout: &Layout,
        (voices, mut high): (&mut [Voice], Option<&mut High>),
        books: &Books,
        bands: &[Bands; 2],
    ) -> Option<()> {
        let is_alone = bits.flag();
        if self.is_lost && !is_alone {
            return None;
        }
        // (Until all of it is read.)
        self.is_lost = true;
        let mut pairs = self.pairs.iter_mut();
        let mut number = 0usize;
        let head = Head { books, bands, tables: &self.tables, is_alone };
        for part in self.setup.parts() {
            let (sort, is_noisy, usual) = match part {
                Part::Sound { sort, is_noisy, high } => (sort, is_noisy, high),
                Part::Other { usual, is_cut, .. } => {
                    other(bits, usual, is_cut);
                    continue;
                }
            };
            let element = layout.at(number)?;
            let [first, second] = element.slots;
            let mut above = |bits: &mut Bits<'_>| match (high.as_deref_mut(), usual.as_ref()) {
                (Some(high), Some(usual)) => {
                    high.read_unified(bits, (number, element), usual, is_alone)
                }
                _ => Some(()),
            };
            let next = number.saturating_add(1);
            let name = u8::try_from(next.min(ELEMENTS)).unwrap_or(0);
            if sort != Sort::Pair {
                let voice = voices.get_mut(first)?;
                let past = self.pasts.get_mut(first)?;
                if sort != Sort::Low && bits.flag() {
                    head.speech(bits, (voice, past), 0)?;
                } else {
                    let common = Common {
                        has_filters: (sort == Sort::Low).then_some(false),
                        ..Common::default()
                    };
                    head.channel(bits, (voice, past), &common, is_noisy, 0)?;
                    voice.shape(bands);
                }
                above(bits)?;
                voice.name = Some((sort, name, 0));
                number = next;
                continue;
            }
            // (Of two sides that are made of one, only that is read, and then how.)
            if usual.is_some_and(|own| own.sides.is_some_and(|own| own.way == Way::One)) {
                pairs.next()?.forget();
                let voice = voices.get_mut(first)?;
                let past = self.pasts.get_mut(first)?;
                if bits.flag() {
                    head.speech(bits, (voice, past), 0)?;
                } else {
                    head.channel(bits, (voice, past), &Common::default(), is_noisy, 0)?;
                    voice.shape(bands);
                }
                above(bits)?;
                number = next;
                voice.name = Some((sort, name, 0));
                let other = voices.get_mut(second)?;
                other.channel.silence();
                other.name = Some((sort, name, 1));
                continue;
            }
            let [left, right] = two(voices, first, second)?;
            let pasts = two(&mut self.pasts, first, second)?;
            head.pair(bits, [left, right], pasts, pairs.next()?, is_noisy)?;
            above(bits)?;
            number = next;
            left.name = Some((sort, name, 0));
            right.name = Some((sort, name, 1));
        }
        self.is_lost = bits.is_over();
        (!self.is_lost).then_some(())
    }

    /// Makes the sound of a frame that was read, but for that of speech. False if there cannot be such a sound.
    pub(crate) fn play(&mut self, voices: &mut [Voice], windows: &Windows, samples: usize) -> bool {
        for (voice, past) in voices.iter_mut().zip(&mut self.pasts) {
            if voice.name.is_none() {
                voice.channel.silence();
                past.now = Now::Waves(None);
                past.speech.is_on = false;
            }
            let Now::Waves(speech) = past.now else { continue };
            let is_short = voice.channel.info.is_short();
            past.half = samples.wrapping_shr(if is_short { 4 } else { 3 });
            let bare = past.bare.get_mut(..samples).unwrap_or_default();
            voice.play(windows, samples, Ends { speech, bare });
            if speech.is_some() {
                let sound = voice.sound.get_mut(..samples).unwrap_or_default();
                past.speech.after(&self.tables, is_short, sound);
            }
            past.now = Now::Waves(None);
        }
        // (A voice that repeats itself can become louder without end, and a filter whose lines are beyond
        // the end does at once: only damage makes them. What is no number is no sound either.)
        let is_sound = voices.iter().all(|own| own.sound.iter().all(|own| own.abs() <= MOST));
        if !is_sound {
            self.reset();
            for own in voices {
                own.reset();
                own.sound.fill(0.0);
            }
        }
        is_sound
    }
}

/// Two of a list.
fn two<T>(all: &mut [T], first: usize, second: usize) -> Option<[&mut T; 2]> {
    let (low, high) = all.split_at_mut_checked(first.max(second))?;
    let (one, two) = (low.get_mut(first.min(second))?, high.first_mut()?);
    Some(if first < second { [one, two] } else { [two, one] })
}

/// Takes a part that is not sound.
fn other<'a>(bits: &mut Bits<'a>, usual: usize, is_cut: bool) -> Option<Bits<'a>> {
    if !bits.flag() {
        return None;
    }
    let mut size = usual;
    if !bits.flag() {
        size = bits.count(8);
        if size == 255 {
            size = size.saturating_add(bits.count(16)).saturating_sub(2);
        }
    }
    if size > 0 && is_cut {
        bits.skip(2);
    }
    Some(bits.part(size.saturating_mul(8)))
}

/// Frames that a frame brings with it, as those who begin with it have not had them.
#[derive(Clone, Debug)]
pub(crate) struct Before<'a> {
    bits: Bits<'a>,
    left: usize,
}

impl<'a> Iterator for Before<'a> {
    type Item = Bits<'a>;

    fn next(&mut self) -> Option<Bits<'a>> {
        self.left = self.left.checked_sub(1)?;
        let size = long(&mut self.bits, [16, 16, 0]);
        let own = self.bits.part(size.saturating_mul(8));
        (!self.bits.is_over()).then_some(own)
    }
}

/// What all channels of a frame are read with.
struct Head<'a> {
    books: &'a Books,
    bands: &'a [Bands; 2],
    tables: &'a Tables,
    is_alone: bool,
}

impl Head<'_> {
    /// Reads two channels.
    fn pair(
        &self,
        bits: &mut Bits<'_>,
        [left, right]: [&mut Voice; 2],
        [one, other]: [&mut Past; 2],
        across: &mut Across,
        is_noisy: bool,
    ) -> Option<()> {
        let modes = [bits.flag(), bits.flag()];
        if modes != [false; 2] {
            across.forget();
            let all = [(left, one), (right, other)];
            for ((number, (voice, past)), is_speech) in (0..2).zip(all).zip(modes) {
                if is_speech {
                    self.speech(bits, (voice, past), number)?;
                } else {
                    let own = (&mut *voice, past);
                    self.channel(bits, own, &Common::default(), is_noisy, number)?;
                    voice.shape(self.bands);
                }
            }
            return Some(());
        }
        let has_filters = bits.flag();
        let is_common = bits.flag();
        let mut common = [Common::default(); 2];
        let mut shared = Shared::default();
        let mut told: Option<Told> = None;
        let mut most = 0;
        if is_common {
            let mut info = Info::plain(bits, self.bands)?;
            let mut second = info;
            if !bits.flag() {
                second.bands = bits.count(if info.is_short() { 4 } else { 6 });
                let [long, short] = self.bands;
                if second.bands > if info.is_short() { short.count } else { long.count } {
                    return None;
                }
            }
            most = info.bands.max(second.bands);
            info.sequence = info.sequence.after(one.was_short);
            second.sequence = second.sequence.after(other.was_short);
            match bits.read(2) {
                0 => {}
                1 => {
                    for ((_, _, _), own) in info.groups().zip(&mut shared) {
                        *own = crate::channel::flags(bits, most);
                    }
                }
                2 => shared = [u64::MAX; 8],
                _ => told = Some(across.read(bits, self.books, &info, most, self.is_alone)?),
            }
            common = [info, second].map(|own| Common { info: Some(own), ..Common::default() });
        }
        if told.is_none() {
            across.forget();
        }
        let mut is_after = false;
        let mut has = [false; 2];
        if has_filters {
            let is_same = is_common && bits.flag();
            is_after = bits.flag();
            if is_same {
                let info = common[0].info?;
                let filters = filters(bits, &info, self.bands)?;
                common = common.map(|own| Common { filters: Some(filters), ..own });
            } else if bits.flag() {
                has = [true; 2];
            } else {
                let is_second = bits.flag();
                has = [!is_second, is_second];
            }
        }
        for (own, has) in common.iter_mut().zip(has) {
            own.has_filters = Some(has);
        }
        self.channel(bits, (left, one), &common[0], is_noisy, 0)?;
        self.channel(bits, (right, other), &common[1], is_noisy, 1)?;
        if !is_after {
            left.shape(self.bands);
            right.shape(self.bands);
        }
        let own = *left.channel.bands(self.bands);
        if let Some(told) = &told {
            across.part(told, left, right, &own, most);
        } else if is_common {
            (left.channel.info.bands, right.channel.info.bands) = (most, most);
            shape::middle(&mut left.channel, &mut right.channel, &shared, self.bands);
        }
        if is_after {
            left.shape(self.bands);
            right.shape(self.bands);
        }
        across.keep(left, right, own.waves);
        Some(())
    }

    /// Reads a frame of speech, and makes its sound.
    fn speech(
        &self,
        bits: &mut Bits<'_>,
        (voice, past): (&mut Voice, &mut Past),
        second: usize,
    ) -> Option<()> {
        past.begin(self.is_alone, second);
        let two = (&mut past.coder, &mut past.lot);
        let told = Said::read(bits, self.tables, two, &past.speech.lines, self.is_alone)?;
        if bits.is_over() {
            return None;
        }
        let over = (!past.speech.is_on).then_some((&mut past.bare, past.half));
        past.speech.sound(self.tables, &told, over, &mut voice.sound)?;
        voice.rest.fill(0.0);
        voice.was_steep = false;
        past.was_short = true;
        past.now = Now::Speech;
        Some(())
    }

    /// Reads the waves of one channel, the first or the `second` of an element.
    fn channel(
        &self,
        bits: &mut Bits<'_>,
        (voice, past): (&mut Voice, &mut Past),
        common: &Common,
        is_noisy: bool,
        second: usize,
    ) -> Option<()> {
        past.begin(self.is_alone, second);
        let channel = &mut voice.channel;
        let has_filters = common.has_filters.unwrap_or_else(|| bits.flag());
        let first = bits.number(8);
        let noise = is_noisy.then(|| (bits.number(3), bits.number(5).wrapping_sub(16)));
        channel.info = if let Some(own) = common.info {
            own
        } else {
            let own = Info::plain(bits, self.bands)?;
            Info { sequence: own.sequence.after(past.was_short), ..own }
        };
        let info = channel.info;
        past.was_short = !matches!(info.sequence, Sequence::Long | Sequence::Stop);
        factors(channel, bits, self.books, first)?;
        channel.filters = [[Filter::default(); FILTERS]; SHORTS];
        let all =
            if has_filters { Some(filters(bits, &info, self.bands)?) } else { common.filters };
        if let Some(all) = all {
            for (to, own) in channel.filters.iter_mut().zip(all.as_chunks::<FILTERS>().0) {
                *to = *own;
            }
        }
        let is_new = self.is_alone || bits.flag();
        self.waves(channel, past, bits, is_new, noise)?;
        // (Where speech ends, there may be a seam.)
        let half = self.tables.half(info.is_short());
        let seam = if bits.flag() { Some(speech::loud_seam(bits, half)?) } else { None };
        if bits.is_over() {
            return None;
        }
        past.now = Now::Waves(None);
        if past.speech.is_on {
            let is_cut = past.speech.leave(self.tables, half, seam.as_ref(), &mut voice.rest)?;
            past.now = Now::Waves(Some(is_cut));
        }
        Some(())
    }

    /// Reads the waves themselves, and fills in noise, if there is to be some: so loud, and in bands of nothing else so much louder.
    fn waves(
        &self,
        channel: &mut Channel,
        past: &mut Past,
        bits: &mut Bits<'_>,
        is_new: bool,
        noise: Option<(i32, i32)>,
    ) -> Option<()> {
        let own = *channel.bands(self.bands);
        let info = channel.info;
        channel.waves.fill(0.0);
        let blocks = if info.is_short() { SHORTS } else { 1 };
        let pairs = own.start(info.bands).wrapping_shr(1);
        past.coder.begin(is_new, own.waves.wrapping_shr(1));
        for waves in channel.waves.chunks_exact_mut(own.waves.max(1)).take(blocks) {
            let mut all: [Two; LONG / 2] = [[0; 2]; LONG / 2];
            let all = all.get_mut(..pairs)?;
            past.coder.read(bits, all)?;
            for (to, own) in waves.iter_mut().zip(all.as_flattened()).filter(|own| *own.1 > 0) {
                let size = self.books.power(*own);
                *to = if bits.flag() { size } else { -size };
            }
        }
        let (loud, less) = noise.unwrap_or((0, 0));
        let is_noisy = noise.is_some();
        let noise = if loud > 0 {
            // (Each step is a third of twice as loud, and 14 of them as much as a 1.)
            2.0f32.powf(f32::from(i8::try_from(loud).unwrap_or(0).wrapping_sub(14)) / 3.0)
        } else {
            0.0
        };
        let quiet = own.waves.saturating_mul(QUIET.0).checked_div(QUIET.1).unwrap_or(0);
        for (group, block, count) in info.groups() {
            for band in 0..info.bands {
                let at = group.saturating_mul(SHORT_BANDS).saturating_add(band);
                let mut factor = i32::from(channel.factors.get(at).copied()?);
                let all = || (block..block.saturating_add(count)).map(|own| (own, band));
                if is_noisy && own.start(band) >= quiet {
                    let mut is_empty = true;
                    for (block, band) in all() {
                        for own in channel.waves.get_mut(shape::places(&own, band, block))? {
                            if own.to_bits() == 0 {
                                *own = past.lot.sign() * noise;
                            } else {
                                is_empty = false;
                            }
                        }
                    }
                    if is_empty {
                        factor = factor.saturating_add(less);
                    }
                }
                let by = quarters(factor.saturating_sub(FACTOR));
                for (block, band) in all() {
                    for own in channel.waves.get_mut(shape::places(&own, band, block))? {
                        *own *= by;
                    }
                }
            }
        }
        Some(())
    }
}

/// Reads how loud each band is: how much more than the one before, and the first as was said.
fn factors(channel: &mut Channel, bits: &mut Bits<'_>, books: &Books, first: i32) -> Option<()> {
    channel.kinds.fill(1);
    channel.factors.fill(0);
    let mut factor = first;
    let mut is_first = true;
    for (group, _, _) in channel.info.groups() {
        let from = group.saturating_mul(SHORT_BANDS);
        for to in channel.factors.get_mut(from..from.saturating_add(channel.info.bands))? {
            if !is_first {
                factor = factor.saturating_add(books.steps.step(bits, 60));
            }
            is_first = false;
            if !(0..=255).contains(&factor) {
                return None;
            }
            *to = i16::try_from(factor).ok()?;
        }
    }
    Some(())
}

/// Reads the filters of all blocks of a channel.
fn filters(
    bits: &mut Bits<'_>,
    info: &Info,
    bands: &[Bands; 2],
) -> Option<[Filter; FILTERS * SHORTS]> {
    let [long, short] = bands;
    let (blocks, bands) = if info.is_short() { (SHORTS, short) } else { (1, long) };
    let mut all = [Filter::default(); FILTERS * SHORTS];
    let sizes = if info.is_short() { shape::SHORT_SIZES } else { shape::UNIFIED_SIZES };
    for own in all.as_chunks_mut::<FILTERS>().0.iter_mut().take(blocks) {
        Filter::read(own, bits, sizes, bands.count)?;
    }
    Some(all)
}
