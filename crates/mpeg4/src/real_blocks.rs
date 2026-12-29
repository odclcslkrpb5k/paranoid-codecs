//! The macroblocks of `RealVideo` 1 and 2, where they are not those of telephones: with what ITU-T H.263 has in its annexes I (blocks told as differences to
//! those beside them), O (pictures between two others) and T (scales).

use crate::bits::Bits;
use crate::blocks::{Broken, Codes, Edge, Reader, Said, Side, short};
use crate::header::Kind;
use crate::moves::{Moves, middle, place_of};
use crate::real::{Piece, Pieces, Real};
use crate::tables::{PATTERN_BITS, PATTERNS};
use std::sync::atomic::Ordering;

/// What only these films need while a picture is read.
#[derive(Debug, Default)]
pub(crate) struct More<'b> {
    /// The scale of each macroblock, and 0 where nothing is told of it.
    pub(crate) scales: &'b mut [u8],
    /// In a picture between two others the motions of each macroblock, forward and backward.
    pub(crate) both: &'b mut [[[i16; 2]; 2]],
    /// The last first numbers of the three planes, if they are told as differences, and whether one was read since the piece began.
    pub(crate) firsts: Option<[(i32, bool); 3]>,
    /// How many macroblocks may be read yet, of all pieces: [`TIMES`] as many as there are.
    pub(crate) left: usize,
}

/// How many times all macroblocks of a picture are read at most. Pieces that are damaged can go on into what the next tells; but without an end to that
/// a sample could have the same read for each of 256 pieces.
pub(crate) const TIMES: usize = 2;

/// The scale for colour, which is finer (table T.2).
pub(crate) fn colour_scale(scale: i32) -> i32 {
    match scale {
        ..=6 => scale,
        7..=9 => scale.wrapping_sub(1),
        10 | 11 => 9,
        12 | 13 => 10,
        14 | 15 => 11,
        16..=18 => 12,
        19..=21 => 13,
        22..=26 => 14,
        _ => 15,
    }
}

/// The next scale: a new one, or a small step from the last (§T.2, table T.1).
pub(crate) fn quantity(bits: &mut Bits<'_>, last: i32) -> i32 {
    if !bits.flag() {
        return bits.number(5).max(1);
    }
    let step = match (last, bits.flag()) {
        (..=1, false) | (29, true) => 2,
        (..=10 | 30, true) => 1,
        (..=10, false) => -1,
        (..=20, false) => -2,
        (..=20, true) => 2,
        (_, false) => -3,
        (..=28, true) => 3,
        (_, true) => -5,
    };
    last.wrapping_add(step).clamp(1, 31)
}

/// A motion that can go farther than telephones have it: only beyond that it goes round.
pub(crate) fn long(guess: i16, change: i32) -> i16 {
    let guess = i32::from(guess);
    let own = guess.wrapping_add(change);
    let own = if guess < -31 && own < -63 {
        own.wrapping_add(64)
    } else if guess > 32 && own > 63 {
        own.wrapping_sub(64)
    } else {
        own
    };
    i16::try_from(own).unwrap_or(0)
}

/// A number of a block that needs more than 8 bits.
pub(crate) fn large(bits: &mut Bits<'_>, real: Real) -> i32 {
    let (own, half) = if real.is_second() {
        // (Its lowest five come first: §T.4.)
        let low = bits.number(5);
        (bits.number(6).wrapping_mul(32).wrapping_add(low), 1024)
    } else {
        (bits.number(12), 2048)
    };
    if own < half { own } else { own.wrapping_sub(half.wrapping_mul(2)) }
}

