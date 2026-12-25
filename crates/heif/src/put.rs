//! What is done to a picture once it is made: a part of it is taken, it is turned, and mirrored (ISO/IEC 23008-12,
//! 6.5.9, 6.5.10 and 6.5.12).

use crate::file::Said;
use crate::{Error, many};

/// A part of a picture, turned and mirrored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Put {
    /// How large the picture is.
    from: (u32, u32),
    /// What is taken of it: where it begins, and how large it is.
    at: (u32, u32),
    part: (u32, u32),
    turns: u8,
    mirror: Option<bool>,
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "`as` takes what is too large, less than 0 or no number for the nearest there is"
)]
fn nearest(v: f64) -> u32 {
    v.round() as u32
}

/// Where a side of what is taken begins and how long it is: of a length, and how far its middle is from the middle.
fn side(whole: u32, len: [u32; 2], far: [u32; 2]) -> Option<(u32, u32)> {
    let ([len, len_by], [far, far_by]) = (len, far);
    if len_by == 0 || far_by == 0 {
        return None;
    }
    let len = f64::from(len) / f64::from(len_by);
    let far = f64::from(far.cast_signed()) / f64::from(far_by.cast_signed());
    let begin = (f64::from(whole) - len) / 2.0 + far;
    let (begin, len) = (if begin > -0.5 { nearest(begin) } else { return None }, nearest(len));
    (len > 0 && begin.checked_add(len)? <= whole).then_some((begin, len))
}

impl Put {
    /// As is said of a picture of a size; and whether that can be.
    #[must_use]
    pub fn new(from: (u32, u32), said: &Said<'_>) -> (Self, bool) {
        let mut own = Self { from, at: (0, 0), part: from, turns: said.turns, mirror: said.mirror };
        let Some([w, w_by, h, h_by, x, x_by, y, y_by]) = said.crop else { return (own, true) };
        let across = side(from.0, [w, w_by], [x, x_by]);
        let Some((across, down)) = across.zip(side(from.1, [h, h_by], [y, y_by])) else {
            return (own, false);
        };
        (own.at, own.part) = ((across.0, down.0), (across.1, down.1));
        (own, true)
    }

    pub(crate) fn size(self) -> (u32, u32) {
        if self.turns & 1 == 1 { (self.part.1, self.part.0) } else { self.part }
    }

    pub(crate) fn is_nothing(self) -> bool {
        self.part == self.from && self.turns == 0 && self.mirror.is_none()
    }

    /// Samples so many a pixel, as they are to be.
    pub(crate) fn put<T: Copy + Default>(
        self,
        samples: &[T],
        each: usize,
    ) -> Result<Vec<T>, Error> {
        let long = |v: u32| usize::try_from(v).unwrap_or(0);
        let (wide, high) = (long(self.size().0), long(self.size().1));
        let count = wide.checked_mul(high).and_then(|count| count.checked_mul(each));
        let mut out = many(count.ok_or(Error::OutOfMemory)?, T::default())?;
        // From each pixel of what is made back to the first, and how far it is there to the next one across and down.
        let stride = long(self.from.0);
        let (last_x, last_y) =
            (long(self.part.0).saturating_sub(1), long(self.part.1).saturating_sub(1));
        let place = |x: usize, y: usize| {
            let (x, y) = match self.mirror {
                Some(true) => (wide.saturating_sub(1).saturating_sub(x), y),
                Some(false) => (x, high.saturating_sub(1).saturating_sub(y)),
                None => (x, y),
            };
            let (x, y) = match self.turns {
                1 => (last_x.saturating_sub(y), x),
                2 => (last_x.saturating_sub(x), last_y.saturating_sub(y)),
                3 => (y, last_y.saturating_sub(x)),
                _ => (x, y),
            };
            let (x, y) = (x.saturating_add(long(self.at.0)), y.saturating_add(long(self.at.1)));
            y.saturating_mul(stride).saturating_add(x).saturating_mul(each)
        };
        for (y, row) in (0..high).zip(out.chunks_exact_mut(wide.saturating_mul(each).max(1))) {
            for (x, to) in (0..wide).zip(row.chunks_exact_mut(each.max(1))) {
                let from = samples.get(place(x, y)..).unwrap_or_default();
                to.iter_mut().zip(from).for_each(|(slot, &v)| *slot = v);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{Put, Said, side};

    #[test]
    fn a_side_is_cut_as_is_said() {
        let less = |v: i32| v.cast_unsigned();
        for (whole, len, far, wanted) in [
            (40, [40, 1], [0, 1], Some((0, 40))),
            (40, [60, 2], [0, 1], Some((5, 30))),
            (40, [30, 1], [4, 2], Some((7, 30))),
            (40, [30, 1], [less(-10), 2], Some((0, 30))),
            (40, [30, 1], [6, 1], None),
            // (Half a pixel outside is outside, and less than that is not.)
            (40, [40, 1], [less(-1), 2], None),
            (40, [40, 1], [less(-1), 3], Some((0, 40))),
            (40, [0, 1], [0, 1], None),
            (40, [40, 0], [0, 1], None),
            (40, [40, 1], [0, 0], None),
        ] {
            assert_eq!(side(whole, len, far), wanted, "{len:?} {far:?}");
        }
    }

    #[test]
    fn nothing_is_done_only_where_nothing_is_said() {
        let plain = Said::default();
        let crop = Some([2, 1, 4, 1, 0, 1, 0, 1]);
        for (said, wanted) in [
            (plain, true),
            (Said { turns: 2, ..plain }, false),
            (Said { mirror: Some(false), ..plain }, false),
            (Said { crop, ..plain }, false),
        ] {
            assert_eq!(Put::new((4, 4), &said).0.is_nothing(), wanted, "{said:?}");
        }
    }
}
