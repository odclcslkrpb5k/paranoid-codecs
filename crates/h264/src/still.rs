//! Pictures as they are shown: where they were decoded, or copied from there.

use crate::between::View;
use crate::frame::{Frame, Planes, Sample, Sheets};
use crate::header::Lines;
use crate::run::{info, size};
use crate::sets::Sequence;
use crate::{Error, Info, Layer, Picture, Samples};
use std::fmt;
use std::sync::Arc;

/// A picture where it was decoded: no sample is copied. As long as it is there, a [`Run`](crate::Run) can make no other in its place, and it takes
/// room that [`Limits::max_pixels`](crate::Limits::max_pixels) does not count once the run has let go of it: so it should go before the next
/// picture is asked for, or soon after.
#[derive(Clone)]
pub struct Still {
    pub info: Info,
    /// As [`Picture::fields`].
    pub fields: Option<Lines>,
    /// As [`Picture::complete`].
    pub complete: bool,
    frame: Arc<Frame>,
    parts: [Part; 3],
}

impl fmt::Debug for Still {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut own = f.debug_struct("Still");
        own.field("info", &self.info).field("fields", &self.fields).finish_non_exhaustive()
    }
}

/// Samples in a line, of 8 bits or of more, as [`Samples`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row<'a> {
    Narrow(&'a [u8]),
    Wide(&'a [u16]),
}

/// What of a plane is to be seen.
#[derive(Clone, Copy, Default)]
struct Part {
    left: usize,
    above: usize,
    width: usize,
    height: usize,
}

impl Part {
    /// Of a plane of which a macroblock has so many samples across and down.
    fn of(sequence: &Sequence, (wide, high): (usize, usize)) -> Self {
        let own = |own: u32| usize::try_from(own).unwrap_or(0);
        let [left, _, above, _] = sequence.crop.map(own);
        let (width, height) = size(sequence);
        // (So many of brightness for one of it; without any, there is nothing.)
        let (Some(over), Some(down)) = (16usize.checked_div(wide), 16usize.checked_div(high))
        else {
            return Self::default();
        };
        Self {
            left: left.checked_div(over).unwrap_or(0),
            above: above.checked_div(down).unwrap_or(0),
            width: own(width).div_ceil(over.max(1)),
            height: own(height).div_ceil(down.max(1)),
        }
    }
}

impl Still {
    pub(crate) fn of(
        frame: Arc<Frame>,
        sequence: &Sequence,
        (fields, complete): (Option<Lines>, bool),
    ) -> Self {
        let parts = [0, 1, 2].map(|plane| Part::of(sequence, frame.shape.block(plane)));
        Self { info: info(sequence), fields, complete, frame, parts }
    }

    /// How many planes there are: how light it is, and then the two colours, unless there are none.
    #[must_use]
    pub fn planes(&self) -> usize {
        if self.frame.shape.block(1).0 == 0 { 1 } else { 3 }
    }

    /// How many samples a plane has across and down; none if there is no such plane.
    #[must_use]
    pub fn size(&self, plane: usize) -> (usize, usize) {
        self.parts.get(plane).map_or((0, 0), |own| (own.width, own.height))
    }

    /// The samples of a row of a plane; none if there is no such row. (Several threads may ask at once.)
    #[must_use]
    pub fn row(&self, plane: usize, y: usize) -> Row<'_> {
        match &self.frame.planes {
            Planes::Narrow(own) => Row::Narrow(self.line(own, plane, y)),
            Planes::Wide(own) => Row::Wide(self.line(own, plane, y)),
        }
    }

    fn line<'a, T: Sample>(&self, sheets: &'a Sheets<T>, plane: usize, y: usize) -> &'a [T] {
        let own = self.parts.get(plane).filter(|own| y < own.height).copied().unwrap_or_default();
        let to = own.left.saturating_add(own.width);
        let view = View::new((sheets, None), (&self.frame.shape, plane), Lines::All);
        view.line(y.saturating_add(own.above)).get(own.left..to).unwrap_or_default()
    }

    /// A copy of it, that takes no part in what a [`Run`](crate::Run) holds.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn picture(&self) -> Result<Picture, Error> {
        let mut planes = Vec::new();
        planes.try_reserve_exact(3).map_err(|_e| Error::OutOfMemory)?;
        for plane in 0..self.planes() {
            let (width, height) = self.size(plane);
            let samples = match &self.frame.planes {
                Planes::Narrow(own) => Samples::Narrow(self.copy(own, plane)?),
                Planes::Wide(own) => Samples::Wide(self.copy(own, plane)?),
            };
            planes.push(Layer { width, height, samples });
        }
        let Self { info, fields, complete, .. } = *self;
        Ok(Picture { info, planes, fields, complete })
    }

    fn copy<T: Sample>(&self, sheets: &Sheets<T>, plane: usize) -> Result<Vec<T>, Error> {
        let (width, height) = self.size(plane);
        let mut all = Vec::new();
        let count = width.saturating_mul(height);
        all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        for y in 0..height {
            all.extend_from_slice(self.line(sheets, plane, y));
        }
        Ok(all)
    }
}