/// How much a first number is more than the last of its plane, as `RealVideo` 1 tells it: some 1s and a 0 say with how many bits, and of those numbers the positive
/// come first, the largest before all others. (Measured: so `FFmpeg` reads all codes there are.) Only the lowest eight bits of it count.
fn difference(bits: &mut Bits<'_>, is_light: bool) -> Result<i32, Broken> {
    let next = bits.next();
    let ones = next.leading_ones();
    let three = next.wrapping_shr(29);
    // How long the beginning is, and how many bits come after it.
    let (long, size) = match (is_light, three) {
        (_, 0 | 1) => (2, 0),
        (true, 2..=6) => (3, three.wrapping_sub(1)),
        (false, 2 | 3) => (2, 1),
        (false, 4 | 5) => (2, 2),
        (true, _) if ones < 7 => (ones.wrapping_add(1), ones.wrapping_add(3)),
        (false, _) if ones < 8 => (ones.wrapping_add(1), ones.wrapping_add(1)),
        _ if is_light || ones == 8 => {
            bits.skip(18);
            return Ok(-1);
        }
        _ => return Err(Broken),
    };
    bits.skip(long);
    if size == 0 {
        return Ok(0);
    }
    let own = bits.number(size);
    let half = 1i32.wrapping_shl(size.wrapping_sub(1));
    // (Those of nine bits say again what has shorter codes, half of all that there is further on.)
    let moved: i32 = if size == 9 { 128 } else { 0 };
    Ok(if own < half {
        moved.wrapping_add(half.wrapping_mul(2)).wrapping_sub(1).wrapping_sub(own)
    } else {
        moved.wrapping_sub(own)
    })
}

/// What a macroblock of a picture between two others is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    /// Nothing else.
    None,
    /// Both, with the motions of the later picture.
    Direct,
    Forward,
    Backward,
    Both,
    /// It is no macroblock, but fills up.
    Filling,
}

/// How that is told (tables O.1; the bit before, 0 but for the first, is here too): the code, its length, whether there are numbers, and whether a scale.
const KINDS_BETWEEN: [(u32, u32, Of, bool, bool); 15] = [
    (0b1, 1, Of::Direct, false, false),
    (0b011, 3, Of::Direct, true, false),
    (0b0_0001, 5, Of::Direct, true, true),
    (0b0100, 4, Of::Forward, false, false),
    (0b0101, 4, Of::Forward, true, false),
    (0b00_0110, 6, Of::Forward, true, true),
    (0b0010, 4, Of::Backward, false, false),
    (0b0011, 4, Of::Backward, true, false),
    (0b00_0111, 6, Of::Backward, true, true),
    (0b00_0100, 6, Of::Both, false, false),
    (0b00_0101, 6, Of::Both, true, false),
    (0b00_0001, 6, Of::Both, true, true),
    (0b000_0001, 7, Of::None, true, false),
    (0b0000_0001, 8, Of::None, true, true),
    (0b00_0000_0001, 10, Of::Filling, false, false),
];

