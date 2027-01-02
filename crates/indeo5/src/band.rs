//! A band of a picture: the heads of its blocks, and then what is in them.

use crate::Error;
use crate::bits::{Bits, Book, signed};
use crate::frame::Plane;
use crate::haar;
use crate::head::Own;
use crate::moved::{Place, add};
use crate::slant::{self, Block};
use crate::tables::{END, PLACES, RUN_END, Steps, Symbols, TOLD, Turn, Way};

/// The largest value that is taken as it is: far more than any picture has, and no sum of a transform of such goes over.
const LARGEST: i32 = 1 << 18;
/// How much is written of how long a band is before the rest: 255 says that it is in three bytes more.
const LONG: u32 = 255;
/// The bits of the second of two symbols that make a number begin here.
const LOW: u32 = 6;

/// What the head of one block, or of four, says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Heading {
    /// It is made of an earlier picture,
    is_moved: bool,
    /// from so far down and to the right.
    motion: [i32; 2],
    /// Which of its blocks have something stored.
    coded: u8,
    /// How much its step is above that of the band.
    step: i32,
}

/// What a band is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shape {
    pub(crate) way: Way,
    /// How many blocks across and down have one head: 1 or 2.
    pub(crate) across: usize,
    pub(crate) has_halves: bool,
    /// Blocks can be made of an earlier picture.
    pub(crate) has_past: bool,
    /// Blocks with nothing stored have a step too.
    pub(crate) has_all_steps: bool,
    /// How many times as far motions of the first band go.
    pub(crate) ratio: i32,
}

impl Shape {
    /// The side of a block, and of what has a head.
    pub(crate) fn sides(&self) -> (usize, usize) {
        let own: usize = if self.way.is_small { 4 } else { 8 };
        (own, own.wrapping_mul(self.across))
    }
}

/// A motion of the first band, in the samples of a smaller one: halves away from zero.
fn smaller(own: i32, ratio: i32) -> i32 {
    if ratio < 2 {
        return own;
    }
    let size = own.saturating_abs().saturating_add(ratio.wrapping_shr(1));
    size.checked_div(ratio).unwrap_or(0).wrapping_mul(own.signum())
}

