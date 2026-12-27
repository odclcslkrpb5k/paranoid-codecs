//! What headers say of the pictures of a sample, for others who decode them: hardware takes its parameters, where its slices lie, and
//! what they are made of.

use crate::header::{Lines, Slice};
use crate::order::Held;
use crate::picture::{cuts, others};
use crate::run::{Known, Run};
use crate::sets::{Parameters, Sequence};
use crate::{BYTE_WORK, Error, spend};
use std::ops::Range;

/// A frame, or a field of one, by its headers. What it is made of is told by the numbers of samples, as [`Run::picture`] has them.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Coded<'a> {
    pub sequence: &'a Sequence,
    /// Its own number (`frame_num`), which goes round.
    pub number: u32,
    pub lines: Lines,
    /// When its upper and its lower field are shown (`TopFieldOrderCnt` and `BottomFieldOrderCnt`): of a field only its own.
    pub order: [i32; 2],
    /// The pictures that are held when it begins, for this one and others to be made of.
    pub held: Vec<Kept>,
    pub slices: Vec<CodedSlice<'a>>,
    /// All its slices could be read.
    pub is_whole: bool,
}

/// A frame that is held for others, or its fields: bit 0 stands for the upper one, bit 1 for the lower.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Kept {
    /// `None` for one that was left out, as the film's numbers say.
    pub sample: Option<usize>,
    pub number: u32,
    /// Which fields are held as one of the last ones; and which for long, and under which number then.
    pub short: u8,
    pub long: u8,
    pub place: u32,
    pub order: [i32; 2],
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct CodedSlice<'a> {
    pub header: Slice,
    pub parameters: &'a Parameters,
    /// Where its unit lies in the sample: from the byte that says its kind, after what tells where it begins.
    pub at: Range<usize>,
    /// Its macroblocks begin after so many bits. (Those of the first byte do not count, nor the bytes that are only there so that
    /// nothing looks like a start code, §7.4.1.)
    pub skip: usize,
    /// The pictures that it chooses from. One that is not there is told as another that is, or not at all if there is none.
    pub lists: [Vec<Reference>; 2],
}

/// A picture that a slice chooses from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Reference {
    pub sample: usize,
    pub lines: Lines,
    pub is_long: bool,
}

impl Run {
    /// What headers say of the picture of a sample: of its frame, or of each of its two fields. `data` is the sample as it was given
    /// to [`Self::push`]. Nothing is decoded, and nothing changes for [`Self::picture`].
    ///
    /// # Errors
    /// As [`Error`] says. A sample that shows no picture has nothing.
    pub fn coded(&mut self, sample: usize, data: &[u8]) -> Result<Vec<Coded<'_>>, Error> {
        let number = self.number(sample);
        let work = self.begin_work();
        let bytes = u64::try_from(data.len()).unwrap_or(u64::MAX);
        spend(work.0, work.1, bytes.saturating_mul(BYTE_WORK))?;
        let mut all = Vec::new();
        let Some(number) = number else { return Ok(all) };
        let (known, long) = self.known();
        all.try_reserve_exact(2).map_err(|_e| Error::OutOfMemory)?;
        for which in 0..2 {
            all.extend(known.coded((number, which), sample, (data, long))?);
        }
        Ok(all)
    }
}

impl Known {
    /// Of a frame, or its first field, or its second: if it is in this sample.
    fn coded(
        &self,
        (number, which): (usize, usize),
        sample: usize,
        (data, long): (&[u8], usize),
    ) -> Result<Option<Coded<'_>>, Error> {
        let part = self.frames.get(number).and_then(|own| own.parts.get(which)?.as_ref());
        let Some(part) = part.filter(|own| own.sample == sample) else { return Ok(None) };
        let Some(of) = self.stored(part, data, long) else { return Ok(None) };
        // (Not that of `of`: this one lives as long as the film, that one as the data of the sample.)
        let Some(sequence) = self.sequences.get(part.sequence) else { return Ok(None) };
        let count = usize::try_from(sequence.across.saturating_mul(sequence.down));
        let planes: usize = if sequence.is_apart { 3 } else { 1 };
        let (cuts, is_whole) = cuts(&of, count.unwrap_or(usize::MAX).saturating_mul(planes))?;
        let mut held = Vec::new();
        held.try_reserve_exact(part.held.len()).map_err(|_e| Error::OutOfMemory)?;
        held.extend(part.held.iter().map(|own| self.kept(own)));
        let mut slices = Vec::new();
        slices.try_reserve_exact(cuts.len()).map_err(|_e| Error::OutOfMemory)?;
        for (cut, _) in cuts {
            let Some((parameters, _)) = self.parameters.get(cut.parameters) else { continue };
            let mut lists = [Vec::new(), Vec::new()];
            for (to, list) in lists.iter_mut().zip(part.now.lists(&part.held, &cut.slice)) {
                let list = others(&list, &part.held, |_| true)?;
                to.try_reserve_exact(list.len()).map_err(|_e| Error::OutOfMemory)?;
                to.extend(list.iter().map(|own| Reference {
                    sample: self.sample(own.frame),
                    lines: own.lines,
                    is_long: own.is_long,
                }));
            }
            let (header, at, skip) = (cut.slice, cut.at, cut.slice.long);
            slices.push(CodedSlice { header, parameters, at, skip, lists });
        }
        let now = part.now;
        let (number, lines, order) = (now.number, now.lines, now.order);
        Ok(Some(Coded { sequence, number, lines, order, held, slices, is_whole }))
    }

    fn kept(&self, own: &Held) -> Kept {
        let Held { frame, number, short, long, place, order, .. } = *own;
        Kept { sample: frame.map(|own| self.sample(own)), number, short, long, place, order }
    }
}
