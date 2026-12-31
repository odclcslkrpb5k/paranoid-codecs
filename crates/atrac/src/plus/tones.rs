//! Tones of `ATRAC3plus`: up to 48 sines a frame, each in a band. They swell and fade over two frames, or begin and end where a frame says.

use super::read::{flags, small};
use super::tables::{Codes, TONES};
use super::{BAND, BANDS};
use crate::bits::Bits;
use crate::wave::single;
use crate::{OutOfMemory, many};
use std::f64::consts::PI;

/// The most tones of a frame.
const MOST: usize = 48;
/// The most tones that a band has.
const MOST_OF_BAND: u8 = 15;
/// Bits of a frequency, all of them 1.
const FREQUENCY: u16 = 0x3FF;
/// Bits of a loudness, all of them 1.
const LOUDNESS: u8 = 0x3F;
/// The least loudness in codes.
const LEAST: u8 = 20;
/// What a loudness steps from where the first channel has no such tone, and what it is where none is told.
const UNTOLD: (u8, u8) = (34, 32);
/// Tones are the same if they are nearer than this.
const NEAR: u16 = 8;
/// Parts of a turn: frequencies are so many of these for each sample.
const TURN: u16 = 2048;
/// Places in a frame, of four samples each.
const PLACES: u8 = 32;

/// A tone.
#[derive(Clone, Copy, Debug)]
struct Tone {
    frequency: u16,
    loudness: u8,
    phase: u8,
}

/// Where tones begin and end, if they don't swell or fade.
#[derive(Clone, Copy, Debug, Default)]
struct Span {
    begins: Option<u8>,
    ends: Option<u8>,
}

/// The tones of a band.
#[derive(Clone, Copy, Debug)]
struct Group {
    /// As the frame tells it, for the end of the tones before and the beginning of these.
    told: Span,
    /// For all the two frames that these have.
    span: Span,
    from: usize,
    count: u8,
}

/// The tones of a frame, for two channels.
#[derive(Clone, Copy, Debug)]
pub(super) struct Tones {
    all: [Tone; MOST],
    groups: [[Group; BANDS]; 2],
    /// Whether the second channel's stand on their heads.
    is_turned: [bool; BANDS],
}

/// One of the codes of tones.
fn code(bits: &mut Bits<'_>, number: usize) -> Option<u8> {
    TONES.get(number).and_then(|own: &Codes| own.read(bits))
}

impl Group {
    const NEW: Self = Self {
        told: Span { begins: None, ends: None },
        span: Span { begins: None, ends: None },
        from: 0,
        count: 0,
    };

    /// Those of a frame's tones that are this band's.
    fn own<'a>(&self, all: &'a [Tone; MOST]) -> &'a [Tone] {
        all.get(self.from..).and_then(|own| own.get(..self.count.into())).unwrap_or_default()
    }

    fn own_mut<'a>(&self, all: &'a mut [Tone; MOST]) -> &'a mut [Tone] {
        let own = all.get_mut(self.from..);
        own.and_then(|own| own.get_mut(..self.count.into())).unwrap_or_default()
    }
}

/// Where tones begin or end, if it is said.
fn place(bits: &mut Bits<'_>) -> Option<u8> {
    bits.flag().then(|| small(bits, 5))
}

/// How many bits a number needs, 1 at the least.
fn size(of: u16) -> u8 {
    of.checked_ilog2().and_then(|own| u8::try_from(own).ok()).unwrap_or(0).wrapping_add(1)
}

impl Tones {
    /// None.
    pub(super) const NEW: Self = Self {
        all: [Tone { frequency: 0, loudness: 0, phase: 0 }; MOST],
        groups: [[Group::NEW; BANDS]; 2],
        is_turned: [false; BANDS],
    };

    pub(super) fn read(bits: &mut Bits<'_>, channels: usize) -> Option<Self> {
        let mut own = Self::NEW;
        if !bits.flag() {
            return Some(own);
        }
        // (Else all of a band have one loudness, and how that is told is not known.)
        if !bits.flag() {
            return None;
        }
        let bands = usize::from(code(bits, 0)?).wrapping_add(1);
        let (mut is_shared, mut is_swapped) = ([false; BANDS], [false; BANDS]);
        if channels > 1 {
            is_shared = flags(bits, bands);
            is_swapped = flags(bits, bands);
            own.is_turned = flags(bits, bands);
        }
        let Self { all, groups: [one, two], .. } = &mut own;
        let mut used = 0usize;
        let (first, second) = (one.get_mut(..bands)?, two.get_mut(..bands)?);
        channel(bits, all, (first, None), &is_shared, &mut used)?;
        if channels > 1 {
            channel(bits, all, (second, Some(first)), &is_shared, &mut used)?;
        }
        for (((one, two), is_shared), is_swapped) in
            first.iter_mut().zip(second).zip(is_shared).zip(is_swapped)
        {
            if is_shared {
                *two = *one;
            }
            if is_swapped {
                std::mem::swap(one, two);
            }
        }
        Some(own)
    }
}