/// Reads the heads; `first` are those of the first band.
fn headings(
    bits: &mut Bits<'_>,
    (own, book, shape): (&Own<'_>, &Book, &Shape),
    first: &[Heading],
    to: &mut [Heading],
) {
    let mut motion = [0i32; 2];
    let mut first = if first.len() == to.len() { first } else { &[] }.iter();
    for to in to {
        if bits.is_over() {
            return;
        }
        let like = first.next();
        let of = like.filter(|_| own.as_first);
        let step = like.filter(|_| own.steps_as_first && own.has_steps).map(|own| own.step);
        *to = Heading { is_moved: shape.has_past, ..Heading::default() };
        let is_empty = bits.flag();
        if !is_empty {
            to.is_moved = match of {
                Some(own) => own.is_moved,
                None => shape.has_past && bits.flag(),
            };
            to.coded = bits.small(if shape.across > 1 { 4 } else { 1 });
        }
        // (Of those that say nothing else it is told even if the band has no steps.)
        let has_step =
            to.coded > 0 && own.has_steps || shape.has_all_steps && (is_empty || own.has_steps);
        to.step = match step {
            Some(own) => own,
            None if has_step => bits.signed(book),
            None => 0,
        };
        if let Some(own) = of {
            to.motion = own.motion;
        } else if to.is_moved && !is_empty {
            for own in &mut motion {
                *own = own.wrapping_add(bits.signed(book));
            }
            to.motion = motion;
        }
    }
}

/// Reads what is stored of a block; `None` if that is none, and else how many values there were but for the first place.
#[inline]
fn values(
    bits: &mut Bits<'_>,
    (book, symbols): (&Book, &Symbols),
    (steps, places): (&[u16], &[u8; PLACES]),
    to: &mut Block,
) -> Option<bool> {
    let mut rest = steps.iter().zip(places);
    let mut is_flat = true;
    let mut is_first = true;
    loop {
        let symbol = usize::try_from(bits.code(book)).ok()?;
        let &[run, number] = symbols.get(symbol)?;
        let (run, number) = match run {
            // (One that is said to have something has to have it.)
            END => return (!is_first).then_some(is_flat),
            TOLD => {
                let run = bits.code(book);
                let low = bits.code(book);
                (usize::try_from(run).ok()?, low | bits.code(book).wrapping_shl(LOW))
            }
            RUN_END.. => return None,
            _ => (run.into(), number.into()),
        };
        let (&step, &place) = rest.nth(run)?;
        let (step, number) = (i32::from(step), signed(number));
        // (Somewhat more than so many steps: values are nearer to the middle than to the edge of what they stand for.)
        let more = if step < 2 { 0 } else { (step ^ 1).wrapping_sub(1).wrapping_shr(1) };
        let size = number.saturating_abs().saturating_mul(step).saturating_add(more).min(LARGEST);
        let own = if number < 0 { size.wrapping_neg() } else { size };
        let own = if number == 0 { 0 } else { own };
        *to.get_mut(usize::from(place.wrapping_shr(3)))?.get_mut(usize::from(place & 7))? = own;
        is_flat &= is_first && run == 0;
        is_first = false;
    }
}

/// Decodes a band over what `to` has: the earlier picture, or nothing. Says how many bytes it was, and whether all was right.
pub(crate) fn band(
    own: &Own<'_>,
    (book, shape): (&Book, &Shape),
    (past, first): (Option<&Plane>, &[Heading]),
    to: &mut Plane,
    headings_to: &mut Vec<Heading>,
) -> Result<(usize, bool), Error> {
    let mut bits = Bits::new(own.data);
    let (side, large) = shape.sides();
    let large = large.max(1);
    let (width, height) = (to.width, to.height);
    let wide = width.div_ceil(large).max(1);
    let count = wide.saturating_mul(height.div_ceil(large));
    headings_to.clear();
    let is_empty = bits.flag();
    if is_empty && !(own.as_first && first.len() == count) {
        // (Nothing is stored of it, and it stays as it was.)
        return Ok((1, past.is_some() && !bits.is_over()));
    }
    headings_to.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    headings_to.resize(count, Heading::default());
    if is_empty {
        // (But it moves as the first band does.)
        for (to, from) in headings_to.iter_mut().zip(first) {
            *to = Heading { is_moved: shape.has_past, motion: from.motion, ..Heading::default() };
        }
    }
    let long = (!is_empty && bits.flag()).then(|| match bits.read(8) {
        LONG => bits.read(24),
        own => own,
    });
    bits.align();
    if !is_empty {
        headings(&mut bits, (own, book, shape), first, headings_to);
    }
    bits.align();
    let (mut steps, mut known): (Steps, _) = ([0; PLACES], None);
    let places = shape.way.places();
    let all: &[(usize, usize)] =
        if shape.across > 1 { &[(0, 0), (1, 0), (0, 1), (1, 1)] } else { &[(0, 0)] };
    let mut sum = 0i32;
    let rows = headings_to.chunks(wide).zip((0..height).step_by(large));
    for (row, y) in rows {
        for (heading, x) in row.iter().zip((0..width).step_by(large)) {
            let step = (heading.is_moved, heading.step);
            if heading.coded > 0 && known != Some(step) {
                // (Most are as those before.)
                let level = heading.step.saturating_add(own.step.into());
                shape.way.steps(heading.is_moved, level, &mut steps);
                known = Some(step);
            }
            let steps = steps.get(..shape.way.count()).unwrap_or_default();
            let mut coded = heading.coded;
            for &(right, down) in all {
                let has_own = coded & 1 == 1;
                coded = coded.wrapping_shr(1);
                if !has_own && heading.is_moved && heading.motion == [0; 2] {
                    // (It is there already.)
                    continue;
                }
                let mut block = [[0; 8]; 8];
                let mut is_flat = true;
                if has_own {
                    let read =
                        values(&mut bits, (&own.book, &own.symbols), (steps, places), &mut block);
                    let Some(own) = read.filter(|_| !bits.is_over()) else {
                        return Ok((bits.bytes(), false));
                    };
                    is_flat = own;
                }
                if !heading.is_moved && shape.way.is_carried {
                    // (The first value is told as how much it is above that of the block before.)
                    let [[first, ..], ..] = &mut block;
                    sum = sum.saturating_add(*first).min(LARGEST).max(LARGEST.wrapping_neg());
                    *first = sum;
                }
                let is_small = shape.way.is_small;
                match shape.way.turn {
                    Turn::Plain => {}
                    Turn::Slant if is_flat => slant::flat(&mut block),
                    Turn::Slant => slant::both(&mut block, is_small),
                    Turn::SlantRows => slant::rows(&mut block, is_small),
                    Turn::SlantColumns => slant::columns(&mut block, is_small),
                    Turn::Haar => haar::both(&mut block, is_small),
                    Turn::HaarRows => haar::rows(&mut block, is_small),
                    Turn::HaarColumns => haar::columns(&mut block, is_small),
                }
                let x = x.wrapping_add(right.wrapping_mul(side));
                let y = y.wrapping_add(down.wrapping_mul(side));
                if let Some(past) = past.filter(|_| heading.is_moved) {
                    let ratio = if own.as_first { shape.ratio } else { 1 };
                    let motion = heading.motion.map(|own| smaller(own, ratio));
                    add(&mut block, past, Place { x, y, motion, has_halves: shape.has_halves });
                }
                to.put((x, y), side, &block);
            }
        }
    }
    bits.align();
    let end = long.and_then(|own| usize::try_from(own).ok());
    let is_right = end.is_none_or(|own| own == bits.bytes()) && !bits.is_over();
    Ok((bits.bytes(), is_right && (past.is_some() || !shape.has_past)))
}
