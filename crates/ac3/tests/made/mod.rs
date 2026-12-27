//! Streams of any frames that the standard allows, made by lot; and what `FFmpeg` makes of them.
//!
//! How many bits each number has is only known to those who find it as the decoder does: so the maker has the decoder's own way to find
//! it. If that is wrong `FFmpeg` finds its numbers elsewhere, and the sound is another.

#[path = "../../src/allocation.rs"]
mod allocation;

use allocation::{Change, HYBRID, Model, Own, PLAIN, allocate};
use std::process::Command;

/// Numbers by lot, the same ones for the same seed.
#[derive(Clone)]
pub(crate) struct Lot(pub(crate) u64);

impl Lot {
    pub(crate) fn below(&mut self, end: usize) -> usize {
        self.0 =
            self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % end
    }

    fn one_of(&mut self, count: usize) -> bool {
        self.below(count) == 0
    }
}

/// Bits that are written, the first the highest.
#[derive(Clone, Default)]
struct Pen {
    bits: Vec<bool>,
}

impl Pen {
    fn put(&mut self, own: usize, long: usize) {
        self.bits.extend((0..long).rev().map(|at| own >> at & 1 == 1));
    }

    fn flag(&mut self, own: bool) -> bool {
        self.bits.push(own);
        own
    }

    fn bytes(&self) -> Vec<u8> {
        let one = |own: &[bool]| {
            own.iter().zip(0..).fold(0, |all, (own, at)| all | u8::from(*own) << (7 - at))
        };
        self.bits.chunks(8).map(one).collect()
    }
}

/// How channels are coupled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Couple {
    Any,
    Never,
    /// Always from the same bin, all levels being 1/4: in the plain way, and in the enhanced one.
    Plain,
    Fine,
}

/// What a frame is of its stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Main,
    /// It was AC-3 before.
    Changed,
    /// More channels, in the places of a map.
    More(Option<usize>),
    /// Another programme's.
    Other,
}

/// What a stream is: all of its frames have it.
#[derive(Clone, Copy, Debug)]
#[expect(clippy::struct_excessive_bools, reason = "what a stream may be, each on its own")]
pub(crate) struct Form {
    pub(crate) is_enhanced: bool,
    pub(crate) role: Role,
    /// The code of the rate, and whether it is half of that.
    pub(crate) rate: usize,
    pub(crate) is_half: bool,
    pub(crate) blocks: usize,
    pub(crate) mode: usize,
    pub(crate) has_low: bool,
    pub(crate) couple: Couple,
    /// Numbers that are not stored may be noise.
    pub(crate) is_noisy: bool,
    /// No number is stored.
    pub(crate) is_empty: bool,
    /// All six blocks' numbers at once, and high waves made of lower ones, may be in it.
    pub(crate) has_more: bool,
    /// Blocks may be louder or less loud. (Not the channel for low sounds next to two programmes: whose it is nobody says.)
    pub(crate) has_ranges: bool,
    /// How it is told how much more is stored than has to be, of Enhanced AC-3 (Table E.1.8, from 0): `FFmpeg` only knows the first way.
    pub(crate) offsets: usize,
    pub(crate) is_sum_right: bool,
    /// The first of a stream.
    pub(crate) is_start: bool,
}

pub(crate) const PLAIN_FORM: Form = Form {
    is_enhanced: false,
    role: Role::Main,
    rate: 0,
    is_half: false,
    blocks: 6,
    mode: 2,
    has_low: false,
    couple: Couple::Any,
    is_noisy: false,
    is_empty: false,
    has_more: false,
    has_ranges: true,
    offsets: 0,
    is_sum_right: true,
    is_start: false,
};
pub(crate) const ENHANCED: Form = Form { is_enhanced: true, has_more: true, ..PLAIN_FORM };

const FULL: [usize; 8] = [2, 1, 2, 3, 3, 4, 4, 5];
const LOW: usize = 5;
const SHARED: usize = 6;
const SPEEDS: [usize; 19] =
    [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640];

impl Form {
    pub(crate) fn any(lot: &mut Lot) -> Self {
        let is_enhanced = !lot.one_of(3);
        let blocks = if is_enhanced { [1, 2, 3, 6, 6, 6][lot.below(6)] } else { 6 };
        Self {
            is_enhanced,
            role: if lot.one_of(4) && is_enhanced { Role::Changed } else { Role::Main },
            rate: lot.below(3),
            blocks,
            mode: lot.below(8),
            has_low: lot.one_of(2),
            has_more: is_enhanced,
            ..PLAIN_FORM
        }
    }

    pub(crate) fn channels(&self) -> usize {
        FULL[self.mode] + usize::from(self.has_low)
    }

    pub(crate) fn frame(self, lot: &mut Lot) -> Vec<u8> {
        // (Not all that is asked for by lot fits, or can be compared: then again, with less in it.)
        let own = (0..400).find_map(|less| Maker::new(self, lot, less / 8).frame());
        assert!(own.is_some(), "{self:?}: no frame fits");
        own.unwrap()
    }
}

