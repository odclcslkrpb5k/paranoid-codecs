//! The samples of a frame, square by square.

use crate::bools::Bools;
use crate::frame::{Frame, MIDDLE};
use crate::guess::{How, guess};
use crate::header::{Header, Stored};
use crate::numbers::{Codes, Likely, Numbers};
use crate::set::Set;
use crate::squares::{ALONE, BEFORE, KEPT, Squares, Told};
use crate::tables::{FIRST_STEPS, SMOOTH, STEPS};
use crate::turn::turned;
use crate::{Error, at, low, many};
use std::sync::atomic::{AtomicBool, Ordering};

/// The version that has shorter transforms, by how far in the usual order the numbers of a block go: see [`shorter`].
const SHORT_VERSION: u8 = 6;
/// The number, in the usual order, that its transform for few numbers leaves out though it is taken for a block that may have it: the first of the fifth row.
const LEFT_OUT: u8 = 10;

/// In version 6.0 a block of one number, unless it is guessed by nothing, has a transform that rounds in another way. And one whose numbers go no further than
/// number 10 of the usual order has one for the first four of the first four rows, which is without that number itself. Encoders do the same, so that a film
/// is as it should be only with both. (From version 6.1 on all is counted one further, which makes them the same as the whole transform.)
fn shorter(own: &mut Numbers, reach: &[u8; 64], from: u8) -> Option<[[i16; 8]; 8]> {
    match at(reach, own.count.min(63)) {
        0 | 1 if from != ALONE => {
            return Some([[own.all[0][0].wrapping_add(15).wrapping_shr(5); 8]; 8]);
        }
        LEFT_OUT => own.all[0][4] = 0,
        _ => {}
    }
    None
}

/// All that a frame is made of.
pub(crate) struct Whole<'a> {
    pub(crate) head: &'a Header,
    pub(crate) set: &'a Set,
    pub(crate) data: &'a [u8],
    /// The one before, and the one that was kept.
    pub(crate) frames: [Option<&'a Frame>; 2],
    pub(crate) stop: &'a AtomicBool,
}

/// The first number of a block, for those beside it.
#[derive(Clone, Copy, Default)]
struct Beside {
    /// What the block was guessed by; 0, if there is none.
    from: u8,
    first: i16,
    /// What was told of it was not 0.
    is_told: bool,
}

/// First numbers are told by how far they are from those beside them (14).
struct Firsts {
    /// Of the blocks above: two for each square, and one for each of both colours.
    above: Vec<[Beside; 4]>,
    /// Of those before: of two rows, and both colours.
    before: [Beside; 4],
    /// The last of each plane, for each thing that it was guessed by.
    last: [[i16; 4]; 3],
}

/// Of each block of a square: its plane, which one it has above it, and which before it.
static BLOCKS: [(usize, usize, usize); 6] =
    [(0, 0, 0), (0, 1, 0), (0, 0, 1), (0, 1, 1), (1, 2, 2), (2, 3, 3)];

impl Firsts {
    fn new(wide: usize) -> Result<Self, Error> {
        let above = many(wide, [Beside::default(); 4])?;
        // (Colours begin in the middle.)
        let colour = [0, MIDDLE.into(), 0, 0];
        Ok(Self { above, before: [Beside::default(); 4], last: [[0; 4], colour, colour] })
    }

    /// How many of the two beside a block have a first number that was not told to be 0.
    fn beside(&self, x: usize, (_, up, back): (usize, usize, usize)) -> usize {
        let [up, back] = [at(&at(&self.above, x), up), at(&self.before, back)];
        usize::from(up.is_told).wrapping_add(back.is_told.into())
    }

    /// The first number of a block, of what is told.
    fn first(
        &mut self,
        x: usize,
        (plane, up, back): (usize, usize, usize),
        from: u8,
        told: i16,
    ) -> i16 {
        let mut last = 0;
        let last = self
            .last
            .get_mut(plane)
            .and_then(|own| own.get_mut(usize::from(from)))
            .unwrap_or(&mut last);
        let above = self.above.get_mut(x).and_then(|own| own.get_mut(up));
        let before = self.before.get_mut(back);
        let same = |own: Option<&Beside>| own.filter(|own| own.from == from).map(|own| own.first);
        let guess = match (same(above.as_deref()), same(before.as_deref())) {
            (Some(one), Some(two)) => low(i32::from(one).wrapping_add(two.into()) / 2),
            (Some(one), None) | (None, Some(one)) => one,
            (None, None) => *last,
        };
        let first = told.wrapping_add(guess);
        *last = first;
        let own = Beside { from, first, is_told: told != 0 };
        above.into_iter().chain(before).for_each(|to| *to = own);
        first
    }
}

/// Where the numbers of blocks are read from.
enum Source<'a> {
    /// Among all else.
    Among(Likely),
    /// On their own.
    Apart(Likely, Bools<'a>),
    /// As codes of whole bits.
    Codes(Codes<'a>),
}

impl Source<'_> {
    fn read(
        &mut self,
        bits: &mut Bools<'_>,
        (plane, beside): (usize, usize),
        (order, step): (&[u8; 64], i16),
    ) -> Numbers {
        match self {
            Self::Among(own) => own.read(bits, (plane, beside), (order, step)),
            Self::Apart(own, bits) => own.read(bits, (plane, beside), (order, step)),
            Self::Codes(own) => own.read(plane, order, step),
        }
    }

    fn is_over(&self) -> bool {
        match self {
            Self::Among(_) => false,
            Self::Apart(_, bits) => bits.is_over(),
            Self::Codes(own) => own.bits.is_over(),
        }
    }
}

