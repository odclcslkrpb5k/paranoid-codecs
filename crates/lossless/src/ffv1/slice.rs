//! The samples of a slice (3 and 4.7), each guessed from those around it.

use super::range::{Coder, FRESH, States, Steps};
use super::rice::{Bits, Mean};
use super::setup::{Set, Setup, Store};
use crate::{Colours, Error, many};
use std::sync::atomic::{AtomicBool, Ordering};

/// What the contexts of a plane have learnt.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Memory {
    states: Vec<States>,
    means: Vec<Mean>,
    /// Which set of tables it is for.
    set: usize,
}

impl Memory {
    /// Where every picture that stands for itself begins.
    pub(crate) fn fresh(&mut self, setup: &Setup, which: usize) -> Result<(), Error> {
        let Some(set) = setup.sets.get(which) else {
            return Err(Error::Corrupt("tables that there are not"));
        };
        self.set = which;
        let room = |_e| Error::OutOfMemory;
        self.states.clear();
        self.means.clear();
        match setup.store {
            Store::Range => {
                self.states.try_reserve_exact(set.contexts).map_err(room)?;
                if set.first.is_empty() {
                    self.states.resize(set.contexts, FRESH);
                } else {
                    self.states.extend_from_slice(&set.first);
                }
            }
            Store::Rice => {
                self.means.try_reserve_exact(set.contexts).map_err(room)?;
                self.means.resize(set.contexts, Mean::FRESH);
            }
        }
        Ok(())
    }

    pub(crate) fn is_for(&self, which: usize) -> bool {
        self.set == which && !(self.states.is_empty() && self.means.is_empty())
    }

    /// As it is in another, in memory that is there.
    pub(crate) fn copy(&mut self, from: &Self) -> Result<(), Error> {
        let room = |_e| Error::OutOfMemory;
        self.states.clear();
        self.states.try_reserve_exact(from.states.len()).map_err(room)?;
        self.states.extend_from_slice(&from.states);
        self.means.clear();
        self.means.try_reserve_exact(from.means.len()).map_err(room)?;
        self.means.extend_from_slice(&from.means);
        self.set = from.set;
        Ok(())
    }
}