/// One channel's exponents, and what is known of its numbers.
#[derive(Clone)]
struct Set {
    exponents: [u8; 256],
    kinds: [u8; 256],
    from: usize,
    to: usize,
    fine: usize,
    fast_gain: usize,
    changes: Vec<Change>,
    is_hybrid: bool,
    strategies: [usize; 6],
}

#[expect(clippy::struct_excessive_bools, reason = "as in the stream, each on its own")]
struct Coupling {
    is_on: bool,
    is_fine: bool,
    channels: [bool; 5],
    from: usize,
    to: usize,
    joined: [bool; 22],
    has_turns: bool,
    has_levels: [bool; 5],
    has_leaks: bool,
    leaks: (usize, usize),
}

struct Extension {
    is_on: bool,
    channels: [bool; 5],
    from: usize,
    to: usize,
    joined: [bool; 17],
    has_levels: [bool; 5],
}

struct Maker<'a> {
    form: Form,
    lot: &'a mut Lot,
    less: usize,
    pen: Pen,
    sets: Vec<Set>,
    coupling: Coupling,
    extension: Extension,
    /// Which blocks say how channels are coupled, and whether they are.
    says: [bool; 6],
    is_coupled: [bool; 6],
    model: [usize; 5],
    coarse: usize,
    /// The code of how wide most channels are that are neither coupled nor continued.
    wide: usize,
    /// What a frame says that its blocks say, of Enhanced AC-3; and how often how much more is stored than has to be.
    told: [bool; 6],
    /// Numbers that are left of a group of three, five and eleven steps.
    left: [usize; 3],
}

fn coupled_bin(band: usize, is_fine: bool) -> usize {
    match (is_fine, band) {
        (false, _) => 37 + 12 * band,
        (true, 0..4) => 13 + 6 * band,
        (true, _) => 12 * band - 11,
    }
}

fn bands(joined: &[bool], from: usize, to: usize) -> usize {
    1 + joined[from + 1..to].iter().filter(|own| !**own).count()
}

impl<'a> Maker<'a> {
    fn new(form: Form, lot: &'a mut Lot, less: usize) -> Self {
        let set = Set {
            exponents: [0; 256],
            kinds: [0; 256],
            from: 0,
            to: 0,
            fine: 0,
            fast_gain: 4,
            changes: Vec::new(),
            is_hybrid: false,
            strategies: [0; 6],
        };
        let mask = |own: usize, at: usize| own >> at & 1 == 1;
        let is_fine = form.couple == Couple::Fine;
        let (plain, fine) = (0b11_1110_1101_0000_0000, 0b11_1011_1010_1010_0000_0000);
        Self {
            form,
            less,
            pen: Pen::default(),
            sets: vec![set; 7],
            coupling: Coupling {
                is_on: false,
                is_fine,
                channels: [false; 5],
                from: 0,
                to: 0,
                joined: std::array::from_fn(|at| mask(if is_fine { fine } else { plain }, at)),
                has_turns: false,
                has_levels: [false; 5],
                has_leaks: false,
                leaks: (0, 0),
            },
            extension: Extension {
                is_on: false,
                channels: [false; 5],
                from: 0,
                to: 0,
                joined: std::array::from_fn(|at| mask(0b1_0101_0101_0000_0000, at)),
                has_levels: [false; 5],
            },
            says: [false; 6],
            is_coupled: [false; 6],
            model: [2, 1, 1, 2, 7],
            coarse: 0,
            wide: lot.below(61) >> lot.below(4),
            told: std::array::from_fn(|at| lot.one_of(2) || (at == 0 && form.is_start)),
            left: [0; 3],
            lot,
        }
    }

    fn full(&self) -> usize {
        FULL[self.form.mode]
    }

    /// A bit by lot, and whether it is 1 with so many more behind it.
    fn maybe(&mut self, long: usize) {
        if self.lot.one_of(3) {
            self.pen.put(1, 1);
            let own = self.lot.below(1 << long.min(16));
            self.pen.put(own, long);
        } else {
            self.pen.put(0, 1);
        }
    }

    fn any(&mut self, long: usize) -> usize {
        let own = self.lot.below(1 << long);
        self.pen.put(own, long);
        own
    }

    fn frame(mut self) -> Option<Vec<u8>> {
        if self.form.is_enhanced {
            self.enhanced_head();
            self.plan();
        } else {
            self.plain_head();
        }
        for block in 0..self.form.blocks {
            self.block(block)?;
        }
        self.end()
    }

    fn plain_head(&mut self) {
        let mode = self.form.mode;
        self.pen.put(0x0B77, 16);
        self.pen.put(0, 16);
        self.pen.put(self.form.rate, 2);
        self.pen.put(0, 6);
        let version = if self.lot.one_of(2) { 6 } else { 8 };
        self.pen.put(version, 5);
        self.pen.put(0, 3);
        self.pen.put(mode, 3);
        if mode & 1 != 0 && mode > 1 {
            self.any(2);
        }
        if mode & 4 != 0 {
            self.any(2);
        }
        if mode == 2 {
            self.any(2);
        }
        self.pen.flag(self.form.has_low);
        for _ in 0..if mode == 0 { 2 } else { 1 } {
            self.any(5);
            self.maybe(8);
            self.maybe(8);
            self.maybe(7);
        }
        self.any(2);
        self.maybe(14);
        self.maybe(14);
        self.addition();
    }

