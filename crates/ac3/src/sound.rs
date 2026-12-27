//! The blocks of a frame, from bits to waves (ETSI TS 102 366, 4.3.3, 6 and E.1.2.4).

use crate::allocation::{self, Change, Model, Own};
use crate::bits::Bits;
use crate::header::{BLOCKS, Header};
use crate::numbers::{self, Groups};
use crate::plan::{Offsets, Plan};
use crate::transform::BLOCK;

/// Full channels of a frame at the most.
pub(crate) const FULL: usize = 5;
/// The channel for low sounds, and the one that others share.
pub(crate) const LOW: usize = 5;
pub(crate) const SHARED: usize = 6;
/// How many channels have exponents of their own.
pub(crate) const SETS: usize = 7;
/// Bins of the channel for low sounds.
const LOW_BINS: usize = 7;
/// Coupling's bands of 12 bins, and the finer ones of the enhanced kind (Tables 6.24 and E.2.7).
const FINE: usize = 22;
/// Bands of 12 bins in which waves can be continued, with those that are only copied (Table E.2.11).
const EXTENDED: usize = 17;
/// Which bands go with the one before them where a frame does not say it (Tables E.1.12, E.1.13 and E.1.10).
const COUPLED_JOINED: u32 = 0b11_1110_1101_0000_0000;
const FINE_JOINED: u32 = 0b11_1011_1010_1010_0000_0000;
const EXTENDED_JOINED: u32 = 0b1_0101_0101_0000_0000;
/// The first bin of each band in which two channels can be stored as their sum and their difference (Table 6.25).
const TURNED: [usize; 4] = [13, 25, 37, 61];
/// The bin after the last that any channel has.
const END: usize = 253;
/// The quietest exponent: 2 ^ -24.
const QUIETEST: u8 = 24;
/// The codes that a frame of Enhanced AC-3 has for how much sounds hide, unless it says others (E.1.2.4).
const MODEL: [usize; 5] = [2, 1, 1, 2, 7];
/// And for its fast gain.
const FAST_GAIN: u8 = 4;
/// How loud noise is in the place of numbers that are not stored (6.3.4).
const NOISE: f32 = 0.707;
/// How much even noise from -1 to 1 has to be louder for its root mean square to be 1: the root of 3.
const EVEN: f32 = 1.732_050_8;
/// How loud each code of enhanced coupling is: of four in each 6 dB these, the first of all being 1 (Table E.2.10).
const AMPLITUDES: [f32; 4] = [27.0 / 32.0, 23.0 / 32.0, 19.0 / 32.0, 16.0 / 32.0];

/// One channel's exponents, and what is stored of their waves.
#[derive(Clone, Debug)]
struct Set {
    exponents: [u8; BLOCK],
    /// The kind of each number.
    kinds: [u8; BLOCK],
    from: usize,
    to: usize,
    /// How its exponents are stored in this block, 0 if they are those of the one before.
    strategy: u8,
    /// It has exponents.
    is_ready: bool,
    fine: u8,
    fast_gain: u8,
    changes: [Change; 8],
    changed: usize,
    is_hybrid: bool,
}

impl Set {
    fn new() -> Self {
        Self {
            exponents: [0; BLOCK],
            kinds: [0; BLOCK],
            from: 0,
            to: 0,
            strategy: 0,
            is_ready: false,
            fine: 0,
            fast_gain: FAST_GAIN,
            changes: [Change::default(); 8],
            changed: 0,
            is_hybrid: false,
        }
    }

    /// Reads exponents, each of which says how much it differs from the one before (6.1.3).
    fn read(&mut self, bits: &mut Bits<'_>, first: u8, is_shared: bool) -> Option<()> {
        // (For one bin, for two, or for four.)
        let span = 1usize.wrapping_shl(u32::from(self.strategy).wrapping_sub(1));
        let count = self.to.saturating_sub(self.from);
        // (Of the shared channel the first is only what the next differs from.)
        let count = if is_shared {
            count
        } else {
            if let Some(to) = self.exponents.first_mut() {
                *to = first;
            }
            count.saturating_sub(1)
        };
        let groups = count.div_ceil(span.saturating_mul(3).max(1));
        let from = if is_shared { self.from } else { 1 };
        let mut all = self.exponents.get_mut(from..).unwrap_or_default().iter_mut();
        let mut own = i16::from_ne_bytes([first, 0]);
        if cfg!(target_endian = "big") {
            own = i16::from(first);
        }
        for _ in 0..groups {
            let code = bits.small(7);
            if code > 124 {
                return None;
            }
            for step in [code / 25, code / 5 % 5, code % 5] {
                own = own.wrapping_add(i16::from(step)).wrapping_sub(2);
                let exponent = u8::try_from(own).ok().filter(|own| *own <= QUIETEST)?;
                for to in all.by_ref().take(span) {
                    *to = exponent;
                }
            }
        }
        self.is_ready = true;
        Some(())
    }
}

