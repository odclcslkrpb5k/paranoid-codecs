//! Pictures as they are kept, and the making of one out of its data.

use crate::bits::{Bits, Unit, Units, code, plain};
use crate::blocks::{Lights, Reader, Sight, State, Task};
use crate::header::{FIELD, Head, Kind, Lines, Profile, SLICE, Sequence, Told};
use crate::motion::{Light, View, within};
use crate::{Error, many};
use std::borrow::Cow;
use std::iter::Peekable;
use std::sync::atomic::AtomicBool;

/// What a sample is where nothing is known of it.
pub(crate) const GREY: u8 = 128;

/// How many macroblocks a row has, and how many rows there are; and how many samples of these are of the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shape {
    pub(crate) across: usize,
    pub(crate) down: usize,
    pub(crate) size: (usize, usize),
    /// What lies beyond the picture is as its last samples; if not, as the last of its macroblocks.
    is_exact: bool,
}

impl Shape {
    /// That of one of its fields.
    fn field(self, is_second: bool) -> Self {
        let (width, height) = self.size;
        let height = height.saturating_add(usize::from(!is_second)).wrapping_shr(1);
        Self { down: height.div_ceil(16), size: (width, height), ..self }
    }

    pub(crate) fn of(film: &Sequence, told: &Told) -> Self {
        let [thin, low] = told.is_small;
        let own = |own: u32, is_small: bool| {
            let own = usize::try_from(own).unwrap_or(0);
            if is_small {
                (own.div_ceil(16).saturating_mul(8).div_ceil(16), own.div_ceil(2))
            } else {
                (own.div_ceil(16), own)
            }
        };
        let ((across, width), (down, height)) = (own(film.size.0, thin), own(film.size.1, low));
        let is_exact = film.profile == Profile::Advanced;
        Self { across, down, size: (width, height), is_exact }
    }

    /// How wide and high a macroblock is in a plane.
    #[inline]
    pub(crate) fn block(plane: usize) -> usize {
        if plane == 0 { 16 } else { 8 }
    }

    /// How many samples a row of a plane has, and how many rows there are.
    pub(crate) fn plane(self, plane: usize) -> (usize, usize) {
        let size = Self::block(plane);
        (self.across.saturating_mul(size), self.down.saturating_mul(size))
    }

    /// How many of these are to be seen.
    pub(crate) fn seen(self, plane: usize) -> (usize, usize) {
        let (width, height) = self.size;
        if plane == 0 { (width, height) } else { (width.div_ceil(2), height.div_ceil(2)) }
    }
}

/// A picture as it is made and referred to: whole macroblocks.
#[derive(Debug)]
pub(crate) struct Frame {
    pub(crate) shape: Shape,
    pub(crate) planes: [Vec<u8>; 3],
    /// Its lines are of two fields.
    pub(crate) by_lines: bool,
    /// How others see the lines of its first field, and of its second, after that was made: of one whose second field has the first in
    /// another light.
    pub(crate) lights: [Option<Lights>; 2],
    /// How it sees those of the frame before; and so does all between the two.
    pub(crate) before: [Option<Lights>; 2],
    /// The motion of each macroblock of its fields, and whether it is to the field with the other lines.
    pub(crate) fields: [Vec<([i16; 2], bool)>; 2],
    /// The motion of each macroblock, of a picture that others can be between and that has any.
    pub(crate) motions: Vec<[i16; 2]>,
    /// The same of the upper half and the lower of each, or of the first field and the second.
    pub(crate) pairs: Vec<[[i16; 2]; 2]>,
}

/// Another picture that one is made of.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Other<'a> {
    pub(crate) frame: &'a Frame,
    pub(crate) told: &'a Told,
}

impl Frame {
    fn new(shape: Shape) -> Result<Self, Error> {
        let plane = |plane| {
            let (wide, high) = shape.plane(plane);
            many(wide.saturating_mul(high), GREY)
        };
        Ok(Self {
            shape,
            planes: [plane(0)?, plane(1)?, plane(2)?],
            motions: Vec::new(),
            pairs: Vec::new(),
            fields: [Vec::new(), Vec::new()],
            lights: [None; 2],
            before: [None; 2],
            by_lines: false,
        })
    }

