//! Units one after the other (§5.3), and in them the first frame there is and its tiles.

use crate::bits::Bits;
use crate::frame::Frame;
use crate::sequence::Sequence;
use crate::{Error, Limits};

/// One frame, as it is stored.
pub(crate) struct Stored<'a> {
    pub(crate) sequence: Sequence,
    pub(crate) frame: Frame,
    /// The data of each tile, a row after the other; those not there have none.
    pub(crate) tiles: Vec<&'a [u8]>,
    /// Whether all were there.
    pub(crate) whole: bool,
    /// Why the frame after it was not read.
    pub(crate) more: Option<Error>,
}

/// `leb128()`: seven bits a byte, the lowest first; and what is after it.
fn length(data: &[u8]) -> Option<(usize, &[u8])> {
    let mut v = 0u64;
    for (i, &byte) in (0u32..8).zip(data) {
        v |= u64::from(byte & 0x7F).wrapping_shl(i.wrapping_mul(7));
        if byte < 0x80 {
            let after = data.get(usize::try_from(i).ok()?.wrapping_add(1)..)?;
            return Some((usize::try_from(v).ok()?, after));
        }
    }
    None
}

impl<'a> Stored<'a> {
    /// The first frame that is shown and needs no other. `layers` is how many layers there are to go through for
    /// the best there is: all of them, and the last is taken.
    pub(crate) fn find(data: &'a [u8], limits: Limits) -> Result<Self, Error> {
        let mut rest = data;
        let mut sequence: Option<Sequence> = None;
        let mut found: Option<Self> = None;
        while let Some((&head, after)) = rest.split_first() {
            let (kind, extended, sized) = (head.wrapping_shr(3) & 15, head & 4 != 0, head & 2 != 0);
            let mut after = after;
            let mut layer = (0, 0);
            if extended {
                let Some((&own, more)) = after.split_first() else { break };
                layer = (u32::from(own.wrapping_shr(5)), u32::from(own.wrapping_shr(3) & 3));
                after = more;
            }
            let (len, after) = if sized {
                match length(after) {
                    Some(own) => own,
                    None => break,
                }
            } else {
                (after.len(), after)
            };
            let own = after.get(..len).unwrap_or(after);
            rest = after.get(len..).unwrap_or_default();
            if let Some(sequence) = &sequence
                && let (true, true, Some(&(layers, _))) =
                    (kind != 1, extended, sequence.points[0].as_ref())
                && layers != 0
                && layers.wrapping_shr(layer.0) & layers.wrapping_shr(layer.1.wrapping_add(8)) & 1
                    == 0
            {
                continue;
            }
            match kind {
                1 => match Sequence::read(own) {
                    Ok(own) => sequence = Some(own),
                    // (What there is already is better than nothing.)
                    Err(_) if found.is_some() => break,
                    Err(why) => return Err(why),
                },
                // What comes now is of another time.
                2 if found.is_some() => break,
                // A frame's header, by itself or with its tiles.
                3 | 6 => {
                    if found.as_ref().is_some_and(|own| own.count() > own.tiles.len()) {
                        // (The same header again.)
                        continue;
                    }
                    let Some(sequence) = &sequence else {
                        return Err(Error::Corrupt("a frame before what is said of all"));
                    };
                    let mut bits = Bits::new(own);
                    let frame = match Frame::read(&mut bits, sequence, layer, limits) {
                        Ok(frame) => frame,
                        Err(why) => match &mut found {
                            Some(found) => {
                                found.more = Some(why);
                                break;
                            }
                            None => return Err(why),
                        },
                    };
                    let mut stored = Self {
                        sequence: *sequence,
                        frame,
                        tiles: Vec::new(),
                        whole: false,
                        more: None,
                    };
                    if kind == 6 {
                        stored.group(bits.rest())?;
                    }
                    found = Some(stored);
                }
                4 => {
                    if let Some(stored) = &mut found
                        && let Err(why) = stored.group(own)
                    {
                        // (Nor are the tiles before these lost for them.)
                        if why == Error::OutOfMemory {
                            return Err(why);
                        }
                        break;
                    }
                }
                _ => {}
            }
        }
        let mut found = found.ok_or(Error::Truncated)?;
        found.whole =
            found.tiles.len() == found.count() && found.tiles.iter().all(|own| !own.is_empty());
        Ok(found)
    }

    /// How many tiles there are to be.
    pub(crate) fn count(&self) -> usize {
        let side = |all: &[u32]| all.len().saturating_sub(1);
        side(&self.frame.columns).saturating_mul(side(&self.frame.rows))
    }

    /// `tile_group_obu` (§5.11.1): some tiles, each but the last with its length before it.
    fn group(&mut self, data: &'a [u8]) -> Result<(), Error> {
        let mut bits = Bits::new(data);
        let count = self.count();
        let (mut first, mut last) = (0, count.saturating_sub(1));
        if count > 1 && bits.flag()? {
            let number = |bits: &mut Bits<'_>| {
                Ok::<_, Error>(usize::try_from(bits.number(self.frame.tile_bits)?).unwrap_or(0))
            };
            (first, last) = (number(&mut bits)?, number(&mut bits)?);
        }
        if first < self.tiles.len() || last < first || last >= count {
            return Err(Error::Corrupt("tiles in no order"));
        }
        let mut rest = if count > 1 { bits.rest() } else { data };
        self.tiles.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        self.tiles.resize(first, &[]);
        for which in first..=last {
            let mut len = rest.len();
            if which < last {
                let (own, after) =
                    rest.split_at_checked(self.frame.length_bytes.into()).unwrap_or_default();
                let long =
                    own.iter().rev().fold(0usize, |v, &byte| v.wrapping_shl(8) | usize::from(byte));
                len = long.saturating_add(usize::from(!own.is_empty()));
                rest = after;
            }
            let (own, after) = rest.split_at_checked(len).unwrap_or((rest, &[]));
            self.tiles.push(own);
            rest = after;
        }
        Ok(())
    }
}