    fn addition(&mut self) {
        if self.lot.one_of(4) {
            // (`FFmpeg` takes one byte for two, of Enhanced AC-3.)
            let bytes = self.lot.below(8) + usize::from(self.form.is_enhanced);
            self.pen.put(64 + bytes, 7);
            for _ in 0..=bytes {
                self.any(8);
            }
        } else {
            self.pen.put(0, 1);
        }
    }

    fn enhanced_head(&mut self) {
        let Form { role, mode, blocks, has_low, .. } = self.form;
        self.pen.put(0x0B77, 16);
        self.pen.put(
            match role {
                Role::Main | Role::Other => 0,
                Role::More(_) => 1,
                Role::Changed => 2,
            },
            2,
        );
        self.pen.put(usize::from(role == Role::Other), 3);
        self.pen.put(0, 11);
        if self.form.is_half {
            self.pen.put(3, 2);
            self.pen.put(self.form.rate, 2);
        } else {
            self.pen.put(self.form.rate, 2);
            self.pen.put(if blocks == 6 { 3 } else { blocks - 1 }, 2);
        }
        self.pen.put(mode, 3);
        self.pen.flag(has_low);
        let version = 11 + self.lot.below(6);
        self.pen.put(version, 5);
        let programmes = if mode == 0 { 2 } else { 1 };
        for _ in 0..programmes {
            self.any(5);
            self.maybe(8);
        }
        if let Role::More(map) = role {
            self.pen.flag(map.is_some());
            if let Some(map) = map {
                self.pen.put(map, 16);
            }
        }
        if self.lot.one_of(2) {
            self.pen.put(1, 1);
            self.mixing(programmes);
        } else {
            self.pen.put(0, 1);
        }
        if self.lot.one_of(2) {
            self.pen.put(1, 1);
            self.any(5);
            self.any(if mode == 2 { 4 } else { 0 });
            self.any(if mode >= 6 { 2 } else { 0 });
            for _ in 0..programmes {
                self.maybe(8);
            }
            self.any(usize::from(!self.form.is_half));
        } else {
            self.pen.put(0, 1);
        }
        if matches!(role, Role::Main | Role::Other) && blocks != 6 {
            self.any(1);
        }
        if role == Role::Changed && (blocks == 6 || self.pen.flag(self.says_first())) {
            self.any(6);
        }
        self.addition();
    }

    fn says_first(&self) -> bool {
        self.wide & 1 == 0
    }

    fn mixing(&mut self, programmes: usize) {
        let Form { role, mode, blocks, has_low, .. } = self.form;
        self.any(if mode > 2 { 2 } else { 0 });
        self.any(if mode & 1 == 1 && mode > 2 { 6 } else { 0 });
        self.any(if mode & 4 != 0 { 6 } else { 0 });
        if has_low {
            self.maybe(5);
        }
        if !matches!(role, Role::Main | Role::Other) {
            return;
        }
        for _ in 0..=programmes {
            self.maybe(6);
        }
        match self.any(2) {
            0 => {}
            1 => _ = self.any(5),
            2 => _ = self.any(12),
            _ => {
                let bytes = self.lot.below(5);
                self.pen.put(bytes, 5);
                for _ in 0..bytes + 2 {
                    self.any(8);
                }
            }
        }
        if mode < 2 {
            for _ in 0..programmes {
                self.maybe(14);
            }
        }
        if self.any(1) == 1 {
            if blocks == 1 {
                self.any(5);
            } else {
                for _ in 0..blocks {
                    self.maybe(5);
                }
            }
        }
    }

    /// How finely the exponents of a channel are stored, that has to have some in the first of these blocks: now and then only there.
    fn strategies(&mut self, needs: [bool; 6], is_once: bool) -> [usize; 6] {
        std::array::from_fn(|at| {
            if needs[at] {
                1 + self.lot.below(3)
            } else if is_once || !self.lot.one_of(3) {
                0
            } else {
                1 + self.lot.below(3)
            }
        })
    }

