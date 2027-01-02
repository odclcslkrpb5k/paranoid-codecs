//! A frame, and how it is made of what is stored.

use crate::Error;
use crate::cell::{Cell, cell};
use crate::head::Head;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a sample is where nothing is known of it, and above the first row. (Samples are from 0 to 127 here.)
pub(crate) const GREY: u8 = 64;
/// How wide the parts are that planes are first cut in: of light, and of the colours.
const PARTS: [usize; 3] = [160, 40, 40];
/// How many cells may wait to be read. Halving the largest plane again and again leaves fewer.
const WAITING: usize = 40;
/// The most motions a plane has.
const MOTIONS: usize = 256;

/// How large a plane is as it is to be seen.
pub(crate) fn seen((width, height): (u32, u32), plane: usize) -> (usize, usize) {
    let side = |own: u32| {
        let own = usize::try_from(own).unwrap_or(0);
        if plane > 0 { own.div_ceil(4) } else { own }
    };
    (side(width), side(height))
}

/// And as it is held: whole blocks of 4 by 4.
pub(crate) fn held(size: (u32, u32), plane: usize) -> (usize, usize) {
    let (width, height) = seen(size, plane);
    let whole = |own: usize| own.div_ceil(4).saturating_mul(4);
    (whole(width), whole(height))
}

/// Samples, a row after the other.
#[derive(Debug, Default)]
pub(crate) struct Plane {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) samples: Vec<u8>,
}

#[derive(Debug, Default)]
pub(crate) struct Frame {
    /// How light it is, and the colours blue and red.
    pub(crate) planes: [Plane; 3],
}

impl Plane {
    /// One like that of an earlier picture, if there is such and it is as large; else grey.
    fn new((width, height): (usize, usize), past: Option<&Self>) -> Result<Self, Error> {
        let all = width.saturating_mul(height);
        let mut samples = Vec::new();
        samples.try_reserve_exact(all).map_err(|_e| Error::OutOfMemory)?;
        if let Some(past) = past.filter(|own| (own.width, own.height) == (width, height)) {
            samples.extend_from_slice(&past.samples);
        }
        samples.resize(all, GREY);
        Ok(Self { width, height, samples })
    }

    fn at(&self, (x, y): (usize, usize)) -> usize {
        y.saturating_mul(self.width).saturating_add(x)
    }

    /// Some samples of a row.
    #[inline]
    pub(crate) fn get<const N: usize>(&self, place: (usize, usize)) -> Option<[u8; N]> {
        self.samples.get(self.at(place)..)?.first_chunk().copied()
    }

    #[inline]
    pub(crate) fn put<const N: usize>(
        &mut self,
        place: (usize, usize),
        own: [u8; N],
    ) -> Option<()> {
        let at = self.at(place);
        *self.samples.get_mut(at..)?.first_chunk_mut()? = own;
        Some(())
    }

    /// So many samples of a row.
    pub(crate) fn row(&mut self, place: (usize, usize), wide: usize) -> Option<&mut [u8]> {
        let at = self.at(place);
        self.samples.get_mut(at..)?.get_mut(..wide)
    }

    /// Takes a cell from another plane, by a motion down and to the right, which does not lead out of it.
    fn take(&mut self, past: &Self, own: &Cell, [below, right]: [i8; 2]) -> Option<()> {
        let x = own.x.checked_add_signed(right.into())?;
        let y = own.y.checked_add_signed(below.into())?;
        if x.checked_add(own.wide)? > past.width || y.checked_add(own.high)? > past.height {
            return None;
        }
        let from = past.samples.get(past.at((x, y))..)?.chunks(past.width.max(1));
        let first = self.at((own.x, own.y));
        let to = self.samples.get_mut(first..)?.chunks_mut(self.width.max(1));
        for (to, from) in to.zip(from).take(own.high) {
            for (to, from) in to.iter_mut().zip(from).take(own.wide) {
                *to = *from;
            }
        }
        Some(())
    }
}

/// What is stored, of which bytes are taken, and codes of two bits: four to a byte, which comes where the first of them is needed.
#[derive(Debug)]
pub(crate) struct Bytes<'a> {
    rest: &'a [u8],
    codes: u8,
    left: u8,
}

