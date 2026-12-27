//! The shape of speech in a frame: 10 or 16 frequencies told from a book, and the filter that they stand for (RFC 6716, 4.2.7.5).

use crate::lots::{
    APART_NARROW, APART_WIDE, BEYOND, CHOICES_NARROW, CHOICES_WIDE, COSINES, FORETOLD_NARROW,
    FORETOLD_WIDE, SHAPE_NARROW, SHAPE_WIDE, SHAPES_NARROW, SHAPES_WIDE, STEPS_NARROW, STEPS_WIDE,
    WEIGHTS_NARROW, WEIGHTS_WIDE,
};
use crate::range::Range;
use crate::whole::{
    clip, either, half, inverse, long, low, round, round_long, times, times_half, upper,
};

/// Numbers of a shape at the most, and samples that a filter looks back on.
pub(crate) const ORDER: usize = 16;
/// Those of a shape at 8 and 12 kHz.
const NARROW: usize = 10;
/// How many times a filter is made duller at the most until it cannot run away: then it is all but nothing.
const TRIES: u32 = 16;

/// The numbers of a filter, in 1/4096.
pub(crate) type Filter = [i32; ORDER];

/// The book of shapes of a rate.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Book {
    pub(crate) order: usize,
    shapes: &'static [u8],
    weights: &'static [i32],
    odds: &'static [[u8; 32]; 2],
    choices: &'static [u8],
    steps: &'static [[u8; 9]; 8],
    foretold: &'static [u8],
    apart: &'static [i32],
    /// What a step is worth, in 1/65536.
    step: i32,
}

/// Those of speech with so many thousands of samples a second.
pub(crate) fn book(rate: usize) -> Book {
    if rate > 12 {
        Book {
            order: ORDER,
            shapes: SHAPES_WIDE.as_flattened(),
            weights: WEIGHTS_WIDE.as_flattened(),
            odds: &SHAPE_WIDE,
            choices: CHOICES_WIDE.as_flattened(),
            steps: &STEPS_WIDE,
            foretold: FORETOLD_WIDE.as_flattened(),
            apart: &APART_WIDE,
            // (0.15.)
            step: 9830,
        }
    } else {
        Book {
            order: NARROW,
            shapes: SHAPES_NARROW.as_flattened(),
            weights: WEIGHTS_NARROW.as_flattened(),
            odds: &SHAPE_NARROW,
            choices: CHOICES_NARROW.as_flattened(),
            steps: &STEPS_NARROW,
            foretold: FORETOLD_NARROW.as_flattened(),
            apart: &APART_NARROW,
            // (0.18.)
            step: 11796,
        }
    }
}

/// How each number of a shape is told: which odds it has, and how far it is foretold by the one after it.
fn ways(book: &Book, shape: usize) -> [(usize, i32); ORDER] {
    let pairs = book.order >> 1;
    let own = book.choices.chunks_exact(pairs.max(1)).nth(shape).unwrap_or_default();
    std::array::from_fn(|at| {
        let byte = own.get(at >> 1).copied().unwrap_or(0) >> if at & 1 == 1 { 4 } else { 0 };
        let row = if byte & 1 == 1 { book.order.saturating_sub(1) } else { 0 };
        let by = book.foretold.get(at.saturating_add(row)).copied().unwrap_or(0);
        (usize::from((byte >> 1) & 7), i32::from(by))
    })
}

/// Reads a shape: which of the book, and by how many steps each of its numbers is off.
pub(crate) fn read(range: &mut Range<'_>, book: &Book, is_voiced: bool) -> (usize, [i32; ORDER]) {
    let shape = range.pick(either(is_voiced, book.odds), 8);
    let mut steps = [0i32; ORDER];
    for (to, (odds, _)) in steps.iter_mut().zip(ways(book, shape)).take(book.order) {
        let odds = book.steps.get(odds).map_or(&[][..], |own| &own[..]);
        let own = range.value(odds).wrapping_sub(4);
        *to = match own {
            -4 => own.wrapping_sub(range.value(&BEYOND)),
            4 => own.wrapping_add(range.value(&BEYOND)),
            _ => own,
        };
    }
    (shape, steps)
}