    /// What a frame of Enhanced AC-3 says of all its blocks.
    fn plan(&mut self) {
        let Form { mode, blocks, has_low, role, .. } = self.form;
        let full = self.full();
        let is_whole = blocks == 6;
        let is_each = !is_whole || !self.lot.one_of(3);
        let has_hybrid = is_whole && self.form.has_more && self.lot.one_of(2);
        if is_whole {
            self.pen.flag(is_each);
            self.pen.flag(has_hybrid);
        }
        self.pen.put(self.form.offsets, 2);
        let has_repairs = self.pen.flag(self.wide.is_multiple_of(7));
        // (All say that there is no noise, if there is to be none.)
        self.told[1] |= !self.form.is_noisy;
        self.couplings();
        // (`FFmpeg` knows the gain that the shared channel has if none is told only where there is one in the first block.)
        self.told[3] |= !self.is_coupled[0] && self.is_coupled.contains(&true);

        for own in self.told {
            self.pen.flag(own);
        }
        let is_softened = self.lot.one_of(2);
        self.pen.flag(is_softened);
        if mode > 1 {
            self.pen.flag(self.is_coupled[0]);
            for at in 1..blocks {
                if self.pen.flag(self.says[at]) {
                    self.pen.flag(self.is_coupled[at]);
                }
            }
        }
        if is_each {
            for at in 0..blocks {
                if self.is_coupled[at] {
                    self.pen.put(self.sets[SHARED].strategies[at], 2);
                }
                for own in &self.sets[..full] {
                    self.pen.put(own.strategies[at], 2);
                }
            }
        } else {
            let is_any = self.is_coupled.contains(&true);
            for at in [SHARED].into_iter().filter(|_| is_any).chain(0..full) {
                // (New ones have to be where channels are coupled in another way.)
                let least = self.says[1..].iter().fold(0, |all, own| all << 1 | usize::from(*own));
                let code = if self.lot.one_of(3) { least } else { least | self.lot.below(32) };
                self.pen.put(code, 5);
                let starts: Vec<usize> =
                    (0..6).filter(|at| *at == 0 || code >> (5 - at) & 1 == 1).chain([6]).collect();
                self.sets[at].strategies = [0; 6];
                for own in starts.windows(2) {
                    self.sets[at].strategies[own[0]] = [3, 2, 2, 1, 1, 1][own[1] - own[0] - 1];
                }
            }
        }
        if has_low {
            for at in 0..blocks {
                self.pen.put(self.sets[LOW].strategies[at], 1);
            }
        }
        if matches!(role, Role::Main | Role::Other) && (is_whole || self.any(1) == 1) {
            for _ in 0..full {
                self.any(5);
            }
        }
        if has_hybrid {
            let is_all = self.is_coupled == [true; 6]
                && self.says == [true, false, false, false, false, false];
            let low = has_low.then_some(LOW);
            for at in [SHARED].into_iter().filter(|_| is_all).chain(0..full).chain(low) {
                if self.sets[at].strategies[1..] == [0; 5] {
                    self.sets[at].is_hybrid = self.lot.one_of(2);
                    self.pen.flag(self.sets[at].is_hybrid);
                }
            }
        }
        self.coarse = self.coarse_of();
        let fine = if self.form.is_empty { 0 } else { self.lot.below(16) };
        self.sets.iter_mut().for_each(|own| own.fine = fine);
        if self.form.offsets == 0 {
            self.pen.put(self.coarse, 6);
            self.pen.put(fine, 4);
        }
        if has_repairs {
            for _ in 0..full {
                // (`FFmpeg` does not repair anything either.)
                self.maybe(18);
            }
        }
        if is_softened {
            for _ in 0..full {
                self.maybe(5);
            }
        }
        if blocks > 1 {
            self.pen.put(0, 1);
        }
    }

    /// How much more is stored than has to be: less each time that it did not fit.
    fn coarse_of(&mut self) -> usize {
        if self.form.is_empty {
            return 0;
        }
        let most: usize = if self.sets.iter().any(|own| own.is_hybrid) { 48 } else { 40 };
        most.saturating_sub(self.less).saturating_sub(self.lot.below(12)).max(1)
    }

    /// Decides which blocks couple channels, and which have exponents.
    fn couplings(&mut self) {
        let may = self.form.mode > 1 && self.form.couple != Couple::Never;
        let is_fixed = !matches!(self.form.couple, Couple::Any | Couple::Never);
        let is_always = is_fixed || self.lot.one_of(2);
        for at in 0..self.form.blocks {
            self.says[at] = at == 0 || (!is_always && self.lot.one_of(3));
            self.is_coupled[at] = if self.says[at] {
                may && (is_always || self.lot.one_of(2))
            } else {
                self.is_coupled[at - 1]
            };
        }
        // (Where another bin is the last of a channel its exponents are to be new.)
        let is_once = self.lot.one_of(2);
        for at in 0..7 {
            let own = self.strategies(self.says, is_once);
            self.sets[at].strategies = if at == LOW { own.map(|own| own.min(1)) } else { own };
        }
    }

    fn block(&mut self, block: usize) -> Option<()> {
        let is_enhanced = self.form.is_enhanced;
        let full = self.full();
        let [switches, noise, model, gains, changes, skips] = self.told;
        let is_first = block == 0;
        if !is_enhanced && is_first {
            self.couplings();
        }
        if !is_enhanced || switches {
            for at in 0..full {
                let own = if self.form.is_start && is_first { at == 0 } else { self.lot.one_of(4) };
                self.pen.flag(own);
            }
        }
        if !is_enhanced || noise {
            for _ in 0..full {
                let own = self.form.is_noisy && self.lot.one_of(2);
                self.pen.flag(own);
            }
        }
        for _ in 0..if self.form.mode == 0 { 2 } else { 1 } {
            if !self.form.has_ranges || (self.form.mode == 0 && self.form.has_low) {
                self.pen.put(0, 1);
            } else {
                self.maybe(8);
            }
        }
        if is_enhanced {
            self.extension(is_first);
        }
        self.coupling(block)?;
        if self.form.mode == 2 {
            self.turns(is_first, self.says[block]);
        }
        self.exponents(block);
        if !is_enhanced || model {
            let is_new = is_first || self.lot.one_of(3);
            if self.pen.flag(is_new) {
                self.model = [2, 2, 2, 2, 3].map(|long| self.any(long));
            }
        }
        self.offsets(is_first, gains);
        if !is_enhanced || changes {
            self.changes(is_first);
        }
        if (!is_enhanced || skips) && self.pen.flag(self.wide.is_multiple_of(5)) {
            let bytes = self.lot.below(20);
            self.pen.put(bytes, 9);
            for _ in 0..bytes {
                self.any(8);
            }
        }
        self.numbers(is_first)
    }