/// Channels that share the waves of another above some bin.
#[derive(Clone, Debug)]
#[expect(clippy::struct_excessive_bools, reason = "what is stored of it, each on its own")]
struct Coupling {
    is_on: bool,
    is_fine: bool,
    channels: [bool; FULL],
    from: usize,
    to: usize,
    /// Whether each band goes with the one before.
    joined: [bool; FINE],
    fine_joined: [bool; FINE],
    /// How loud each channel's part is, for each band that is left.
    levels: [[f32; FINE]; FULL],
    has_levels: [bool; FULL],
    /// Of the right channel some bands are upside down.
    has_turns: bool,
    turns: [bool; FINE],
    leaks: (i32, i32),
    has_leaks: bool,
}

/// Waves that are those of lower ones again, with noise.
#[derive(Clone, Debug)]
struct Extension {
    is_on: bool,
    channels: [bool; FULL],
    /// The first band that is copied, the first that is made, and the end.
    copied: usize,
    from: usize,
    to: usize,
    joined: [bool; EXTENDED],
    levels: [[f32; EXTENDED]; FULL],
    has_levels: [bool; FULL],
    /// How much of it is not noise, of 32.
    pure: [u8; FULL],
}

/// Which bands go with the one before, from a mask.
fn joined<const N: usize>(mask: u32) -> [bool; N] {
    std::array::from_fn(|at| mask.wrapping_shr(u32::try_from(at).unwrap_or(0)) & 1 == 1)
}

/// The first bin of a band of coupling.
fn coupled_bin(band: usize, is_fine: bool) -> usize {
    match (is_fine, band) {
        (false, _) => band.saturating_mul(12).saturating_add(37),
        (true, 0..4) => band.saturating_mul(6).saturating_add(13),
        (true, _) => band.saturating_mul(12).saturating_sub(11),
    }
}

/// The first bin of a band that is made of lower ones.
fn extended_bin(band: usize) -> usize {
    band.saturating_mul(12).saturating_add(25)
}

/// 2 to the power of `-of`.
fn power(of: u8) -> f32 {
    f32::from_bits(127u32.saturating_sub(of.into()).wrapping_shl(23))
}

/// How many bands are left when some go with the one before.
fn groups(joined: &[bool], from: usize, to: usize) -> usize {
    let after = joined.get(from.saturating_add(1)..to).unwrap_or_default();
    after.iter().filter(|own| !**own).map(|_| 1usize).sum::<usize>().saturating_add(1)
}

/// A level of a coarse and a fine part, all of a channel being less loud by `master` times 18 dB (6.4.3 and E.2.6.3).
fn level(bits: &mut Bits<'_>, master: u8, long: u8) -> f32 {
    let coarse = bits.small(4);
    let fine = f32::from(bits.read(long));
    let steps = f32::from(1u8.wrapping_shl(long.into()));
    let own = if coarse == 15 { fine / steps } else { (fine + steps) / (2.0 * steps) };
    own * power(coarse.saturating_add(master.saturating_mul(3)))
}

/// Reads the blocks of a frame one after the other.
#[derive(Debug)]
pub(crate) struct Reading<'a> {
    header: &'a Header,
    bits: Bits<'a>,
    plan: Option<Plan>,
    /// How many blocks were read.
    number: usize,
    sets: [Set; SETS],
    /// The numbers of six blocks of each set, for those that have them all at once.
    hybrid: &'a mut [[f32; BLOCK]],
    coupling: Coupling,
    extension: Extension,
    turned: [bool; 4],
    model: Model,
    coarse: u8,
    noise: u32,
    is_noisy: [bool; SETS],
    shared: [f32; BLOCK],
    /// How much louder each programme is to be, so that all of it is heard where it is not quiet.
    pub(crate) gains: [f32; 2],
    /// Waves of each channel, those for low sounds in the last place.
    pub(crate) waves: [[f32; BLOCK]; 6],
    /// Those are of two short blocks.
    pub(crate) is_short: [bool; SETS],
}

