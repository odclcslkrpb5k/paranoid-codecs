//! What is told before the pictures (4.2): how many bits a sample has, how slices lie, and which differences of the samples around one are taken for alike.

use crate::range::{Coder, FRESH};
use crate::slice::Place;
use crate::{Colours, Error, Info, Plane, Samples, Ways, crc};

/// The most slices of a picture: `FFmpeg` writes and reads no more.
const SLICES: u32 = 1024;
/// About how many pixels a slice has if nobody says it: it takes some milliseconds, and what its contexts have to learn anew costs less than a hundredth.
const PIXELS: u32 = 1 << 18;
/// The longest side of a film.
const SIDE: u32 = 65_535;
/// Bytes that are enough for a description, whose numbers are some 40.
const RECORD: usize = 256;

/// From which size on differences of the samples around one count for the next number, of 8 bits; of samples of more bits they are as many times larger. Of the
/// five differences (3.4), the first three are between the nearest four samples, and the others to those two to the left, and two above. (Chosen by
/// measuring, among twenty: of photographs, films and drawings none was the smallest of all, and this one was never more than 1% larger than that.)
const STEPS: [&[u32]; 5] = [&[1, 4, 11, 28, 64], &[1, 4, 11, 28, 64], &[1, 8], &[1, 8], &[1]];

/// What a difference counts for, by its lowest byte.
pub(crate) type Table = [i32; 256];

#[derive(Clone, Debug)]
pub(crate) struct Setup {
    pub(crate) info: Info,
    pub(crate) slices: (u32, u32),
    pub(crate) tables: [Table; 5],
    pub(crate) contexts: usize,
}

/// From which size on, if a sample has so many bits. What is over 127 is told from what is below 0 no more, so that no step is there.
fn steps(own: &[u32], depth: u32) -> impl Iterator<Item = usize> {
    let more = depth.saturating_sub(8);
    let all = own.iter().map(move |own| own.wrapping_shl(more)).filter(|own| *own < 128);
    all.filter_map(|own| usize::try_from(own).ok())
}

/// Whether all samples of a side are in one of so many slices, if there is one for each two pixels, or four, and so on. Slices begin where they do whatever that
/// makes of colours (4.6): the last sample of an odd side is in none, if the last slice begins at an odd place.
fn fits(side: u32, count: u32, less: u8) -> bool {
    let up = |own: u32| own.div_ceil(1u32.wrapping_shl(less.into()));
    let begin = |own: u32| own.saturating_mul(side).checked_div(count).unwrap_or(0);
    let mut done = 0u32;
    for own in 0..count {
        let (from, to) = (begin(own), begin(own.saturating_add(1)));
        let start = from.wrapping_shr(less.into());
        if start > done {
            return false;
        }
        done = start.saturating_add(up(to.saturating_sub(from)));
    }
    done >= up(side)
}