    fn extension(&mut self, is_first: bool) {
        let is_new = is_first || (self.lot.one_of(4) && !self.is_coupled.contains(&true));
        if !is_first {
            // (Channels' last bins are to change only where they have new exponents: in the first block.)
            self.pen.put(0, 1);
        }
        let full = self.full();
        if is_new && is_first {
            let own = &mut self.extension;
            own.is_on = self.form.has_more && self.lot.one_of(2);
            let [mut copied, mut from, mut to] = [0; 3];
            let mut joined = own.joined;
            let mut is_told = false;
            if own.is_on {
                loop {
                    [copied, from, to] = [self.lot.below(4), self.lot.below(8), self.lot.below(8)];
                    own.from = if from < 6 { from + 2 } else { 2 * from - 3 };
                    own.to = if to < 3 { to + 5 } else { 2 * to + 3 };
                    is_told = self.lot.one_of(2);
                    joined = own.joined;
                    if own.from >= own.to || copied >= own.from {
                        continue;
                    }
                    if is_told {
                        for own in &mut joined[own.from + 1..own.to] {
                            *own = self.lot.one_of(2);
                        }
                    }
                    // (31 of 32 parts at the most are not noise, less the higher a band is: the last has to be wide enough.)
                    let last = joined[own.from + 1..own.to].iter().rev().take_while(|own| **own);
                    let wide = 12 * (last.count() + 1);
                    if self.form.is_noisy || wide * 16 >= 25 + 12 * own.to {
                        break;
                    }
                }
            }
            if self.pen.flag(own.is_on) {
                for to in &mut own.channels[..full] {
                    *to = self.form.mode == 1 || self.pen.flag(self.lot.one_of(2));
                }
                self.pen.put(copied, 2);
                self.pen.put(from, 3);
                self.pen.put(to, 3);
                if self.pen.flag(is_told) {
                    for own in &joined[own.from + 1..own.to] {
                        self.pen.flag(*own);
                    }
                    own.joined = joined;
                }
            }
        }
        if !self.extension.is_on {
            return;
        }
        let count = bands(&self.extension.joined, self.extension.from, self.extension.to);
        for at in 0..full {
            if !self.extension.channels[at] {
                continue;
            }
            let is_told = !self.extension.has_levels[at] || self.pen.flag(self.lot.one_of(3));
            self.extension.has_levels[at] = true;
            if is_told {
                self.pen.put(if self.form.is_noisy { 9 } else { 31 }, 5);
                self.any(2);
                for _ in 0..count {
                    self.any(4);
                    self.any(2);
                }
            }
        }
    }

    fn coupling(&mut self, block: usize) -> Option<()> {
        let is_enhanced = self.form.is_enhanced;
        let (mode, full) = (self.form.mode, self.full());
        if self.says[block] {
            self.coupling.is_on = self.is_coupled[block];
        }
        if !is_enhanced && self.pen.flag(self.says[block]) {
            self.pen.flag(self.is_coupled[block]);
        }
        if self.says[block] {
            self.coupling.channels = [false; 5];
            self.coupling.has_turns = false;
            self.sets[SHARED].changes.clear();
            if !self.coupling.is_on {
                self.coupling.has_levels = [false; 5];
                self.coupling.has_leaks = false;
            }
        }
        if !self.coupling.is_on {
            return Some(());
        }
        let is_fixed = self.form.couple != Couple::Any;
        let is_fine = self.coupling.is_fine;
        if self.says[block] {
            let extended = self.extension.is_on.then_some(self.extension.from);
            if is_enhanced {
                self.pen.flag(is_fine);
            }
            for at in 0..full {
                // (At least two.)
                let own = at < 2 || is_fixed || self.lot.one_of(2);
                self.coupling.channels[at] = own;
                if !(is_enhanced && mode == 2) {
                    self.pen.flag(own);
                }
            }
            if mode == 2 && !is_fine {
                self.coupling.has_turns = !is_fixed && self.lot.one_of(2);
                self.pen.flag(self.coupling.has_turns);
            }
            // The first code of enhanced coupling's bands, and the last: the same bins as those of plain coupling.
            let from = if is_fixed { 2 } else { self.lot.below(16) };
            self.pen.put(if is_fine { 4 } else { from }, 4);
            self.coupling.from = if is_fine { 6 } else { from };
            self.coupling.to = if let Some(own) = extended {
                if is_fine { own + 3 } else { own - 1 }
            } else {
                let to = if is_fixed { 9 } else { self.lot.below(16) };
                self.pen.put(to, 4);
                if is_fine { to + 7 } else { to + 3 }
            };
            if self.coupling.from >= self.coupling.to {
                return None;
            }
            // (Not told: as before in this frame, or as the standard has it, of which `FFmpeg` only knows in the first block.)
            let is_known = self.is_coupled[0];
            if !is_enhanced || self.pen.flag(is_fixed || !is_known || self.lot.one_of(2)) {
                let first = self.coupling.from + 1;
                let first = if is_fine { first.max(9) } else { first };
                for at in first..self.coupling.to {
                    // (Those of the enhanced kind that begin with the same bin are 4 further on.)
                    let own = if is_fixed { at % 2 == 0 && at > 8 } else { self.lot.one_of(2) };
                    self.coupling.joined[at] = self.pen.flag(own);
                }
            }
            self.sets[SHARED].from = coupled_bin(self.coupling.from, is_fine);
            self.sets[SHARED].to = coupled_bin(self.coupling.to, is_fine);
        }
        self.levels(self.says[block]);
        Some(())
    }

