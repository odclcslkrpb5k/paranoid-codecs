//! Edges that are not of the strongest kind, in samples of 8 bits (§8.7.2.3): nearly all there are in pictures made of others. Reckoned with bytes only, sixteen lines at
//! once: twice as many at a time as with the numbers of 16 bits that the standard's words ask for.
//!
//! Each step is done for all lines before the next, in a loop of its own, which becomes the one instruction there is for it. (As one loop with all steps in it, some are taken
//! apart into single bytes.)

/// A sample, or a limit or a mask, of each of sixteen lines across an edge.
pub(crate) type Row = [u8; 16];

/// What [`come`] has for two samples that stay as they are.
const STAY: Row = [161; 16];
/// The last bit.
const LAST: Row = [1; 16];

#[expect(clippy::indexing_slicing, reason = "one loop over places that all rows have")]
#[inline]
fn each(a: &Row, b: &Row, own: impl Fn(u8, u8) -> u8) -> Row {
    let mut to = [0; 16];
    for i in 0..16 {
        to[i] = own(a[i], b[i]);
    }
    to
}

/// The mean, rounded up.
#[inline]
fn mean(a: &Row, b: &Row) -> Row {
    each(a, b, |a, b| {
        let sum = u16::from(a).wrapping_add(b.into()).wrapping_add(1);
        sum.wrapping_shr(1).to_le_bytes()[0]
    })
}

/// All bits where two are less than `most` apart, else none.
#[inline]
fn near(a: &Row, b: &Row, most: &Row) -> Row {
    let far = each(a, b, |a, b| a.saturating_sub(b) | b.saturating_sub(a));
    each(&far, most, |far, most| u8::from(far < most).wrapping_neg())
}

#[inline]
fn and(a: &Row, b: &Row) -> Row {
    each(a, b, |a, b| a & b)
}

#[inline]
fn least(a: &Row, b: &Row) -> Row {
    each(a, b, u8::min)
}

#[inline]
fn more(a: &Row, b: &Row) -> Row {
    each(a, b, u8::saturating_add)
}

#[inline]
fn less(a: &Row, b: &Row) -> Row {
    each(a, b, u8::saturating_sub)
}

/// The last bit of what is between two.
#[inline]
fn odd(a: &Row, b: &Row) -> Row {
    and(&each(a, b, |a, b| a ^ b), &LAST)
}

/// By how much the two samples next to an edge come nearer to each other (8-470), and [`STAY`] more: (4 (q0 - p0) + (p1 - q1) + 4) / 8, rounded down, without a number
/// that needs more than a byte. With D = q0 - p0 and E = p1 - q1, the mean of q0 and 255 - p0 is D / 2 + 128, rounded down, and that of p1 and 255 - q1 is E / 2 + 128. What is
/// missing of D / 2 is its last bit, r. Left is (E / 2 + 2 + 2 r) / 4: the mean of E / 2 + 128 and 3 is E / 4 + 66, and that of this and r is (E / 4 + 1 + r) / 2 + 33,
/// each rounded down. 128 and 33 are 161. What is more than 255 is far more than anything is changed by, so it may stay at that.
#[inline]
fn come([p1, p0, q0, q1]: [&Row; 4]) -> Row {
    let rest = |own: &Row| own.map(|own| !own);
    let half = mean(q0, &rest(p0));
    let quarter = mean(&mean(p1, &rest(q1)), &[3; 16]);
    more(&half, &mean(&quarter, &odd(p0, q0)))
}

/// The two samples next to an edge, each changed by no more than `limit`.
#[inline]
fn nearer(own: [&Row; 4], limit: &Row) -> [Row; 2] {
    let by = come(own);
    let [_, p0, q0, _] = own;
    let (up, down) = (least(&less(&by, &STAY), limit), least(&less(&STAY, &by), limit));
    [less(&more(p0, &up), &down), more(&less(q0, &up), &down)]
}

/// The second sample from an edge: what is between the one after it and the middle of the edge, but changed by no more than `limit` (8-476).
#[inline]
fn second(one: &Row, next: &Row, middle: &Row, limit: &Row) -> Row {
    // (Rounded down: one less than the mean, if there was a half.)
    let own = less(&mean(next, middle), &odd(next, middle));
    least(&each(&own, &less(one, limit), u8::max), &more(one, limit))
}

/// Which lines are smoothed, of those that `on` has: none if there is none.
#[inline]
fn lines([p1, p0, q0, q1]: [&Row; 4], on: &Row, across: &Row, beside: &Row) -> Option<Row> {
    let on = and(on, &near(p0, q0, across));
    let on = and(&on, &and(&near(p1, p0, beside), &near(q1, q0, beside)));
    (u128::from_ne_bytes(on) != 0).then_some(on)
}

/// What the two samples on both sides next to an edge are then, if any is another: where `on` is not 0, by `change` at most.
pub(crate) fn two_each(
    [_, p2, p1, p0, q0, q1, q2, _]: &[Row; 8],
    (on, change): (&Row, &Row),
    (across, beside): (u8, u8),
) -> Option<[Row; 4]> {
    let beside = [beside; 16];
    let on = lines([p1, p0, q0, q1], on, &[across; 16], &beside)?;
    let (a, b) = (near(p2, p0, &beside), near(q2, q0, &beside));
    let change = and(change, &on);
    // (One more for each side that is as even. None of them is more than 25.)
    let limit = more(&more(&change, &and(&a, &LAST)), &and(&b, &LAST));
    let [first, other] = nearer([p1, p0, q0, q1], &and(&limit, &on));
    let middle = mean(p0, q0);
    let before = second(p1, p2, &middle, &and(&change, &a));
    let after = second(q1, q2, &middle, &and(&change, &b));
    Some([before, first, other, after])
}

/// What the one sample on both sides is, in planes of colour: by one more than `change` at most.
pub(crate) fn one_each(
    [p1, p0, q0, q1]: &[Row; 4],
    (on, change): (&Row, &Row),
    (across, beside): (&Row, &Row),
) -> Option<[Row; 2]> {
    let own = [p1, p0, q0, q1];
    let on = lines(own, on, across, beside)?;
    Some(nearer(own, &and(&more(change, &LAST), &on)))
}
