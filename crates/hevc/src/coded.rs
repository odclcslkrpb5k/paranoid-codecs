//! What headers say of the picture of a sample, for others who decode it: hardware takes its parameters, where its slices lie, and what
//! they are made of.

use crate::bits::{Bits, plain};
use crate::grid::Tiled;
use crate::run::{Known, ONLY_HELD, Other, Run, SLICE_WORK, Units};
use crate::sets::{Others, Sequence, Settings, Strengths};
use crate::slice::{self, Between, Slice, kind};
use crate::weights::Weights;
use crate::{BYTE_WORK, Error, open, spend};
use std::ops::Range;

/// A picture by its headers. What it is made of is told by the numbers of samples, as [`Run::picture`] has them.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Coded<'a> {
    pub sequence: &'a Sequence,
    pub settings: &'a Settings,
    /// The kind of its units (`nal_unit_type`, Table 7-1): 16 to 23 are those at which a film can be entered, 19 and 20 of these begin anew.
    pub unit: u8,
    /// Its layer of time (`TemporalId`).
    pub layer: u8,
    /// When it is shown (`PicOrderCntVal`).
    pub order: i32,
    /// The pictures that are held when it begins, for this one and for others to be made of.
    pub held: Vec<Kept>,
    pub slices: Vec<CodedSlice>,
    /// How wide tiles are, and how high, in squares of the largest size: one of each if there are none.
    pub tiles: [Vec<u32>; 2],
    /// All its slices could be read.
    pub is_whole: bool,
}

/// A picture that is held for others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Kept {
    /// `None` for one that is not there though this one may be made of it.
    pub sample: Option<usize>,
    pub order: i32,
    pub is_long: bool,
    /// This picture may be made of it: others are only held for those that come.
    pub is_used: bool,
}

/// What blocks of a slice are made of (Table 7-7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Of their own picture only (I).
    Own,
    /// Or of one other each (P).
    One,
    /// Or of two (B).
    Two,
}

/// A slice, or a part of one that depends on the one before (`slice_segment`).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct CodedSlice {
    /// Where its unit lies in the sample: from the first of the two bytes that say its kind, after what tells where it begins.
    pub at: Range<usize>,
    /// Its squares begin after so many bytes of the unit; and so many of these are only there so that nothing looks like a start
    /// code (§7.4.2).
    pub skip: usize,
    pub guards: usize,
    /// Its first square, in the order of rows.
    pub first: u32,
    /// It depends on the slice before, whose header is given with it.
    pub is_part: bool,
    /// How long its parts are but the last, in bytes with those that are only there as [`Self::guards`] says: those of tiles, or of rows of
    /// squares.
    pub parts: Vec<u32>,
    pub header: SliceHeader,
    /// The pictures that it chooses from (`RefPicList0` and `RefPicList1`).
    pub lists: [Vec<Reference>; 2],
}

/// A picture that a slice chooses from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Reference {
    /// `None` if it is not there. (In its place [`Run::picture`] takes the first that the picture is made of, or grey.)
    pub sample: Option<usize>,
    pub order: i32,
    pub is_long: bool,
}

/// What a slice says of itself (§7.3.6.1).
#[derive(Clone, Debug)]
#[expect(clippy::struct_excessive_bools, reason = "as the header has them")]
#[non_exhaustive]
pub struct SliceHeader {
    /// The first square of the slice that this is, or depends on (`SliceAddrRs`).
    pub from: u32,
    pub kind: Kind,
    /// Its picture is not to be shown.
    pub is_hidden: bool,
    /// The lower bits of when it is.
    pub time: u32,
    /// The pictures that are held but for those of long before; and how many bits say so here, 0 if it is a set of the sequence that says
    /// it.
    pub near: Others,
    pub near_bits: usize,
    /// How many bits say which ones of long before are held.
    pub long_bits: usize,
    /// How many pictures of each list it chooses from.
    pub counts: [u8; 2],
    /// Offsets are added to light, and to colours.
    pub offsets: (bool, bool),
    /// Its first steps (`SliceQpY`); and what is added for each colour, with what its picture's settings add.
    pub step: i32,
    pub colour_steps: (i8, i8),
    /// Squares may choose from [`Settings::some_colour_steps`].
    pub some_colour_steps: bool,
    /// Those of the picture's settings, if it says nothing else.
    pub strengths: Strengths,
    /// Filters go on over its upper and left edges.
    pub across: bool,
    /// The second list's differences of vectors are nothing where both are used.
    pub no_second: bool,
    /// Its codes begin as those of the other kind of slice (`cabac_init_flag`).
    pub other_codes: bool,
    /// Where vectors of another picture are taken from, if they are: its list, and its place there.
    pub old: Option<(usize, usize)>,
    pub weights: Option<Weights>,
    /// How many vectors there are to choose from (`MaxNumMergeCand`): 0 for one that is made of no other picture.
    pub choices: u8,
}