    /// How loud the shared waves are in each channel. They have to be told where the bands are others.
    fn levels(&mut self, has_to: bool) {
        let is_fine = self.coupling.is_fine;
        let is_fixed = self.form.couple != Couple::Any;
        let count = bands(&self.coupling.joined, self.coupling.from, self.coupling.to);
        if is_fine {
            self.pen.put(0, 1);
        }
        let mut is_new = false;
        for at in 0..self.full() {
            if !self.coupling.channels[at] {
                self.coupling.has_levels[at] = false;
                continue;
            }
            let is_first = !self.coupling.has_levels[at];
            self.coupling.has_levels[at] = true;
            let is_told = is_first || has_to || self.lot.one_of(3);
            if !(is_first && self.form.is_enhanced) {
                self.pen.flag(is_told);
                if is_fine && at > 0 {
                    self.pen.put(0, 1);
                }
            }
            if is_told && is_fine {
                for _ in 0..count {
                    self.pen.put(8, 5);
                }
            } else if is_told {
                is_new = true;
                self.pen.put(if is_fixed { 0 } else { self.lot.below(4) }, 2);
                for _ in 0..count {
                    self.pen.put(if is_fixed { 0x40 } else { self.lot.below(256) }, 8);
                }
            }
            if is_fine && at > 0 {
                if is_first {
                    self.pen.put(0, 9 * (count - 1));
                }
                self.pen.put(0, 1);
            }
        }
        if self.coupling.has_turns && is_new {
            for _ in 0..count {
                self.any(1);
            }
        }
    }

    /// (Told where there may be more bands than before.)
    fn turns(&mut self, is_first: bool, has_to: bool) {
        let is_told = is_first || has_to || self.lot.one_of(3);
        if !(is_first && self.form.is_enhanced) {
            self.pen.flag(is_told);
        }
        let end = if self.coupling.is_on {
            self.sets[SHARED].from
        } else if self.extension.is_on {
            25 + 12 * self.extension.from
        } else {
            253
        };
        if is_told {
            for _ in [13, 25, 37, 61].iter().filter(|own| **own < end) {
                self.any(1);
            }
        }
    }

    fn exponents(&mut self, block: usize) {
        let full = self.full();
        let shared = [SHARED].into_iter().filter(|_| self.coupling.is_on);
        let used: Vec<usize> = shared.chain(0..full).collect();
        if !self.form.is_enhanced {
            for at in &used {
                self.pen.put(self.sets[*at].strategies[block], 2);
            }
            if self.form.has_low {
                self.pen.put(self.sets[LOW].strategies[block], 1);
            }
        }
        for at in 0..full {
            if self.sets[at].strategies[block] == 0 {
                continue;
            }
            self.sets[at].to = if self.coupling.channels[at] {
                self.sets[SHARED].from
            } else if self.extension.channels[at] {
                25 + 12 * self.extension.from
            } else {
                let wide = if self.lot.one_of(2) { self.wide } else { self.lot.below(61) };
                self.pen.put(wide, 6);
                73 + 3 * wide
            };
        }
        for at in used {
            if self.sets[at].strategies[block] > 0 {
                self.walk(at, block);
                if at != SHARED {
                    self.any(2);
                }
            }
        }
        if self.form.has_low && self.sets[LOW].strategies[block] > 0 {
            self.sets[LOW].to = 7;
            self.walk(LOW, block);
        }
    }

    /// Exponents that go up and down by lot.
    fn walk(&mut self, at: usize, block: usize) {
        let own = &mut self.sets[at];
        let span = 1 << (own.strategies[block] - 1);
        let quietest = if own.is_hybrid { 10 } else { 21 };
        let mut now = self.lot.below(5) * 2;
        let from = if at == SHARED {
            self.pen.put(now / 2, 4);
            own.from
        } else {
            self.pen.put(now, 4);
            own.exponents[0] = u8::try_from(now).unwrap();
            1
        };
        let groups = (own.to - from).div_ceil(3 * span);
        for group in 0..groups {
            let mut code = 0;
            for third in 0..3 {
                let step = loop {
                    let step = self.lot.below(5);
                    if now + step >= 2 && now + step - 2 <= quietest {
                        break step;
                    }
                };
                now = now + step - 2;
                code = code * 5 + step;
                let first = from + (group * 3 + third) * span;
                for to in own.exponents.iter_mut().skip(first).take(span) {
                    *to = u8::try_from(now).unwrap();
                }
            }
            self.pen.put(code, 7);
        }
    }

