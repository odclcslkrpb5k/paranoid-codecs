//! Puts numbers that come again and again into one code (appendix F of `GIF89a`).

use crate::{Error, many, put, reserve};

/// The longest code, and how many there are then.
const LONGEST: u32 = 12;
const CODES: u32 = 1 << LONGEST;
/// Places where a chain is looked for: twice as many as there can be, so that few are in the way of others. And how many bits tell one.
const PLACES: usize = 1 << PLACES_BITS;
const PLACES_BITS: u32 = 13;
/// How many bytes a piece has at the most.
const PIECE: usize = 255;

/// Writes codes, the first bit lowest, and bytes in pieces that say how many they have.
struct Codes<'a> {
    to: &'a mut Vec<u8>,
    own: u32,
    count: u32,
    piece: [u8; PIECE],
    used: usize,
}

impl Codes<'_> {
    fn put(&mut self, code: u32, long: u32) -> Result<(), Error> {
        self.own |= code.wrapping_shl(self.count);
        self.count = self.count.saturating_add(long);
        while self.count >= 8 {
            self.byte()?;
        }
        Ok(())
    }

    fn byte(&mut self) -> Result<(), Error> {
        if let Some(to) = self.piece.get_mut(self.used) {
            *to = self.own.to_le_bytes()[0];
        }
        self.used = self.used.saturating_add(1);
        self.own = self.own.wrapping_shr(8);
        self.count = self.count.saturating_sub(8);
        if self.used == PIECE { self.flush() } else { Ok(()) }
    }

    fn flush(&mut self) -> Result<(), Error> {
        let own = self.piece.get(..self.used).unwrap_or_default();
        if !own.is_empty() {
            put(self.to, &[u8::try_from(own.len()).unwrap_or(0)])?;
            put(self.to, own)?;
        }
        self.used = 0;
        Ok(())
    }
}

/// Writes numbers of so many bits, 2 to 8.
pub(crate) fn write(numbers: &[u8], bits: u8, to: &mut Vec<u8>) -> Result<(), Error> {
    let clear = 1u32.wrapping_shl(bits.into());
    let end = clear.saturating_add(1);
    put(to, &[bits])?;
    reserve(to, numbers.len() / 4)?;
    let mut codes = Codes { to, own: 0, count: 0, piece: [0; PIECE], used: 0 };
    // Each chain is another with one number more: these two and one more, as one number, or 0 for a free place; and the chain's code.
    let mut places = many(PLACES, (0u32, 0u32))?;
    let (mut next, mut long) = (end.saturating_add(1), u32::from(bits).saturating_add(1));
    codes.put(clear, long)?;
    let mut chain: Option<u32> = None;
    for own in numbers {
        let Some(before) = chain else {
            chain = Some((*own).into());
            continue;
        };
        let key = (before.wrapping_shl(8) | u32::from(*own)).saturating_add(1);
        // (An odd number, about 2^32 divided by the golden ratio, which spreads them.)
        let from = key.wrapping_mul(0x9E37_79B1).wrapping_shr(32u32.wrapping_sub(PLACES_BITS));
        let mut at = usize::try_from(from).unwrap_or(0);
        let place = loop {
            match places.get_mut(at % PLACES) {
                Some(place) if place.0 != 0 && place.0 != key => at = at.wrapping_add(1),
                place => break place,
            }
        };
        let Some(place) = place else { break };
        if place.0 == key {
            chain = Some(place.1);
            continue;
        }
        codes.put(before, long)?;
        chain = Some((*own).into());
        if next == CODES {
            // All are used: begin anew.
            codes.put(clear, long)?;
            places.fill((0, 0));
            (next, long) = (end.saturating_add(1), u32::from(bits).saturating_add(1));
            continue;
        }
        *place = (key, next);
        // (The reader knows each chain one code later than it is made here.)
        if next == 1u32.wrapping_shl(long) {
            long = long.saturating_add(1);
        }
        next = next.saturating_add(1);
    }
    if let Some(last) = chain {
        codes.put(last, long)?;
        if next == 1u32.wrapping_shl(long) && long < LONGEST {
            long = long.saturating_add(1);
        }
    }
    codes.put(end, long)?;
    if codes.count > 0 {
        codes.byte()?;
    }
    codes.flush()?;
    put(codes.to, &[0])
}
