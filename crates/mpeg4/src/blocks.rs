//! The macroblocks of a picture, each read and made in its turn (§6.2.6 to §6.2.8, §7.3 to §7.7).

use crate::bits::{Bits, MARKER};
use crate::frame::{Frame, Other, Was, What};
use crate::header::{Head, Kind, Sequence, signed};
use crate::moves::{Moves, Shift, middle, place_of};
use crate::real::Real;
use crate::real_blocks::More as RealMore;
use crate::tables::{
    BESIDE, Code, FILLING, INTER, INTER_MORE, INTRA, INTRA_MORE, KIND_BITS, KINDS, KINDS_INTRA,
    MOTION_BITS, MOTIONS, More, PATTERN_BITS, PATTERNS, SCANS, SIZE_BITS, SIZES, STEP_BITS, Step,
    TWO_WAY, TWO_WAY_BITS,
};
use std::sync::atomic::{AtomicBool, Ordering};

/// Data that cannot be read any further.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Broken;

/// What is the same for all macroblocks of a picture.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Task<'a> {
    pub(crate) film: &'a Sequence,
    pub(crate) head: &'a Head,
    pub(crate) past: Option<Other<'a>>,
    pub(crate) next: Option<Other<'a>>,
    /// Those of the film, a column after the other.
    pub(crate) weights: &'a [[i32; 64]; 2],
    pub(crate) shift: Option<Shift>,
    pub(crate) stop: &'a AtomicBool,
}

/// What a block leaves for those beside and below it: its first number as it is multiplied, and the others of its first row and of its first column.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Edge {
    pub(crate) first: i32,
    pub(crate) row: [i16; 7],
    pub(crate) column: [i16; 7],
}

/// What a macroblock leaves, if it is made of nothing else.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Side {
    /// One more than its number.
    at: usize,
    scale: i32,
    pub(crate) blocks: [Edge; 6],
}

/// What a first number is told as if there is nothing beside it.
const MIDDLE: i32 = 1024;

/// What is said of a macroblock, but for its motions and numbers.
#[derive(Clone, Copy, Debug, Default)]
#[expect(clippy::struct_excessive_bools, reason = "each is a thing of its own that is so or not")]
pub(crate) struct Said {
    pub(crate) is_intra: bool,
    pub(crate) is_skipped: bool,
    is_warped: bool,
    /// Which of its six blocks have numbers, the first the highest bit.
    pub(crate) pattern: u32,
    /// Numbers of its edges are told as differences too.
    pub(crate) has_edges: bool,
    /// And those are of the block on its left, if the macroblock says which.
    pub(crate) from_left: bool,
    /// First numbers have codes of their own.
    has_firsts: bool,
    by_field: bool,
    pub(crate) scale: i32,
    /// First numbers that were read before the others.
    firsts: Option<[i32; 6]>,
}

/// A picture that is read.
pub(crate) struct Reader<'a, 'b> {
    pub(crate) task: &'b Task<'a>,
    pub(crate) bits: Bits<'a>,
    pub(crate) frame: &'b mut Frame,
    pub(crate) done: &'b mut [bool],
    /// Those of the row above and of this one, by whether a row's number is odd.
    pub(crate) sides: [&'b mut [Side]; 2],
    /// What is told of the macroblocks of a packet before their numbers.
    pub(crate) said: &'b mut [Said],
    /// Where the packet begins.
    pub(crate) first: usize,
    pub(crate) scale: i32,
    /// The last motions of a row in a picture between two: forward of both fields, and backward.
    pub(crate) last: [[[i32; 2]; 2]; 2],
    pub(crate) lacks: bool,
    /// What only `RealVideo` needs.
    pub(crate) real: RealMore<'b>,
}

/// By which table the numbers of a block are told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Codes {
    Intra,
    Inter,
    /// As differences to a block beside it, as H.263 has it.
    Beside,
}

fn code(table: &[Code], next: u32, bits: u32) -> Result<Code, Broken> {
    let at = usize::try_from(next.wrapping_shr(32u32.wrapping_sub(bits))).unwrap_or(0);
    table.get(at).copied().filter(|own| own.long > 0).ok_or(Broken)
}

/// Divided to the nearest, and what is right between two away from 0.
fn nearest(own: i32, by: i32) -> i32 {
    let half = by.wrapping_shr(1);
    let own = if own < 0 { own.wrapping_sub(half) } else { own.wrapping_add(half) };
    own.checked_div(by).unwrap_or(0)
}

pub(crate) fn short(own: i32) -> i16 {
    i16::try_from(own.clamp(-2048, 2047)).unwrap_or(0)
}

impl Reader<'_, '_> {
    pub(crate) fn across(&self) -> usize {
        self.frame.shape.across
    }

    pub(crate) fn all(&self) -> usize {
        self.across().saturating_mul(self.frame.shape.down)
    }

    pub(crate) fn code(&mut self, table: &[Code], bits: u32) -> Result<i8, Broken> {
        let own = code(table, self.bits.next(), bits)?;
        self.bits.skip(own.long.into());
        Ok(own.value)
    }