/// The numbers of a shape, in 1/32768 of half the rate.
pub(crate) fn make(book: &Book, shape: usize, steps: &[i32; ORDER]) -> [i32; ORDER] {
    /// By how much a step is nearer to nothing than it says, in 1/1024: a tenth.
    const NEARER: i32 = 102;
    let order = book.order;
    let ways = ways(book, shape);
    let shapes = book.shapes.chunks_exact(order.max(1)).nth(shape).unwrap_or_default();
    let weights = book.weights.chunks_exact(order.max(1)).nth(shape).unwrap_or_default();
    let mut own = [0i32; ORDER];
    let mut after = 0i32;
    let places = own.iter_mut().zip(steps).zip(ways).zip(shapes.iter().zip(weights));
    // (An array's end is not the list's: only as many as the book has.)
    let mut places = places.take(order);
    let mut reversed: [Option<_>; ORDER] = std::array::from_fn(|_| places.next());
    for place in reversed.iter_mut().rev() {
        let Some((((to, steps), (_, by)), (shape, weight))) = place.take() else { continue };
        let foretold = half(after).wrapping_mul(by) >> 8;
        let far = steps.wrapping_mul(1024);
        let far = far.wrapping_sub(far.signum().wrapping_mul(NEARER));
        // (The step has more than 15 bits at no rate.)
        after = foretold.wrapping_add(times_half(far, book.step));
        let off = after.wrapping_shl(14).checked_div(*weight).unwrap_or(0);
        *to = off.wrapping_add(i32::from(*shape).wrapping_shl(7)).clamp(0, 32_767);
    }
    part(own.get_mut(..order).unwrap_or_default(), book.apart);
    own
}

/// Moves the numbers of a shape apart, until each is as far from the next as it has to be.
fn part(own: &mut [i32], apart: &[i32]) {
    /// How often that is tried: after this all are put in order.
    const TRIES: usize = 20;
    /// Half the rate.
    const END: i32 = 32_768;
    let order = own.len();
    let gap = |at: usize| apart.get(at).copied().unwrap_or(0);
    for _ in 0..TRIES {
        let mut worst = (i32::MAX, 0usize);
        let mut before = 0i32;
        for (at, next) in (0..usize::MAX).zip(own.iter().copied().chain([END])) {
            let room = next.wrapping_sub(before).wrapping_sub(gap(at));
            if room < worst.0 {
                worst = (room, at);
            }
            before = next;
        }
        let (room, at) = worst;
        if room >= 0 {
            return;
        }
        let near = gap(at) >> 1;
        if at == 0 {
            if let Some(first) = own.first_mut() {
                *first = gap(0);
            }
        } else if at == order {
            if let Some(last) = own.last_mut() {
                *last = END.wrapping_sub(gap(order));
            }
        } else if let Some([one, two]) = own.get_mut(at.wrapping_sub(1)..=at) {
            let sum = |all: i32, own: &i32| all.wrapping_add(*own);
            let least = apart.iter().take(at).fold(near, sum);
            let most = apart.iter().skip(at.saturating_add(1)).fold(near, sum);
            let most = END.wrapping_sub(most);
            let middle = round(one.wrapping_add(*two), 1);
            // (As the reference has it if there is no room between.)
            let middle =
                if least > most { middle.clamp(most, least) } else { middle.clamp(least, most) };
            *one = middle.wrapping_sub(near);
            *two = one.wrapping_add(gap(at));
        }
    }
    own.sort_unstable();
    let mut least = 0i32;
    for (to, gap) in own.iter_mut().zip(apart) {
        *to = (*to).max(clip(least.wrapping_add(*gap)));
        least = *to;
    }
    let mut most = END;
    for (to, gap) in own.iter_mut().zip(apart.iter().skip(1)).rev() {
        *to = (*to).min(most.wrapping_sub(*gap));
        most = *to;
    }
}