    /// The same samples once more, as others see them.
    fn like(other: &Self) -> Result<Self, Error> {
        let mut own = Self::new(other.shape)?;
        for ((to, from), plane) in own.planes.iter_mut().zip(&other.planes).zip(0..usize::MAX) {
            let (step, _) = other.shape.plane(plane);
            let rows = to.chunks_mut(step.max(1)).zip(from.chunks(step.max(1)));
            for ((to, from), light) in rows.zip([0usize, 1].into_iter().cycle()) {
                let light = other.lights.get(light).and_then(Option::as_ref);
                let light = light.map(|[own, colour]| if plane == 0 { own } else { colour });
                for (to, from) in to.iter_mut().zip(from) {
                    let seen = light.and_then(|own| own.get(usize::from(*from)));
                    *to = seen.copied().unwrap_or(*from);
                }
            }
        }
        own.before = other.lights;
        Ok(own)
    }

    /// Takes the lines of one of its fields.
    fn weave(&mut self, field: &Self, is_second: bool) {
        for (plane, (to, from)) in (0..3).zip(self.planes.iter_mut().zip(&field.planes)) {
            let (step, _) = self.shape.plane(plane);
            let to = to.chunks_mut(step.max(1)).skip(is_second.into()).step_by(2);
            for (to, from) in to.zip(from.chunks(step.max(1))) {
                for (to, from) in to.iter_mut().zip(from) {
                    *to = *from;
                }
            }
        }
    }

    /// All lines of a plane, as others see it.
    #[inline]
    pub(crate) fn view<'a>(
        &'a self,
        plane: usize,
        light: [Option<&'a Light>; 2],
    ) -> Option<View<'a>> {
        let (step, high) = self.shape.plane(plane);
        let (width, height) =
            if self.shape.is_exact { self.shape.seen(plane) } else { (step, high) };
        let data = self.planes.get(plane)?;
        let by_lines = self.by_lines;
        Some(View { data, step, width, height, by_lines, field: None, light })
    }

    /// The samples from some macroblock on, and how far a line is from the next.
    #[inline]
    pub(crate) fn at(&mut self, plane: usize, (x, y): (usize, usize)) -> (&mut [u8], usize) {
        let size = Shape::block(plane);
        let (step, _) = self.shape.plane(plane);
        let first = y.saturating_mul(size).saturating_mul(step);
        let first = first.saturating_add(x.saturating_mul(size));
        let own = self.planes.get_mut(plane).and_then(|own| own.get_mut(first..));
        (own.unwrap_or_default(), step)
    }

    /// The same for one of its six blocks.
    #[inline]
    pub(crate) fn block(&mut self, block: usize, at: (usize, usize)) -> (&mut [u8], usize) {
        let plane = block.saturating_sub(3);
        let (own, step) = self.at(plane, at);
        let first = match block {
            1 => 8,
            2 => step.saturating_mul(8),
            3 => step.saturating_mul(8).saturating_add(8),
            _ => 0,
        };
        (own.get_mut(first..).unwrap_or_default(), step)
    }

    /// The same where a macroblock may have the lines of one field in its first two blocks, and those of the other in the next.
    #[inline]
    pub(crate) fn block_by(
        &mut self,
        block: usize,
        at: (usize, usize),
        by_lines: bool,
    ) -> (&mut [u8], usize) {
        if !by_lines || block > 3 {
            return self.block(block, at);
        }
        let (own, step) = self.at(0, at);
        let first = (block >> 1).saturating_mul(step).saturating_add((block & 1).wrapping_mul(8));
        (own.get_mut(first..).unwrap_or_default(), step.saturating_mul(2))
    }

    /// Puts something where macroblocks are missing: what an earlier picture has there; or the last line above.
    fn mend(&mut self, done: &[bool], past: Option<(&Self, Option<bool>)>) {
        let across = self.shape.across.max(1);
        for plane in 0..3 {
            let size = Shape::block(plane);
            let (step, _) = self.shape.plane(plane);
            for (y, row) in (0..usize::MAX).zip(done.chunks(across)) {
                for (x, _) in (0..usize::MAX).zip(row).filter(|own| !own.1) {
                    let start = y.saturating_mul(size).saturating_mul(step);
                    let start = start.saturating_add(x.saturating_mul(size));
                    // (Of a field, every other line of a frame.)
                    let (first, by) = match past.and_then(|own| own.1) {
                        None => (0, 1usize),
                        Some(is_second) => (step.saturating_mul(is_second.into()), 2),
                    };
                    let row = start.saturating_sub(x.saturating_mul(size)).saturating_mul(by);
                    let place = row.saturating_add(first).saturating_add(x.saturating_mul(size));
                    let from = past.and_then(|own| own.0.planes.get(plane)?.get(place..));
                    let mut above = [GREY; 16];
                    if let Some(line) = start.checked_sub(step).filter(|_| from.is_none()) {
                        let own = self.planes.get(plane).and_then(|own| own.get(line..));
                        for (to, own) in above.iter_mut().zip(own.unwrap_or_default()) {
                            *to = *own;
                        }
                    }
                    let (to, step) = self.at(plane, (x, y));
                    let mut lines = from.unwrap_or_default().chunks(step.saturating_mul(by).max(1));
                    for to in to.chunks_mut(step.max(1)).take(size) {
                        let own = lines.next().unwrap_or(&above);
                        for (to, own) in to.iter_mut().take(size).zip(own) {
                            *to = *own;
                        }
                    }
                }
            }
        }
    }
}