impl<'a> Reading<'a> {
    /// `bits` are where the sound begins; `noise` is anything, and the same for the same frame. `None` if nothing can be read.
    pub(crate) fn new(
        header: &'a Header,
        mut bits: Bits<'a>,
        hybrid: &'a mut [[f32; BLOCK]],
        noise: u32,
    ) -> Option<Self> {
        let plan = if header.is_enhanced { Some(Plan::read(header, &mut bits)?) } else { None };
        let mut own = Self {
            header,
            bits,
            plan,
            number: 0,
            sets: std::array::from_fn(|_| Set::new()),
            hybrid,
            coupling: Coupling {
                is_on: false,
                is_fine: false,
                channels: [false; FULL],
                from: 0,
                to: 0,
                joined: joined(COUPLED_JOINED),
                fine_joined: joined(FINE_JOINED),
                levels: [[0.0; FINE]; FULL],
                has_levels: [false; FULL],
                has_turns: false,
                turns: [false; FINE],
                leaks: (0, 0),
                has_leaks: false,
            },
            extension: Extension {
                is_on: false,
                channels: [false; FULL],
                copied: 0,
                from: 0,
                to: 0,
                joined: joined(EXTENDED_JOINED),
                levels: [[0.0; EXTENDED]; FULL],
                has_levels: [false; FULL],
                pure: [0; FULL],
            },
            turned: [false; 4],
            model: Model::new(MODEL),
            coarse: 0,
            noise,
            is_noisy: [false; SETS],
            shared: [0.0; BLOCK],
            gains: [1.0; 2],
            waves: [[0.0; BLOCK]; 6],
            is_short: [false; SETS],
        };
        if let Some(plan) = own.plan {
            for (set, is_hybrid) in own.sets.iter_mut().zip(plan.is_hybrid) {
                set.is_hybrid = is_hybrid;
            }
            if let Offsets::Once(coarse, fine) = plan.offsets {
                own.coarse = coarse;
                own.sets.iter_mut().for_each(|own| own.fine = fine);
            }
        }
        Some(own)
    }

    /// Reads the next block. `None` if it is not what it was: nothing after it can be read then.
    pub(crate) fn block(&mut self) -> Option<()> {
        self.waves.iter_mut().for_each(|own| own.fill(0.0));
        self.switches();
        self.loudness();
        if self.header.is_enhanced {
            self.extension_of()?;
            self.extension_levels();
        }
        self.coupling_of()?;
        self.coupling_levels();
        if self.header.mode == 2 {
            self.turns();
        }
        self.exponents()?;
        self.offsets()?;
        self.changes()?;
        if self.is_told(|own| own.skips) && self.bits.flag() {
            let bytes = self.bits.count(9);
            self.bits.skip(bytes.saturating_mul(8));
        }
        self.allocate();
        self.numbers();
        if self.bits.is_over() {
            return None;
        }
        self.uncouple();
        self.unturn();
        self.extend();
        self.number = self.number.saturating_add(1);
        Some(())
    }

    /// Whether this block has something: in AC-3 all have everything.
    fn is_told(&self, of: impl Fn(&crate::plan::Told) -> bool) -> bool {
        self.plan.as_ref().is_none_or(|own| of(&own.told))
    }

    fn is_first(&self) -> bool {
        self.number == 0
    }

    /// The sets that there are: the shared one, the full channels, and the one for low sounds.
    fn used(&self) -> impl Iterator<Item = usize> + use<> {
        let shared = [SHARED].into_iter().take(usize::from(self.coupling.is_on));
        let low = [LOW].into_iter().take(usize::from(self.header.has_low));
        shared.chain(0..self.header.full()).chain(low)
    }

    fn switches(&mut self) {
        let full = self.header.full();
        self.is_short = [false; SETS];
        if self.is_told(|own| own.switches) {
            for to in self.is_short.iter_mut().take(full) {
                *to = self.bits.flag();
            }
        }
        let is_told = self.is_told(|own| own.noise);
        for to in self.is_noisy.iter_mut().take(full) {
            *to = !is_told || self.bits.flag();
        }
    }

