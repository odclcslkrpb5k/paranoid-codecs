//! The samples of a slice (3 and 4.7), each guessed from those around it.

use crate::range::{Coder, FRESH, States};
use crate::setup::{Setup, Table};
use crate::{Colours, Info, Plane, Samples, crc};
use std::sync::atomic::{AtomicBool, Ordering};

/// The most bytes that a sample takes: of 17 bits it is stored in up to 36, each of which takes 5.2 at the most, where its state says that it is the least likely.
const DEAREST: usize = 24;
/// Bytes that are enough for the head of a slice, and for what is after its samples.
const MORE: usize = 256;

/// Where a slice is in the picture, in samples of a plane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) width: usize,
    pub(crate) height: usize,
}

impl Place {
    pub(crate) fn whole(info: &Info) -> Self {
        let size = |own: u32| usize::try_from(own).unwrap_or(0);
        Self { x: 0, y: 0, width: size(info.width), height: size(info.height) }
    }

    /// Of a plane: colours may have fewer samples.
    pub(crate) fn of(self, info: &Info, plane: usize) -> Self {
        let Colours::Yuv { across, down } = info.colours else { return self };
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

/// How differences are cut to their bits.
#[derive(Clone, Copy)]
struct Form {
    bits: u32,
    /// Samples of 16 bits are taken for numbers from -32,768 on where one is guessed (3.3.1).
    is_signed: bool,
}

impl Form {
    #[inline]
    fn guess(self, left: i32, above: i32, corner: i32) -> i32 {
        let signed = |own: i32| {
            if self.is_signed && own >= 0x8000 { own.wrapping_sub(0x1_0000) } else { own }
        };
        let (left, above, corner) = (signed(left), signed(above), signed(corner));
        let slope = left.wrapping_add(above).wrapping_sub(corner);
        slope.max(left.min(above)).min(left.max(above))
    }

    /// The nearest to 0 of all that stand for the same.
    #[inline]
    fn fold(self, own: i32) -> i32 {
        let unused = 32u32.wrapping_sub(self.bits);
        own.wrapping_shl(unused).wrapping_shr(unused)
    }
}

/// How many places a line has before its first sample. (And one after its last.)
const BEFORE: usize = 2;

/// Three lines of a plane: the last two, and the one that is written; each with what lies beside it (3.1). And what the contexts of its kind have learnt is elsewhere.
struct Lines {
    all: [Vec<i32>; 3],
}

impl Lines {
    fn new(width: usize) -> Option<Self> {
        let mut all = [Vec::new(), Vec::new(), Vec::new()];
        let long = width.saturating_add(BEFORE).saturating_add(1);
        for own in &mut all {
            own.try_reserve_exact(long).ok()?;
            own.resize(long, 0);
        }
        Some(Self { all })
    }

    /// Goes to the next line, which is to be filled.
    fn turn(&mut self) -> &mut [i32] {
        self.all.rotate_left(1);
        let [_, _, own] = &mut self.all;
        let end = own.len().saturating_sub(1);
        own.get_mut(BEFORE..end).unwrap_or_default()
    }

    /// What is beside the line: before it the first of the line above, and after it its own last.
    fn close(&mut self) {
        let [_, above, own] = &mut self.all;
        if let (Some(to), Some(from)) = (own.get_mut(1), above.get(BEFORE)) {
            *to = *from;
        }
        if let [.., last, after] = &mut own[..] {
            *after = *last;
        }
    }

    /// Writes the line.
    fn write(&mut self, to: &mut Coder, memory: &mut [States], setup: &Setup, form: Form) {
        self.close();
        let [top, above, own] = &self.all;
        let [first, second, third, fourth, fifth] = &setup.tables;
        let top = top.get(BEFORE..).unwrap_or_default();
        let above = above.get(1..).unwrap_or_default().array_windows::<3>();
        let own = own.array_windows::<3>();
        for (([far, left, own], [corner, above, right]), top) in own.zip(above).zip(top) {
            let context = count(first, *left, *corner)
                .wrapping_add(count(second, *corner, *above))
                .wrapping_add(count(third, *above, *right))
                .wrapping_add(count(fourth, *far, *left))
                .wrapping_add(count(fifth, *top, *above));
            let more = form.fold(own.wrapping_sub(form.guess(*left, *above, *corner)));
            let more = if context < 0 { more.wrapping_neg() } else { more };
            let states = usize::try_from(context.unsigned_abs()).ok();
            if let Some(states) = states.and_then(|own| memory.get_mut(own)) {
                to.number(states, more, true);
            }
        }
    }
}

#[inline]
#[expect(clippy::indexing_slicing, reason = "a byte is less than 256")]
fn count(table: &Table, one: i32, other: i32) -> i32 {
    table[usize::from(one.wrapping_sub(other).to_le_bytes()[0])]
}

/// A line of a plane within a slice, in numbers.
fn line(to: &mut [i32], from: &Plane<'_>, place: Place, row: usize) {
    let start = place.y.saturating_add(row).saturating_mul(from.pitch).saturating_add(place.x);
    match from.samples {
        Samples::Eight(all) => {
            for (to, own) in to.iter_mut().zip(all.get(start..).unwrap_or_default()) {
                *to = (*own).into();
            }
        }
        Samples::More(all) => {
            for (to, own) in to.iter_mut().zip(all.get(start..).unwrap_or_default()) {
                *to = (*own).into();
            }
        }
    }
}

/// What the contexts of a kind of planes have learnt.
fn memory(setup: &Setup) -> Option<Vec<States>> {
    let mut own = Vec::new();
    own.try_reserve_exact(setup.contexts).ok()?;
    own.resize(setup.contexts, FRESH);
    Some(own)
}

/// Writes a slice. None, if there is no memory for it, or it was stopped.
pub(crate) fn write(
    setup: &Setup,
    number: usize,
    planes: &[Plane<'_>],
    stop: &AtomicBool,
) -> Option<Vec<u8>> {
    let info = &setup.info;
    let number = u32::try_from(number).ok()?;
    let (across, down) = setup.slices;
    let (x, y) = (number.checked_rem(across)?, number.checked_div(across)?);
    let part = |own: u32, all: u32, side: u32| {
        let place = |own: u32| {
            let own = u64::from(own).saturating_mul(side.into()).checked_div(all.into())?;
            usize::try_from(own).ok()
        };
        let from = place(own)?;
        Some((from, place(own.saturating_add(1))?.saturating_sub(from)))
    };
    let (left, width) = part(x, across, info.width)?;
    let (top, height) = part(y, down, info.height)?;
    let place = Place { x: left, y: top, width, height };
    let mut to = Coder::new();
    if !to.reserve(MORE) {
        return None;
    }
    if number == 0 {
        // The picture stands for itself.
        to.bit(&mut 128, true);
    }
    // The head (4.6): where it is, one slice wide and high; for each kind of planes the first set of tables; and that nothing is known of fields, nor of the shape
    // of a pixel, which is 0 to 1 then.
    let kinds = if info.has_alpha { 3 } else { 2 };
    let mut states = FRESH;
    for own in [x, y, 0, 0].into_iter().chain(std::iter::repeat_n(0, kinds)).chain([0, 0, 1]) {
        to.count(&mut states, own);
    }
    let mut writer = Writer { to, setup, stop };
    if info.colours == Colours::Rgb {
        writer.pixels(place, planes)?;
    } else {
        writer.planes(place, planes)?;
    }
    let mut own = writer.to.close()?;
    let long = u32::try_from(own.len()).ok()?.to_be_bytes();
    own.try_reserve_exact(8).ok()?;
    own.extend_from_slice(long.last_chunk::<3>()?);
    // (No error was mended.)
    own.push(0);
    crc::close(&mut own).then_some(own)
}

struct Writer<'a> {
    to: Coder,
    setup: &'a Setup,
    stop: &'a AtomicBool,
}

impl Writer<'_> {
    /// Makes room for a line of so many samples: none if there is none, or if it was stopped.
    fn room(&mut self, width: usize) -> Option<()> {
        let is_on = !self.stop.load(Ordering::Relaxed);
        (is_on && self.to.reserve(width.saturating_mul(DEAREST))).then_some(())
    }

    fn planes(&mut self, place: Place, planes: &[Plane<'_>]) -> Option<()> {
        let info = &self.setup.info;
        let form = Form { bits: info.depth, is_signed: info.depth == 16 };
        let mut known = memory(self.setup)?;
        for (number, plane) in (0usize..).zip(planes) {
            // (Both colours learn together.)
            if number > 0 && !(number == 2 && info.colours != Colours::Grey) {
                known.fill(FRESH);
            }
            let place = place.of(info, number);
            let mut lines = Lines::new(place.width)?;
            for row in 0..place.height {
                self.room(place.width)?;
                line(lines.turn(), plane, place, row);
                lines.write(&mut self.to, &mut known, self.setup, form);
            }
        }
        Some(())
    }

    /// Red, green and blue, which are stored as light and two differences, a line of each in turn (3.7.2).
    fn pixels(&mut self, place: Place, planes: &[Plane<'_>]) -> Option<()> {
        let Info { depth, has_alpha, .. } = self.setup.info;
        let form = Form { bits: depth.saturating_add(1), is_signed: false };
        // (Green and blue have changed places in all films of 9 to 15 bits: 3.7.2.1.)
        let is_turned = (9..=15).contains(&depth) && !has_alpha;
        let half = 1i32.wrapping_shl(depth);
        let [red, green, blue, alpha @ ..] = planes else { return None };
        let (base, other) = if is_turned { (blue, green) } else { (green, blue) };
        let width = place.width;
        let mut light = (Lines::new(width)?, memory(self.setup)?);
        let mut colours = ([Lines::new(width)?, Lines::new(width)?], memory(self.setup)?);
        let mut clear = (Lines::new(width)?, memory(self.setup)?);
        for row in 0..place.height {
            self.room(width.saturating_mul(4))?;
            let [first, second] = &mut colours.0;
            let (to, first, second) = (light.0.turn(), first.turn(), second.turn());
            line(to, base, place, row);
            line(first, other, place, row);
            line(second, red, place, row);
            for ((to, first), second) in to.iter_mut().zip(first).zip(second) {
                let (one, other) = (first.wrapping_sub(*to), second.wrapping_sub(*to));
                *to = to.wrapping_add(one.wrapping_add(other) >> 2);
                (*first, *second) = (one.wrapping_add(half), other.wrapping_add(half));
            }
            light.0.write(&mut self.to, &mut light.1, self.setup, form);
            for own in &mut colours.0 {
                own.write(&mut self.to, &mut colours.1, self.setup, form);
            }
            if let Some(alpha) = alpha.first() {
                line(clear.0.turn(), alpha, place, row);
                clear.0.write(&mut self.to, &mut clear.1, self.setup, form);
            }
        }
        Some(())
    }
}