impl Run {
    /// What headers say of the picture of a sample. `data` is the sample as it was given to [`Self::push`]. Nothing is decoded, and
    /// nothing changes for [`Self::picture`].
    ///
    /// # Errors
    /// As [`Error`] says. A sample that has no picture has nothing.
    pub fn coded(&mut self, sample: usize, data: &[u8]) -> Result<Option<Coded<'_>>, Error> {
        let number = self.number(sample);
        let (known, long, work, limits) = self.parts();
        let bytes = u64::try_from(data.len()).unwrap_or(u64::MAX);
        spend(work, limits, bytes.saturating_mul(BYTE_WORK))?;
        let mut pay = || spend(work, limits, SLICE_WORK);
        number.map_or(Ok(None), |own| known.coded(own, (data, long), &mut pay))
    }
}

/// The slices of a picture as they are read: the one before, for those that depend on it.
struct Reading<'a> {
    known: &'a Known,
    number: usize,
    /// How many squares there are.
    count: u32,
    slice: Option<Slice>,
    between: Between,
}

impl Known {
    /// `pay` is asked for each slice.
    fn coded(
        &self,
        number: usize,
        (data, long): (&[u8], usize),
        pay: &mut dyn FnMut() -> Result<(), Error>,
    ) -> Result<Option<Coded<'_>>, Error> {
        let entry = self.pictures.get(number);
        let Some((entry, (sequence, settings))) =
            entry.and_then(|own| Some((own, self.sets(own)?)))
        else {
            return Ok(None);
        };
        let tiled = Tiled::new(sequence, settings.tiles.as_ref())?;
        let count = tiled.across.saturating_mul(tiled.down);
        let between = Between::default();
        let mut reading = Reading { known: self, number, count, slice: None, between };
        let mut held = Vec::new();
        held.try_reserve_exact(entry.listed.len()).map_err(|_e| Error::OutOfMemory)?;
        for kind in 0..=ONLY_HELD {
            held.extend(entry.listed.of(kind).iter().map(|own| {
                let Other { order, is_long, .. } = *own;
                let sample = own.number.map(|own| self.sample(own));
                Kept { sample, order, is_long, is_used: kind != ONLY_HELD }
            }));
        }
        let mut own = Coded {
            sequence,
            settings,
            unit: 0,
            layer: 0,
            order: entry.turn.1,
            held,
            slices: Vec::new(),
            tiles: tiled.sizes()?,
            is_whole: true,
        };
        let mut units = Units { data, long };
        loop {
            let left = units.data;
            let Some(unit) = units.next() else { break };
            let Some((kind, body)) = open(&unit) else { continue };
            if kind >= kind::NO_SLICE {
                continue;
            }
            pay()?;
            // (Where it begins: after its length, or after the first start code.)
            let code = || left.windows(3).position(|own| own == [0, 0, 1]);
            let before = if long > 0 { long } else { code().unwrap_or(0).saturating_add(3) };
            let from = data.len().saturating_sub(left.len()).saturating_add(before);
            let at = from..from.saturating_add(unit.len());
            let is_first = own.slices.is_empty();
            match reading.slice(kind, body, (at, is_first)) {
                Ok(Some(slice)) => {
                    if is_first {
                        let layer = unit.get(1).copied().unwrap_or(1) & 7;
                        (own.unit, own.layer) = (kind, layer.saturating_sub(1));
                    }
                    own.slices.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
                    own.slices.push(slice);
                }
                // (Another picture begins.)
                Ok(None) => break,
                Err(Error::OutOfMemory) => return Err(Error::OutOfMemory),
                Err(_) => {
                    reading.slice = None;
                    own.is_whole = false;
                }
            }
        }
        own.is_whole &= !own.slices.is_empty();
        Ok(Some(own))
    }
}