/// The samples of a picture of half the contrast as they are to be seen.
pub(crate) fn full(own: u8) -> u8 {
    within(i32::from(own).wrapping_sub(128).wrapping_mul(2).wrapping_add(128))
}

/// How a picture sees another: brightness and colours (§8.3.4.11, §8.3.8).
fn light(told: &Told, past: &Told, by: Option<[u8; 2]>) -> Option<Lights> {
    if told.is_flat == past.is_flat && by.is_none() {
        return None;
    }
    let (mut own, mut colour) = ([0; 256], [0; 256]);
    for ((to, colour), at) in own.iter_mut().zip(&mut colour).zip(0u8..=255) {
        let seen = match (past.is_flat, told.is_flat) {
            (false, true) => (at >> 1).wrapping_add(64),
            (true, false) => full(at),
            _ => at,
        };
        (*to, *colour) = (seen, seen);
        if let Some([scale, more]) = by {
            let (scale, more) = (i32::from(scale), i32::from(more));
            let v = i32::from(seen);
            // (6 bits of the parts of samples.)
            let (scale, more) = if scale == 0 {
                let own = 255i32.wrapping_sub(more.wrapping_mul(2));
                (-64, if more > 31 { own.wrapping_add(128) } else { own })
            } else {
                (scale.wrapping_add(32), if more > 31 { more.wrapping_sub(64) } else { more })
            };
            let sum = scale.wrapping_mul(v).wrapping_add(more.wrapping_mul(64));
            *to = within(sum.wrapping_add(32).wrapping_shr(6));
            let sum = scale.wrapping_mul(v.wrapping_sub(128)).wrapping_add(128 * 64);
            *colour = within(sum.wrapping_add(32).wrapping_shr(6));
        }
    }
    Some([own, colour])
}

/// One light after the other.
fn after(first: Option<&Lights>, then: Option<&Lights>) -> Option<Lights> {
    let Some(first) = first else { return then.copied() };
    let mut own = *first;
    if let Some(then) = then {
        for (own, then) in own.iter_mut().zip(then) {
            for own in own {
                *own = then.get(usize::from(*own)).copied().unwrap_or(0);
            }
        }
    }
    Some(own)
}

/// The other pictures that one is made of.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Others<'a> {
    pub(crate) past: Option<Other<'a>>,
    pub(crate) next: Option<Other<'a>>,
}

/// Which row a slice begins with (§7.1.2.1).
fn slice(rest: &[u8]) -> usize {
    usize::try_from(Bits::new(rest).read(9)).unwrap_or(usize::MAX)
}

/// A picture out of its data, which begins at some place of its sample; and whether all of it was there.
pub(crate) fn make(
    film: &Sequence,
    told: &Told,
    (data, at): (&[u8], usize),
    others: Others<'_>,
    stop: &AtomicBool,
) -> Result<(Frame, bool), Error> {
    let shape = Shape::of(film, told);
    let past = others.past.filter(|own| own.frame.shape == shape);
    let next = others.next.filter(|own| own.frame.shape == shape);
    if told.kind == Kind::Same {
        return match past {
            Some(own) => {
                let mut frame = Frame::like(own.frame)?;
                frame.by_lines = told.lines != Lines::Whole;
                Ok((frame, true))
            }
            None => Ok((Frame::new(shape)?, false)),
        };
    }
    let is_new = film.profile == Profile::Advanced;
    let end = if is_new { code(data, at).unwrap_or(data.len()) } else { data.len() };
    let own = data.get(at..end).unwrap_or_default();
    let units = Units { data, at: end }
        .filter(|own| is_new && matches!(own.kind, SLICE | FIELD))
        .peekable();
    let bytes = if is_new { Cow::Owned(plain(own)?) } else { Cow::Borrowed(own) };
    let mut bits = Bits::new(&bytes);
    // (All that was read of it once already.)
    let again = Told::read(film, &mut bits, bytes.len())?;
    let known = Known { film, told, past, next, stop };
    if told.lines == Lines::Fields {
        return known.fields(&again, bits, units);
    }
    known.whole(shape, bits, units)
}