/// The filter that a shape stands for.
pub(crate) fn filter(shape: &[i32; ORDER], order: usize) -> Filter {
    /// In which order the frequencies are taken, so that as little as can be is lost.
    const WIDE_ORDER: [usize; ORDER] = [0, 15, 8, 7, 4, 11, 12, 3, 2, 13, 10, 5, 6, 9, 14, 1];
    const NARROW_ORDER: [usize; NARROW] = [0, 9, 6, 3, 4, 5, 8, 1, 2, 7];
    let places = if order == ORDER { &WIDE_ORDER[..] } else { &NARROW_ORDER[..] };
    let mut cosines = [0i32; ORDER];
    for (own, place) in shape.iter().zip(places) {
        let at = usize::try_from(own >> 8).unwrap_or(0);
        let one = COSINES.get(at).copied().unwrap_or(0);
        let two = COSINES.get(at.saturating_add(1)).copied().unwrap_or(0);
        let between = two.wrapping_sub(one).wrapping_mul(own & 255);
        if let Some(to) = cosines.get_mut(*place) {
            *to = round(one.wrapping_shl(8).wrapping_add(between), 4);
        }
    }
    let pairs = order >> 1;
    let (even, odd) = (
        product(cosines.iter().step_by(2), pairs),
        product(cosines.iter().skip(1).step_by(2), pairs),
    );
    // (In 1/131072.)
    let mut fine = [0i32; ORDER];
    let two = even.windows(2).zip(odd.windows(2)).take(pairs);
    for (at, own) in (0..pairs).zip(two) {
        let ([e, e_next], [o, o_next]) = own else { continue };
        let (sum, far) = (e_next.wrapping_add(*e), o_next.wrapping_sub(*o));
        if let Some(to) = fine.get_mut(at) {
            *to = far.wrapping_add(sum).wrapping_neg();
        }
        if let Some(to) = fine.get_mut(order.wrapping_sub(at).wrapping_sub(1)) {
            *to = far.wrapping_sub(sum);
        }
    }
    let fine = fine.get_mut(..order).unwrap_or_default();
    let mut own = [0i32; ORDER];
    fit(&mut own, fine);
    for time in 0..TRIES {
        if gain(&own, order) != 0 {
            break;
        }
        duller(fine, 65_536i32.wrapping_sub(2i32.wrapping_shl(time)));
        for (to, own) in own.iter_mut().zip(&*fine) {
            *to = half(round(*own, 5));
        }
    }
    own
}

/// Half of the product of (1 - 2 cos x + x^2) of so many cosines: the rest is the same again.
fn product<'a>(cosines: impl Iterator<Item = &'a i32>, count: usize) -> [i32; (ORDER >> 1) + 1] {
    let mut own = [0i32; (ORDER >> 1) + 1];
    own[0] = 1 << 16;
    for (at, cosine) in (0..count).zip(cosines) {
        let less = |own: i32| low(round_long(long(*cosine, own), 16));
        if at == 0 {
            own[1] = cosine.wrapping_neg();
            continue;
        }
        let get = |own: &[i32], at: usize| own.get(at).copied().unwrap_or(0);
        let (last, next) = (at.wrapping_sub(1), at.wrapping_add(1));
        let top = get(&own, last).wrapping_shl(1).wrapping_sub(less(get(&own, at)));
        if let Some(to) = own.get_mut(next) {
            *to = top;
        }
        for place in (2..=at).rev() {
            let more = get(&own, place.wrapping_sub(2))
                .wrapping_sub(less(get(&own, place.wrapping_sub(1))));
            if let Some(to) = own.get_mut(place) {
                *to = to.wrapping_add(more);
            }
        }
        own[1] = own[1].wrapping_sub(*cosine);
    }
    own
}