impl Bytes<'_> {
    #[inline]
    pub(crate) fn next(&mut self) -> Option<u8> {
        let (own, rest) = self.rest.split_first()?;
        self.rest = rest;
        Some(*own)
    }

    fn code(&mut self) -> Option<u8> {
        if self.left == 0 {
            (self.codes, self.left) = (self.next()?, 4);
        }
        self.left = self.left.wrapping_sub(1);
        self.codes = self.codes.rotate_left(2);
        Some(self.codes & 3)
    }
}

/// Where a side is cut in two: in the middle, but the first part is of 8 samples, 16 and so on. (All sides are of blocks of 4.)
fn half(side: usize) -> usize {
    if side <= 8 {
        return 4;
    }
    side.wrapping_shr(2).saturating_add(2).wrapping_shr(2).saturating_mul(8)
}

/// How a cell is found: cut in two again and again, first as far as there is one motion for each, and then as there is one way to read it.
fn plane(
    to: &mut Plane,
    past: Option<&Plane>,
    (data, strip): (&[u8], usize),
    head: &Head<'_>,
) -> Option<bool> {
    let count = usize::try_from(u32::from_le_bytes(*data.first_chunk()?)).ok()?;
    if count > MOTIONS {
        return None;
    }
    let (motions, rest) = data.get(4..)?.split_at_checked(count.saturating_mul(2))?;
    let motions = motions.as_chunks::<2>().0;
    let mut bytes = Bytes { rest, codes: 0, left: 0 };
    let mut waiting = [Cell::default(); WAITING];
    let [first, ..] = &mut waiting;
    *first = Cell { wide: to.width, high: to.height, ..Cell::default() };
    let mut count = 1usize;
    let mut is_known = true;
    while let Some(last) = count.checked_sub(1) {
        let mut own = *waiting.get(last)?;
        count = last;
        let cut = match (bytes.code()?, own.has_motion) {
            (0, _) => {
                let high = half(own.high);
                let rest = own.high.checked_sub(high)?;
                [Cell { high, ..own }, Cell { y: own.y.checked_add(high)?, high: rest, ..own }]
            }
            (1, _) => {
                let wide = if own.wide > strip {
                    // (Whole parts, as many on each side, or one more on the left.)
                    own.wide.div_ceil(strip.max(1)).div_ceil(2).saturating_mul(strip)
                } else {
                    half(own.wide)
                };
                let rest = own.wide.checked_sub(wide)?;
                [Cell { wide, ..own }, Cell { x: own.x.checked_add(wide)?, wide: rest, ..own }]
            }
            (code, false) => {
                own.has_motion = true;
                if code == 3 {
                    own.motion =
                        Some(motions.get(usize::from(bytes.next()?))?.map(u8::cast_signed));
                }
                *waiting.get_mut(last)? = own;
                count = last.wrapping_add(1);
                continue;
            }
            (2, true) => {
                match bytes.code()? {
                    0 => to.take(past?, &own, own.motion.unwrap_or_default())?,
                    // (It stays as it is: nobody knows what there is.)
                    1 => is_known = false,
                    _ => return None,
                }
                continue;
            }
            (_, true) => {
                if let Some(motion) = own.motion {
                    to.take(past?, &own, motion)?;
                }
                is_known &= cell(to, &own, &mut bytes, head)?;
                continue;
            }
        };
        // (The second is read after all of the first. What is one block cannot be cut.)
        let [first, second] = cut;
        if second.wide == 0 || second.high == 0 {
            return None;
        }
        for own in [second, first] {
            *waiting.get_mut(count)? = own;
            count = count.wrapping_add(1);
        }
    }
    Some(is_known)
}

/// Makes a frame, and says whether all of it was there.
pub(crate) fn make(
    head: &Head<'_>,
    past: Option<&Frame>,
    stop: &AtomicBool,
) -> Result<(Frame, bool), Error> {
    let mut frame = Frame::default();
    let mut is_whole = head.is_alone || past.is_some();
    for (((to, data), part), number) in
        frame.planes.iter_mut().zip(head.planes).zip(PARTS).zip(0..3)
    {
        if stop.load(Ordering::Relaxed) {
            return Err(Error::Stopped);
        }
        let past = past.and_then(|own| own.planes.get(number));
        *to = Plane::new(held(head.size, number), past)?;
        let past = past.filter(|own| (own.width, own.height) == (to.width, to.height));
        is_whole &= plane(to, past, (data, part), head) == Some(true);
    }
    Ok((frame, is_whole))
}
