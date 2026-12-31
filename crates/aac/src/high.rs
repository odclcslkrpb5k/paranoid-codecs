//! The high sounds of all channels: what is told of them, and what makes them.

use crate::apart::Maker;
use crate::bands::{Header, Pitch, Tables};
use crate::banks::{BANDS, Banks, LOW_BANDS, Mouth};
use crate::bits::Bits;
use crate::config::{Config, ELEMENTS, Element, More, Sort};
use crate::setup::{Part, Setup};
use crate::sides::{Sides, Way};
use crate::split::Split;
use crate::told::{self, Form, LevelBooks, Stretches, Told};
use crate::transform::LONG;
use crate::upper::{Source, Upper};
use crate::voice::Voice;
use crate::{OutOfMemory, grow};

/// Samples of a frame at the most, of each channel.
pub(crate) const FULL: usize = 4 * LONG;

/// What is told of all channels of an element.
type Top = Option<(Header, Option<Tables>)>;

/// What a stream of USAC says of an element's high sounds, for all its frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Usual {
    pub(crate) header: Header,
    pub(crate) has_shapes: bool,
    /// Frames may tell only in which way high sounds follow from low ones.
    pub(crate) has_ways: bool,
    /// Frames tell whether they are copies of low ones, or low ones stretched.
    pub(crate) can_stretch: bool,
    /// Two sides are made of one.
    pub(crate) sides: Option<Sides>,
}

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
    /// The same of USAC, for the two channels each that have these numbers.
    makers: Vec<([usize; 2], Maker)>,
    /// Values of a band in a frame.
    slots: usize,
    /// The rate that bands are told for.
    pub(crate) pitch: Pitch,
    /// Samples of the sound for each value of a band.
    pub(crate) each: usize,
}

impl High {
    pub(crate) fn new(config: &Config, count: usize) -> Result<Self, OutOfMemory> {
        // (What the setup says is the rate of all, where it is known from the beginning; else it is twice that of the low sounds.)
        let is_unified = config.high == More::Has && config.is_unified;
        let pitch = Pitch {
            rate: if is_unified { config.full } else { config.rate.saturating_mul(2) },
            is_unified,
            is_deep: config.low < LOW_BANDS / 2 + 1,
        };
        let mut own = Self {
            banks: Banks::new(config.low)?,
            books: LevelBooks::new(),
            tops: Vec::new(),
            sides: Vec::new(),
            split: Vec::new(),
            can_split: count == 1 && config.sides != More::Not,
            makers: Vec::new(),
            slots: config.samples.checked_div(config.low).unwrap_or(0),
            pitch,
            each: if config.full == config.rate { LOW_BANDS } else { BANDS },
        };
        grow(&mut own.tops, count, None)?;
        own.sides.try_reserve_exact(count).map_err(|_unavailable| OutOfMemory)?;
        for _ in 0..count {
            own.sides.push(Side {
                upper: Upper::new(config.low, config.can_stretch)?,
                told: Told::NEW,
                by: None,
            });
        }
        if config.sides == More::Has {
            own.halve()?;
        }
        Ok(own)
    }

    /// Makes ready for pairs of channels that are made of one, as a setup says.
    pub(crate) fn split_all(&mut self, setup: &Setup, config: &Config) -> Result<(), OutOfMemory> {
        let sounds = setup.parts().filter_map(|part| match part {
            Part::Sound { high, .. } => Some(high),
            Part::Other { .. } => None,
        });
        for (number, usual) in (0..ELEMENTS).zip(sounds) {
            let Some(sides) = usual.and_then(|own| own.sides) else { continue };
            let Some(element) = config.layout.and_then(|own| own.at(number)) else { continue };
            self.makers.try_reserve_exact(1).map_err(|_unavailable| OutOfMemory)?;
            self.makers.push((element.slots, Maker::new(&sides, self.slots)?));
        }
        Ok(())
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
        self.makers.iter_mut().for_each(|own| own.1.reset());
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
        let header = if bits.flag() { Some(Header::read(bits)) } else { None };
        self.levels(bits, (number, element), header, samples, Form::default())?;
        if element.sort == Sort::One && self.is_known(number) && bits.flag() {
            return self.more(bits, samples.wrapping_shr(5));
        }
        Some(())
    }

    /// The same of USAC.
    pub(crate) fn read_unified(
        &mut self,
        bits: &mut Bits<'_>,
        (number, element): (usize, Element),
        usual: &Usual,
        is_alone: bool,
    ) -> Option<()> {
        let last = self.tops.get(number)?.as_ref().map(|own| &own.0);
        let header = Header::next(bits, &usual.header, last, (is_alone, usual.has_ways))?;
        let form = Form {
            is_unified: true,
            is_alone,
            has_shapes: usual.has_shapes,
            stretches: if usual.can_stretch { Stretches::Told } else { Stretches::Never },
        };
        // (Of two sides that are made of one, only that has high sounds.)
        let [first, _] = element.slots;
        let is_one = usual.sides.is_some_and(|own| !matches!(own.way, Way::Before(_)));
        let own = if is_one {
            Element { sort: Sort::One, slots: [first; 2], ..element }
        } else {
            element
        };
        self.levels(bits, (number, own), Some(header), LONG, form)?;
        // (Its bands have to be known, for what comes after to be found.)
        if !self.is_known(number) || bits.is_over() {
            return None;
        }
        let maker = self.makers.iter_mut().find(|own| own.0 == element.slots);
        maker.map_or(Some(()), |own| own.1.read(bits, self.slots, is_alone))
    }

