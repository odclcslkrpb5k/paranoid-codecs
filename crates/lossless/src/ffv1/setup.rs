//! What is told before the pictures (4.2): how many bits a sample has, how slices lie, and which differences of the samples around one are taken for alike.

use super::range::{Coder, FRESH, States, Steps};
use crate::{Colours, Error, Info, Limits, crc};

/// The most contexts of a set of tables (4.1.2).
const CONTEXTS: usize = 1 << 15;
/// The most sets (4.2.13).
const SETS: u32 = 8;
/// The most slices of a picture: `FFmpeg` writes and reads no more.
const SLICES: u32 = 1024;

/// How differences are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Store {
    Rice,
    Range,
}

/// What five differences of the samples around one count for (3.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Set {
    pub(crate) tables: [[i32; 256]; 5],
    pub(crate) contexts: usize,
    /// Where the states of each context begin, if that is told.
    pub(crate) first: Vec<States>,
}

/// All that is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Setup {
    pub(crate) version: u32,
    pub(crate) store: Store,
    pub(crate) steps: Steps,
    pub(crate) info: Info,
    /// Whether light has colours beside it.
    pub(crate) has_colours: bool,
    pub(crate) slices: (u32, u32),
    pub(crate) sets: Vec<Set>,
    /// Whether each slice has a sum at its end that tells damage.
    pub(crate) has_sums: bool,
    /// Whether all pictures stand for themselves.
    pub(crate) is_alone: bool,
}

/// One set of tables: of each, how many numbers count for the same, up to 127. The others are the same below 0.
fn set(coder: &mut Coder<'_>, steps: &Steps) -> Result<Set, Error> {
    let mut own = Set { tables: [[0; 256]; 5], contexts: 0, first: Vec::new() };
    let mut scale = 1i32;
    for table in &mut own.tables {
        let mut states = FRESH;
        let (upper, lower) = table.split_at_mut(128);
        let (mut rest, mut value) = (&mut upper[..], 0i32);
        while !rest.is_empty() {
            let count = coder
                .count(&mut states, steps)
                .ok_or(Error::Corrupt("a number that is too large"))?;
            let count = crate::size(count).saturating_add(1);
            let (now, later) = rest
                .split_at_mut_checked(count)
                .ok_or(Error::Corrupt("more differences than there are"))?;
            now.fill(scale.saturating_mul(value));
            value = value.saturating_add(1);
            rest = later;
        }
        // (-128 is as -127, and there is no -0.)
        let below = upper.iter().skip(1).chain(upper.last()).rev();
        for (to, from) in lower.iter_mut().zip(below) {
            *to = from.wrapping_neg();
        }
        scale = scale.saturating_mul(value.saturating_mul(2).saturating_sub(1));
        own.contexts = usize::try_from(scale.saturating_add(1) / 2).unwrap_or(usize::MAX);
        if own.contexts > CONTEXTS {
            return Err(Error::Corrupt("more contexts than there may be"));
        }
    }
    Ok(own)
}

