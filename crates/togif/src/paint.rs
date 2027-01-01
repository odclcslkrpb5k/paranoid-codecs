//! A picture in the colours that were chosen.

use crate::choice::Near;
use crate::{CLEAR, Error, Pixel, many, put};

/// Colours at the most.
pub(crate) const MOST: usize = 256;

/// Colours, and how many there are.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Palette {
    pub(crate) all: [[u8; 3]; MOST],
    pub(crate) count: usize,
}

impl Palette {
    /// How many bits their numbers have.
    pub(crate) fn bits(&self) -> u8 {
        let most = u8::try_from(self.count.saturating_sub(1)).unwrap_or(255);
        8u8.saturating_sub(u8::try_from(most.leading_zeros()).unwrap_or(0)).max(1)
    }

    /// Writes as many as there are numbers of its bits.
    pub(crate) fn write(&self, to: &mut Vec<u8>) -> Result<(), Error> {
        let count = 1usize.wrapping_shl(self.bits().into());
        put(to, self.all.get(..count).unwrap_or_default().as_flattened())
    }
}

/// How much a pixel lacks of each colour, in sixteenths.
type Lack = [i32; 3];

fn add(to: Option<&mut Lack>, own: Lack, times: i32) {
    if let Some(to) = to {
        for (to, own) in to.iter_mut().zip(own) {
            *to = to.saturating_add(own.saturating_mul(times));
        }
    }
}

/// Writes the number of each pixel's colour: the nearest, or, with dots, the nearest to what it is with what the pixels around it lack (Floyd and Steinberg).
pub(crate) fn paint(
    own: &[Pixel],
    wide: usize,
    is_dithered: bool,
    near: &mut Near,
    to: &mut Vec<u8>,
) -> Result<(), Error> {
    if !is_dithered {
        to.extend(own.iter().map(|own| near.find([own[0], own[1], own[2]]).0));
        return Ok(());
    }
    // What this line lacks, and the next one, with a place more at each end.
    let mut lacks =
        [many(wide.saturating_add(2), [0i32; 3])?, many(wide.saturating_add(2), [0; 3])?];
    let mut numbers = many(wide, 0u8)?;
    for (line, own) in (0..usize::MAX).zip(own.chunks_exact(wide.max(1))) {
        let [here, below] = &mut lacks;
        // Each second line goes back, so that dots make no stripes.
        let is_back = line & 1 == 1;
        for step in 0..wide {
            let at = if is_back { wide.saturating_sub(step).saturating_sub(1) } else { step };
            let (Some(own), Some(number)) = (own.get(at), numbers.get_mut(at)) else { break };
            if *own == CLEAR {
                continue;
            }
            let lack = here.get(at.saturating_add(1)).copied().unwrap_or_default();
            let mut wanted = [0u8; 3];
            for ((to, own), lack) in wanted.iter_mut().zip(own).zip(lack) {
                let sum = i32::from(*own).saturating_add(lack.saturating_add(8).wrapping_shr(4));
                *to = u8::try_from(sum.clamp(0, 255)).unwrap_or(0);
            }
            let (own, colour) = near.find(wanted);
            *number = own;
            let mut left = [0i32; 3];
            for ((to, own), colour) in left.iter_mut().zip(wanted).zip(colour) {
                *to = i32::from(own).saturating_sub(colour.into());
            }
            // (Places are one further than pixels.)
            let (before, after) = (at, at.saturating_add(2));
            let (ahead, behind) = if is_back { (before, after) } else { (after, before) };
            add(here.get_mut(ahead), left, 7);
            add(below.get_mut(behind), left, 3);
            add(below.get_mut(at.saturating_add(1)), left, 5);
            add(below.get_mut(ahead), left, 1);
        }
        to.extend_from_slice(&numbers);
        here.fill([0; 3]);
        lacks.swap(0, 1);
    }
    Ok(())
}
