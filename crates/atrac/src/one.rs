//! ATRAC, the sound of `MiniDiscs`: 212 bytes for 512 samples of a channel. Three bands, of 128, 128 and 256 lines, which each are one long block or blocks of 32.

use crate::OutOfMemory;
use crate::bits::Bits;
use crate::wave::{Join, Waves, level, single};
use std::f64::consts::PI;

/// Bytes of a channel's part of a frame.
pub(crate) const SIZE: usize = 212;
/// Samples of it.
pub(crate) const SAMPLES: usize = 512;
/// Lines of a short block; and how many samples two blocks have in common.
const SHORT: usize = 32;
/// Samples of that that are told in a block's middle: the others are the same backwards.
const SEAM: usize = SHORT / 2;
/// Samples of the lower bands, for a frame.
const LOW: usize = 128;
/// Samples of the highest band, for a frame.
const HIGH: usize = 256;
/// How many samples later the highest band comes than the others: they go through one more filter.
const LATER: usize = 39;

/// Parts of the bands, each with a size of its words and a level: how many lines each has, of four that follow each other in the lower two bands, and of
/// eight in the highest one. Short blocks have one of the four each, or of the eight.
const PARTS: [&[usize]; 3] = [&[8, 4, 8, 6, 6], &[6, 7, 9, 10], &[12, 20]];
/// How many parts there are at the most.
const MOST: usize = 52;
/// How many parts a frame tells of, by its number.
const TOLD: [usize; 8] = [20, 28, 32, 36, 40, 44, 48, MOST];

/// What all channels need.
#[derive(Clone, Debug)]
pub(crate) struct Tables {
    short: Waves<SHORT>,
    low: Waves<LOW>,
    high: Waves<HIGH>,
    /// How a block begins where the one before it ends.
    slope: [f32; SHORT],
}

impl Tables {
    pub(crate) fn new() -> Result<Self, OutOfMemory> {
        let mut slope = [0.0; SHORT];
        for (to, at) in slope.iter_mut().zip(0u32..) {
            *to = single(((f64::from(at) + 0.5) * PI / 64.0).sin());
        }
        Ok(Self { short: Waves::new()?, low: Waves::new()?, high: Waves::new()?, slope })
    }

    /// Adds the end of the last block, which it takes away, and the beginning of the next one.
    fn seam(&self, last: &mut [f32; SEAM], next: &[f32], to: &mut [f32]) {
        let begins =
            next.iter().take(SEAM).rev().map(|own| -own).chain(next.iter().take(SEAM).copied());
        let ends = last.iter().chain(last.iter().rev());
        let slopes = self.slope.iter().zip(self.slope.iter().rev());
        for (((to, own), last), (up, down)) in to.iter_mut().zip(begins).zip(ends).zip(slopes) {
            *to = own * up + last * down;
        }
        for (to, own) in last.iter_mut().zip(next.iter().rev().take(SEAM).rev()) {
            *to = *own;
        }
    }

    /// The sound of a band.
    fn band(
        &self,
        lines: &[f32],
        is_short: bool,
        is_turned: bool,
        last: &mut [f32; SEAM],
        to: &mut [f32],
    ) {
        if is_short {
            for (lines, to) in
                lines.as_chunks::<SHORT>().0.iter().zip(to.as_chunks_mut::<SHORT>().0)
            {
                self.seam(last, &turned(&self.short, lines, is_turned), to);
            }
            return;
        }
        if lines.len() == LOW {
            self.long(&turned(&self.low, lines, is_turned), last, to);
        } else {
            self.long(&turned(&self.high, lines, is_turned), last, to);
        }
    }

    fn long(&self, own: &[f32], last: &mut [f32; SEAM], to: &mut [f32]) {
        self.seam(last, own, to);
        for (to, own) in to.iter_mut().skip(SHORT).zip(own.iter().skip(SEAM)) {
            *to = *own;
        }
    }
}

/// The higher bands have their lines backwards, as the filter turns them round.
fn turned<const N: usize>(waves: &Waves<N>, lines: &[f32], is_turned: bool) -> [f32; N] {
    if is_turned { waves.middle(lines.iter().rev()) } else { waves.middle(lines.iter()) }
}

