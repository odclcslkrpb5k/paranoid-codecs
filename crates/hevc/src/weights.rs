//! How much each picture counts where a block is made of others (§7.3.6.3).

use crate::Error;
use crate::bits::Bits;
use crate::sets::Sequence;
use crate::slice::MOST;

/// By what samples are multiplied, in parts of a power of two, and what is added then, in steps of a sample's own depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Weight {
    pub by: i16,
    pub more: i16,
}

/// The weights of a slice.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Weights {
    /// The powers of two, for light and for colours.
    pub shifts: [u32; 2],
    /// For each list and each picture in it: of light and both colours.
    pub all: [[[Weight; 3]; MOST]; 2],
}

impl Weights {
    pub(crate) fn read(
        bits: &mut Bits<'_>,
        sequence: &Sequence,
        counts: &[usize; 2],
    ) -> Result<Self, Error> {
        let format = sequence.format;
        let wrong = "a weight";
        let light = bits.most(7, wrong)?;
        let mut colour = light;
        if !format.grey {
            let more = bits.signed((-7, 7), wrong)?;
            let own = light.checked_add_signed(more).filter(|own| *own <= 7);
            colour = own.ok_or(Error::Corrupt(wrong))?;
        }
        // What is added is of 8 bits, or of all that a sample has.
        let half = |depth: u8| {
            let depth = if sequence.range.fine_weights { depth } else { 8 };
            1i32.wrapping_shl(u32::from(depth).wrapping_sub(1))
        };
        let halves = [half(format.depth), half(format.colour_depth)];
        let one = |shift: u32| Weight { by: 1i16.wrapping_shl(shift), more: 0 };
        let usual = [one(light), one(colour), one(colour)];
        // (What is of 8 bits is made as deep as samples are.)
        let up = |depth: u8| {
            if sequence.range.fine_weights { 0 } else { u32::from(depth).wrapping_sub(8) }
        };
        let ups = [up(format.depth), up(format.colour_depth)];
        let mut all = [[usual; MOST]; 2];
        for (list, &count) in all.iter_mut().zip(counts) {
            let mut said = [(false, false); MOST];
            for slot in said.iter_mut().take(count) {
                slot.0 = bits.flag()?;
            }
            for slot in said.iter_mut().take(if format.grey { 0 } else { count }) {
                slot.1 = bits.flag()?;
            }
            for ([own, colours @ ..], said) in list.iter_mut().zip(said).take(count) {
                if said.0 {
                    own.by = own.by.wrapping_add(small(bits.signed((-128, 127), wrong)?));
                    let most = halves[0].wrapping_sub(1);
                    own.more = small(
                        bits.signed((halves[0].wrapping_neg(), most), wrong)?.wrapping_shl(ups[0]),
                    );
                }
                for own in colours.iter_mut().take(if said.1 { 2 } else { 0 }) {
                    own.by = own.by.wrapping_add(small(bits.signed((-128, 127), wrong)?));
                    let half = halves[1];
                    let far = half.wrapping_mul(4);
                    let more = bits.signed((far.wrapping_neg(), far.wrapping_sub(1)), wrong)?;
                    // (§7.4.7.3: it is told as what differs from what the weight alone would change of the middle.)
                    let less = half.wrapping_mul(own.by.into()).wrapping_shr(colour);
                    let more = half.wrapping_add(more).wrapping_sub(less);
                    own.more = small(
                        more.max(half.wrapping_neg())
                            .min(half.wrapping_sub(1))
                            .wrapping_shl(ups[1]),
                    );
                }
            }
        }
        Ok(Self { shifts: [light, colour], all })
    }
}

fn small(own: i32) -> i16 {
    i16::try_from(own).unwrap_or(0)
}