    /// How much louder a block is to be (6.7.2.2).
    fn loudness(&mut self) {
        let programmes = if self.header.mode == 0 { 2 } else { 1 };
        for to in self.gains.iter_mut().take(programmes) {
            if self.bits.flag() {
                let code = self.bits.small(8);
                // (Three bits with a sign, of 6 dB each, and five of what is between 1/2 and 1.)
                let coarse = code.wrapping_shr(5) ^ 4;
                let fine = f32::from(code & 31) + 32.0;
                *to = fine / 64.0 * power(7u8.wrapping_sub(coarse)) * 16.0;
            }
        }
        if programmes == 1 {
            self.gains = [self.gains.first().copied().unwrap_or(1.0); 2];
        }
    }

    fn extension_of(&mut self) -> Option<()> {
        if !self.is_first() && !self.bits.flag() {
            return Some(());
        }
        let own = &mut self.extension;
        own.is_on = self.bits.flag();
        own.channels = [false; FULL];
        if !own.is_on {
            own.has_levels = [false; FULL];
            return Some(());
        }
        for to in own.channels.iter_mut().take(self.header.full()) {
            *to = self.header.mode == 1 || self.bits.flag();
        }
        own.copied = self.bits.count(2);
        let from = self.bits.count(3);
        let to = self.bits.count(3);
        own.from =
            if from < 6 { from.wrapping_add(2) } else { from.wrapping_mul(2).wrapping_sub(3) };
        own.to = if to < 3 { to.wrapping_add(5) } else { to.wrapping_mul(2).wrapping_add(3) };
        if own.from >= own.to || own.copied >= own.from {
            return None;
        }
        if self.bits.flag() {
            let after = own.from.wrapping_add(1)..own.to;
            for to in own.joined.get_mut(after).unwrap_or_default() {
                *to = self.bits.flag();
            }
        }
        Some(())
    }

    fn extension_levels(&mut self) {
        let own = &mut self.extension;
        if !own.is_on {
            return;
        }
        let bands = groups(&own.joined, own.from, own.to);
        let of = own.channels.iter().zip(&mut own.has_levels).zip(&mut own.levels);
        for (((is_in, has), levels), pure) in of.zip(&mut own.pure).take(self.header.full()) {
            if !is_in {
                *has = false;
                continue;
            }
            if !*has || self.bits.flag() {
                *has = true;
                *pure = self.bits.small(5);
                let master = self.bits.small(2);
                for to in levels.iter_mut().take(bands) {
                    *to = level(&mut self.bits, master, 2);
                }
            }
        }
    }

    fn coupling_of(&mut self) -> Option<()> {
        let (says, is_on) = if let Some(plan) = &self.plan {
            let of = |own: &[bool; BLOCKS]| own.get(self.number).copied().unwrap_or(false);
            (of(&plan.says_coupling), of(&plan.is_coupled))
        } else {
            let says = self.bits.flag();
            (says, says && self.bits.flag())
        };
        if !says {
            return Some(());
        }
        let own = &mut self.coupling;
        own.is_on = is_on;
        own.channels = [false; FULL];
        own.has_turns = false;
        if !is_on {
            (own.has_levels, own.has_leaks) = ([false; FULL], false);
            if let Some(shared) = self.sets.get_mut(SHARED) {
                (shared.is_ready, shared.changed) = (false, 0);
            }
            return Some(());
        }
        let mode = self.header.mode;
        if mode < 2 {
            return None;
        }
        let is_enhanced = self.header.is_enhanced;
        own.is_fine = is_enhanced && self.bits.flag();
        for to in own.channels.iter_mut().take(self.header.full()) {
            *to = (is_enhanced && mode == 2) || self.bits.flag();
        }
        if !own.is_fine && mode == 2 {
            own.has_turns = self.bits.flag();
        }
        let from = self.bits.count(4);
        // (Where waves are made of lower ones the shared ones end.)
        let extended = self.extension.is_on.then_some(self.extension.from);
        let to = if let Some(extended) = extended { extended } else { self.bits.count(4) };
        (own.from, own.to) = if own.is_fine {
            let from = match from {
                0..3 => from.wrapping_mul(2),
                3..13 => from.wrapping_add(2),
                _ => from.wrapping_mul(2).wrapping_sub(10),
            };
            (from, if extended.is_some() { to.wrapping_add(3) } else { to.wrapping_add(7) })
        } else {
            (from, if extended.is_some() { to.wrapping_sub(1) } else { to.wrapping_add(3) })
        };
        if own.from >= own.to {
            return None;
        }
        if !is_enhanced || self.bits.flag() {
            // (The first eight fine bands are never joined.)
            let first = own.from.wrapping_add(1).max(if own.is_fine { 9 } else { 0 });
            let all = if own.is_fine { &mut own.fine_joined } else { &mut own.joined };
            for to in all.get_mut(first..own.to).unwrap_or_default() {
                *to = self.bits.flag();
            }
        }
        if let Some(shared) = self.sets.get_mut(SHARED) {
            shared.from = coupled_bin(own.from, own.is_fine);
            shared.to = coupled_bin(own.to, own.is_fine);
        }
        Some(())
    }