    /// Reads all there is: whether all of it could be.
    pub(crate) fn read(&mut self) -> bool {
        let mut at = 0;
        let mut is_whole = true;
        loop {
            let is_apart = self.task.film.is_apart && self.task.head.kind != Kind::Both;
            let own = if is_apart { self.apart(&mut at) } else { self.together(&mut at) };
            if self.task.stop.load(Ordering::Relaxed) {
                return false;
            }
            if at >= self.all() {
                // (Damage can look like many macroblocks without data: then there are packets left.)
                return is_whole && own.is_ok() && !self.bits.is_over() && self.find(0).is_none();
            }
            let next = own.and_then(|()| self.packet(at));
            if let Ok(next) = next {
                // (What needs no data need not be in any packet.)
                is_whole &= (at..next).all(|own| self.passes(own));
                at = next;
            } else {
                is_whole = false;
                let Some(next) = self.find(at) else { return false };
                at = next;
            }
            self.first = at;
            self.last = Default::default();
        }
    }

    /// Looks for the next packet that has a macroblock after those that were read.
    fn find(&mut self, at: usize) -> Option<usize> {
        // (Flash's pictures have none.)
        while !self.task.film.is_flash && self.bits.find(self.marker()) {
            let from = self.bits;
            if let Ok(next) = self.packet(at) {
                return Some(next);
            }
            self.bits = from;
        }
        None
    }

    /// How many zeros a new packet begins with: more than any code has here (§6.3.6).
    fn marker(&self) -> u32 {
        let [forward, backward] = self.task.head.reach;
        match self.task.head.kind {
            _ if self.task.film.is_short => MARKER,
            Kind::Intra => MARKER,
            Kind::Forward | Kind::Warped => forward.saturating_add(15),
            Kind::Both => forward.max(backward).max(2).saturating_add(15),
        }
    }

    /// Reads the head of a packet, from its zeros on: which macroblock comes next.
    fn packet(&mut self, at: usize) -> Result<usize, Broken> {
        let film = self.task.film;
        if film.is_flash {
            return Err(Broken);
        }
        if film.is_short {
            return self.group(at);
        }
        if self.bits.next().leading_zeros() != self.marker() {
            return Err(Broken);
        }
        self.bits.skip(self.marker().saturating_add(1));
        let last = u32::try_from(self.all().saturating_sub(1)).unwrap_or(0);
        let long = 32u32.wrapping_sub(last.leading_zeros()).max(1);
        let next = usize::try_from(self.bits.read(long)).unwrap_or(usize::MAX);
        if next < at || next >= self.all() {
            return Err(Broken);
        }
        let scale = self.bits.number(5);
        if scale > 0 {
            self.scale = scale;
        }
        if self.bits.flag() {
            // (What the picture said, once more.)
            while self.bits.flag() {}
            self.bits.skip(film.time_bits.saturating_add(7));
            if self.task.head.kind == Kind::Warped {
                self.task.shift.ok_or(Broken)?;
                for _ in 0..film.warp.map_or(0, |own| own.points) {
                    crate::header::corner(&mut self.bits).map_err(|_told| Broken)?;
                }
            }
            self.bits.skip(match self.task.head.kind {
                Kind::Intra => 0,
                Kind::Forward | Kind::Warped => 3,
                Kind::Both => 6,
            });
        }
        if self.bits.is_over() { Err(Broken) } else { Ok(next) }
    }

    /// The same, of telephones (ITU-T H.263 §5.2): which group of rows it is.
    fn group(&mut self, at: usize) -> Result<usize, Broken> {
        let zeros = self.bits.next().leading_zeros();
        if !(MARKER..MARKER.saturating_add(8)).contains(&zeros) {
            return Err(Broken);
        }
        self.bits.skip(zeros.saturating_add(1));
        let number = usize::try_from(self.bits.read(5)).unwrap_or(0);
        self.bits.skip(2);
        let scale = self.bits.number(5);
        let next = number.saturating_mul(self.rows()).saturating_mul(self.across());
        if next < at || next >= self.all() || scale == 0 || self.bits.is_over() {
            return Err(Broken);
        }
        self.scale = scale;
        Ok(next)
    }

    /// How many rows of macroblocks a group of telephones' pictures has.
    fn rows(&self) -> usize {
        match self.frame.shape.down {
            0..=25 => 1,
            26..=50 => 2,
            _ => 4,
        }
    }

    /// Whether a new packet begins here, and what comes before it is read then.
    fn ends(&mut self, at: usize) -> bool {
        if self.task.film.is_flash {
            return false;
        }
        if self.task.film.is_short {
            let every = self.rows().saturating_mul(self.across());
            return at.checked_rem(every) == Some(0) && self.bits.next().leading_zeros() >= MARKER;
        }
        let marker = self.marker();
        self.task.film.has_markers && self.bits.marker_of(marker)
    }

    /// Reads a packet whose macroblocks are each told in one piece.
    fn together(&mut self, at: &mut usize) -> Result<(), Broken> {
        loop {
            let said = match self.task.head.kind {
                Kind::Intra => self.say_intra(false)?,
                Kind::Forward | Kind::Warped => self.say(*at)?,
                Kind::Both => {
                    self.between(*at)?;
                    None
                }
            };
            if let Some(said) = said {
                self.make(*at, &said)?;
            }
            self.finish(at)?;
            if *at >= self.all() || self.ends(*at) {
                return Ok(());
            }
        }
    }

    /// One more is done.
    fn finish(&mut self, at: &mut usize) -> Result<(), Broken> {
        if self.bits.is_over() || self.task.stop.load(Ordering::Relaxed) {
            return Err(Broken);
        }
        *self.done.get_mut(*at).ok_or(Broken)? = true;
        *at = at.saturating_add(1);
        Ok(())
    }