    fn is_known(&self, number: usize) -> bool {
        matches!(self.tops.get(number), Some(Some((_, Some(_)))))
    }

    /// Reads the levels of an element, by a new header or the one there is.
    fn levels(
        &mut self,
        bits: &mut Bits<'_>,
        (number, element): (usize, Element),
        header: Option<Header>,
        samples: usize,
        form: Form,
    ) -> Option<()> {
        let top = self.tops.get_mut(number)?;
        let [first, second] = element.slots;
        let second = if element.sort == Sort::Pair { second } else { first };
        if let Some(header) = header
            && top.as_ref().is_none_or(|own| own.0 != header)
        {
            let is_new = top.as_ref().is_none_or(|own| own.0.scale != header.scale);
            *top = Some((header, Tables::new(&header, self.pitch)));
            if is_new {
                for own in [first, second] {
                    self.sides.get_mut(own)?.upper.start();
                }
            }
        }
        // (Nothing is known yet: another frame will tell.)
        let Some((header, tables)) = top else { return Some(()) };
        let known = (&*header, tables.as_ref()?, form);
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

    /// Hears the low parts of all channels, and makes the rest of them.
    pub(crate) fn hear(&mut self, voices: &[Voice], samples: usize) {
        for (slot, own) in (0..voices.len()).zip(voices) {
            let mut sound = own.sound;
            let maker = self.makers.iter_mut().find(|own| own.0.contains(&slot));
            let mut is_before = false;
            if let Some(([first, second], maker)) = maker {
                is_before = maker.is_before();
                if slot == *second && !maker.has_two() {
                    continue;
                }
                let two = (voices.get(*first), voices.get(*second));
                if let (true, (Some(one), Some(other))) = (maker.sides.is_apart, two) {
                    let sign = if slot == *first { 1.0 } else { -1.0 };
                    let both = one.sound.iter().zip(&other.sound);
                    for (to, (one, other)) in sound.iter_mut().zip(both) {
                        *to = (one + sign * other) * std::f32::consts::FRAC_1_SQRT_2;
                    }
                }
                let [left, right] = &mut maker.rows;
                let rows = if slot == *first { left } else { right };
                if let (true, Some(side)) = (is_before, self.sides.get_mut(slot)) {
                    side.upper.listen(&self.banks, sound.get(..samples).unwrap_or_default(), rows);
                }
            }
            if !is_before {
                self.make(slot, Source::Sound(sound.get(..samples).unwrap_or_default()));
            }
        }
        // (Those that are made of others.)
        let mut makers = std::mem::take(&mut self.makers);
        for (slots, maker) in &mut makers {
            let [first, second] = *slots;
            if maker.is_before() {
                let rows = std::mem::take(&mut maker.rows);
                maker.make(&rows[0], Some(&rows[1]), self.slots, self.banks.low);
                maker.rows = rows;
                for (slot, own) in slots.iter().zip(&maker.both) {
                    self.make(*slot, Source::Rows(own.get(..self.slots).unwrap_or_default()));
                }
            } else if let Some(own) = self.sides.get(first) {
                let known = own.by.and_then(|by| self.tops.get(by)?.as_ref()?.1.as_ref());
                let end = known.map_or(LOW_BANDS, |own| own.fine.last());
                let more = self.sides.get(second).filter(|_| maker.has_two());
                let more = more.map(|own| own.upper.heard());
                maker.make(own.upper.heard(), more, self.slots, end);
            }
        }
        self.makers = makers;
    }

    /// Makes all bands of a channel from the low ones.
    fn make(&mut self, slot: usize, sound: Source<'_>) {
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
            split.make(own.upper.heard(), self.slots);
        }
    }

    /// Makes the sound of a channel of all its bands.
    pub(crate) fn speak(&mut self, slot: usize, to: &mut [f32]) {
        let Some(own) = self.sides.get_mut(slot) else { return };
        let maker = self.makers.iter().find(|own| own.0.contains(&slot));
        if let Some((split, _)) = self.split.first() {
            own.upper.speak_of(&self.banks, &split.both[0], to, self.each);
        } else if let Some((slots, maker)) = maker.filter(|own| !own.1.is_before()) {
            let rows = if slot == slots[0] { &maker.both[0] } else { &maker.both[1] };
            own.upper.speak_of(&self.banks, rows, to, self.each);
        } else {
            own.upper.speak(&self.banks, to, self.each);
        }
    }
}