    fn coupling_levels(&mut self) {
        let own = &mut self.coupling;
        if !own.is_on {
            return;
        }
        let all = if own.is_fine { &own.fine_joined } else { &own.joined };
        let bands = groups(all, own.from, own.to);
        if own.is_fine {
            self.bits.skip(1);
        }
        let mut is_new = false;
        // (In AC-3 all blocks say whether there are new ones.)
        let is_silent = self.header.is_enhanced;
        let mut is_after = false;
        let of = own.channels.iter().zip(&mut own.has_levels).zip(&mut own.levels);
        for ((is_in, has), levels) in of.take(self.header.full()) {
            if !is_in {
                *has = false;
                continue;
            }
            let is_first = is_silent && !*has;
            let is_told = is_first || self.bits.flag();
            let has_more = own.is_fine && is_after && (is_first || self.bits.flag());
            if is_told && own.is_fine {
                for to in levels.iter_mut().take(bands) {
                    *to = match self.bits.small(5) {
                        0 => 1.0,
                        31 => 0.0,
                        code => {
                            let code = code.wrapping_sub(1);
                            let fine = AMPLITUDES.get(usize::from(code & 3)).copied();
                            fine.unwrap_or(0.0) * power(code.wrapping_shr(2))
                        }
                    };
                }
            } else if is_told {
                is_new = true;
                let master = self.bits.small(2);
                for to in levels.iter_mut().take(bands) {
                    // (All of them are made 8 times as loud.)
                    *to = 8.0 * level(&mut self.bits, master, 4);
                }
            }
            if has_more {
                self.bits.skip(bands.saturating_sub(1).saturating_mul(9));
            }
            if own.is_fine && is_after {
                self.bits.skip(1);
            }
            *has |= is_told;
            is_after = true;
        }
        if own.has_turns && is_new {
            for to in own.turns.iter_mut().take(bands) {
                *to = self.bits.flag();
            }
        }
    }

    /// The bin from which on both channels have waves of others.
    fn turned_end(&self) -> usize {
        if self.coupling.is_on {
            coupled_bin(self.coupling.from, self.coupling.is_fine)
        } else if self.extension.is_on {
            extended_bin(self.extension.from)
        } else {
            END
        }
    }

    fn turns(&mut self) {
        if (self.is_first() && self.header.is_enhanced) || self.bits.flag() {
            let end = self.turned_end();
            for (to, _) in self.turned.iter_mut().zip(TURNED).filter(|own| own.1 < end) {
                *to = self.bits.flag();
            }
        }
    }

    fn exponents(&mut self) -> Option<()> {
        for at in self.used() {
            let own = if let Some(plan) = &self.plan {
                plan.strategies.get(at).and_then(|own| own.get(self.number)).copied().unwrap_or(0)
            } else {
                self.bits.small(if at == LOW { 1 } else { 2 })
            };
            let set = self.sets.get_mut(at)?;
            set.strategy = own;
            if own == 0 && !set.is_ready {
                return None;
            }
        }
        let shared = coupled_bin(self.coupling.from, self.coupling.is_fine);
        for (at, set) in self.sets.iter_mut().enumerate().take(self.header.full()) {
            if set.strategy == 0 {
                continue;
            }
            let is_in = |own: &[bool; FULL]| own.get(at).copied().unwrap_or(false);
            set.to = if is_in(&self.coupling.channels) {
                shared
            } else if is_in(&self.extension.channels) {
                extended_bin(self.extension.from)
            } else {
                let code = self.bits.count(6);
                if code > 60 {
                    return None;
                }
                code.wrapping_mul(3).wrapping_add(73)
            };
        }
        for at in self.used() {
            let set = self.sets.get_mut(at)?;
            if set.strategy == 0 {
                continue;
            }
            let first = self.bits.small(4);
            if at == SHARED {
                set.read(&mut self.bits, first.wrapping_mul(2), true)?;
                continue;
            }
            if at == LOW {
                set.to = LOW_BINS;
            }
            set.read(&mut self.bits, first, false)?;
            // (How loud the block is at most: for those who have few bits to compute with.)
            self.bits.skip(if at == LOW { 0 } else { 2 });
        }
        Some(())
    }