    /// Motions and numbers of a macroblock of which the rest is told.
    pub(crate) fn make(&mut self, at: usize, said: &Said) -> Result<(), Broken> {
        if !said.is_intra {
            let was = *self.frame.was.get(at).ok_or(Broken)?;
            let moves = if said.is_warped { Moves::WARPED } else { Moves::of(&was) };
            self.predict(at, &moves);
        }
        self.numbers(at, said)
    }

    pub(crate) fn quantity(&mut self) {
        if self.task.film.real.is_some_and(Real::is_second) {
            self.scale = crate::real_blocks::quantity(&mut self.bits, self.scale);
            return;
        }
        let by = [-1, -2, 1, 2];
        let own = usize::try_from(self.bits.read(2)).unwrap_or(0);
        self.scale = self.scale.saturating_add(by.get(own).copied().unwrap_or(0)).clamp(1, 31);
    }

    /// The six first numbers of a macroblock.
    fn six(&mut self) -> Result<[i32; 6], Broken> {
        let mut all = [0; 6];
        for (own, block) in all.iter_mut().zip(0..6) {
            *own = self.first(block)?;
        }
        Ok(all)
    }

    /// The first number of a block, by the codes that only those have (§7.3.1.1).
    fn first(&mut self, block: usize) -> Result<i32, Broken> {
        let [light, colour] = &SIZES;
        let size = self.code(if block < 4 { light } else { colour }, SIZE_BITS)?;
        let size = u32::try_from(size).unwrap_or(0);
        if size == 0 {
            return Ok(0);
        }
        let own = signed(self.bits.read(size), size);
        if size > 8 {
            self.bits.skip(1);
        }
        Ok(own)
    }

    /// A macroblock of a picture that is made of nothing else. Of one that is told in pieces only the first.
    pub(crate) fn say_intra(&mut self, is_apart: bool) -> Result<Option<Said>, Broken> {
        let mut kind = FILLING;
        while kind == FILLING {
            if self.bits.is_over() {
                return Err(Broken);
            }
            kind = self.code(&KINDS_INTRA, KIND_BITS)?;
        }
        self.intra(kind, is_apart).map(Some)
    }

    fn intra(&mut self, kind: i8, is_apart: bool) -> Result<Said, Broken> {
        let is_short = self.task.film.is_short;
        let mut own = Said {
            is_intra: true,
            // (By the scale of the one before.)
            has_firsts: self.scale < self.task.head.firsts_until,
            pattern: u32::try_from(kind & 3).unwrap_or(0),
            ..Said::default()
        };
        if is_apart {
            if kind >= 16 {
                self.quantity();
            }
            if own.has_firsts {
                own.firsts = Some(self.six()?);
            }
        } else {
            let is_told = self.task.film.real.is_some_and(Real::is_second)
                && self.task.head.kind == Kind::Intra;
            own.has_edges = (is_told || !is_short) && self.bits.flag();
            own.from_left = is_told && own.has_edges && self.bits.flag();
            let more = u32::try_from(self.code(&PATTERNS, PATTERN_BITS)?).unwrap_or(0);
            own.pattern |= more.wrapping_shl(2);
            if kind >= 16 {
                self.quantity();
            }
            own.by_field = self.task.head.has_fields && self.bits.flag();
        }
        own.scale = self.scale;
        Ok(own)
    }

    /// A macroblock of a picture that is made of the one before: all but its numbers.
    pub(crate) fn say(&mut self, at: usize) -> Result<Option<Said>, Broken> {
        let Some(kind) = self.kind(at)? else { return Ok(Some(self.skipped(at)?)) };
        if kind >= 12 {
            self.keep(at, Was { what: What::Intra, ..Was::default() })?;
            return self.intra(kind, false).map(Some);
        }
        let (is_one, more) = (kind < 8, (4..8).contains(&kind));
        let is_warped = is_one && self.task.head.kind == Kind::Warped && self.bits.flag();
        let light = u32::try_from(self.code(&PATTERNS, PATTERN_BITS)?).unwrap_or(0) ^ 15;
        let mut own = Said {
            pattern: light.wrapping_shl(2) | u32::try_from(kind & 3).unwrap_or(0),
            is_warped,
            ..Said::default()
        };
        if more {
            self.quantity();
        }
        own.scale = self.scale;
        let mut fields = None;
        if self.task.head.has_fields {
            own.by_field = own.pattern > 0 && self.bits.flag();
            if is_one && !is_warped && self.bits.flag() {
                fields = Some([self.bits.flag(), self.bits.flag()]);
            }
        }
        self.motions(at, is_one, is_warped, fields)?;
        Ok(Some(own))
    }

    /// What a macroblock is, unless nothing is told of it.
    fn kind(&mut self, _at: usize) -> Result<Option<i8>, Broken> {
        loop {
            if self.bits.is_over() {
                return Err(Broken);
            }
            if self.bits.flag() {
                return Ok(None);
            }
            let kind = self.code(&KINDS, KIND_BITS)?;
            if kind != FILLING {
                return Ok(Some(kind));
            }
        }
    }

    pub(crate) fn keep(&mut self, at: usize, own: Was) -> Result<(), Broken> {
        *self.frame.was.get_mut(at).ok_or(Broken)? = own;
        Ok(())
    }

    /// One of which nothing is told: as the picture before, or as that is turned.
    fn skipped(&mut self, at: usize) -> Result<Said, Broken> {
        let is_warped = self.task.head.kind == Kind::Warped;
        if is_warped {
            self.motions(at, true, true, None)?;
        } else {
            self.keep(at, Was::default())?;
        }
        Ok(Said { is_skipped: true, is_warped, scale: self.scale, ..Said::default() })
    }