/// Where differences come from.
pub(crate) enum Source<'a> {
    Range(Coder<'a>),
    Rice(Bits<'a>),
}

/// How differences and samples are cut to their bits.
#[derive(Clone, Copy)]
struct Form {
    bits: u32,
    /// Samples of 16 bits are taken for numbers from -32,768 on where one is guessed (3.3.1).
    is_signed: bool,
}

impl Form {
    fn guess(self, left: i32, above: i32, corner: i32) -> i32 {
        let signed = |own: i32| {
            if self.is_signed && own >= 0x8000 { own.wrapping_sub(0x1_0000) } else { own }
        };
        let (left, above, corner) = (signed(left), signed(above), signed(corner));
        let slope = left.wrapping_add(above).wrapping_sub(corner);
        slope.clamp(left.min(above), left.max(above))
    }

    fn sample(self, guess: i32, more: i32) -> i32 {
        guess.wrapping_add(more) & 1i32.wrapping_shl(self.bits).wrapping_sub(1)
    }
}

/// The samples around one: those to its left, and what was read of the lines above.
struct Around {
    far: i32,
    left: i32,
    corner: i32,
    above: i32,
}

impl Around {
    #[expect(clippy::indexing_slicing, reason = "a byte is less than 256")]
    fn context(&self, set: &Set, right: i32, top: i32) -> i32 {
        let around = [
            self.left.wrapping_sub(self.corner),
            self.corner.wrapping_sub(self.above),
            self.above.wrapping_sub(right),
            self.far.wrapping_sub(self.left),
            top.wrapping_sub(self.above),
        ];
        let mut context = 0i32;
        for (table, own) in set.tables.iter().zip(around) {
            context = context.wrapping_add(table[usize::from(own.to_le_bytes()[0])]);
        }
        context
    }

    fn next(&mut self, own: i32, right: i32) {
        self.far = self.left;
        self.left = own;
        self.corner = self.above;
        self.above = right;
    }
}

/// How many places a line has before its first sample. (And one after its last.)
const BEFORE: usize = 2;

/// Three lines of a plane: the last two, and the one that is read; each with what lies beside it (3.1).
struct Lines {
    top: Vec<i32>,
    above: Vec<i32>,
    own: Vec<i32>,
}

impl Lines {
    fn new(width: usize) -> Result<Self, Error> {
        let one = || many(width.saturating_add(BEFORE).saturating_add(1), 0i32);
        Ok(Self { top: one()?, above: one()?, own: one()? })
    }

    /// Goes to the next line.
    fn turn(&mut self) {
        std::mem::swap(&mut self.top, &mut self.above);
        std::mem::swap(&mut self.above, &mut self.own);
    }

    fn samples(&self) -> &[i32] {
        let end = self.own.len().saturating_sub(1);
        self.own.get(BEFORE..end).unwrap_or_default()
    }

    /// The samples around the first; and for each sample where it goes to, the one above to its right, and the one two lines above.
    fn begin(&mut self) -> (Around, impl Iterator<Item = (&mut i32, (i32, i32))>) {
        let first = |own: &[i32], at: usize| own.get(at).copied().unwrap_or(0);
        let left = first(&self.above, BEFORE);
        let around = Around { far: 0, left, corner: first(&self.above, 1), above: left };
        if let Some(to) = self.own.get_mut(1) {
            *to = left;
        }
        let end = self.own.len().saturating_sub(1);
        let own = self.own.get_mut(BEFORE..end).unwrap_or_default().iter_mut();
        let right = self.above.iter().skip(BEFORE.saturating_add(1)).copied();
        let top = self.top.iter().skip(BEFORE).copied();
        (around, own.zip(right.zip(top)))
    }

    /// The place after the last sample is as the last.
    fn end(&mut self) {
        if let [.., last, after] = &mut self.own[..] {
            *after = *last;
        }
    }
}

/// Reads a line whose differences are range coded. None, if there is a number that is too large.
fn range(
    coder: &mut Coder<'_>,
    steps: &Steps,
    (set, memory): (&Set, &mut Memory),
    lines: &mut Lines,
    form: Form,
) -> Option<()> {
    let (mut around, all) = lines.begin();
    for (to, (right, top)) in all {
        let context = around.context(set, right, top);
        let states = memory.states.get_mut(usize::try_from(context.unsigned_abs()).ok()?)?;
        let more = coder.number(states, steps, true)?;
        let more = if context < 0 { more.wrapping_neg() } else { more };
        let guess = form.guess(around.left, around.above, around.corner);
        *to = form.sample(guess, more);
        around.next(*to, right);
    }
    Some(())
}

/// Reads one whose differences are Golomb-Rice codes, with runs of none where all around is alike (3.8.2).
fn rice(
    bits: &mut Bits<'_>,
    run: &mut usize,
    (set, memory): (&Set, &mut Memory),
    lines: &mut Lines,
    form: Form,
) -> Option<()> {
    let width = lines.samples().len();
    let (mut around, all) = lines.begin();
    // How many differences of 0 are to come, if a run was begun; and whether another may follow.
    let mut going: Option<(u32, bool)> = None;
    for ((to, (right, top)), x) in all.zip(0..usize::MAX) {
        let context = around.context(set, right, top);
        if context == 0 && going.is_none() {
            going = Some((0, true));
        }
        let mean = memory.means.get_mut(usize::try_from(context.unsigned_abs()).ok()?)?;
        let more = match going {
            None => mean.read(bits, form.bits),
            Some((left, has_more)) => {
                let (left, has_more) = if left == 0 && has_more {
                    bits.run(run, width.saturating_sub(x))
                } else {
                    (left, has_more)
                };
                if let Some(left) = left.checked_sub(1) {
                    going = Some((left, has_more));
                    0
                } else {
                    going = None;
                    // (It is not 0, so that none need say so.)
                    let own = mean.read(bits, form.bits);
                    if own >= 0 { own.wrapping_add(1) } else { own }
                }
            }
        };
        let more = if context < 0 { more.wrapping_neg() } else { more };
        let guess = form.guess(around.left, around.above, around.corner);
        *to = form.sample(guess, more);
        around.next(*to, right);
    }
    Some(())
}

/// Where a slice is in the picture, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) width: usize,
    pub(crate) height: usize,
}

impl Place {
    /// Whether two have pixels in common.
    pub(crate) fn is_over(self, other: Self) -> bool {
        let is_beside = |from: usize, long: usize, other: usize, more: usize| {
            from.saturating_add(long) <= other || other.saturating_add(more) <= from
        };
        !is_beside(self.x, self.width, other.x, other.width)
            && !is_beside(self.y, self.height, other.y, other.height)
    }

    /// Of a plane: colours may have fewer samples.
    pub(crate) fn of(self, setup: &Setup, plane: usize) -> Self {
        let Colours::Yuv { across, down } = setup.info.colours else { return self };
        if !matches!(plane, 1 | 2) {
            return self;
        }
        let less = |own: usize, by: u8| own.wrapping_shr(by.into());
        let up = |own: usize, by: u8| own.div_ceil(1usize.wrapping_shl(by.into()));
        Self {
            x: less(self.x, across),
            y: less(self.y, down),
            width: up(self.width, across),
            height: up(self.height, down),
        }
    }
}