impl Tones {
    /// Forgets the tones of a band that isn't there: they don't fade in the next frame either.
    pub(super) fn silence(&mut self, channel: usize, band: usize) {
        if let Some(own) = self.groups.get_mut(channel).and_then(|own| own.get_mut(band)) {
            own.count = 0;
        }
    }
}

/// Reads a channel's tones, the second one's by the first's; but for those bands that have the first's.
fn channel(
    bits: &mut Bits<'_>,
    all: &mut [Tone; MOST],
    (own, first): (&mut [Group], Option<&[Group]>),
    is_shared: &[bool; BANDS],
    used: &mut usize,
) -> Option<()> {
    let has = |band: usize| first.is_none() || !is_shared.get(band).copied().unwrap_or(false);
    let before = |band: usize| first.and_then(|own| own.get(band)).copied().unwrap_or(Group::NEW);
    let is_second = first.is_some();
    // Where they begin and end.
    let is_as_first = is_second && bits.flag();
    for (own, band) in own.iter_mut().zip(0usize..BANDS).filter(|own| has(own.1)) {
        own.told = if is_as_first {
            before(band).told
        } else {
            let begins = place(bits);
            Span { begins, ends: place(bits) }
        };
    }
    // How many there are.
    let way = bits.read(if is_second { 2 } else { 1 });
    for (own, band) in own.iter_mut().zip(0usize..BANDS).filter(|own| has(own.1)) {
        own.count = match way {
            0 => small(bits, 4),
            1 => code(bits, 1)?,
            2 => code(bits, 2)?.wrapping_add(before(band).count) & MOST_OF_BAND,
            _ => before(band).count,
        };
        own.from = *used;
        *used = used.wrapping_add(own.count.into());
        if *used > MOST {
            return None;
        }
    }
    // How high they are.
    let is_by_first = is_second && bits.flag();
    for (own, band) in own.iter().zip(0usize..BANDS).filter(|own| has(own.1) && own.0.count > 0) {
        if is_by_first {
            let than = before(band);
            let mut last = 0u16;
            for number in 0..usize::from(own.count) {
                // (From the first's of the same number, or its last one.)
                last = than.own(all).get(number).map_or(last, |own| own.frequency);
                let step = i16::from(code(bits, 5)?.cast_signed());
                let to = own.own_mut(all).get_mut(number)?;
                to.frequency = last.wrapping_add_signed(step) & FREQUENCY;
            }
        } else {
            frequencies(bits, own.own_mut(all));
        }
    }
    // How loud they are.
    let way = bits.read(if is_second { 2 } else { 1 });
    for (own, band) in own.iter().zip(0usize..BANDS).filter(|own| has(own.1)) {
        let than = before(band);
        for number in 0..usize::from(own.count) {
            let loudness = match way {
                0 => small(bits, 6),
                1 => code(bits, 3)?.wrapping_add(LEAST),
                _ => {
                    let like = like(*own.own(all).get(number)?, number, than.own(all));
                    if way == 2 {
                        like.unwrap_or(UNTOLD.0).wrapping_add(code(bits, 4)?) & LOUDNESS
                    } else {
                        like.unwrap_or(UNTOLD.1)
                    }
                }
            };
            own.own_mut(all).get_mut(number)?.loudness = loudness;
        }
    }
    // Where in their turn they are.
    for (own, _) in own.iter().zip(0usize..BANDS).filter(|own| has(own.1)) {
        for to in own.own_mut(all) {
            to.phase = small(bits, 5);
        }
    }
    Some(())
}

/// Frequencies in rising or in falling order, each in as many bits as it can need.
fn frequencies(bits: &mut Bits<'_>, to: &mut [Tone]) {
    let is_falling = to.len() > 1 && bits.flag();
    let mut last = None;
    if is_falling {
        for to in to.iter_mut().rev() {
            to.frequency = bits.read(last.map_or(10, size));
            last = Some(to.frequency);
        }
    } else {
        for to in to {
            to.frequency = match last.filter(|own| *own >= 512) {
                None => bits.read(10),
                Some(last) => {
                    let size = size(FREQUENCY.saturating_sub(last));
                    let base =
                        (FREQUENCY.wrapping_add(1)).wrapping_sub(1u16.wrapping_shl(size.into()));
                    bits.read(size).wrapping_add(base)
                }
            };
            last = Some(to.frequency);
        }
    }
}

/// How loud the first channel's tone is that is nearest, or else that of the same number.
fn like(own: Tone, number: usize, first: &[Tone]) -> Option<u8> {
    let far = |than: &&Tone| than.frequency.abs_diff(own.frequency);
    let nearest = first.iter().min_by_key(far).filter(|than| far(than) < NEAR);
    nearest.or_else(|| first.get(number)).map(|own| own.loudness)
}

/// What tones are made of.
#[derive(Clone, Debug)]
pub(super) struct Turns {
    sine: Vec<f32>,
    /// How tones swell in a frame; they fade the same way, backwards but for the first.
    swell: [f32; BAND],
    fade: [f32; BAND],
}