    /// How many bits are taken: how much sounds hide, and how much more is stored than has to be.
    fn offsets(&mut self) -> Option<()> {
        let is_plain = !self.header.is_enhanced;
        if self.is_told(|own| own.model) {
            if self.bits.flag() {
                let of = |long: u8| self.bits.count(long);
                self.model = Model::new([2, 2, 2, 2, 3].map(of));
            } else if self.is_first() {
                return None;
            }
        }
        let strategy = self.plan.as_ref().map(|own| own.offsets);
        let is_once = matches!(strategy, Some(Offsets::Once(..)));
        let is_first = self.is_first();
        let is_new = !is_once && ((is_first && !is_plain) || self.bits.flag());
        if is_new {
            self.coarse = self.bits.small(6);
        } else if is_first && !is_once {
            return None;
        }
        if is_new && strategy == Some(Offsets::Block) {
            let fine = self.bits.small(4);
            self.sets.iter_mut().for_each(|own| own.fine = fine);
        } else if is_new {
            for at in self.used() {
                let set = self.sets.get_mut(at)?;
                set.fine = self.bits.small(4);
                if is_plain {
                    set.fast_gain = self.bits.small(3);
                }
            }
        }
        if !is_plain {
            let has_gains = self.is_told(|own| own.gains) && self.bits.flag();
            for at in self.used() {
                let set = self.sets.get_mut(at)?;
                set.fast_gain = if has_gains { self.bits.small(3) } else { FAST_GAIN };
            }
            // (For those who make AC-3 of it.)
            if self.header.is_first_kind && self.bits.flag() {
                self.bits.skip(10);
            }
        }
        if self.coupling.is_on {
            let is_silent = !is_plain && !self.coupling.has_leaks;
            if is_silent || self.bits.flag() {
                let mut of = || i32::from(self.bits.small(3)).wrapping_mul(256).wrapping_add(768);
                self.coupling.leaks = (of(), of());
                self.coupling.has_leaks = true;
            } else if !self.coupling.has_leaks {
                return None;
            }
        }
        Some(())
    }

    /// Bands that have more or fewer bits than are found.
    fn changes(&mut self) -> Option<()> {
        if !self.is_told(|own| own.changes) || !self.bits.flag() {
            return Some(());
        }
        let mut codes = [0; SETS];
        for at in self.used().filter(|own| *own != LOW) {
            *codes.get_mut(at)? = self.bits.small(2);
        }
        for at in self.used().filter(|own| *own != LOW) {
            let set = self.sets.get_mut(at)?;
            match codes.get(at)? {
                0 => {}
                1 => {
                    set.changed = self.bits.count(3).wrapping_add(1);
                    for to in set.changes.iter_mut().take(set.changed) {
                        *to = Change {
                            skip: self.bits.count(5),
                            bands: self.bits.count(4),
                            code: self.bits.small(3),
                        };
                    }
                }
                2 => set.changed = 0,
                _ => return None,
            }
        }
        Some(())
    }

    fn allocate(&mut self) {
        let coarse = i32::from(self.coarse);
        let is_nothing =
            coarse == 0 && self.used().all(|at| self.sets.get(at).is_none_or(|own| own.fine == 0));
        for at in self.used() {
            let Some(set) = self.sets.get_mut(at) else { return };
            if set.is_hybrid && self.number > 0 {
                continue;
            }
            if is_nothing {
                set.kinds.fill(0);
                continue;
            }
            let offset = coarse.wrapping_sub(15).wrapping_mul(16).wrapping_add(set.fine.into());
            let own = Own {
                exponents: &set.exponents,
                from: set.from,
                to: set.to,
                rate: (self.header.code, self.header.is_half),
                fast_gain: set.fast_gain,
                offset: offset.wrapping_mul(4),
                leaks: (at == SHARED).then_some(self.coupling.leaks),
                changes: set.changes.get(..set.changed).unwrap_or_default(),
            };
            let kinds = if set.is_hybrid { &allocation::HYBRID } else { &allocation::PLAIN };
            allocation::allocate(&self.model, &own, kinds, &mut set.kinds);
        }
    }