impl Setup {
    /// Reads it. `is_apart` says that it is in the film's description, and not in a picture.
    pub(crate) fn read(
        coder: &mut Coder<'_>,
        (width, height): (u32, u32),
        is_apart: bool,
        limits: Limits,
    ) -> Result<Self, Error> {
        /// What is wrong with a number that does not fit into 32 bits.
        const LARGE: Error = Error::Corrupt("a number that is too large");
        let usual = Steps::usual();
        let mut states = FRESH;
        let version = coder.count(&mut states, &usual).ok_or(LARGE)?;
        match (version, is_apart) {
            (0 | 1, false) | (3, true) => {}
            _ => return Err(Error::Unsupported("another version of FFV1")),
        }
        if version == 3 && coder.count(&mut states, &usual).ok_or(LARGE)? < 4 {
            return Err(Error::Unsupported("a version of FFV1 that was tried out"));
        }
        let kind = coder.count(&mut states, &usual).ok_or(LARGE)?;
        let mut changes = [0; 256];
        if kind > 1 {
            for to in changes.iter_mut().skip(1) {
                let own = coder.number(&mut states, &usual, true).ok_or(LARGE)?;
                *to = own.to_le_bytes()[0];
            }
        }
        let store = match kind {
            0 => Store::Rice,
            1 | 2 => Store::Range,
            _ => return Err(Error::Unsupported("another way to store differences")),
        };
        let is_rgb = match coder.count(&mut states, &usual).ok_or(LARGE)? {
            0 => false,
            1 => true,
            _ => return Err(Error::Unsupported("other colours")),
        };
        let depth = if version > 0 { coder.count(&mut states, &usual).ok_or(LARGE)? } else { 8 };
        let depth = if depth == 0 { 8 } else { depth };
        let has_colours = coder.bit(&mut states[0], &usual);
        let mut shift = || {
            let own = coder.count(&mut states, &usual).ok_or(LARGE)?;
            u8::try_from(own)
                .ok()
                .filter(|own| *own <= 4)
                .ok_or(Error::Corrupt("colours of too few samples"))
        };
        let (across, down) = (shift()?, shift()?);
        let has_alpha = coder.bit(&mut states[0], &usual);
        if !(8..=16).contains(&depth) || store == Store::Rice && depth > 8 {
            return Err(Error::Unsupported("samples of so many bits"));
        }
        if is_rgb && (!has_colours || across > 0 || down > 0) {
            return Err(Error::Corrupt("red, green and blue of which some are not there"));
        }
        let colours = match (is_rgb, has_colours) {
            (true, _) => Colours::Rgb,
            (_, true) => Colours::Yuv { across, down },
            _ => Colours::Grey,
        };
        let (mut slices, mut count) = ((1, 1), 1);
        if version == 3 {
            let mut more =
                || coder.count(&mut states, &usual).ok_or(LARGE).map(|own| own.saturating_add(1));
            slices = (more()?, more()?);
            count = more()?.saturating_sub(1);
            if slices.0 > width || slices.1 > height || slices.0.saturating_mul(slices.1) > SLICES {
                return Err(Error::Corrupt("more slices than there may be"));
            }
        }
        if count == 0 || count > SETS {
            return Err(Error::Corrupt("no tables, or too many"));
        }
        let info = Info { width, height, depth, colours, has_alpha };
        info.check(limits)?;
        let mut sets = Vec::new();
        sets.try_reserve_exact(crate::size(count)).map_err(|_e| Error::OutOfMemory)?;
        for _ in 0..count {
            sets.push(set(coder, &usual)?);
        }
        let (mut has_sums, mut is_alone) = (false, false);
        if version == 3 {
            let mut each = [FRESH; 32];
            for own in &mut sets {
                if !coder.bit(&mut states[0], &usual) {
                    continue;
                }
                own.first.try_reserve_exact(own.contexts).map_err(|_e| Error::OutOfMemory)?;
                let mut last = FRESH;
                for _ in 0..own.contexts {
                    for (to, states) in last.iter_mut().zip(&mut each) {
                        let more = coder.number(states, &usual, true).ok_or(LARGE)?;
                        *to = to.wrapping_add(more.to_le_bytes()[0]);
                    }
                    if !coder.is_sound() {
                        return Err(Error::Truncated);
                    }
                    own.first.push(last);
                }
            }
            has_sums = coder.count(&mut states, &usual).ok_or(LARGE)? > 0;
            is_alone = coder.count(&mut states, &usual).ok_or(LARGE)? > 0;
        }
        if !coder.is_sound() {
            return Err(Error::Truncated);
        }
        let steps = Steps::new(&changes);
        Ok(Self { version, store, steps, info, has_colours, slices, sets, has_sums, is_alone })
    }

    /// Reads the description of a film ("Configuration Record", 4.3).
    pub(crate) fn of_film(own: &[u8], size: (u32, u32), limits: Limits) -> Result<Self, Error> {
        if crc::sum(own) != 0 {
            return Err(Error::Corrupt("a description whose sum is wrong"));
        }
        let (own, _sum) = own.split_last_chunk::<4>().ok_or(Error::Truncated)?;
        Self::read(&mut Coder::new(own), size, true, limits)
    }

    /// How many kinds of planes have contexts of their own: light, both colours together, and how opaque it is. (Version 3 counts colours that are not there.)
    pub(crate) fn kinds(&self) -> usize {
        1usize
            .saturating_add(usize::from(self.has_colours || self.version == 3))
            .saturating_add(usize::from(self.info.has_alpha))
    }

    /// Which of them a plane is of.
    pub(crate) fn kind(&self, plane: usize) -> usize {
        match (plane, self.has_colours) {
            (0, _) => 0,
            (1 | 2, true) => 1,
            _ => self.kinds().saturating_sub(1),
        }
    }
}