impl Setup {
    pub(crate) fn new(info: Info, ways: &Ways) -> Result<Self, Error> {
        let Info { width, height, depth, colours, .. } = info;
        if width == 0 || height == 0 || width.max(height) > SIDE {
            return Err(Error::BadSize);
        }
        let is_less = matches!(colours, Colours::Yuv { across, down } if across.max(down) > 4);
        if !(8..=16).contains(&depth) || is_less {
            return Err(Error::BadKind);
        }
        let less =
            if let Colours::Yuv { across, down } = colours { (across, down) } else { (0, 0) };
        let slices = ways.slices.unwrap_or_else(|| {
            let count = width.saturating_mul(height).div_ceil(PIXELS).min(64);
            // (Lines are cut the least: what is beside a sample says the most of it.)
            let across = count.div_ceil(16).min(width);
            let down = count.div_ceil(across.max(1)).min(height);
            // (One always fits.)
            let nearest = |most: u32, side: u32, less: u8| {
                (1..=most).rev().find(|own| fits(side, *own, less)).unwrap_or(1)
            };
            (nearest(across, width, less.0), nearest(down, height, less.1))
        });
        let (across, down) = slices;
        if !(1..=width).contains(&across)
            || !(1..=height).contains(&down)
            || across.saturating_mul(down) > SLICES
            || !fits(width, across, less.0)
            || !fits(height, down, less.1)
        {
            return Err(Error::BadSlices);
        }
        let mut tables = [[0; 256]; 5];
        let mut scale = 1i32;
        for (table, own) in tables.iter_mut().zip(STEPS) {
            let (upper, lower) = table.split_at_mut(128);
            let mut count = 1i32;
            for from in steps(own, depth) {
                for to in upper.iter_mut().skip(from) {
                    *to = count.wrapping_mul(scale);
                }
                count = count.wrapping_add(1);
            }
            // (-128 is as -127, and there is no -0.)
            let below = upper.iter().skip(1).chain(upper.last()).rev();
            for (to, from) in lower.iter_mut().zip(below) {
                *to = from.wrapping_neg();
            }
            scale = scale.wrapping_mul(count.wrapping_mul(2).wrapping_sub(1));
        }
        let contexts = usize::try_from(scale.wrapping_add(1) >> 1).unwrap_or(0);
        Ok(Self { info, slices, tables, contexts })
    }

    pub(crate) fn count(&self) -> usize {
        usize::try_from(self.slices.0.saturating_mul(self.slices.1)).unwrap_or(0)
    }

    /// The description of a film ("Configuration Record", 4.3).
    pub(crate) fn record(&self) -> Option<Vec<u8>> {
        let Info { depth, colours, has_alpha, .. } = self.info;
        let mut to = Coder::new();
        if !to.reserve(RECORD) {
            return None;
        }
        let mut states = FRESH;
        // Version 3.4; the range coder with the usual states.
        for own in [3, 4, 1, u32::from(colours == Colours::Rgb), depth] {
            to.count(&mut states, own);
        }
        to.bit(&mut states[0], colours != Colours::Grey);
        let (across, down) =
            if let Colours::Yuv { across, down } = colours { (across, down) } else { (0, 0) };
        to.count(&mut states, across.into());
        to.count(&mut states, down.into());
        to.bit(&mut states[0], has_alpha);
        to.count(&mut states, self.slices.0.saturating_sub(1));
        to.count(&mut states, self.slices.1.saturating_sub(1));
        // One set of tables: of each, how many numbers count for the same, less one.
        to.count(&mut states, 1);
        for own in STEPS {
            let mut states = FRESH;
            let mut last = 0usize;
            for end in steps(own, depth).chain([128]) {
                let count = end.saturating_sub(last).saturating_sub(1);
                to.count(&mut states, u32::try_from(count).unwrap_or(0));
                last = end;
            }
        }
        // The states begin where they usually do; slices have sums; and every picture stands for itself.
        to.bit(&mut states[0], false);
        to.count(&mut states, 1);
        to.count(&mut states, 1);
        let mut own = to.end()?;
        crc::close(&mut own).then_some(own)
    }

    /// Whether these are the planes of such a picture.
    pub(crate) fn check(&self, planes: &[Plane<'_>]) -> Result<(), Error> {
        if planes.len() != self.info.planes() {
            return Err(Error::BadSamples);
        }
        let most = u16::MAX.wrapping_shr(16u32.saturating_sub(self.info.depth));
        for (own, number) in planes.iter().zip(0usize..) {
            let Place { width, height, .. } = Place::whole(&self.info).of(&self.info, number);
            let (count, is_fit) = match own.samples {
                Samples::Eight(all) => (all.len(), self.info.depth == 8),
                Samples::More(all) => {
                    (all.len(), self.info.depth > 8 && all.iter().all(|own| *own <= most))
                }
            };
            let long = own.pitch.checked_mul(height.saturating_sub(1));
            let long = long.and_then(|own| own.checked_add(width));
            if !is_fit || own.pitch < width || long.is_none_or(|own| own > count) {
                return Err(Error::BadSamples);
            }
        }
        Ok(())
    }
}