    /// Reads the waves of all channels; those that are shared come after the first that has them.
    fn numbers(&mut self) {
        let mut groups = Groups::default();
        let mut has_shared = false;
        for at in 0..self.header.full() {
            self.waves_of(at, &mut groups);
            let is_in = self.coupling.channels.get(at).copied().unwrap_or(false);
            if is_in && self.coupling.is_on && !has_shared {
                self.waves_of(SHARED, &mut groups);
                has_shared = true;
            }
        }
        if self.header.has_low {
            self.waves_of(LOW, &mut groups);
        }
    }

    fn waves_of(&mut self, at: usize, groups: &mut Groups) {
        let Some(set) = self.sets.get(at) else { return };
        let to = match self.waves.get_mut(at) {
            Some(own) => own,
            None => &mut self.shared,
        };
        // (Noise of the shared channel is made for each that has it.)
        let is_noisy = at != SHARED && self.is_noisy.get(at).copied().unwrap_or(false);
        let bins = set.from..set.to;
        let kinds = set.kinds.get(bins.clone()).unwrap_or_default();
        let exponents = set.exponents.get(bins.clone()).unwrap_or_default();
        let to = to.get_mut(bins).unwrap_or_default();
        if set.is_hybrid {
            let six = at.wrapping_mul(BLOCKS)..at.wrapping_add(1).wrapping_mul(BLOCKS);
            let six = self.hybrid.get_mut(six).unwrap_or_default();
            if self.number == 0 {
                numbers::hybrid(&mut self.bits, kinds, six);
            }
            let own = six.get(self.number).map_or(&[][..], |own| own.as_slice());
            for (to, own) in to.iter_mut().zip(own) {
                *to = *own;
            }
        }
        for ((to, kind), exponent) in to.iter_mut().zip(kinds).zip(exponents) {
            if *kind == 0 {
                *to = if is_noisy { NOISE * random(&mut self.noise) } else { 0.0 };
            } else if !set.is_hybrid {
                *to = groups.number(&mut self.bits, *kind);
            }
            *to *= power(*exponent);
        }
    }

    /// Gives each channel its part of the shared waves (6.4 and E.2.5).
    fn uncouple(&mut self) {
        let own = &self.coupling;
        let Some(set) = self.sets.get(SHARED).filter(|_| own.is_on) else { return };
        let joined = if own.is_fine { &own.fine_joined } else { &own.joined };
        let of = self.waves.iter_mut().zip(&own.channels).zip(&own.levels).zip(&self.is_noisy);
        for (at, (((waves, _), levels), is_noisy)) in of.enumerate().filter(|own| *own.1.0.0.1) {
            let mut left = levels.iter().zip(&own.turns);
            let mut level = 0.0;
            for band in own.from..own.to {
                if band == own.from || !joined.get(band).copied().unwrap_or(false) {
                    level = left.next().map_or(0.0, |(level, is_turned)| {
                        if own.has_turns && at == 1 && *is_turned { -*level } else { *level }
                    });
                }
                let bins = coupled_bin(band, own.is_fine)
                    ..coupled_bin(band.saturating_add(1), own.is_fine);
                let from = self.shared.get(bins.clone()).unwrap_or_default();
                let kinds = set.kinds.get(bins.clone()).unwrap_or_default();
                let exponents = set.exponents.get(bins.clone()).unwrap_or_default();
                let to = waves.get_mut(bins).unwrap_or_default();
                for (((to, from), kind), exponent) in
                    to.iter_mut().zip(from).zip(kinds).zip(exponents)
                {
                    let own = if *kind == 0 && *is_noisy {
                        NOISE * random(&mut self.noise) * power(*exponent)
                    } else {
                        *from
                    };
                    *to = own * level;
                }
            }
        }
    }

    /// Makes left and right of their sum and their difference (6.5.4).
    fn unturn(&mut self) {
        if self.header.mode != 2 {
            return;
        }
        // (Only as far as both have waves: 6.5.4.)
        let end = self.sets.iter().take(2).fold(END, |end, own| end.min(own.to));
        let [left, right, ..] = &mut self.waves;
        let ends = TURNED.iter().skip(1).chain([&END]);
        for ((from, to), _) in TURNED.iter().zip(ends).zip(self.turned).filter(|own| own.1) {
            let bins = *from..(*to).min(end);
            let left = left.get_mut(bins.clone()).unwrap_or_default();
            for (left, right) in left.iter_mut().zip(right.get_mut(bins).unwrap_or_default()) {
                (*left, *right) = (*left + *right, *left - *right);
            }
        }
    }