    /// Reads the motions of a macroblock, and keeps them.
    fn motions(
        &mut self,
        at: usize,
        is_one: bool,
        is_warped: bool,
        fields: Option<[bool; 2]>,
    ) -> Result<(), Broken> {
        let mut own = Was { what: What::Moved, ..Was::default() };
        if is_warped {
            let (x, y) = place_of(at, self.across());
            let shift = self.task.shift.ok_or(Broken)?;
            own.vectors = [shift.mean(x, y); 4];
            return self.keep(at, own);
        }
        let [reach, _] = self.task.head.reach;
        if let Some(refs) = fields {
            own.what = What::Fields;
            own.refs = refs;
            let [aside, along] = self.guess(at, 0, &own);
            let guess = [aside, along.wrapping_div(2)];
            for to in &mut own.fields {
                *to = self.vector(guess, reach)?;
            }
            let [[a, b], [c, d]] = own.fields;
            let sum = a.wrapping_add(c);
            own.vectors = [[sum.wrapping_shr(1) | (sum & 1), b.wrapping_add(d)]; 4];
        } else if is_one {
            let guess = self.guess(at, 0, &own);
            own.vectors = [self.vector(guess, reach)?; 4];
        } else {
            own.what = What::Four;
            for block in 0..4 {
                let guess = self.guess(at, block, &own);
                let vector = self.vector(guess, reach)?;
                if let Some(to) = own.vectors.get_mut(block) {
                    *to = vector;
                }
            }
        }
        self.keep(at, own)
    }

    /// What a motion is told as the difference to: the middle one of three beside it (§7.5.5).
    fn guess(&self, at: usize, block: usize, own: &Was) -> [i16; 2] {
        let across = self.across();
        let (x, _) = place_of(at, across);
        let of = |number: Option<usize>, block: usize| {
            let was = self.frame.was.get(number.filter(|own| *own >= self.first)?)?;
            was.vectors.get(block).copied()
        };
        let left = at.checked_sub(1).filter(|_| x > 0);
        let above = at.checked_sub(across);
        let beyond = above.and_then(|own| own.checked_add(1));
        let beyond = beyond.filter(|_| x.saturating_add(1) < across);
        // (Telephones: without the one above, that beyond it does not count either.)
        let is_first = above.is_none_or(|own| own < self.first);
        let beyond = beyond.filter(|_| !(self.task.film.is_short && is_first));
        let [first, second, third, _] = own.vectors;
        let three = match block {
            0 => [of(left, 1), of(above, 2), of(beyond, 2)],
            1 => [Some(first), of(above, 3), of(beyond, 2)],
            2 => [of(left, 3), Some(first), Some(second)],
            _ => [Some(third), Some(first), Some(second)],
        };
        middle(three)
    }

    /// One motion, across and down (§7.5.3).
    pub(crate) fn vector(&mut self, guess: [i16; 2], reach: u32) -> Result<[i16; 2], Broken> {
        let mut out = [0; 2];
        for (to, guess) in out.iter_mut().zip(guess) {
            let bits = reach.wrapping_sub(1);
            let mut change = i32::from(self.code(&MOTIONS, MOTION_BITS)?);
            if change != 0 && bits > 0 {
                let rest = self.bits.number(bits);
                let far = change.wrapping_abs().wrapping_sub(1).wrapping_shl(bits);
                let far = far.wrapping_add(rest).wrapping_add(1);
                change = if change < 0 { far.wrapping_neg() } else { far };
            }
            if self.task.film.real.is_some_and(|own| own.has_long) {
                *to = crate::real_blocks::long(guess, change);
                continue;
            }
            // It goes round: from -32 to 31, times 2 to the number of bits.
            let most = 32i32.wrapping_shl(bits);
            let mut own = i32::from(guess).wrapping_add(change);
            if own < most.wrapping_neg() {
                own = own.wrapping_add(most.wrapping_mul(2));
            } else if own >= most {
                own = own.wrapping_sub(most.wrapping_mul(2));
            }
            *to = i16::try_from(own).map_err(|_far| Broken)?;
        }
        Ok(out)
    }

    /// Makes a macroblock of a picture between two if nothing is told of it, as nothing was told of it in the later one either: whether
    /// that is so.
    fn passes(&mut self, at: usize) -> bool {
        let is_both = self.task.head.kind == Kind::Both;
        let next = self.task.next.filter(|own| is_both && own.kind == Kind::Forward);
        let other = next.and_then(|own| own.frame.was.get(at));
        if other.is_none_or(|own| own.what != What::Still) {
            return false;
        }
        self.predict(at, &Moves::STILL);
        if let Some(own) = self.done.get_mut(at) {
            *own = true;
        }
        true
    }