    fn used(&self) -> Vec<usize> {
        let shared = [SHARED].into_iter().filter(|_| self.coupling.is_on);
        shared.chain(0..self.full()).chain(self.form.has_low.then_some(LOW)).collect()
    }

    fn offsets(&mut self, is_first: bool, gains: bool) {
        let is_enhanced = self.form.is_enhanced;
        if !is_enhanced {
            // (Where there is a new channel that others share it has to have its own.)
            let is_new = is_first || self.lot.one_of(3) || self.says[1..].contains(&true);
            if self.pen.flag(is_new) {
                self.coarse = self.coarse_of();
                self.pen.put(self.coarse, 6);
                for at in self.used() {
                    let fine = if self.form.is_empty { 0 } else { self.lot.below(16) };
                    self.pen.put(fine, 4);
                    self.sets[at].fine = fine;
                    self.sets[at].fast_gain = self.any(3);
                }
            }
        } else if self.form.offsets > 0 {
            // (The same numbers for all blocks and channels, so that it is the sound that it is when they are told once.)
            let is_new = is_first || self.wide.is_multiple_of(2) || self.says[1..].contains(&true);
            if !is_first {
                self.pen.flag(is_new);
            }
            if is_new {
                self.pen.put(self.coarse, 6);
                for _ in 0..if self.form.offsets == 1 { 1 } else { self.used().len() } {
                    self.pen.put(self.sets[0].fine, 4);
                }
            }
        }
        if is_enhanced {
            // (Every block tells them or none does: `FFmpeg` keeps those of the block before, where the standard goes back to the usual.)
            let is_told = gains && self.pen.flag(true);
            for at in self.used() {
                self.sets[at].fast_gain = if is_told { self.any(3) } else { 4 };
            }
            if matches!(self.form.role, Role::Main | Role::Other) {
                self.maybe(10);
            }
        }
        if self.coupling.is_on {
            let is_told = !self.coupling.has_leaks || self.lot.one_of(3);
            if !is_enhanced || self.coupling.has_leaks {
                self.pen.flag(is_told);
            }
            self.coupling.has_leaks = true;
            if is_told {
                self.coupling.leaks = (self.any(3), self.any(3));
            }
        }
    }

    fn changes(&mut self, is_first: bool) {
        let is_told = self.lot.one_of(3);
        if !self.pen.flag(is_told) {
            return;
        }
        let used: Vec<usize> = self.used().into_iter().filter(|own| *own != LOW).collect();
        let codes: Vec<usize> = used
            .iter()
            // (As before is not said of none: `FFmpeg` takes those from before that.)
            .map(|at| {
                // (`FFmpeg` counts the shared channel's bands from its own first, the standard from the first of all.)
                if *at == SHARED {
                    return 2;
                }
                let least = usize::from(is_first || self.sets[*at].changes.is_empty());
                least + self.lot.below(3 - least)
            })
            .collect();
        for own in &codes {
            self.pen.put(*own, 2);
        }
        for (at, code) in used.into_iter().zip(codes) {
            match code {
                0 => {}
                1 => {
                    let count = 1 + self.lot.below(8);
                    self.pen.put(count - 1, 3);
                    let changes = (0..count).map(|_| {
                        let skip = self.lot.below(3);
                        let bands = self.lot.below(4);
                        let code = self.lot.below(8);
                        self.pen.put(skip, 5);
                        self.pen.put(bands, 4);
                        self.pen.put(code, 3);
                        Change { skip, bands, code: u8::try_from(code).unwrap() }
                    });
                    self.sets[at].changes = changes.collect();
                }
                _ => self.sets[at].changes.clear(),
            }
        }
    }

    fn numbers(&mut self, is_first: bool) -> Option<()> {
        let model = Model::new(self.model);
        for at in self.used() {
            let leaks = self.coupling.leaks;
            let leak = |own: usize| i32::try_from(own * 256 + 768).unwrap();
            let set = &mut self.sets[at];
            if set.is_hybrid && !is_first {
                continue;
            }
            if self.form.is_empty {
                // (Then no number is stored, whatever would be found: 6.2.2.1.)
                set.kinds = [0; 256];
                continue;
            }
            let small = |own: usize| i32::try_from(own).unwrap();
            let own = Own {
                exponents: &set.exponents,
                from: set.from,
                to: set.to,
                rate: (self.form.rate, self.form.is_half),
                fast_gain: u8::try_from(set.fast_gain).unwrap(),
                offset: ((small(self.coarse) - 15) * 16 + small(set.fine)) * 4,
                leaks: (at == SHARED).then_some((leak(leaks.0), leak(leaks.1))),
                changes: &set.changes,
            };
            allocate(&model, &own, if set.is_hybrid { &HYBRID } else { &PLAIN }, &mut set.kinds);
            // (`FFmpeg` puts noise there, whatever the stream says.)
            if set.is_hybrid && set.kinds[set.from..set.to].contains(&0) {
                return None;
            }
        }
        self.left = [0; 3];
        let mut has_shared = false;
        for at in 0..self.full() {
            self.numbers_of(at, is_first);
            if self.coupling.is_on && self.coupling.channels[at] && !has_shared {
                has_shared = true;
                self.numbers_of(SHARED, is_first);
            }
        }
        if self.form.has_low {
            self.numbers_of(LOW, is_first);
        }
        Some(())
    }

