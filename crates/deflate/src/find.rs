//! Looks for bytes that were there before.

use crate::ways::{Block, MOST};
use crate::{Effort, Error, reserve};

/// How far back deflate can look, and its mask.
const BACK: usize = 1 << 15;
const MASK: usize = BACK - 1;
/// How many bytes are kept: places in them have 16 bits.
const KEPT: usize = 65_535;
/// How many bytes have to be there after a place, if more may come: the longest repeat, one place later, and what is looked up at its end.
const AHEAD: usize = MOST + 4;
/// Bits of what is made of four bytes, and of three.
const FOUR: u32 = 15;
const THREE: u32 = 12;
/// How far back three bytes may be: further, they take as many bits as they do alone.
const NEAR: usize = 4096;
/// Bytes that are compared for one more place to look at: long ones that are almost the same take time too.
const PER_PLACE: usize = 32;

/// How long to look.
#[derive(Clone, Copy)]
struct Ways {
    /// Places at the most;
    places: usize,
    /// what is long enough to look no further;
    enough: usize,
    /// and what is so long that the next byte is not tried as well, for something longer.
    lazy: usize,
}

/// Something that was there before: how long it is, and how far back.
#[derive(Clone, Copy, Default)]
struct Found {
    long: usize,
    back: usize,
}

pub(crate) struct Finder {
    ways: Ways,
    /// The bytes that can be looked back to, and those that are still to be done from `at` on.
    data: Vec<u8>,
    at: usize,
    /// Where four bytes, or three, were last, by what is made of them; and where they were before that. 0 is nowhere.
    fours: Vec<u16>,
    threes: Vec<u16>,
    before: Vec<u16>,
    /// What was found for the byte before `at`, which is not written yet.
    kept: Option<Found>,
}

/// How many bytes are the same from the first on.
#[inline]
fn same(one: &[u8], two: &[u8]) -> usize {
    let mut own = 0usize;
    for (one, two) in one.as_chunks::<8>().0.iter().zip(two.as_chunks::<8>().0) {
        let other = u64::from_le_bytes(*one) ^ u64::from_le_bytes(*two);
        if other != 0 {
            let more = usize::try_from(other.trailing_zeros().wrapping_shr(3)).unwrap_or(0);
            return own.wrapping_add(more);
        }
        own = own.wrapping_add(8);
    }
    let rest = |all: &[u8]| -> [u8; 8] {
        let mut to = [0; 8];
        to.iter_mut().zip(all.get(own..).unwrap_or_default()).for_each(|(to, own)| *to = *own);
        to
    };
    let ends = one.len().min(two.len());
    let other = u64::from_le_bytes(rest(one)) ^ u64::from_le_bytes(rest(two));
    let more = usize::try_from(other.trailing_zeros().wrapping_shr(3)).unwrap_or(0);
    own.wrapping_add(more).min(ends)
}

/// Makes a number of so many bits of four bytes: by a number that is odd, and about 2^32 divided by the golden ratio.
#[inline]
fn mixed(own: u32, bits: u32) -> usize {
    let own = own.wrapping_mul(0x9E37_79B1).wrapping_shr(32u32.wrapping_sub(bits));
    usize::try_from(own).unwrap_or(0)
}

fn zeros(count: usize) -> Result<Vec<u16>, Error> {
    let mut own = Vec::new();
    reserve(&mut own, count)?;
    own.resize(count, 0);
    Ok(own)
}

impl Finder {
    pub(crate) fn new(effort: Effort) -> Result<Self, Error> {
        let ways = match effort {
            Effort::Fast => Ways { places: 6, enough: 32, lazy: 0 },
            Effort::Normal => Ways { places: 48, enough: 128, lazy: 32 },
            Effort::Small => Ways { places: 1024, enough: MOST, lazy: MOST },
        };
        let mut data = Vec::new();
        reserve(&mut data, KEPT)?;
        let fours = zeros(1usize.wrapping_shl(FOUR))?;
        let threes = zeros(1usize.wrapping_shl(THREE))?;
        Ok(Self { ways, data, at: 0, fours, threes, before: zeros(BACK)?, kept: None })
    }

    /// Takes as many bytes as there is room for, and says how many: at least one, if [`Finder::steps`] was called before.
    pub(crate) fn fill(&mut self, from: &[u8]) -> usize {
        if self.data.len() >= KEPT {
            self.forget();
        }
        let count = KEPT.saturating_sub(self.data.len()).min(from.len());
        if self.data.capacity().saturating_sub(self.data.len()) >= count {
            self.data.extend_from_slice(from.get(..count).unwrap_or_default());
        }
        count
    }