    /// A macroblock of a picture between two (§6.2.7, §7.5.8, §7.6.2.2).
    fn between(&mut self, at: usize) -> Result<(), Broken> {
        let across = self.across();
        if at.checked_rem(across) == Some(0) {
            self.last = Default::default();
        }
        let next = self.task.next.ok_or(Broken)?;
        let other = *next.frame.was.get(at).ok_or(Broken)?;
        if self.passes(at) {
            return Ok(());
        }
        let mut said = Said { scale: self.scale, ..Said::default() };
        if self.bits.flag() {
            let moves = Moves::direct(&other, [0; 2], self.task);
            self.predict(at, &moves);
            return Ok(());
        }
        let has_numbers = !self.bits.flag();
        let kind = self.bits.next().leading_zeros();
        if kind > 3 {
            return Err(Broken);
        }
        self.bits.skip(kind.wrapping_add(1));
        if has_numbers {
            said.pattern = self.bits.read(6);
        }
        let is_direct = kind == 0;
        if !is_direct && said.pattern > 0 && self.bits.flag() {
            let by = if self.bits.flag() { 2 } else { -2 };
            self.scale = self.scale.saturating_add(by).clamp(1, 31);
        }
        said.scale = self.scale;
        // Both, backward, or forward.
        let has = [kind & 1 == 1, kind < 3];
        let mut refs = None;
        if self.task.head.has_fields {
            said.by_field = said.pattern > 0 && self.bits.flag();
            if !is_direct && self.bits.flag() {
                let mut own = [[false; 2]; 2];
                for (own, _) in own.iter_mut().zip(has).filter(|own| own.1) {
                    *own = [self.bits.flag(), self.bits.flag()];
                }
                refs = Some(own);
            }
        }
        let moves = if is_direct {
            let delta = self.vector([0; 2], 1)?;
            Moves::direct(&other, delta, self.task)
        } else {
            self.both(has, refs)?
        };
        self.predict(at, &moves);
        self.numbers(at, &said)
    }

    /// The motions of a macroblock between two pictures, told as differences to the last of their kind.
    fn both(&mut self, has: [bool; 2], refs: Option<[[bool; 2]; 2]>) -> Result<Moves, Broken> {
        let mut moves = Moves { has, ..Moves::STILL };
        for dir in [0, 1] {
            if has.get(dir) != Some(&true) {
                continue;
            }
            let reach = *self.task.head.reach.get(dir).ok_or(Broken)?;
            let last = *self.last.get(dir).ok_or(Broken)?;
            let [first, second] = last.map(|own| own.map(|own| i16::try_from(own).unwrap_or(0)));
            let to = moves.vectors.get_mut(dir).ok_or(Broken)?;
            let new = if let Some(refs) = refs {
                moves.what = What::Fields;
                *moves.refs.get_mut(dir).ok_or(Broken)? = *refs.get(dir).ok_or(Broken)?;
                let half = |own: [i16; 2]| {
                    let [x, y] = own;
                    [x, y.wrapping_div(2)]
                };
                let own = [self.vector(half(first), reach)?, self.vector(half(second), reach)?];
                let [top, bottom] = own.map(|own| own.map(i32::from));
                *to = [top, bottom, [0; 2], [0; 2]];
                let double = |own: [i32; 2]| {
                    let [x, y] = own;
                    [x, y.wrapping_mul(2)]
                };
                [double(top), double(bottom)]
            } else {
                let own = self.vector(first, reach)?.map(i32::from);
                *to = [own; 4];
                [own; 2]
            };
            *self.last.get_mut(dir).ok_or(Broken)? = new;
        }
        Ok(moves)
    }

    /// Reads a packet of which first the kinds and motions of all macroblocks are told, and then what is lost with less harm (§6.2.6.1).
    fn apart(&mut self, at: &mut usize) -> Result<(), Broken> {
        /// What comes after the kinds and first numbers, or the kinds and motions: 19 bits, and 17.
        const AFTER_FIRSTS: u32 = 0b110_1011_0000_0000_0001;
        const AFTER_MOTIONS: u32 = 0b1_1111_0000_0000_0001;
        let is_intra = self.task.head.kind == Kind::Intra;
        let (marker, long) = if is_intra { (AFTER_FIRSTS, 19) } else { (AFTER_MOTIONS, 17) };
        let first = *at;
        let mut end = first;
        while self.bits.next().wrapping_shr(32u32.wrapping_sub(long)) != marker {
            if end >= self.all() || self.bits.is_over() {
                return Err(Broken);
            }
            let said =
                if is_intra { self.say_intra(true)?.ok_or(Broken)? } else { self.say_moved(end)? };
            *self.said.get_mut(end).ok_or(Broken)? = said;
            end = end.saturating_add(1);
        }
        self.bits.skip(long);
        for number in first..end {
            let mut said = *self.said.get(number).ok_or(Broken)?;
            if said.is_skipped {
                continue;
            }
            if said.is_intra {
                said.has_edges = self.bits.flag();
            }
            let own = u32::try_from(self.code(&PATTERNS, PATTERN_BITS)?).unwrap_or(0);
            let own = if said.is_intra { own } else { own ^ 15 };
            said.pattern |= own.wrapping_shl(2);
            if !is_intra {
                said.has_firsts = said.is_intra && self.scale < self.task.head.firsts_until;
                // (That a scale is told was kept in its place.)
                if said.scale > 0 {
                    self.quantity();
                }
                said.scale = self.scale;
                if said.has_firsts {
                    said.firsts = Some(self.six()?);
                }
            }
            *self.said.get_mut(number).ok_or(Broken)? = said;
        }
        while *at < end {
            let mut said = *self.said.get(*at).ok_or(Broken)?;
            if said.is_skipped {
                said.pattern = 0;
            }
            self.make(*at, &said)?;
            self.finish(at)?;
        }
        if *at >= self.all() || self.ends(*at) { Ok(()) } else { Err(Broken) }
    }