/// What is known of a picture before it is read.
#[derive(Clone, Copy)]
struct Known<'a> {
    film: &'a Sequence,
    told: &'a Told,
    past: Option<Other<'a>>,
    next: Option<Other<'a>>,
    stop: &'a AtomicBool,
}

/// How pictures are seen.
type Seen = [Option<Lights>; 2];

fn sight<'a>(own: Other<'a>, field: Option<bool>, lights: &'a Seen) -> Sight<'a> {
    let [even, odd] = lights;
    Sight { frame: own.frame, field, lights: [even.as_ref(), odd.as_ref()] }
}

impl Known<'_> {
    /// One that is not two fields.
    fn whole<'d>(
        self,
        shape: Shape,
        bits: Bits<'_>,
        mut units: Peekable<impl Iterator<Item = Unit<'d>>>,
    ) -> Result<(Frame, bool), Error> {
        let Self { film, told, past, next, stop } = self;
        let mut before = [None; 2];
        if let Some(past) = past {
            for ((to, by), old) in before.iter_mut().zip(told.light).zip(&past.frame.lights) {
                *to = after(old.as_ref(), light(told, past.told, by).as_ref());
            }
        }
        if let (Kind::Both, Some(next)) = (told.kind, next) {
            // The light of the picture after this is that in which this one sees the one before, too.
            if film.profile == Profile::Advanced {
                before = next.frame.before;
            } else if let Some(past) = past {
                before = [light(told, past.told, next.told.light[0]); 2];
            }
        }

        let task = Task {
            film,
            told,
            head: &Head::default(),
            next: next.map(|own| own.frame),
            sees: [
                [past.map(|own| sight(own, None, &before)), None],
                [next.map(|own| sight(own, None, &own.frame.lights)), None],
            ],
            is_bottom: false,
            is_later: false,
            distances: [0; 2],
            stop,
        };
        let by_lines = told.lines != Lines::Whole;
        let (mut frame, state, whole) = one(&task, (shape, by_lines, 0), bits, &mut units)?;
        if !whole {
            frame.mend(&state.done, past.map(|own| (own.frame, None)));
        }
        frame.before = before;
        if told.kind == Kind::Past {
            frame.motions = state.motions(film.profile, shape)?;
            frame.pairs = state.pairs()?;
        }
        Ok((frame, whole && !state.lacks))
    }

    /// The two fields of a frame. (What the first says of itself is read again, as its data goes on after that.)
    fn fields<'d>(
        self,
        own: &Told,
        bits: Bits<'_>,
        mut units: Peekable<impl Iterator<Item = Unit<'d>>>,
    ) -> Result<(Frame, bool), Error> {
        let Self { film, past, next, stop, .. } = self;
        let shape = Shape::of(film, own);
        let mut frame = Frame::new(shape)?;
        frame.by_lines = true;
        // How far it is from the two others (§10.4.6).
        let mut distances = [own.distance, 0];
        let mut before = past.map_or([None; 2], |own| own.frame.lights);
        if matches!(own.kind, Kind::Both | Kind::Alone) {
            let far = i32::from(next.map_or(0, |own| own.told.distance));
            let first = own.way.wrapping_mul(far).wrapping_shr(8);
            let rest = far.wrapping_sub(first).wrapping_sub(1);
            distances = [first, rest].map(|own| u8::try_from(own.max(0)).unwrap_or(0));
            before = next.map_or([None; 2], |own| own.frame.before);
        }
        let first_is_bottom = !own.top_first;
        // The first field, how it is seen, and how many rows it has.
        let mut first: Option<(Frame, Option<Lights>)> = None;
        let mut rows = 0;
        let mut whole = true;
        for (at, is_later) in [(0usize, false), (1, true)] {
            let is_bottom = first_is_bottom != is_later;
            let data;
            let mut told = own.of(at);
            let bits = if is_later {
                while units.next_if(|own| own.kind != FIELD).is_some() {}
                let Some(unit) = units.next() else {
                    // (As the other, then.)
                    whole = false;
                    if let Some((first, _)) = &first {
                        frame.weave(first, is_bottom);
                    }
                    break;
                };
                data = plain(unit.rest)?;
                let mut bits = Bits::new(&data);
                told = told.rest(film, &mut bits)?;
                bits
            } else {
                bits
            };
            for ((to, by), i) in before.iter_mut().zip(told.light).zip([false, true]) {
                if told.kind != Kind::Past || by.is_none() {
                    continue;
                }
                let light = light(&told, &told, by);
                match &mut first {
                    Some((_, first)) if i == first_is_bottom => *first = light,
                    _ => *to = after(to.as_ref(), light.as_ref()),
                }
            }

            let old = |is_second| past.map(|own| sight(own, Some(is_second), &before));
            let after = |is_second| next.map(|own| sight(own, Some(is_second), &own.frame.lights));
            let own_first = first.as_ref().map(|(frame, light)| Sight {
                frame,
                field: None,
                lights: [light.as_ref(); 2],
            });
            let other = if is_later { own_first } else { old(!is_bottom) };
            let task = Task {
                film,
                told: &told,
                head: &Head::default(),
                next: next.map(|own| own.frame),
                sees: [[old(is_bottom), other], [after(is_bottom), after(!is_bottom)]],
                is_bottom,
                is_later,
                distances,
                stop,
            };
            let shape = shape.field(is_bottom);
            let (mut made, state, is_whole) = one(&task, (shape, false, rows), bits, &mut units)?;
            rows = shape.down;
            if !is_whole {
                let old = past.map(|own| (own.frame, Some(is_bottom)));
                made.mend(&state.done, old);
            }
            whole &= is_whole && !state.lacks;
            if told.kind == Kind::Past {
                let [upper, lower] = &mut frame.fields;
                *(if is_bottom { lower } else { upper }) = state.fields()?;
            }
            frame.weave(&made, is_bottom);
            if !is_later {
                first = Some((made, None));
            }
        }
        frame.before = before;
        if let Some((_, light)) = first {
            let [upper, lower] = &mut frame.lights;
            *(if first_is_bottom { lower } else { upper }) = light;
        }
        Ok((frame, whole))
    }
}