/// Rounds a filter to 1/4096, and makes it duller before if its numbers would need more than 16 bits.
fn fit(to: &mut Filter, fine: &mut [i32]) {
    /// How often that is tried.
    const TRIES: usize = 10;
    /// 0.999, in 1/65536.
    const NEARLY: i32 = 65_470;
    /// Of more than this a product would need more than 31 bits.
    const MOST: i32 = 163_838;
    for _ in 0..TRIES {
        let mut largest = (0i32, 0i32);
        for (at, own) in (1..i32::MAX).zip(fine.iter()) {
            if own.wrapping_abs() > largest.0 {
                largest = (own.wrapping_abs(), at);
            }
        }
        let own = round(largest.0, 5);
        if own <= 32_767 {
            for (to, own) in to.iter_mut().zip(&*fine) {
                *to = half(round(*own, 5));
            }
            return;
        }
        let own = own.min(MOST);
        let far = own.wrapping_sub(32_767).wrapping_shl(14);
        let by = far.checked_div(own.wrapping_mul(largest.1) >> 2).unwrap_or(0);
        duller(fine, NEARLY.wrapping_sub(by));
    }
    for (to, own) in to.iter_mut().zip(fine) {
        *to = clip(round(*own, 5));
        *own = to.wrapping_shl(5);
    }
}

/// Makes a filter's peaks wider: the first number times `by`, in 1/65536, the second times its square, and so on.
fn duller(own: &mut [i32], by: i32) {
    let less = by.wrapping_sub(65_536);
    let mut now = by;
    for to in own {
        *to = times(now, *to);
        now = now.wrapping_add(round(now.wrapping_mul(less), 16));
    }
}

/// The same of one that is rounded.
pub(crate) fn duller_rounded(own: &mut [i32], by: i32) {
    let less = by.wrapping_sub(65_536);
    let mut now = by;
    for to in own {
        *to = half(round(now.wrapping_mul(*to), 16));
        now = now.wrapping_add(round(now.wrapping_mul(less), 16));
    }
}

/// How much smaller than the sound is what the filter leaves of it, in 1 / 2^30; and 0 if it could run away.
pub(crate) fn gain(filter: &Filter, order: usize) -> i32 {
    /// From this on a filter is taken for one that runs away: 0.99975, in 1 / 2^24.
    const LIMIT: i32 = 16_773_022;
    /// 1 of 10,000.
    const LEAST: i32 = 107_374;
    const ONE: i32 = 1 << 30;
    if filter.iter().take(order).fold(0i32, |all, own| all.wrapping_add(*own)) >= 4096 {
        return 0;
    }
    let mut own = filter.map(|own| own.wrapping_shl(12));
    let mut all = ONE;
    for at in (0..order).rev() {
        let (low_part, rest) = own.split_at_mut_checked(at).unwrap_or_default();
        let last = rest.first().copied().unwrap_or(0);
        if !(-LIMIT..=LIMIT).contains(&last) {
            return 0;
        }
        let part = last.wrapping_shl(7).wrapping_neg();
        let left = ONE.wrapping_sub(upper(part, part));
        all = upper(all, left).wrapping_shl(2);
        if all < LEAST {
            return 0;
        }
        let bits = 32u32.wrapping_sub(left.leading_zeros());
        let by = inverse(left, bits.wrapping_add(30).cast_signed());
        let less = |one: i32, two: i32| {
            let off = low(round_long(long(two, part), 31));
            let own = round_long(long(one.saturating_sub(off), by), bits);
            i32::try_from(own).ok()
        };
        for near in 0..at.div_ceil(2) {
            let far = at.wrapping_sub(near).wrapping_sub(1);
            let get = |at: usize| low_part.get(at).copied().unwrap_or(0);
            let (one, two) = (get(near), get(far));
            let (Some(first), Some(second)) = (less(one, two), less(two, one)) else { return 0 };
            if let Some(to) = low_part.get_mut(near) {
                *to = first;
            }
            if let Some(to) = low_part.get_mut(far) {
                *to = second;
            }
        }
    }
    all
}