impl<'a> Reader<'a, '_> {
    pub(crate) fn colour_scale(&self, scale: i32) -> i32 {
        if self.task.film.real.is_some_and(Real::is_second) { colour_scale(scale) } else { scale }
    }

    /// Reads all pieces of a picture: whether all could be read. What is told twice is so as the last says.
    pub(crate) fn real(&mut self, sample: &'a [u8]) -> bool {
        let Some(pieces) = Pieces::new(sample) else { return false };
        self.real.left = self.all().saturating_mul(TIMES);
        let mut is_whole = true;
        // How many were taken as part of the one before.
        let mut taken = 0usize;
        let mut is_first = true;
        for number in 0..pieces.len() {
            if self.task.stop.load(Ordering::Relaxed) {
                return false;
            }
            if taken > 0 {
                taken = taken.wrapping_sub(1);
                continue;
            }
            let own = pieces.get(number).ok_or(Broken);
            let own = own.and_then(|(data, long)| self.piece(data, long, is_first));
            is_first = false;
            match own {
                Ok(is_joined) => taken = is_joined.into(),
                Err(Broken) => is_whole = false,
            }
        }
        is_whole
    }

    /// Reads one, which may go on in the next: whether it did.
    fn piece(&mut self, data: &'a [u8], long: usize, is_first: bool) -> Result<bool, Broken> {
        let film = self.task.film;
        let own = Piece::read(data, film, is_first).map_err(|_told| Broken)?;
        if own.kind != self.task.head.kind {
            return Err(Broken);
        }
        self.bits = Bits::new(data);
        self.bits.skip(own.data_at);
        self.scale = own.scale;
        // (Pieces of RealVideo 1 go on where the last ended, but for first numbers.)
        self.first = if film.real.is_some_and(Real::is_second) { own.first } else { 0 };
        self.real.firsts = own.firsts.map(|all| all.map(|own| (own, false)));
        let most = |bytes: usize| u32::try_from(bytes.saturating_mul(8)).unwrap_or(u32::MAX);
        let mut end = most(long);
        for at in own.first..own.first.saturating_add(own.count) {
            self.one_more(at)?;
            let now = self.bits.at();
            if now > end {
                if now > most(data.len()) || end == most(data.len()) {
                    return Err(Broken);
                }
                end = most(data.len());
            }
            // (Nothing but zeros, for as far as a code has none: then it ends.)
            let left = end.saturating_sub(now).min(16);
            if self.bits.next().leading_zeros() >= left {
                break;
            }
        }
        Ok(end > most(long))
    }

    /// One macroblock.
    fn one_more(&mut self, at: usize) -> Result<(), Broken> {
        if self.task.stop.load(Ordering::Relaxed) {
            return Err(Broken);
        }
        self.real.left = self.real.left.checked_sub(1).ok_or(Broken)?;
        let said = match self.task.head.kind {
            Kind::Intra => self.say_intra(false)?,
            Kind::Forward | Kind::Warped => self.say(at)?,
            Kind::Both => self.say_between(at)?,
        };
        if let Some(said) = said {
            self.make(at, &said)?;
        }
        if let Some(to) = self.real.scales.get_mut(at) {
            let is_told = said.is_none_or(|own| !own.is_skipped);
            *to = if is_told { u8::try_from(self.scale).unwrap_or(0) } else { 0 };
        }
        *self.done.get_mut(at).ok_or(Broken)? = true;
        Ok(())
    }

    /// The first number of a block that is not told as a difference to those beside it.
    pub(crate) fn first_plain(&mut self, block: usize) -> Result<i32, Broken> {
        let plane = block.saturating_sub(3);
        if let Some(firsts) = &mut self.real.firsts {
            let (last, was_read) = firsts.get_mut(plane).ok_or(Broken)?;
            if *was_read {
                let own = difference(&mut self.bits, plane == 0)?;
                *last = last.wrapping_add(own) & 255;
            }
            *was_read = true;
            return Ok(*last);
        }
        // (Of 8 bits, and 255 stands for 128, as that would be too many zeros after 1.)
        Ok(match self.bits.number(8) {
            255 => 128,
            own => own,
        })
    }

    /// A block that is made of nothing else, and told as differences to those beside it (§I.3).
    pub(crate) fn block_beside(
        &mut self,
        at: usize,
        block: usize,
        said: &Said,
        has: bool,
        (all, own): (&mut [i16; 64], &Side),
    ) -> Result<Edge, Broken> {
        if has {
            let scan = self.scan(said.has_edges.then_some(said.from_left));
            self.steps(Codes::Beside, 0, |number, level| {
                let to = all.get_mut(usize::from(*scan.get(number)?))?;
                *to = short(level.wrapping_mul(2).wrapping_mul(said.scale));
                Some(())
            })?;
        }
        let across = self.across();
        let left = self.side(at.checked_sub(1).filter(|_| at.checked_rem(across) != Some(0)));
        let above = self.side(at.checked_sub(across));
        let of = |side: Option<&Side>, block: usize| side?.blocks.get(block).copied();
        let own = Some(own);
        let (left, above) = match block {
            0 => (of(left, 1), of(above, 2)),
            1 => (of(own, 0), of(above, 3)),
            2 => (of(left, 3), of(own, 0)),
            3 => (of(own, 2), of(own, 1)),
            _ => (of(left, block), of(above, block)),
        };
        let first = |own: Option<Edge>| own.map(|own| own.first);
        let guess = match (said.has_edges, said.from_left) {
            (true, true) => first(left),
            (true, false) => first(above),
            (false, _) => match (first(left), first(above)) {
                (Some(a), Some(b)) => Some(a.wrapping_add(b).wrapping_shr(1)),
                (a, b) => a.or(b),
            },
        };
        if said.has_edges {
            // (A column after the other: that on the left goes on in the first.)
            let (edge, by) = if said.from_left {
                (left.map(|own| own.column), 1usize)
            } else {
                (above.map(|own| own.row), 8)
            };
            for (own, number) in edge.unwrap_or_default().iter().zip(1..usize::MAX) {
                if let Some(to) = all.get_mut(number.wrapping_mul(by)) {
                    *to = short(i32::from(*own).wrapping_add((*to).into()));
                }
            }
        }
        let [to, ..] = &mut *all;
        // (Always odd: §I.3.)
        let first = (i32::from(*to).wrapping_add(guess.unwrap_or(1024)) | 1).clamp(0, 2047);
        *to = short(first);
        let mut edge = Edge { first, ..Edge::default() };
        for ((row, column), number) in edge.row.iter_mut().zip(&mut edge.column).zip(1..usize::MAX)
        {
            *column = all.get(number).copied().unwrap_or(0);
            *row = all.get(number.wrapping_mul(8)).copied().unwrap_or(0);
        }
        Ok(edge)
    }

    /// What a macroblock of a picture between two others is made of, whether it has numbers, and whether a scale.
    fn kind_between(&mut self) -> Result<(Of, bool, bool), Broken> {
        loop {
            let next = self.bits.next();
            let own = KINDS_BETWEEN
                .iter()
                .find(|own| next.wrapping_shr(32u32.wrapping_sub(own.1)) == own.0)
                .ok_or(Broken)?;
            self.bits.skip(own.1);
            if own.2 != Of::Filling {
                return Ok((own.2, own.3, own.4));
            }
            if self.bits.is_over() {
                return Err(Broken);
            }
        }
    }

    /// The motion that one of a macroblock between two others is told as the difference to: by those of the same direction beside it.
    fn guess_both(&self, at: usize, dir: usize) -> [i16; 2] {
        let across = self.across();
        let (x, _) = place_of(at, across);
        let of = |number: Option<usize>| {
            self.real.both.get(number.filter(|own| *own >= self.first)?)?.get(dir).copied()
        };
        let above = at.checked_sub(across).filter(|own| *own >= self.first);
        let beyond = above.and_then(|own| own.checked_add(1));
        let beyond = beyond.filter(|_| x.saturating_add(1) < across);
        middle([of(at.checked_sub(1).filter(|_| x > 0)), of(above), of(beyond)])
    }

    /// A macroblock of a picture between two others, all but its numbers (§O.4).
    fn say_between(&mut self, at: usize) -> Result<Option<Said>, Broken> {
        let (of, has_numbers, has_scale) = self.kind_between()?;
        let mut said = Said::default();
        let is_intra = of == Of::None;
        if has_numbers {
            // (Which blocks of colour have numbers: 0, 10, 111 and 110.)
            let (long, colour) = match self.bits.next().leading_ones() {
                0 => (1, 0),
                1 => (2, 1),
                2 => (3, 3),
                _ => (3, 2),
            };
            self.bits.skip(long);
            let light = u32::try_from(self.code(&PATTERNS, PATTERN_BITS)?).unwrap_or(0);
            let light = if is_intra { light } else { light ^ 15 };
            said.pattern = light.wrapping_shl(2) | colour;
        }
        if has_scale {
            self.quantity();
        }
        said.scale = self.scale;
        said.is_intra = is_intra;
        if is_intra {
            return Ok(Some(said));
        }
        let moves = if of == Of::Direct {
            let next = self.task.next.ok_or(Broken)?;
            let other = *next.frame.was.get(at).ok_or(Broken)?;
            Moves::direct(&other, [0; 2], self.task)
        } else {
            let has = [of != Of::Backward, of != Of::Forward];
            let mut moves = Moves { has, ..Moves::STILL };
            for dir in [0, 1] {
                if has.get(dir) != Some(&true) {
                    continue;
                }
                let guess = self.guess_both(at, dir);
                let vector = self.vector(guess, 1)?;
                let all = self.real.both.get_mut(at).ok_or(Broken)?;
                *all.get_mut(dir).ok_or(Broken)? = vector;
                *moves.vectors.get_mut(dir).ok_or(Broken)? = [vector.map(i32::from); 4];
            }
            moves
        };
        self.predict(at, &moves);
        self.numbers(at, &said)?;
        Ok(None)
    }
}
