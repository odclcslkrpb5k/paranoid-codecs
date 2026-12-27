//! The high sounds of all channels: what is told of them, and what makes them.

use crate::bands::{Header, Tables};
use crate::banks::{BANDS, Banks, LOW_BANDS, Mouth};
use crate::bits::Bits;
use crate::config::{Config, Element, More, Sort};
use crate::split::Split;
use crate::told::{self, LevelBooks, Told};
use crate::transform::LONG;
use crate::upper::Upper;
use crate::{OutOfMemory, grow};

/// Samples of a frame at the most, of each channel.
pub(crate) const FULL: usize = 2 * LONG;

/// What is told of all channels of an element.
type Top = Option<(Header, Option<Tables>)>;

/// One channel.
#[derive(Clone, Debug)]
struct Side {
    upper: Upper,
    told: Told,
    /// The element that this frame tells its high sounds in.
    by: Option<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct High {
    banks: Banks,
    books: LevelBooks,
    tops: Vec<Top>,
    sides: Vec<Side>,
    /// What makes two sides of the only channel, if the stream is known to have them; and the second one's sound.
    /// What makes two sides of one, if there are any: one at the most.
    split: Vec<(Split, Mouth)>,
    can_split: bool,
    /// The rate that bands are told for: twice that of the low sounds.
    rate: u32,
    /// Samples of the sound for each 32 of the low sounds.
    pub(crate) each: usize,
}

impl High {
    pub(crate) fn new(config: &Config, count: usize) -> Result<Self, OutOfMemory> {
        let mut own = Self {
            banks: Banks::new()?,
            books: LevelBooks::new(),
            tops: Vec::new(),
            sides: Vec::new(),
            split: Vec::new(),
            can_split: count == 1 && config.sides != More::Not,
            rate: config.rate.saturating_mul(2),
            each: if config.full == config.rate { LOW_BANDS } else { BANDS },
        };
        grow(&mut own.tops, count, None)?;
        own.sides.try_reserve_exact(count).map_err(|_unavailable| OutOfMemory)?;
        for _ in 0..count {
            own.sides.push(Side { upper: Upper::new()?, told: Told::NEW, by: None });
        }
        if config.sides == More::Has {
            own.halve()?;
        }
        Ok(own)
    }

    /// From now on the channel has two sides.
    fn halve(&mut self) -> Result<(), OutOfMemory> {
        if self.can_split && self.split.is_empty() {
            self.split.try_reserve_exact(1).map_err(|_unavailable| OutOfMemory)?;
            self.split.push((Split::new()?, Mouth::NEW));
        }
        Ok(())
    }

    pub(crate) fn is_split(&self) -> bool {
        !self.split.is_empty()
    }

    /// Forgets all sound, but not what headers have said: they need not come again soon.
    pub(crate) fn reset(&mut self) {
        for own in &mut self.sides {
            own.upper.reset();
            own.told.forget();
        }
        if let Some((split, mouth)) = self.split.first_mut() {
            split.reset();
            *mouth = Mouth::NEW;
        }
    }

    /// Another frame begins.
    pub(crate) fn begin(&mut self) {
        self.sides.iter_mut().for_each(|own| own.by = None);
    }

    /// Reads what is told of an element, which is the one of this number; returns whether that is what it was.
    pub(crate) fn read(
        &mut self,
        bits: &mut Bits<'_>,
        (number, element): (usize, Element),
        samples: usize,
    ) -> Option<()> {
        let top = self.tops.get_mut(number)?;
        let [first, second] = element.slots;
        let second = if element.sort == Sort::Pair { second } else { first };
        let is_changed = bits.flag();
        if is_changed {
            let header = Header::read(bits);
            if top.as_ref().is_none_or(|own| own.0 != header) {
                let is_new = top.as_ref().is_none_or(|own| own.0.scale != header.scale);
                *top = Some((header, Tables::new(&header, self.rate)));
                if is_new {
                    for own in [first, second] {
                        self.sides.get_mut(own)?.upper.start();
                    }
                }
            }
        }
        // (Nothing is known yet: another frame will tell.)
        let Some((header, tables)) = top else { return Some(()) };
        let known = (&*header, tables.as_ref()?);
        let times = samples.wrapping_shr(6);
        let is_told = if first == second {
            let own = self.sides.get_mut(first)?;
            told::read(bits, &self.books, known, times, &mut own.told, None)
        } else {
            let (low, high) = self.sides.split_at_mut_checked(first.max(second))?;
            let (one, two) = (low.get_mut(first.min(second))?, high.first_mut()?);
            let (one, two) = if first < second { (one, two) } else { (two, one) };
            told::read(bits, &self.books, known, times, &mut one.told, Some(&mut two.told))
        };
        if bits.is_over() || is_told.is_none() {
            for own in [first, second] {
                self.sides.get_mut(own)?.told.forget();
            }
            return None;
        }
        if is_told == Some(true) {
            for own in [first, second] {
                self.sides.get_mut(own)?.by = Some(number);
            }
        }
        if element.sort == Sort::One && bits.flag() {
            return self.more(bits, samples.wrapping_shr(5));
        }
        Some(())
    }

    /// Reads what follows what is told of high sounds: two sides, or something that is of no matter.
    fn more(&mut self, bits: &mut Bits<'_>, slots: usize) -> Option<()> {
        let mut count = bits.count(4);
        if count == 15 {
            count = count.saturating_add(bits.count(8));
        }
        let mut bits = bits.part(count.saturating_mul(8));
        if bits.left() >= 8 && bits.read(2) == 2 && self.can_split {
            self.halve().ok()?;
            if let Some((split, _)) = self.split.first_mut() {
                split.read(&mut bits, slots);
            }
        }
        (!bits.is_over()).then_some(())
    }

    /// Makes the sound of the second side, after that of the first.
    pub(crate) fn play_other(&mut self, to: &mut [f32]) {
        let Some((split, mouth)) = self.split.first_mut() else { return };
        for (to, row) in to.chunks_exact_mut(self.each.max(1)).zip(&split.both[1]) {
            mouth.speak(&self.banks, row, to);
        }
    }

    /// Makes all of a channel's sound from the low part of it.
    pub(crate) fn play(&mut self, slot: usize, sound: &[f32], to: &mut [f32]) {
        let Some(own) = self.sides.get_mut(slot) else { return };
        let top = own.by.and_then(|by| self.tops.get(by)?.as_ref());
        let known = top.and_then(|(header, tables)| Some((header, tables.as_ref()?, &own.told)));
        let end = known.map_or(LOW_BANDS, |(_, tables, _)| tables.fine.last());
        if known.is_none() {
            own.told.pass();
            own.upper.hear(&self.banks, sound, None);
        } else {
            own.upper.hear(&self.banks, sound, known);
        }
        if let Some((split, _)) = self.split.first_mut() {
            split.hush(end);
            split.make(own.upper.heard(), sound.len() / LOW_BANDS);
            own.upper.speak_of(&self.banks, &split.both[0], to, self.each);
        } else {
            own.upper.speak(&self.banks, to, self.each);
        }
    }
}