    /// The first piece of what is told of a macroblock that can be made of the picture before.
    fn say_moved(&mut self, at: usize) -> Result<Said, Broken> {
        let Some(kind) = self.kind(at)? else { return self.skipped(at) };
        let is_told = (4..8).contains(&kind) || kind >= 16;
        let pattern = u32::try_from(kind & 3).unwrap_or(0);
        let mut said = Said { pattern, scale: is_told.into(), ..Said::default() };
        if kind >= 12 {
            said.is_intra = true;
            self.keep(at, Was { what: What::Intra, ..Was::default() })?;
            return Ok(said);
        }
        said.is_warped = kind < 8 && self.task.head.kind == Kind::Warped && self.bits.flag();
        self.motions(at, kind < 8, said.is_warped, None)?;
        Ok(said)
    }

    /// The side of a macroblock beside this one, if it is made of nothing else and in the same packet.
    pub(crate) fn side(&self, at: Option<usize>) -> Option<&Side> {
        let at = at.filter(|own| *own >= self.first)?;
        let (x, y) = place_of(at, self.across());
        let own = self.sides.get(y & 1)?.get(x)?;
        (own.at == at.saturating_add(1)).then_some(own)
    }

    /// The numbers of a macroblock's blocks, and what they become.
    pub(crate) fn numbers(&mut self, at: usize, said: &Said) -> Result<(), Broken> {
        let mut own = Side { at: at.saturating_add(1), scale: said.scale, ..Side::default() };
        if said.pattern == 0 && !said.is_intra {
            return Ok(());
        }
        let light = *said;
        let colour = Said { scale: self.colour_scale(said.scale), ..light };
        for block in 0..6 {
            let said = if block < 4 { &light } else { &colour };
            let has = said.pattern & 32u32.wrapping_shr(u32::try_from(block).unwrap_or(0)) > 0;
            if said.is_intra {
                let mut all = [0i16; 64];
                let edge = self.intra_block((at, block), said, has, (&mut all, &own))?;
                if let Some(to) = own.blocks.get_mut(block) {
                    *to = edge;
                }
                let is_flat = all.iter().skip(1).all(|own| *own == 0);
                self.frame.put((at, block), said.by_field, (&all, is_flat), true);
            } else if has {
                let mut all = [0i16; 64];
                let is_flat = self.block(said, &mut all)?;
                self.frame.put((at, block), said.by_field, (&all, is_flat), false);
            }
        }
        if said.is_intra {
            let (x, y) = place_of(at, self.across());
            let to = self.sides.get_mut(y & 1).and_then(|own| own.get_mut(x)).ok_or(Broken)?;
            *to = own;
        }
        Ok(())
    }

    /// A block's numbers, multiplied; whether there is only the first (§7.3.4).
    fn block(&mut self, said: &Said, all: &mut [i16; 64]) -> Result<bool, Broken> {
        let [_, weights] = self.task.weights;
        let has_weights = self.task.film.weights.is_some();
        let scale = said.scale;
        // (An even scale adds one less.)
        let more = scale.wrapping_sub(1) | 1;
        let mut odd = 0;
        let mut others = 0;
        let scan = self.scan(None);
        self.steps(Codes::Inter, 0, |number, level| {
            let place = usize::from(*scan.get(number)?);
            let own = level.wrapping_abs().wrapping_mul(2);
            let own = if has_weights {
                let weight = *weights.get(place)?;
                own.wrapping_add(1).wrapping_mul(weight).wrapping_mul(scale).wrapping_shr(4)
            } else {
                own.wrapping_mul(scale).wrapping_add(more)
            };
            let own = short(if level < 0 { own.wrapping_neg() } else { own });
            odd ^= own;
            if place > 0 {
                others |= own;
            }
            *all.get_mut(place)? = own;
            Some(())
        })?;
        if has_weights && odd & 1 == 0 {
            // (§7.3.4.5: the sum of all is odd.)
            let [.., last] = all;
            *last ^= 1;
            others = 1;
        }
        Ok(others == 0)
    }