/// A slice that is read.
pub(crate) struct Reader<'a> {
    pub(crate) source: Source<'a>,
    pub(crate) setup: &'a Setup,
    /// What the contexts know: of light, of colours, and of how opaque it is.
    pub(crate) memories: Vec<Memory>,
    /// Where in [`Bits::run`]'s table runs are by now.
    run: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(source: Source<'a>, setup: &'a Setup, memories: Vec<Memory>) -> Self {
        Self { source, setup, memories, run: 0 }
    }

    /// The next line of a plane. None, if some of it is missing or wrong.
    fn line(&mut self, plane: usize, lines: &mut Lines, form: Form) -> Option<()> {
        let memory = self.memories.get_mut(self.setup.kind(plane))?;
        let set = self.setup.sets.get(memory.set)?;
        lines.turn();
        let done = match &mut self.source {
            Source::Range(coder) => range(coder, &self.setup.steps, (set, memory), lines, form)
                .filter(|()| coder.is_sound()),
            Source::Rice(bits) => {
                rice(bits, &mut self.run, (set, memory), lines, form).filter(|()| bits.is_sound())
            }
        };
        lines.end();
        done
    }

    /// Reads all samples into planes of the slice's size. False, if some are missing or wrong.
    pub(crate) fn read(
        &mut self,
        place: Place,
        planes: &mut [Vec<u16>],
        stop: &AtomicBool,
    ) -> Result<bool, Error> {
        let info = self.setup.info;
        if info.colours == Colours::Rgb {
            return self.pixels(place.width, planes, stop);
        }
        let is_signed = info.depth == 16 && self.setup.store == Store::Range;
        let form = Form { bits: info.depth, is_signed };
        for (number, to) in (0..usize::MAX).zip(planes) {
            let width = place.of(self.setup, number).width;
            let mut lines = Lines::new(width)?;
            self.run = 0;
            for to in to.chunks_exact_mut(width.max(1)) {
                if stop.load(Ordering::Relaxed) {
                    return Err(Error::Stopped);
                }
                let done = self.line(number, &mut lines, form);
                for (to, own) in to.iter_mut().zip(lines.samples()) {
                    *to = low(*own);
                }
                if done.is_none() {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Red, green and blue, which are stored as light and two differences, a line of each in turn (3.7.2).
    fn pixels(
        &mut self,
        width: usize,
        planes: &mut [Vec<u16>],
        stop: &AtomicBool,
    ) -> Result<bool, Error> {
        let depth = self.setup.info.depth;
        let form = Form { bits: depth.saturating_add(1), is_signed: false };
        // (Green and blue have changed places in all films of 9 to 15 bits: 3.7.2.1.)
        let is_turned = (9..=15).contains(&depth) && !self.setup.info.has_alpha;
        let half = 1i32.wrapping_shl(depth);
        let [red, green, blue, alpha @ ..] = planes else { return Ok(false) };
        let count = red.len().checked_div(width).unwrap_or(0);
        let mut all = [Lines::new(width)?, Lines::new(width)?, Lines::new(width)?];
        let mut last = Lines::new(width)?;
        for y in 0..count {
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            for (number, lines) in (0..usize::MAX).zip(&mut all) {
                if self.line(number, lines, form).is_none() {
                    return Ok(false);
                }
            }
            let from = y.saturating_mul(width);
            let place = from..from.saturating_add(width);
            let [light, first, second] = &all;
            let to = red.get_mut(place.clone()).unwrap_or_default().iter_mut();
            let to = to.zip(green.get_mut(place.clone()).unwrap_or_default());
            let to = to.zip(blue.get_mut(place.clone()).unwrap_or_default());
            let from = light.samples().iter().zip(first.samples()).zip(second.samples());
            for (((red, green), blue), ((light, first), second)) in to.zip(from) {
                let (first, second) = (first.wrapping_sub(half), second.wrapping_sub(half));
                let base = light.wrapping_sub(first.wrapping_add(second) >> 2);
                let (first, second) = (first.wrapping_add(base), second.wrapping_add(base));
                *red = low(second);
                (*green, *blue) =
                    if is_turned { (low(first), low(base)) } else { (low(base), low(first)) };
            }
            if let Some(alpha) = alpha.first_mut() {
                if self.line(3, &mut last, form).is_none() {
                    return Ok(false);
                }
                let to = alpha.get_mut(place).unwrap_or_default();
                for (to, own) in to.iter_mut().zip(last.samples()) {
                    *to = low(*own);
                }
            }
        }
        Ok(true)
    }
}

fn low(own: i32) -> u16 {
    let [a, b, ..] = own.to_le_bytes();
    u16::from_le_bytes([a, b])
}