    /// Makes high waves of lower ones and noise (E.2.6).
    fn extend(&mut self) {
        let own = &self.extension;
        if !own.is_on {
            return;
        }
        let softened = self.plan.as_ref().map_or([None; FULL], |own| own.softened);
        let of = self.waves.iter_mut().zip(&own.channels).zip(&own.levels).zip(&own.pure);
        for ((((waves, _), levels), pure), softened) in of.zip(softened).filter(|own| *own.0.0.0.1)
        {
            // (Everything is copied before anything is made softer: what is copied is next to a border too.)
            let mut bands = [Copied::default(); EXTENDED];
            let count = own.copy(waves, &mut bands);
            let bands = bands.get(..count).unwrap_or_default();
            if let Some(code) = softened {
                for band in bands.iter().filter(|own| own.is_border) {
                    soften(waves, band.from, code);
                }
            }
            for (band, level) in bands.iter().zip(levels) {
                let [middle, end] =
                    [band.from.saturating_add(band.to), extended_bin(own.to).saturating_mul(2)]
                        .map(|own| f32::from(u16::try_from(own).unwrap_or(1)));
                let noise = (middle / end - f32::from(*pure) / 32.0).clamp(0.0, 1.0);
                let much = level * 32.0;
                let loud = band.loud * noise.sqrt() * EVEN * much;
                let rest = (1.0 - noise).sqrt() * much;
                for to in waves.get_mut(band.from..band.to).unwrap_or_default() {
                    *to = *to * rest + random(&mut self.noise) * loud;
                }
            }
        }
    }
}

/// A band that is made of lower waves.
#[derive(Clone, Copy, Debug, Default)]
struct Copied {
    from: usize,
    to: usize,
    /// How loud its waves were, before any was made softer.
    loud: f32,
    /// Waves are next to each other at its beginning that were not.
    is_border: bool,
}

impl Extension {
    /// Copies the lower waves into each band, and says how many bands there are.
    fn copy(&self, waves: &mut [f32; BLOCK], bands: &mut [Copied; EXTENDED]) -> usize {
        let first = extended_bin(self.copied);
        let begin = extended_bin(self.from);
        let mut copied = first;
        let mut band = self.from;
        let mut count = 0usize;
        for to in bands {
            if band >= self.to {
                break;
            }
            count = count.saturating_add(1);
            let from = extended_bin(band);
            let after = self.joined.get(band.saturating_add(1)..self.to).unwrap_or_default();
            let more = after.iter().take_while(|own| **own).map(|_| 1usize).sum::<usize>();
            band = band.saturating_add(more).saturating_add(1);
            let bins = from..extended_bin(band);
            // (It begins again at the first if there are not enough left.)
            let is_again = copied.saturating_add(bins.len()) > begin;
            if is_again {
                copied = first;
            }
            let wide = f32::from(u16::try_from(bins.len()).unwrap_or(1));
            let mut sum = 0.0;
            for at in bins.clone() {
                if copied == begin {
                    copied = first;
                }
                let wave = waves.get(copied).copied().unwrap_or(0.0);
                copied = copied.saturating_add(1);
                sum += wave * wave;
                if let Some(to) = waves.get_mut(at) {
                    *to = wave;
                }
            }
            *to = Copied {
                from,
                to: bins.end,
                loud: (sum / wide).sqrt(),
                is_border: is_again || from == begin,
            };
        }
        count
    }
}

/// Makes five waves less loud, the one in the middle most: where waves are next to each other that were not (Table E.2.12, whose
/// numbers are powers of 2 ^ (1 / 15)).
fn soften(waves: &mut [f32; BLOCK], middle: usize, code: u8) {
    let steps = f32::from(code) + 1.0;
    let bins = middle.saturating_sub(2)..middle.saturating_add(3);
    for (to, far) in
        waves.get_mut(bins).unwrap_or_default().iter_mut().zip([1.0, 2.0, 3.0, 2.0, 1.0])
    {
        *to *= (-steps * far / 15.0).exp2();
    }
}

/// Noise from -1 to 1, any number being as likely.
fn random(state: &mut u32) -> f32 {
    *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    let [high, low, _, _] = state.to_be_bytes();
    f32::from(i16::from_be_bytes([high, low])) / 32768.0
}
