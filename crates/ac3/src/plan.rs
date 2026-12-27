//! What all blocks of a frame of Enhanced AC-3 have together (ETSI TS 102 366, E.1.2.3).

use crate::bits::Bits;
use crate::header::{BLOCKS, Header};
use crate::sound::{FULL, LOW, SETS, SHARED};

/// How finely exponents are stored in each block of a frame, for a code of five bits: 0 for as before, 1 for one of each, 2 for one of
/// two and 3 for one of four.
///
/// The standard has a table of all 32 (E.1.9). It is this rule: each bit says whether a block but the first has new ones, and the more
/// blocks have the same, the finer they are.
fn strategies(code: u8) -> [u8; BLOCKS] {
    let mut to = [0; BLOCKS];
    let mut code = code | 1 << 5;
    let mut same = 0u8;
    for to in to.iter_mut().rev() {
        same = same.wrapping_add(1);
        if code & 1 == 1 {
            *to = match same {
                1 => 3,
                2 | 3 => 2,
                _ => 1,
            };
            same = 0;
        }
        code = code.wrapping_shr(1);
    }
    to
}

/// How often it is said how much more is stored than has to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Offsets {
    /// Once for the frame: the coarse and the fine one.
    Once(u8, u8),
    /// For each block, one for all channels.
    Block,
    /// And one for each channel.
    Channel,
}

/// Which blocks say something themselves.
#[derive(Clone, Copy, Debug, Default)]
#[expect(clippy::struct_excessive_bools, reason = "as many flags as the frame has")]
pub(crate) struct Told {
    pub(crate) switches: bool,
    pub(crate) noise: bool,
    pub(crate) model: bool,
    pub(crate) gains: bool,
    pub(crate) changes: bool,
    pub(crate) skips: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Plan {
    pub(crate) told: Told,
    pub(crate) offsets: Offsets,
    /// How the exponents of each set are stored in each block.
    pub(crate) strategies: [[u8; BLOCKS]; SETS],
    /// Whether a block says how channels are coupled, and whether they are.
    pub(crate) says_coupling: [bool; BLOCKS],
    pub(crate) is_coupled: [bool; BLOCKS],
    /// The numbers of all six blocks are stored in the first.
    pub(crate) is_hybrid: [bool; SETS],
    /// By how much waves are softened where they were continued from lower ones.
    pub(crate) softened: [Option<u8>; FULL],
}

impl Plan {
    /// `None` if it has a code that means nothing.
    pub(crate) fn read(header: &Header, bits: &mut Bits<'_>) -> Option<Self> {
        let is_whole = header.blocks == BLOCKS;
        let is_each = !is_whole || bits.flag();
        let may_be_hybrid = is_whole && bits.flag();
        let offsets = match bits.read(2) {
            0 => Offsets::Once(0, 0),
            1 => Offsets::Block,
            2 => Offsets::Channel,
            _ => return None,
        };
        let has_repairs = bits.flag();
        let told = Told {
            switches: bits.flag(),
            noise: bits.flag(),
            model: bits.flag(),
            gains: bits.flag(),
            changes: bits.flag(),
            skips: bits.flag(),
        };
        let is_softened = bits.flag();
        let mut own = Self {
            told,
            offsets,
            strategies: [[0; BLOCKS]; SETS],
            says_coupling: [false; BLOCKS],
            is_coupled: [false; BLOCKS],
            is_hybrid: [false; SETS],
            softened: [None; FULL],
        };
        if header.mode > 1 {
            let mut is_coupled = false;
            let both = own.says_coupling.iter_mut().zip(&mut own.is_coupled);
            for (at, (says, to)) in both.take(header.blocks).enumerate() {
                *says = at == 0 || bits.flag();
                if *says {
                    is_coupled = bits.flag();
                }
                *to = is_coupled;
            }
        }
        own.exponents(header, bits, is_each);
        if may_be_hybrid {
            own.hybrid(header, bits);
        }
        if offsets == Offsets::Once(0, 0) {
            own.offsets = Offsets::Once(bits.small(6), bits.small(4));
        }
        if has_repairs {
            // (Where a loud sound begins, and how long a sound before it could be put in the place of what is heard too early.)
            for _ in 0..header.full() {
                let is_repaired = bits.flag();
                bits.skip(if is_repaired { 18 } else { 0 });
            }
        }
        if is_softened {
            for to in own.softened.iter_mut().take(header.full()) {
                *to = bits.flag().then(|| bits.small(5));
            }
        }
        if header.blocks > 1 && bits.flag() {
            // Where each block but the first begins: in so many bits as the frame's words need, and four more.
            let words = header.size.wrapping_shr(1);
            let long = words.next_power_of_two().trailing_zeros().saturating_add(4);
            let long = usize::try_from(long).unwrap_or(0);
            bits.skip(header.blocks.saturating_sub(1).saturating_mul(long));
        }
        Some(own)
    }

    fn exponents(&mut self, header: &Header, bits: &mut Bits<'_>, is_each: bool) {
        let [first, second, third, fourth, fifth, low, shared] = &mut self.strategies;
        let mut full = [first, second, third, fourth, fifth];
        if is_each {
            for (at, is_coupled) in self.is_coupled.iter().enumerate().take(header.blocks) {
                if let Some(to) = shared.get_mut(at).filter(|_| *is_coupled) {
                    *to = bits.small(2);
                }
                for to in full.iter_mut().take(header.full()).filter_map(|own| own.get_mut(at)) {
                    *to = bits.small(2);
                }
            }
        } else {
            let mut all = || strategies(bits.small(5));
            if self.is_coupled.contains(&true) {
                *shared = all();
            }
            for to in full.iter_mut().take(header.full()) {
                **to = all();
            }
        }
        if header.has_low {
            for to in low.iter_mut().take(header.blocks) {
                *to = bits.small(1);
            }
        }
        // (And how those would be who make AC-3 of it.)
        if header.is_first_kind && (header.blocks == BLOCKS || bits.flag()) {
            bits.skip(header.full().saturating_mul(5));
        }
    }

    /// Only channels whose exponents are the same in all blocks can have all six blocks' numbers at once.
    fn hybrid(&mut self, header: &Header, bits: &mut Bits<'_>) {
        let is_once = |own: Option<&[u8; BLOCKS]>| {
            own.is_some_and(|own| own.iter().skip(1).all(|own| *own == 0) && !own.starts_with(&[0]))
        };
        let is_all = self.is_coupled.iter().all(|own| *own)
            && !self.says_coupling.iter().skip(1).any(|own| *own);
        let shared = [SHARED].into_iter().filter(|_| is_all);
        let low = [LOW].into_iter().filter(|_| header.has_low);
        for at in shared.chain(0..header.full()).chain(low) {
            if is_once(self.strategies.get(at)) {
                let own = bits.flag();
                if let Some(to) = self.is_hybrid.get_mut(at) {
                    *to = own;
                }
            }
        }
    }
}