/// How likely it is that the rows of a square are not of two fields: half as likely as else after one whose rows are, and else half as unlikely.
fn likely(prob: u8, was: Option<bool>) -> u8 {
    match was {
        None => prob,
        Some(true) => prob.wrapping_sub(prob.wrapping_shr(1)),
        // (With 256 for "always", which it never is.)
        Some(false) => {
            let more = 256u16.wrapping_sub(prob.into()).wrapping_shr(1);
            u8::try_from(more).unwrap_or(0).saturating_add(prob)
        }
    }
}

/// Makes a frame. Whether all of it was there, and all that it is made of: from where its data ends on, it is as the one before.
pub(crate) fn make(to: &mut Frame, whole: &Whole<'_>) -> Result<bool, Error> {
    let (head, set) = (whole.head, whole.set);
    let mut bits = Bools::back(whole.data.get(head.from..).unwrap_or_default(), head.place);
    let from = |from: usize| whole.data.get(from..).unwrap_or_default();
    let mut source = match head.numbers {
        Stored::Codes(own) => Source::Codes(Codes::new(set, from(own))),
        Stored::Apart(own) => Source::Apart(Likely::new(set), Bools::new(from(own))),
        Stored::Among => Source::Among(Likely::new(set)),
    };
    let (wide, high) = head.squares();
    let (mut squares, mut firsts) = (Squares::new(set, (wide, high))?, Firsts::new(wide)?);
    let order = set.order();
    let degree = usize::from(head.degree);
    let steps = (at(&FIRST_STEPS, degree), at(&STEPS, degree));
    let smooth = if head.smooths { at(&SMOOTH, degree) } else { 0 };
    let how = How { between: head.between, smooth };
    let reach = (head.version == SHORT_VERSION).then(|| set.reach());
    // Whether its data goes on, and what it is made of was whole.
    let (mut is_there, mut is_sound) = (true, true);
    let still = Told { from: BEFORE, vectors: [[0, 0]; 5] };
    for y in 0..high {
        if whole.stop.load(Ordering::Relaxed) {
            return Err(Error::Stopped);
        }
        firsts.before = [Beside::default(); 4];
        // (The first of a row is not guessed by one before it.)
        let mut was = None;
        for x in 0..wide {
            let mut told = Told { from: ALONE, ..still };
            if let Some(prob) = head.fields.filter(|_| is_there) {
                was = Some(bits.read(likely(prob, was)));
            }
            let step = if was == Some(true) && is_there { 2usize } else { 1 };
            if is_there && !head.key {
                told = squares.read(&mut bits, set, (x, y));
            }
            // (Each square takes some bits of both, so that where one is over nothing more is there.)
            is_there &= !bits.is_over() && !source.is_over();
            if !is_there {
                told = Told { from: if head.key { ALONE } else { BEFORE }, ..still };
            }
            for (block, number) in BLOCKS.iter().zip(0usize..6) {
                let mut more = [[0; 8]; 8];
                if is_there {
                    let beside = firsts.beside(x, *block);
                    let kind = (block.0.min(1), beside);
                    let mut own = source.read(&mut bits, kind, (&order, steps.1));
                    let first = firsts.first(x, *block, told.from, own.all[0][0]);
                    own.all[0][0] = first.wrapping_mul(steps.0);
                    let short = reach.and_then(|reach| shorter(&mut own, &reach, told.from));
                    more = short.unwrap_or_else(|| turned(&own.all));
                }
                let (across, down) = if number < 4 { (number & 1, number / 2) } else { (0, 0) };
                let side = if number < 4 { 16usize } else { 8 };
                // (Colours are never of two fields. The lower two blocks are the second field.)
                let step = if number < 4 { step } else { 1 };
                let down = if step > 1 { down } else { down.wrapping_mul(8) };
                let place = (
                    x.wrapping_mul(side).wrapping_add(across.wrapping_mul(8)),
                    y.wrapping_mul(side).wrapping_add(down),
                );
                let from = match told.from {
                    BEFORE => whole.frames[0],
                    KEPT => whole.frames[1],
                    _ => None,
                };
                let mut guessed = [[MIDDLE; 8]; 8];
                if told.from != ALONE {
                    is_sound &= from.is_some_and(|own| own.is_whole);
                }
                if let Some(own) = from.and_then(|own| own.planes.get(block.0)) {
                    guessed = guess(
                        own,
                        (place.0, place.1, step),
                        at(&told.vectors, number.min(4)),
                        &how,
                        number < 4,
                    );
                }
                if let Some(to) = to.planes.get_mut(block.0) {
                    to.put(place, step, &guessed, &more);
                }
            }
        }
    }
    Ok(is_there && is_sound && !bits.is_over() && !source.is_over())
}
