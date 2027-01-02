//! Finite State Entropy (RFC 8878, 4.1): how often each symbol comes, and the table of states that is made of it.

/// The most bits that a state has: of the codes for lengths.
pub(crate) const MAX_LOG: u32 = 9;
/// The most states there are.
pub(crate) const MAX_STATES: usize = 1 << MAX_LOG;
/// The most symbols of an alphabet: codes of lengths of matches are 0 to 52.
const MAX_SYMBOLS: usize = 53;

/// How often each symbol comes, of `1 << log`. -1 is less than once.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Often {
    counts: [i16; MAX_SYMBOLS],
    log: u32,
}

/// A state: the symbol that it stands for, and how the next state is found.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct State {
    pub(crate) symbol: u8,
    /// How many bits are read.
    pub(crate) bits: u8,
    /// What is added to them.
    pub(crate) base: u16,
}

/// The `count` bits, 0 to 16, from bit `at` on; zeros where there are none.
fn bits(data: &[u8], at: usize, count: u32) -> u32 {
    let rest = data.get(at / 8..).unwrap_or_default();
    let byte = |i: usize| rest.get(i).copied().unwrap_or(0);
    let word = u32::from_le_bytes([byte(0), byte(1), byte(2), 0]);
    let mask = 1u32.wrapping_shl(count).wrapping_sub(1);
    word.wrapping_shr(u32::try_from(at % 8).unwrap_or(0)) & mask
}

impl Often {
    /// One of the distributions that are given.
    pub(crate) fn given(own: &[i8], log: u32) -> Self {
        let mut counts = [0; MAX_SYMBOLS];
        for (to, from) in counts.iter_mut().zip(own) {
            *to = i16::from(*from);
        }
        Self { counts, log }
    }

    /// Reads a description (4.1.1) at the beginning of `data`; and how many bytes it has. None if it is none, of at most so
    /// many bits and symbols.
    pub(crate) fn read(data: &[u8], max_log: u32, symbols: usize) -> Option<(Self, usize)> {
        let log = bits(data, 0, 4).wrapping_add(5);
        if log > max_log.min(MAX_LOG) {
            return None;
        }
        let mut out = Self { counts: [0; MAX_SYMBOLS], log };
        let mut places = out.counts.iter_mut().take(symbols);
        let mut at = 4usize;
        // What is left to be given out.
        let mut left = 1u32.wrapping_shl(log);
        while left > 0 {
            let largest = left.wrapping_add(1);
            let width = u32::BITS.wrapping_sub(largest.leading_zeros());
            let read = bits(data, at, width);
            // So many small values take one bit less.
            let short = 1u32.wrapping_shl(width).wrapping_sub(1).wrapping_sub(largest);
            let half = 1u32.wrapping_shl(width.wrapping_sub(1));
            let low = read & half.wrapping_sub(1);
            let (value, used) = match (low < short, read < half) {
                (true, _) => (low, width.wrapping_sub(1)),
                (false, true) => (read, width),
                (false, false) => (read.wrapping_sub(short), width),
            };
            at = at.wrapping_add(usize::try_from(used).unwrap_or(0));
            let count = i16::try_from(value).ok()?.wrapping_sub(1);
            *places.next()? = count;
            left = left.checked_sub(u32::from(count.unsigned_abs()))?;
            // After one that does not come: how many more do not, up to 3, and then again.
            if count != 0 {
                continue;
            }
            loop {
                let more = bits(data, at, 2);
                at = at.wrapping_add(2);
                for _ in 0..more {
                    places.next()?;
                }
                if more < 3 {
                    break;
                }
            }
        }
        let used = at.div_ceil(8);
        (used <= data.len()).then_some((out, used))
    }

    /// How many states there are.
    pub(crate) fn states(&self) -> usize {
        1usize.wrapping_shl(self.log)
    }

    pub(crate) fn log(&self) -> u32 {
        self.log
    }

    /// The table of states: the first [`Often::states`] of them.
    pub(crate) fn table(&self) -> [State; MAX_STATES] {
        let mut out = [State::default(); MAX_STATES];
        let size = self.states();
        // Those that come less than once have one state each, from the last on.
        let mut free = size;
        for (&count, symbol) in self.counts.iter().zip(0u8..=u8::MAX) {
            if count < 0 {
                free = free.wrapping_sub(1);
                if let Some(state) = out.get_mut(free) {
                    state.symbol = symbol;
                }
            }
        }
        // The others are spread over what is free.
        let (step, mask) =
            ((size / 2).wrapping_add(size / 8).wrapping_add(3), size.wrapping_sub(1));
        let mut at = 0usize;
        for (&count, symbol) in self.counts.iter().zip(0u8..=u8::MAX) {
            for _ in 0..count.max(0) {
                if let Some(state) = out.get_mut(at) {
                    state.symbol = symbol;
                }
                // (The step has no common divisor with the size: each place comes once in `size` steps.)
                for _ in 0..size {
                    at = at.wrapping_add(step) & mask;
                    if at < free {
                        break;
                    }
                }
            }
        }
        // Of the states of a symbol, the first ones read one bit more.
        let mut next = self.counts.map(|count| u32::from(count.unsigned_abs()));
        for state in out.iter_mut().take(size) {
            if let Some(next) = next.get_mut(usize::from(state.symbol)) {
                let width = u32::BITS.wrapping_sub(next.leading_zeros()).wrapping_sub(1);
                let bits = self.log.wrapping_sub(width);
                let base = next.wrapping_shl(bits).wrapping_sub(1u32.wrapping_shl(self.log));
                state.bits = u8::try_from(bits).unwrap_or(0);
                state.base = u16::try_from(base).unwrap_or(0);
                *next = next.wrapping_add(1);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::Often;

    #[test]
    fn a_table_as_the_standard_has_it() {
        // RFC 8878, Table 21: a symbol that comes 5 times of 128.
        let mut counts = [0i8; 3];
        counts[0] = 5;
        counts[1] = 123;
        let table = Often::given(&counts, 7).table();
        let states: Vec<_> =
            table[..128].iter().filter(|s| s.symbol == 0).map(|s| (s.bits, s.base)).collect();
        assert_eq!(states, [(5, 32), (5, 64), (5, 96), (4, 0), (4, 16)]);
    }

    #[test]
    fn descriptions_that_are_none() {
        // More bits than allowed; cut short; more symbols than allowed.
        assert!(Often::read(&[2], 6, 13).is_none());
        assert!(Often::read(&[], 6, 13).is_none());
        assert!(Often::read(&[0x10, 0xFF, 0xFF], 6, 1).is_none());
    }
}