    /// Forgets the bytes that are too far back.
    fn forget(&mut self) {
        if let Some((to, from)) = self.data.split_at_mut_checked(BACK) {
            to.iter_mut().zip(from).for_each(|(to, own)| *to = *own);
        }
        self.data.truncate(self.data.len().saturating_sub(BACK));
        self.at = self.at.saturating_sub(BACK);
        for own in [&mut self.fours, &mut self.threes, &mut self.before] {
            for own in own.iter_mut() {
                *own = own.saturating_sub(0x8000);
            }
        }
    }

    /// Remembers the place, and gives the last one before it with the same four bytes, and with the same three; 0 is none.
    #[inline]
    fn remember(&mut self, at: usize) -> (usize, usize) {
        let Some(own) = self.data.get(at..).and_then(|own| own.first_chunk::<4>()) else {
            return (0, 0);
        };
        let own = u32::from_le_bytes(*own);
        let place = u16::try_from(at).unwrap_or(0);
        let mut last = (0, 0);
        if let Some(to) = self.fours.get_mut(mixed(own, FOUR)) {
            last.0 = usize::from(*to);
            if let Some(before) = self.before.get_mut(at & MASK) {
                *before = *to;
            }
            *to = place;
        }
        if let Some(to) = self.threes.get_mut(mixed(own.wrapping_shl(8), THREE)) {
            last.1 = usize::from(*to);
            *to = place;
        }
        last
    }

    /// Looks for the longest that is there before, and longer than `least`.
    #[inline]
    fn find(&self, at: usize, (four, three): (usize, usize), least: usize) -> Found {
        let mut best = Found { long: least, back: 0 };
        let Some(own) = self.data.get(at..) else { return Found::default() };
        let own = own.get(..MOST).unwrap_or(own);
        if best.long < 3 && three > 0 && at.wrapping_sub(three) <= NEAR {
            let long = self.data.get(three..).map_or(0, |two| same(own, two));
            if long >= 3 {
                best = Found { long, back: at.wrapping_sub(three) };
            }
        }
        let mut place = four;
        let mut left = self.ways.places;
        while place > 0 && place < at && at.wrapping_sub(place) <= BACK && best.long < own.len() {
            let two = self.data.get(place..).unwrap_or_default();
            // (Only what is the same where the best one ended can be longer.)
            let mut cost = 1usize;
            if two.get(best.long) == own.get(best.long) {
                let long = same(own, two);
                cost = cost.wrapping_add(long.wrapping_div(PER_PLACE));
                if long > best.long && long >= 3 {
                    best = Found { long, back: at.wrapping_sub(place) };
                    if long >= self.ways.enough {
                        break;
                    }
                }
            }
            left = left.saturating_sub(cost);
            if left == 0 {
                break;
            }
            let next = self.before.get(place & MASK).copied().map_or(0, usize::from);
            // (What was there before is before it: else it is from bytes that are forgotten.)
            if next >= place {
                break;
            }
            place = next;
        }
        if best.back == 0 { Found::default() } else { best }
    }

    /// Puts steps in a block, until it is full: `true`, and there may be more. If more bytes may come it leaves some.
    pub(crate) fn steps(&mut self, is_last: bool, to: &mut Block) -> bool {
        let ahead = if is_last { 1 } else { AHEAD };
        while !to.is_full() {
            if self.data.len().saturating_sub(self.at) < ahead {
                if is_last {
                    self.last(to);
                }
                return false;
            }
            self.step(to);
        }
        true
    }

    /// Writes what was kept for the byte before the end.
    fn last(&mut self, to: &mut Block) {
        if self.kept.take().is_some()
            && let Some(own) = self.data.get(self.at.wrapping_sub(1))
        {
            to.byte(*own);
        }
    }

    /// Looks at one byte.
    #[inline]
    fn step(&mut self, to: &mut Block) {
        let at = self.at;
        let last = self.remember(at);
        let kept = self.kept.take();
        let shortest = kept.map_or(0, |own| own.long);
        let found = self.find(at, last, shortest);
        self.at = at.wrapping_add(1);
        if let Some(kept) = kept {
            if found.long > kept.long {
                // What comes one later is longer: the byte before is on its own.
                if let Some(own) = self.data.get(at.wrapping_sub(1)) {
                    to.byte(*own);
                }
            } else if kept.long >= 3 {
                self.repeat(at.wrapping_sub(1), kept, to);
                return;
            }
        }
        if found.long < 3 {
            if let Some(own) = self.data.get(at) {
                to.byte(*own);
            }
        } else if found.long < self.ways.lazy {
            self.kept = Some(found);
        } else {
            self.repeat(at, found, to);
        }
    }

    /// Writes what was found at a place, and goes on after it.
    #[inline]
    fn repeat(&mut self, from: usize, own: Found, to: &mut Block) {
        let end = from.wrapping_add(own.long);
        to.repeat(self.data.get(from..end).unwrap_or_default(), own.back);
        for at in self.at..end {
            self.remember(at);
        }
        self.at = end;
    }
}