impl Turns {
    pub(super) fn new() -> Result<Self, OutOfMemory> {
        let mut sine = many(TURN.into(), &0f32)?;
        for (to, at) in sine.iter_mut().zip(0u16..TURN) {
            *to = single((f64::from(at) * 2.0 * PI / f64::from(TURN)).sin());
        }
        let hann = |at: u16| single(0.5 - 0.5 * (f64::from(at) * PI / 128.0).cos());
        let (mut swell, mut fade) = ([0.0; BAND], [0.0; BAND]);
        for ((swell, fade), at) in swell.iter_mut().zip(&mut fade).zip(0u16..TURN) {
            (*swell, *fade) = (hann(at), hann(at.wrapping_add(128)));
        }
        Ok(Self { sine, swell, fade })
    }

    /// The tones of a band in one of its two frames, the second one if it `is_later`, as they begin and end there.
    fn play(&self, tones: &Tones, group: &Group, is_later: bool) -> [f32; BAND] {
        let mut to = [0f32; BAND];
        for tone in group.own(&tones.all) {
            let loud = single(((f64::from(tone.loudness) - 3.0) / 4.0).exp2());
            let begins = u16::from(tone.phase).wrapping_mul(64);
            // (The middle of both frames is where the phase is told for.)
            let back = if is_later { 0 } else { tone.frequency.wrapping_mul(128) };
            let mut at = begins.wrapping_sub(back);
            for to in &mut to {
                let turn = self.sine.get(usize::from(at & TURN.wrapping_sub(1)));
                *to += turn.copied().unwrap_or(0.0) * loud;
                at = at.wrapping_add(tone.frequency);
            }
        }
        // (Places are from the first of the two frames on. Over four samples it gets loud, or silent.)
        let past = |place: u8| {
            let own = usize::from(place).wrapping_mul(4);
            if is_later { own.checked_sub(BAND) } else { Some(own) }.filter(|own| *own <= BAND)
        };
        let steps = || self.swell.iter().step_by(32);
        let Span { begins, ends } = group.span;
        if let Some(from) = begins.and_then(past).filter(|own| *own > 0) {
            to.iter_mut().take(from).for_each(|own| *own = 0.0);
            if begins != ends {
                for (to, by) in to.iter_mut().skip(from).zip(steps()) {
                    *to *= by;
                }
            }
        }
        if let Some(from) = ends.and_then(|own| past(own.wrapping_add(1))).filter(|own| *own > 0) {
            for (to, by) in to.iter_mut().take(from).rev().zip(steps()) {
                *to *= by;
            }
            to.iter_mut().skip(from).for_each(|own| *own = 0.0);
        }
        to
    }

    /// Adds the tones of a band and channel to its sound: those of the frame before end, and those of this one begin.
    pub(super) fn add(
        &self,
        before: &Tones,
        now: &mut Tones,
        (channel, band): (usize, usize),
        to: &mut [f32; BAND],
    ) {
        let old = before.groups.get(channel).and_then(|own| own.get(band));
        let old = old.copied().unwrap_or(Group::NEW);
        let Some(new) = now.groups.get_mut(channel).and_then(|own| own.get_mut(band)) else {
            return;
        };
        if old.count == 0 && new.count == 0 {
            return;
        }
        // (What a frame tells as a beginning is in its second one. So is an end that comes after what begins there.)
        let later = |own: u8| own.wrapping_add(PLACES);
        let is_new = |own: &u8| *own < new.told.ends.unwrap_or(PLACES);
        let begins = new.told.begins.filter(is_new).map(later).or(old.told.begins);
        let first = begins.unwrap_or(0);
        let ends = old.told.ends.filter(|own| *own >= first).or(new.told.ends.map(later));
        new.span = Span { begins, ends };
        let new = *new;
        let is_old = old.count > 0 && old.span.ends.is_none_or(|own| own >= PLACES);
        let is_new = new.count > 0 && new.span.begins.is_none_or(|own| own < PLACES);
        let is_both = is_old && is_new;
        if is_old {
            let is_faded = is_both || old.span.ends.is_none();
            let sign = sign(before, channel, band);
            for ((to, own), by) in to.iter_mut().zip(self.play(before, &old, true)).zip(&self.fade)
            {
                *to += own * sign * if is_faded { *by } else { 1.0 };
            }
        }
        if is_new {
            let is_swelled = is_both || new.span.begins.is_none();
            let sign = sign(now, channel, band);
            for ((to, own), by) in to.iter_mut().zip(self.play(now, &new, false)).zip(&self.swell) {
                *to += own * sign * if is_swelled { *by } else { 1.0 };
            }
        }
    }
}

/// Which way up a channel's tones stand.
fn sign(tones: &Tones, channel: usize, band: usize) -> f32 {
    let is_turned = channel > 0 && tones.is_turned.get(band).copied().unwrap_or(false);
    if is_turned { -1.0 } else { 1.0 }
}