    fn numbers_of(&mut self, at: usize, is_first: bool) {
        let set = &self.sets[at];
        let kinds: Vec<usize> =
            set.kinds[set.from..set.to].iter().map(|own| (*own).into()).collect();
        if set.is_hybrid {
            if is_first {
                self.hybrid(&kinds);
            }
            return;
        }
        for kind in kinds {
            match kind {
                0 => {}
                1 | 2 | 4 => {
                    let (group, codes, count, long) =
                        [(0, 27, 3, 5), (1, 125, 3, 7), (2, 121, 2, 7)][kind / 2];
                    if self.left[group] == 0 {
                        self.left[group] = count;
                        self.pen.put(self.lot.below(codes), long);
                    }
                    self.left[group] -= 1;
                }
                3 => self.pen.put(self.lot.below(7), 3),
                5 => self.pen.put(self.lot.below(15), 4),
                _ => _ = self.any([5, 6, 7, 8, 9, 10, 11, 12, 14, 16][kind - 6]),
            }
        }
    }

    fn hybrid(&mut self, kinds: &[usize]) {
        let mode = self.any(2);
        let end = if mode < 2 { 12 } else { 17 };
        let has = |own: usize| mode > 0 && (8..end).contains(&own);
        let mut gains = Vec::new();
        let count = kinds.iter().filter(|own| has(**own)).count();
        for _ in 0..if mode == 3 { count.div_ceil(3) } else { count } {
            if mode == 3 {
                let own = self.lot.below(27);
                self.pen.put(own, 5);
                gains.extend([own / 9, own / 3 % 3, own % 3]);
            } else {
                gains.push(self.any(1) * mode);
            }
        }
        let mut gains = gains.into_iter();
        for kind in kinds {
            if *kind < 8 {
                self.any([2, 3, 4, 5, 7, 8, 9][kind - 1]);
                continue;
            }
            let long = [3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16][kind - 8];
            let gain = if has(*kind) { gains.next().unwrap() } else { 0 };
            for _ in 0..6 {
                let own = self.any(long - gain);
                if gain > 0 && own == 1 << (long - gain - 1) {
                    self.any(if gain == 1 { long - 1 } else { long });
                }
            }
        }
    }

    /// Fills up a frame that is long enough, and says how long it is.
    fn end(self) -> Option<Vec<u8>> {
        let mut bytes = self.pen.bytes();
        let least = bytes.len() + 4;
        if self.form.is_enhanced {
            let words = least.div_ceil(2) + self.lot.below(3);
            if words > 2048 {
                return None;
            }
            bytes.resize(words * 2, 0);
            let head = usize::from(bytes[2]) << 8 & 0xF800 | (words - 1);
            bytes[2..4].copy_from_slice(&u16::try_from(head).unwrap().to_be_bytes());
        } else {
            let size = |own: usize| {
                let speed = SPEEDS[own / 2];
                2 * match self.form.rate {
                    0 => speed * 2,
                    1 => speed * 320 / 147 + own % 2,
                    _ => speed * 3,
                }
            };
            let code = (0..38).find(|own| size(*own) >= least)?;
            bytes.resize(size(code), 0);
            bytes[4] |= u8::try_from(code).unwrap();
        }
        let count = bytes.len();
        let own = sum(&bytes[2..count - 2]) ^ u16::from(!self.form.is_sum_right);
        bytes[count - 2..].copy_from_slice(&own.to_be_bytes());
        Some(bytes)
    }
}

pub(crate) fn sum(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |sum, own| {
        (0..8)
            .rev()
            .map(|at| own >> at & 1 == 1)
            .fold(sum, |sum: u16, own| sum << 1 ^ if (sum >> 15 == 1) == own { 0 } else { 0x8005 })
    })
}

/// What `FFmpeg` makes of a stream.
pub(crate) fn theirs(name: &str, stream: &[u8], is_enhanced: bool) -> Vec<f32> {
    let path = format!("{}/ac3-{}-{name}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::write(&path, stream).unwrap();
    let kind = if is_enhanced { "eac3" } else { "ac3" };
    let own = Command::new("ffmpeg")
        .args(["-v", "error", "-drc_scale", "1", "-c:a", kind, "-f", kind, "-i", &path])
        .args(["-f", "f32le", "-"])
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(own.status.success(), "{}", String::from_utf8_lossy(&own.stderr));
    own.stdout.as_chunks::<4>().0.iter().map(|own| f32::from_le_bytes(*own)).collect()
}