/// A channel.
#[derive(Clone, Debug)]
pub(crate) struct Channel {
    /// The ends of the last blocks of each band.
    last: [[f32; SEAM]; 3],
    first: Join,
    second: Join,
    /// The last samples of the highest band.
    later: [f32; LATER],
}

/// The lines of a frame, and which bands have short blocks.
struct Lines {
    all: [f32; SAMPLES],
    are_short: [bool; 3],
}

impl Lines {
    /// What a frame has where nothing was stored: silence, in long blocks.
    const NEW: Self = Self { all: [0.0; SAMPLES], are_short: [false; 3] };

    /// `None` where it says what no frame can.
    fn read(unit: &[u8]) -> Option<Self> {
        let mut bits = Bits::new(unit);
        let mut own = Self::NEW;
        for (to, long) in own.are_short.iter_mut().zip([2, 2, 3]) {
            *to = match bits.read(2) {
                0 => true,
                own if own == long => false,
                _ => return None,
            };
        }
        bits.read(2);
        let count = TOLD.get(bits.count(3)).copied()?;
        // (How much of it is there twice, for discs that are damaged: what is played has been mended.)
        bits.read(5);
        let (mut sizes, mut levels) = ([0u8; MOST], [0u16; MOST]);
        for to in sizes.iter_mut().take(count) {
            // (No word has one bit.)
            let own = u8::try_from(bits.read(4)).unwrap_or(0);
            *to = if own == 0 { 0 } else { own.wrapping_add(1) };
        }
        for to in levels.iter_mut().take(count) {
            *to = bits.read(6);
        }
        let mut parts = sizes.iter().zip(&levels);
        let (low, rest) = own.all.split_at_mut(LOW);
        let (middle, high) = rest.split_at_mut(LOW);
        for ((band, is_short), all) in [low, middle, high].into_iter().zip(own.are_short).zip(PARTS)
        {
            let blocks = if band.len() == HIGH { 8usize } else { 4 };
            let mut from = 0usize;
            for long in all {
                for block in 0..blocks {
                    let Some((size, loud)) = parts.next() else { break };
                    // (Short blocks have a part of each kind; in a long one those of a kind follow each other.)
                    let at = if is_short {
                        block.wrapping_mul(SHORT).wrapping_add(from)
                    } else {
                        from.wrapping_mul(blocks).wrapping_add(block.wrapping_mul(*long))
                    };
                    if *size > 0 {
                        let most =
                            1u16.wrapping_shl(u32::from(*size).wrapping_sub(1)).wrapping_sub(1);
                        let by = level(*loud) / f32::from(most);
                        for to in band.iter_mut().skip(at).take(*long) {
                            *to = f32::from(bits.number(*size)) * by;
                        }
                    }
                }
                from = from.wrapping_add(*long);
            }
        }
        if bits.is_over() { None } else { Some(own) }
    }
}

impl Channel {
    /// Before any sound.
    pub(crate) const NEW: Self =
        Self { last: [[0.0; SEAM]; 3], first: Join::NEW, second: Join::NEW, later: [0.0; LATER] };

    /// The sound of a frame, and whether all was well with it: if not, it is as if nothing had been stored.
    pub(crate) fn frame(&mut self, tables: &Tables, unit: &[u8], to: &mut [f32; SAMPLES]) -> bool {
        let lines = Lines::read(unit);
        let is_good = lines.is_some();
        let own = lines.unwrap_or(Lines::NEW);
        let mut sound = [0f32; SAMPLES];
        let bands = [0..LOW, LOW..2 * LOW, 2 * LOW..SAMPLES];
        for (((band, is_short), last), is_turned) in
            bands.into_iter().zip(own.are_short).zip(&mut self.last).zip([false, true, true])
        {
            if let (Some(lines), Some(to)) = (own.all.get(band.clone()), sound.get_mut(band)) {
                tables.band(lines, is_short, is_turned, last, to);
            }
        }
        let (low, rest) = sound.split_at(LOW);
        let (middle, high) = rest.split_at(LOW);
        let mut both = [0f32; HIGH];
        self.first.join(low, middle.iter(), &mut both);
        self.second.join(&both, self.later.iter().chain(high), to);
        for (to, own) in self.later.iter_mut().zip(high.iter().rev().take(LATER).rev()) {
            *to = *own;
        }
        is_good
    }
}