    /// In which order the numbers of a block come: `from_left` is whether its edges are told as differences to the block beside it.
    pub(crate) fn scan(&self, from_left: Option<bool>) -> &'static [u8; 64] {
        let [corners, rows, columns] = &SCANS;
        match from_left {
            _ if self.task.head.other_scan => columns,
            None => corners,
            Some(true) => columns,
            Some(false) => rows,
        }
    }

    /// A block that is made of nothing else: its numbers, multiplied, and what it leaves for others (§7.3.3).
    fn intra_block(
        &mut self,
        (at, block): (usize, usize),
        said: &Said,
        has: bool,
        (all, own): (&mut [i16; 64], &Side),
    ) -> Result<Edge, Broken> {
        let scale = said.scale;
        if self.task.film.is_short {
            if self.task.film.real.is_some_and(Real::is_second)
                && self.task.head.kind == Kind::Intra
            {
                return self.block_beside(at, block, said, has, (all, own));
            }
            let first = self.first_plain(block)?;
            let [to, ..] = &mut *all;
            *to = short(first.wrapping_mul(8));
            if has {
                let scan = self.scan(None);
                let more = scale.wrapping_sub(1) | 1;
                self.steps(Codes::Inter, 1, |number, level| {
                    let size = level.wrapping_abs().wrapping_mul(2).wrapping_mul(scale);
                    let size = size.wrapping_add(more);
                    let own = if level < 0 { size.wrapping_neg() } else { size };
                    *all.get_mut(usize::from(*scan.get(number)?))? = short(own);
                    Some(())
                })?;
            }
            return Ok(Edge::default());
        }
        let first_scale = first_scale(scale, block < 4);
        let (guess, from_left, edge, edge_scale) = self.beside(at, block, own);
        let mut start = 0;
        let mut first = 0;
        if said.has_firsts {
            first = match said.firsts {
                Some(own) => own.get(block).copied().unwrap_or(0),
                None => self.first(block)?,
            };
            start = 1;
        }
        if has {
            let scan = self.scan(said.has_edges.then_some(from_left));
            self.steps(Codes::Intra, start, |number, level| {
                *all.get_mut(usize::from(*scan.get(number)?))? = i16::try_from(level).ok()?;
                Some(())
            })?;
        }
        if !said.has_firsts {
            let [own, ..] = &*all;
            first = i32::from(*own);
        }
        // The first number is a difference to that beside it, by this block's own scale.
        let half = first_scale.wrapping_shr(1);
        let guess = guess.wrapping_add(half).checked_div(first_scale).unwrap_or(0);
        let first = first.wrapping_add(guess).wrapping_mul(first_scale).clamp(0, 2047);
        if said.has_edges {
            let (edge, by) = if from_left { (edge.column, 1usize) } else { (edge.row, 8) };
            for (own, number) in edge.iter().zip(1..usize::MAX) {
                let own = i32::from(*own);
                let own = if edge_scale == scale {
                    own
                } else {
                    nearest(own.wrapping_mul(edge_scale), scale)
                };
                if let Some(to) = all.get_mut(number.wrapping_mul(by)) {
                    *to = short(own.wrapping_add((*to).into()));
                }
            }
        }
        let mut edge = Edge { first, ..Edge::default() };
        for ((row, column), number) in edge.row.iter_mut().zip(&mut edge.column).zip(1..usize::MAX)
        {
            *column = all.get(number).copied().unwrap_or(0);
            *row = all.get(number.wrapping_mul(8)).copied().unwrap_or(0);
        }
        let [to, ..] = &mut *all;
        *to = 0;
        self.multiply(scale, all);
        let [to, ..] = &mut *all;
        *to = short(first);
        if self.task.film.weights.is_some() && all.iter().fold(0, |sum, own| sum ^ own) & 1 == 0 {
            let [.., last] = all;
            *last ^= 1;
        }
        Ok(edge)
    }

    /// All numbers of a block that is made of nothing else, but the first.
    fn multiply(&self, scale: i32, all: &mut [i16; 64]) {
        if self.task.film.weights.is_some() {
            let [weights, _] = self.task.weights;
            for (own, weight) in all.iter_mut().zip(weights) {
                let by = weight.wrapping_mul(scale);
                *own = short(i32::from(*own).wrapping_mul(by).wrapping_div(8));
            }
        } else {
            let more = scale.wrapping_sub(1) | 1;
            for own in all {
                let level = i32::from(*own);
                let more = level.signum().wrapping_mul(more);
                *own = short(level.wrapping_mul(2).wrapping_mul(scale).wrapping_add(more));
            }
        }
    }

    /// What a block's first number is told as the difference to, whether that is the one on its left, and the edges of that block with its
    /// scale (§7.3.3.1).
    fn beside(&self, at: usize, block: usize, own: &Side) -> (i32, bool, Edge, i32) {
        let across = self.across();
        let left = at.checked_sub(1).filter(|_| at.checked_rem(across) != Some(0));
        let above = at.checked_sub(across);
        let corner = above.and(left).and_then(|own| own.checked_sub(across));
        let of = |side: Option<&Side>, block: usize| {
            let side = side?;
            side.blocks.get(block).map(|own| (*own, side.scale))
        };
        let (left, above_it) = (self.side(left), self.side(above));
        let corner = self.side(corner);
        let own = Some(own);
        let (a, b, c) = match block {
            0 => (of(left, 1), of(corner, 3), of(above_it, 2)),
            1 => (of(own, 0), of(above_it, 2), of(above_it, 3)),
            2 => (of(left, 3), of(left, 1), of(own, 0)),
            3 => (of(own, 2), of(own, 0), of(own, 1)),
            _ => (of(left, block), of(corner, block), of(above_it, block)),
        };
        let first = |own: Option<(Edge, i32)>| own.map_or(MIDDLE, |own| own.0.first);
        let up_and_down = first(a).wrapping_sub(first(b)).wrapping_abs();
        let sideways = first(b).wrapping_sub(first(c)).wrapping_abs();
        let from_left = up_and_down >= sideways;
        let chosen = if from_left { a } else { c };
        let (edge, scale) = chosen.unwrap_or_default();
        (first(chosen), from_left, edge, scale)
    }

    /// Reads the numbers of a block, from the first or the second place on, and gives each with its place in their order.
    #[inline]
    pub(crate) fn steps(
        &mut self,
        codes: Codes,
        start: usize,
        mut put: impl FnMut(usize, i32) -> Option<()>,
    ) -> Result<(), Broken> {
        let is_two_way = self.task.film.is_two_way && self.task.head.kind != Kind::Both;
        let is_intra = codes == Codes::Intra;
        let (table, more) = match codes {
            Codes::Intra => (&INTRA, &INTRA_MORE),
            Codes::Inter => (&INTER, &INTER_MORE),
            Codes::Beside => (&BESIDE, &INTER_MORE),
        };
        let mut at = start;
        loop {
            let next = self.bits.next();
            let (run, level, is_last) = if is_two_way {
                self.two_way(is_intra)?
            } else {
                let place = usize::try_from(next.wrapping_shr(32u32.wrapping_sub(STEP_BITS)));
                let own = table.get(place.unwrap_or(0)).copied().unwrap_or_default();
                if own.long > 0 {
                    let long = u32::from(own.long);
                    self.bits.skip(long.wrapping_add(1));
                    let is_less = next.wrapping_shl(long).wrapping_shr(31) == 1;
                    let level = i32::from(own.level);
                    let level = if is_less { level.wrapping_neg() } else { level };
                    (usize::from(own.run), level, own.is_last)
                } else {
                    self.escape(table, more)?
                }
            };
            at = at.saturating_add(run);
            put(at, level).ok_or(Broken)?;
            at = at.saturating_add(1);
            if is_last {
                return Ok(());
            }
        }
    }

    /// Numbers that have no code (§7.3.1.3).
    #[cold]
    fn escape(
        &mut self,
        table: &[Step; 1 << STEP_BITS],
        more: &More,
    ) -> Result<(usize, i32, bool), Broken> {
        if self.bits.read(7) != 0b11 {
            return Err(Broken);
        }
        if self.task.film.is_short {
            let has_long = self.task.film.has_long;
            let long = has_long && self.bits.flag();
            let is_last = self.bits.flag();
            let run = usize::try_from(self.bits.read(6)).unwrap_or(0);
            if has_long {
                let size: u32 = if long { 11 } else { 7 };
                let own = self.bits.number(size);
                let half = 1i32.wrapping_shl(size.wrapping_sub(1));
                let level = if own >= half { own.wrapping_sub(half.wrapping_mul(2)) } else { own };
                return if level == 0 { Err(Broken) } else { Ok((run, level, is_last)) };
            }
            let level = self.bits.number(8);
            let level = if level > 127 { level.wrapping_sub(256) } else { level };
            if let (-128, Some(real)) = (level, self.task.film.real) {
                return Ok((run, crate::real_blocks::large(&mut self.bits, real), is_last));
            }
            // (0 and -128 are none.)
            return if level.trailing_zeros() >= 7 {
                Err(Broken)
            } else {
                Ok((run, level, is_last))
            };
        }
        let is_run = self.bits.flag();
        if is_run && self.bits.flag() {
            let is_last = self.bits.flag();
            let run = usize::try_from(self.bits.read(6)).unwrap_or(0);
            self.bits.skip(1);
            let level = self.bits.number(12);
            self.bits.skip(1);
            let level = if level > 2047 { level.wrapping_sub(4096) } else { level };
            return Ok((run, level, is_last));
        }
        let next = self.bits.next();
        let place = usize::try_from(next.wrapping_shr(32u32.wrapping_sub(STEP_BITS)));
        let own = table.get(place.unwrap_or(0)).copied().filter(|own| own.long > 0);
        let own = own.ok_or(Broken)?;
        self.bits.skip(own.long.into());
        let is_less = self.bits.flag();
        let of = |all: &[[u8; 64]; 2], number: u8| {
            let own =
                all.get(usize::from(own.is_last)).and_then(|all| all.get(usize::from(number)));
            own.copied().unwrap_or(0)
        };
        let (mut run, mut level) = (usize::from(own.run), i32::from(own.level));
        if is_run {
            run = run.saturating_add(of(&more.run, own.level).into());
        } else {
            level = level.saturating_add(of(&more.level, own.run).into());
        }
        Ok((run, if is_less { level.wrapping_neg() } else { level }, own.is_last))
    }

    /// The next number by the codes that can be read from both ends (table B-23).
    #[cold]
    fn two_way(&mut self, is_intra: bool) -> Result<(usize, i32, bool), Broken> {
        /// What a number without a code begins with, and what it ends with but for its sign.
        const ESCAPE: u32 = 1;
        let next = self.bits.next();
        if next.wrapping_shr(27) == ESCAPE {
            self.bits.skip(5);
            let is_last = self.bits.flag();
            let run = usize::try_from(self.bits.read(6)).unwrap_or(0);
            self.bits.skip(1);
            let level = self.bits.number(11);
            // (A 1, and four times 0.)
            if self.bits.read(5) != 0b1_0000 || level == 0 {
                return Err(Broken);
            }
            return Ok((run, if self.bits.flag() { level.wrapping_neg() } else { level }, is_last));
        }
        let left = next.wrapping_shr(32u32.wrapping_sub(TWO_WAY_BITS));
        let after = TWO_WAY.partition_point(|own| u32::from(own.0) <= left);
        let (first, long, all) = *TWO_WAY.get(after.wrapping_sub(1)).ok_or(Broken)?;
        let long = u32::from(long);
        if (left ^ u32::from(first)).wrapping_shr(TWO_WAY_BITS.wrapping_sub(long)) != 0 {
            return Err(Broken);
        }
        self.bits.skip(long);
        let [intra, inter] = all;
        let (last, run, level) = if is_intra { intra } else { inter };
        let level = i32::from(level);
        let level = if self.bits.flag() { level.wrapping_neg() } else { level };
        Ok((run.into(), level, last == 1))
    }
}

/// What the first number of a block of brightness or colour is multiplied by (table 7-2).
fn first_scale(scale: i32, is_light: bool) -> i32 {
    match (scale, is_light) {
        (..=4, _) => 8,
        (5..=8, true) => scale.wrapping_mul(2),
        (9..=24, true) => scale.wrapping_add(8),
        (_, true) => scale.wrapping_mul(2).wrapping_sub(16),
        (5..=24, false) => scale.wrapping_add(13).wrapping_div(2),
        (_, false) => scale.wrapping_sub(6),
    }
}