/// Makes one picture, or a field, of the data up to the next that is no slice: also whether all of it was there. Slices count their rows from
/// some number on.
fn one<'d>(
    task: &Task<'_>,
    (shape, by_lines, rows): (Shape, bool, usize),
    mut bits: Bits<'_>,
    units: &mut Peekable<impl Iterator<Item = Unit<'d>>>,
) -> Result<(Frame, State, bool), Error> {
    let size = (shape.across, shape.down);
    let head = Head::read(task.film, task.told, size, &mut bits)?;
    let task = Task { head: &head, ..*task };
    let mut frame = Frame::new(shape)?;
    frame.by_lines = by_lines;
    let mut state = State::new(&task, shape)?;
    let end = |units: &mut Peekable<_>| {
        let next = units.peek().filter(|own: &&Unit<'_>| own.kind == SLICE);
        next.map_or(shape.down, |own| slice(own.rest).saturating_sub(rows))
    };
    let last = end(units);
    let mut whole = Reader::new(&task, bits, &mut frame, &mut state).rows(0, last);
    while let Some(unit) = units.next_if(|own| own.kind == SLICE) {
        let last = end(units);
        let data = plain(unit.rest)?;
        let mut bits = Bits::new(&data);
        bits.skip(9);
        let mut own = None;
        if bits.flag() {
            // (The same as the picture said, for one that has lost that.)
            let told = Told::start(task.film, &mut bits, data.len());
            let told = told.and_then(|own| own.of(task.is_later.into()).rest(task.film, &mut bits));
            own = told.and_then(|told| Head::read(task.film, &told, size, &mut bits)).ok();
            whole &= own.is_some();
        }
        let first = slice(unit.rest).saturating_sub(rows);
        let task = Task { head: own.as_ref().unwrap_or(&head), ..task };
        whole &= Reader::new(&task, bits, &mut frame, &mut state).rows(first, last);
    }
    whole &= state.done.iter().all(|own| *own);
    state.finish(&task, &mut frame);
    Ok((frame, state, whole))
}