impl Reading<'_> {
    /// Reads the header of a slice, if it is not the first of another picture.
    fn slice(
        &mut self,
        unit: u8,
        body: &[u8],
        (at, is_first): (Range<usize>, bool),
    ) -> Result<Option<CodedSlice>, Error> {
        let wrong = Error::Corrupt("a slice with other settings");
        let entry = self.known.pictures.get(self.number).ok_or(wrong)?;
        let sets = self.known.sets(entry).ok_or(wrong)?;
        let data = plain(body)?;
        let mut bits = Bits::new(&data);
        let (first, named) = slice::begin(&mut bits, unit)?;
        if first && !is_first {
            return Ok(None);
        }
        if named != entry.named {
            return Err(wrong);
        }
        let (first, is_part, own) = slice::read(
            &mut bits,
            (unit, first),
            (sets.0, sets.1, self.count),
            self.slice,
            &mut self.between,
        )?;
        self.slice = Some(own);
        let between = &self.between;
        let (count, long, from) = between.marks.parts;
        let mut some = Bits::new(&data);
        some.pass(from);
        let mut parts = Vec::new();
        for _ in 0..count {
            parts.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            parts.push(some.number(long)?.saturating_add(1));
        }
        let mut lists = [Vec::new(), Vec::new()];
        let all = entry.listed.lists(between);
        for ((to, list), count) in lists.iter_mut().zip(all).zip(between.counts) {
            to.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
            to.extend(list.iter().take(count).map(|own| Reference {
                sample: own.number.map(|own| self.known.sample(own)),
                order: own.order,
                is_long: own.is_long,
            }));
        }
        let header = header(&own, between);
        let guards = guards(body, bits.next_byte());
        let skip = UNIT_HEAD.saturating_add(bits.next_byte()).saturating_add(guards);
        Ok(Some(CodedSlice { at, skip, guards, first, is_part, parts, header, lists }))
    }
}

/// Bytes of a unit that say its kind.
const UNIT_HEAD: usize = 2;

/// How many bytes that are only there so that nothing looks like a start code come before so many others.
fn guards(unit: &[u8], before: usize) -> usize {
    let (mut zeros, mut plain, mut guards) = (0u8, 0usize, 0usize);
    for &byte in unit {
        if plain >= before {
            break;
        }
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            guards = guards.saturating_add(1);
            continue;
        }
        zeros = if byte == 0 { zeros.saturating_add(1) } else { 0 };
        plain = plain.saturating_add(1);
    }
    guards
}

fn header(own: &Slice, between: &Between) -> SliceHeader {
    let kind = match between.lists {
        0 => Kind::Own,
        1 => Kind::One,
        _ => Kind::Two,
    };
    SliceHeader {
        from: own.from,
        kind,
        is_hidden: between.is_hidden,
        time: between.time,
        near: between.near,
        near_bits: between.marks.near,
        long_bits: between.marks.long,
        counts: between.counts.map(|own| u8::try_from(own).unwrap_or(0)),
        offsets: own.offsets,
        step: own.step,
        colour_steps: own.colour_steps,
        some_colour_steps: own.some_colour_steps,
        strengths: own.strengths,
        across: own.across,
        no_second: between.no_second,
        other_codes: between.other_codes,
        old: between.old,
        weights: between.weights.clone(),
        choices: u8::try_from(between.choices).unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::guards;
    use crate::bits::tests::written;
    use crate::sets::tests::{SETTINGS, sequence};
    use crate::{Limits, Run};

    #[test]
    fn bytes_that_only_guard_are_counted_before_what_follows() {
        let unit = [7, 0, 0, 3, 1, 0, 0, 3, 0, 0, 3, 2, 9];
        for (before, wanted) in [(0, 0), (3, 0), (4, 1), (6, 1), (7, 2), (8, 2), (9, 3), (99, 3)] {
            assert_eq!(guards(&unit, before), wanted, "{before}");
        }
    }

    /// A unit with its start code, guarded so that nothing in it looks like one.
    fn unit(kind: u8, plain: &[u8]) -> Vec<u8> {
        let mut out = vec![0, 0, 1, kind << 1, 1];
        let mut zeros = 0u8;
        for &byte in plain {
            if zeros == 2 && byte < 4 {
                out.push(3);
                zeros = 0;
            }
            zeros = if byte == 0 { u8::saturating_add(zeros, 1) } else { 0 };
            out.push(byte);
        }
        out
    }

    #[test]
    fn squares_begin_after_all_that_is_said() {
        // Settings by which slices have a part for later editions; and a slice with six bytes of nothing there: with what is before
        // them and the bit after them 64 bits.
        let settings = SETTINGS.strip_suffix('0').unwrap();
        let text = format!("1 0 u0 00 u2 1 s0 u6 {} 1", "0".repeat(48));
        let mut film = unit(33, &sequence((64, 48), [0; 4], "u0 0"));
        film.extend(unit(34, &written(&format!("{settings}1 0"))));
        film.extend(unit(19, &written(&text)));
        let mut run = Run::new(Limits::default());
        run.push(&film).unwrap();
        let own = run.coded(0, &film).unwrap().unwrap();
        let [slice] = &own.slices[..] else { panic!("one slice") };
        // The two bytes of its kind, eight of its header, and two that guard five bytes of nothing.
        assert_eq!((slice.skip, slice.guards, own.is_whole), (12, 2, true));
        let rest = film.get(slice.at.start.saturating_add(slice.skip)..).unwrap();
        assert!(rest.starts_with(&[0xA5, 0xC3]), "{rest:?}");
    }
}
