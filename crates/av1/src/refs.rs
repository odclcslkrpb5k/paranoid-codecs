//! What frames before one leave for it (§7.20), and which of them it uses (§5.9.2, §7.8).

use crate::Error;
use crate::bits::Bits;
use crate::frame::{Grain, Segments};
use crate::obu::NOT_THERE;
use crate::sequence::{Format, Sequence};

/// How many frames are kept, and how many of those one may use.
pub(crate) const KEPT: usize = 8;
pub(crate) const USED: usize = 7;
/// The names of those used: 0 is the frame itself, and then the last, two before it, a golden one, and three that may be of
/// a time after it.
pub(crate) const GOLDEN: usize = 4;
pub(crate) const BACKWARD: usize = 5;
pub(crate) const SECOND_OTHER: usize = 6;
pub(crate) const OTHER: usize = 7;

/// How a frame may use others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Kind {
    /// None; and none before it are of use for those after it.
    #[default]
    Key,
    Inter,
    /// None, but those before it stay.
    Alone,
    /// Others, but only their samples: a change to another size.
    Switch,
}

impl Kind {
    pub(crate) fn is_intra(self) -> bool {
        matches!(self, Self::Key | Self::Alone)
    }
}

/// How far the filter's level is from its own where a frame is used, and two ways to use one (§7.14.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Deltas {
    pub(crate) refs: [i8; KEPT],
    pub(crate) modes: [i8; 2],
}

impl Default for Deltas {
    /// `setup_past_independence`.
    fn default() -> Self {
        Self { refs: [1, 0, 0, 0, -1, 0, -1, -1], modes: [0, 0] }
    }
}

/// How all of a frame moved from another: two rows of an affine map, 16 bits of each number after the point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) enum Moved {
    #[default]
    Not,
    Along,
    Turned,
    Affine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Motion {
    pub(crate) kind: Moved,
    pub(crate) by: [i32; 6],
}

/// Bits after the point.
const WARP_BITS: u32 = 16;

impl Default for Motion {
    fn default() -> Self {
        let one = 1 << WARP_BITS;
        Self { kind: Moved::Not, by: [0, 0, one, 0, 0, one] }
    }
}

/// Of the frame itself, which has none, and of those used.
pub(crate) type Motions = [Motion; KEPT];

/// What is known of a frame that is kept, but for its samples, codes and vectors.
#[derive(Debug, Clone)]
pub(crate) struct Known {
    pub(crate) kind: Kind,
    pub(crate) showable: bool,
    pub(crate) id: u32,
    /// When it is shown, among others.
    pub(crate) order: u32,
    pub(crate) orders: [u32; KEPT],
    /// As it is stored, and as wide as it is in the end.
    pub(crate) size: (u32, u32),
    pub(crate) full_width: u32,
    pub(crate) format: Format,
    pub(crate) motions: Motions,
    pub(crate) deltas: Deltas,
    pub(crate) segments: Option<Segments>,
    pub(crate) grain: Option<Grain>,
}

/// The frames kept, by what is said of them.
#[derive(Debug, Clone, Default)]
pub(crate) struct Known8 {
    pub(crate) all: [Option<Known>; KEPT],
    /// When each is shown, which may be known of one that is not there.
    pub(crate) orders: [u32; KEPT],
}

impl Known {
    /// How many fours of samples it has across and down.
    pub(crate) fn fours(&self) -> (u32, u32) {
        let fours = |v: u32| v.wrapping_add(7).wrapping_shr(3).wrapping_mul(2);
        (fours(self.size.0), fours(self.size.1))
    }
}

impl Known8 {
    pub(crate) fn get(&self, which: usize) -> Result<&Known, Error> {
        let own = self.all.get(which).and_then(Option::as_ref);
        own.ok_or(NOT_THERE)
    }

    /// Keeps a frame in the places that have a bit in `places` (§7.20).
    pub(crate) fn keep(&mut self, places: u8, known: &Known) {
        let slots = self.all.iter_mut().zip(&mut self.orders);
        for ((slot, order), i) in slots.zip(0..u32::MAX) {
            if places.wrapping_shr(i) & 1 == 1 {
                *slot = Some(known.clone());
                *order = known.order;
            }
        }
    }

    /// Forgets all.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// `mark_ref_frames` (§5.9.4): those whose number is too far off are of no use.
    pub(crate) fn mark(&mut self, id: u32, bits: u32, far_bits: u32) {
        let far = 1u32.wrapping_shl(far_bits);
        let all = 1u32.wrapping_shl(bits);
        for slot in &mut self.all {
            let old = slot.as_ref().is_some_and(|own| {
                if id > far {
                    own.id > id || own.id < id.wrapping_sub(far)
                } else {
                    own.id > id && own.id < all.wrapping_add(id).wrapping_sub(far)
                }
            });
            if old {
                *slot = None;
            }
        }
    }

    /// Those not of the time the frame says they are of are of no use.
    pub(crate) fn check_orders(&mut self, bits: &mut Bits<'_>, count: u32) -> Result<(), Error> {
        for (slot, order) in self.all.iter_mut().zip(&mut self.orders) {
            let own = bits.number(count)?;
            if own != *order || slot.is_none() {
                (*slot, *order) = (None, own);
            }
        }
        Ok(())
    }
}

/// `get_relative_dist` (§5.9.3): how much later one time is than another, of numbers that begin again.
pub(crate) fn later(sequence: &Sequence, a: u32, b: u32) -> i32 {
    if sequence.order_bits == 0 {
        return 0;
    }
    let spare = 32u32.wrapping_sub(sequence.order_bits);
    a.wrapping_sub(b).wrapping_shl(spare).cast_signed().wrapping_shr(spare)
}

/// `set_frame_refs` (§7.8): which frames are used, where only the last and the golden one are said.
pub(crate) fn chosen(
    sequence: &Sequence,
    known: &Known8,
    order: u32,
    (last, golden): (usize, usize),
) -> Result<[usize; USED], Error> {
    let times = known.orders.map(|own| later(sequence, own, order));
    let time = |which: usize| times.get(which).copied().unwrap_or(0);
    if time(last) >= 0 || time(golden) >= 0 {
        return Err(Error::Corrupt("a frame before it that is not"));
    }
    let mut used = [false; KEPT];
    let mut own: [Option<usize>; USED] = [None; USED];
    let mut take = |own: &mut [Option<usize>; USED], name: usize, which: Option<usize>| {
        if let (Some(which), Some(slot)) = (which, own.get_mut(name.wrapping_sub(1))) {
            *slot = Some(which);
            if let Some(slot) = used.get_mut(which) {
                *slot = true;
            }
        }
        used
    };
    take(&mut own, 1, Some(last));
    let mut taken = take(&mut own, GOLDEN, Some(golden));
    // The one that is best of those not taken, of a time after this one or before; of two as good the later, or the first.
    let best = |taken: [bool; KEPT], after: bool, latest: bool| {
        let mut found: Option<(usize, i32)> = None;
        for ((which, &time), taken) in (0..KEPT).zip(&times).zip(taken) {
            if taken || (time >= 0) != after {
                continue;
            }
            let better = found.is_none_or(|(_, own)| if latest { time >= own } else { time < own });
            if better {
                found = Some((which, time));
            }
        }
        found.map(|own| own.0)
    };
    taken = take(&mut own, OTHER, best(taken, true, true));
    taken = take(&mut own, BACKWARD, best(taken, true, false));
    taken = take(&mut own, SECOND_OTHER, best(taken, true, false));
    for name in [2, 3, BACKWARD, SECOND_OTHER, OTHER] {
        if own.get(name.wrapping_sub(1)).is_some_and(Option::is_none) {
            taken = take(&mut own, name, best(taken, false, true));
        }
    }
    let first = (0..KEPT).min_by_key(|&which| time(which)).unwrap_or(0);
    Ok(own.map(|which| which.unwrap_or(first)))
}

/// `skip_mode_params` (§5.9.22): the two frames nearest in time, if there are two.
pub(crate) fn nearest(sequence: &Sequence, orders: [u32; KEPT], order: u32) -> Option<(u8, u8)> {
    let mut before: Option<(u8, u32)> = None;
    let mut after: Option<(u8, u32)> = None;
    let named = || (1..u8::MAX).zip(orders.into_iter().skip(1));
    for (name, own) in named() {
        let far = later(sequence, own, order);
        if far < 0 && before.is_none_or(|(_, best)| later(sequence, own, best) > 0) {
            before = Some((name, own));
        } else if far > 0 && after.is_none_or(|(_, best)| later(sequence, own, best) < 0) {
            after = Some((name, own));
        }
    }
    let (first, time) = before?;
    let second = after.or_else(|| {
        let mut second: Option<(u8, u32)> = None;
        for (name, own) in named().filter(|&(_, own)| later(sequence, own, time) < 0) {
            if second.is_none_or(|(_, best)| later(sequence, own, best) > 0) {
                second = Some((name, own));
            }
        }
        second
    })?;
    Some((first.min(second.0), first.max(second.0)))
}

/// `global_motion_params` (§5.9.24): how all of the frame moved from each it uses. `before`: what was so in the frame whose codes
/// it begins with. `fine`: vectors have eighths.
pub(crate) fn motions(bits: &mut Bits<'_>, before: &Motions, fine: bool) -> Result<Motions, Error> {
    let mut all = Motions::default();
    for (own, before) in all.iter_mut().zip(before).skip(1) {
        own.kind = match () {
            () if !bits.flag()? => Moved::Not,
            () if bits.flag()? => Moved::Turned,
            () if bits.flag()? => Moved::Along,
            () => Moved::Affine,
        };
        let kind = own.kind;
        let mut read = |i: usize| {
            // How many bits a number has, and how many of them are after the point.
            let (count, part) = match (i, kind) {
                (0 | 1, Moved::Along) if fine => (9, 3),
                (0 | 1, Moved::Along) => (8, 2),
                (0 | 1, _) => (12, 6),
                _ => (12, 15),
            };
            let shift = WARP_BITS.wrapping_sub(part);
            let whole = i32::from(matches!(i, 2 | 5));
            let old = before.by.get(i).copied().unwrap_or(0).wrapping_shr(shift);
            let near = old.wrapping_sub(whole.wrapping_shl(part));
            let own = near_signed(bits, 1i32.wrapping_shl(count), near)?;
            Ok::<i32, Error>(own.wrapping_shl(shift).wrapping_add(whole.wrapping_shl(WARP_BITS)))
        };
        if kind >= Moved::Turned {
            own.by[2] = read(2)?;
            own.by[3] = read(3)?;
            if kind == Moved::Affine {
                own.by[4] = read(4)?;
                own.by[5] = read(5)?;
            } else {
                own.by[4] = own.by[3].wrapping_neg();
                own.by[5] = own.by[2];
            }
        }
        if kind >= Moved::Along {
            own.by[0] = read(0)?;
            own.by[1] = read(1)?;
        }
    }
    Ok(all)
}

/// A number from `-most` to `most`, that is near another (§5.9.26 to §5.9.29).
fn near_signed(bits: &mut Bits<'_>, most: i32, near: i32) -> Result<i32, Error> {
    let count = most.wrapping_mul(2).wrapping_add(1).cast_unsigned();
    let near = near.wrapping_add(most).clamp(0, most.wrapping_mul(2)).cast_unsigned();
    let v = stepped(bits, count)?;
    let back = |near: u32, v: u32| {
        if v > near.wrapping_mul(2) {
            v
        } else if v & 1 == 1 {
            near.wrapping_sub(v.wrapping_add(1) / 2)
        } else {
            near.wrapping_add(v / 2)
        }
    };
    let last = count.wrapping_sub(1);
    let own = if near.wrapping_mul(2) <= count {
        back(near, v)
    } else {
        last.wrapping_sub(back(last.wrapping_sub(near), v))
    };
    Ok(own.cast_signed().wrapping_sub(most))
}

/// `decode_subexp` (§5.9.28).
fn stepped(bits: &mut Bits<'_>, count: u32) -> Result<u32, Error> {
    let (mut from, mut step) = (0u32, 3u32);
    let mut first = true;
    loop {
        let long = 1u32.wrapping_shl(step);
        if count <= from.wrapping_add(long.wrapping_mul(3)) {
            return Ok(bits.below(count.wrapping_sub(from))?.wrapping_add(from));
        }
        if !bits.flag()? {
            return Ok(bits.number(step)?.wrapping_add(from));
        }
        from = from.wrapping_add(long);
        // (The second is as long as the first.)
        if first {
            first = false;
        } else {
            step = step.wrapping_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{KEPT, Known8, Motion, Motions, Moved, chosen, motions, near_signed, nearest};
    use crate::bits::Bits;
    use crate::bits::tests::{below, is_at_end, written};
    use crate::frame::tests::{KEY, read, sequence};
    use crate::sequence::Sequence;

    fn of_times() -> Sequence {
        Sequence { order_bits: 5, ..sequence() }
    }

    #[test]
    fn frames_too_far_off_by_number_are_forgotten() {
        let first = read(KEY, &sequence(), &mut Known8::default()).unwrap().1;
        // Numbers of 4 bits, and at most 4 between two.
        for (id, wanted) in [
            (9, &[5, 6, 7, 8, 9][..]),
            (5, &[1, 2, 3, 4, 5]),
            (4, &[0, 1, 2, 3, 4]),
            (2, &[0, 1, 2, 14, 15]),
            (0, &[0, 12, 13, 14, 15]),
        ] {
            let mut left = Vec::new();
            for old in 0..16 {
                let mut known = first.clone();
                known.all[3].as_mut().unwrap().id = old;
                known.mark(id, 4, 2);
                if known.all[3].is_some() {
                    left.push(old);
                }
            }
            assert_eq!(left, wanted, "{id}");
        }
    }

    #[test]
    fn frames_are_chosen_by_their_times() {
        let sequence = of_times();
        for (orders, order, both, wanted) in [
            // Three after it: the latest is the last name, and the nearest come before it.
            ([0, 8, 4, 6, 16, 12, 14, 9], 10, (7, 0), [7, 1, 3, 0, 5, 6, 4]),
            // None after it: the names are those before it, the latest first.
            ([1, 2, 3, 4, 5, 6, 7, 8], 9, (7, 0), [7, 6, 5, 0, 4, 3, 2]),
            // Of the same times the last place is the latest, the first the nearest after it; and the first the
            // earliest, for names of which there are none left.
            ([3; 8], 4, (0, 0), [0, 7, 6, 0, 5, 4, 3]),
            ([1, 1, 9, 9, 9, 9, 9, 9], 5, (0, 1), [0, 0, 0, 1, 2, 3, 7]),
            // One of this frame's own time counts as after it.
            ([3, 4, 5, 2, 2, 2, 2, 2], 5, (1, 0), [1, 7, 6, 0, 5, 4, 2]),
            // Times begin again after 31.
            ([30, 31, 1, 2, 3, 29, 28, 27], 0, (1, 7), [1, 0, 5, 7, 2, 3, 4]),
        ] {
            let known = Known8 { orders, ..Known8::default() };
            assert_eq!(chosen(&sequence, &known, order, both), Ok(wanted), "{orders:?}");
        }
        let known = Known8 { orders: [1, 5, 6, 1, 1, 1, 1, 1], ..Known8::default() };
        for both in [(1, 0), (0, 1), (2, 0), (0, 2)] {
            assert!(chosen(&sequence, &known, 5, both).is_err(), "{both:?}");
        }
    }

    #[test]
    fn two_frames_are_the_nearest_of_both_sides_or_of_one() {
        for (orders, wanted) in [
            ([8, 6, 4, 2, 12, 16, 14], Some((1, 5))),
            ([16, 12, 4, 2, 6, 8, 7], Some((2, 6))),
            // The first of those of the same time.
            ([8, 8, 12, 14, 12, 12, 8], Some((1, 3))),
            // All before it: the nearest, and the nearest before that.
            ([8, 6, 4, 8, 7, 7, 3], Some((1, 5))),
            ([2, 4, 9, 6, 8, 7, 3], Some((3, 5))),
            ([12, 14, 16, 12, 12, 12, 12], None),
            ([8; 7], None),
            // One of its own time is on neither side.
            ([10, 8, 12, 14, 14, 14, 14], Some((2, 3))),
            ([10; 7], None),
        ] {
            let mut all = [0; KEPT];
            all[1..].copy_from_slice(&orders);
            assert_eq!(nearest(&of_times(), all, 10), wanted, "{orders:?}");
        }
        assert_eq!(nearest(&sequence(), [0, 8, 6, 4, 2, 12, 16, 14], 10), None);
    }

    /// A number from `-most` to `most` near another, as the encoder writes it.
    #[expect(clippy::arithmetic_side_effects, reason = "a test: numbers of a few bits")]
    fn near(most: i32, near: i32, v: i32) -> String {
        let count = u32::try_from(2 * most + 1).unwrap();
        let from = |v: i32| u32::try_from(v + most).unwrap();
        let (near, v) = (from(near), from(v));
        let far = |near: u32, v: u32| match v {
            _ if v > 2 * near => v,
            _ if v >= near => 2 * (v - near),
            _ => 2 * (near - v) - 1,
        };
        let v = if 2 * near <= count { far(near, v) } else { far(count - 1 - near, count - 1 - v) };
        // Runs of 8, 8, 16, 32...; a bit tells of each whether it is further; the last are told all at once.
        let (mut text, mut start) = (String::new(), 0);
        for bits in [3, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12] {
            if count <= start + 3 * (1 << bits) {
                break;
            }
            if v < start + (1 << bits) {
                return format!("{text} 0 {bits}:{}", v - start);
            }
            text.push('1');
            start += 1 << bits;
        }
        format!("{text} {}", below(count - start, v - start))
    }

    #[test]
    fn numbers_near_another_are_read_as_they_are_written() {
        for most in [256, 512, 4096] {
            for from in [0, 1, -1, most / 2, most / 2 + 1, -most / 3, most - 1, most, -most] {
                let some = [-most, 1 - most, most - 1, most].into_iter();
                let all = (-most..=most).step_by(7).chain(some).chain(from - 3..from + 4);
                for v in all.filter(|v| (-most..=most).contains(v)) {
                    let data = written(&near(most, from, v));
                    let mut bits = Bits::new(&data);
                    assert_eq!(near_signed(&mut bits, most, from), Ok(v), "{most} {from}");
                    assert!(is_at_end(&mut bits), "{most} {from} {v}");
                }
            }
        }
    }

    #[test]
    fn a_frame_moves_as_it_did_and_a_little_more() {
        const ONE: i32 = 1 << 16;
        // What was so before of the names 1 to 4: nothing; along; turned; and affine.
        let mut before = Motions::default();
        before[2] = Motion { kind: Moved::Along, by: [3 << 13, -5 << 13, ONE, 0, 0, ONE] };
        before[3] =
            Motion { kind: Moved::Turned, by: [-7 << 10, 9 << 10, ONE + 20, 8, -8, ONE + 20] };
        before[4] = Motion { kind: Moved::Affine, by: [64 << 10, 0, ONE - 6, 4, 40, ONE + 2] };
        for (fine, most, part, shift) in [(true, 512, 3, 13), (false, 256, 2, 14)] {
            // Of moves along how many bits numbers have, and how many are after the point, is told by how fine vectors are.
            assert_eq!(part + shift, 16);
            let text = [
                // Not; along, turned, affine; and not again.
                "0".to_owned(),
                format!(
                    "1 0 1 {} {}",
                    near(most, (3 << 13) >> shift, 11),
                    near(most, (-5 << 13) >> shift, -most)
                ),
                format!("1 1 {} {}", near(4096, 10, 4096), near(4096, 4, -30)),
                format!("{} {}", near(4096, -7, -8), near(4096, 9, 4000)),
                format!("1 0 0 {} {}", near(4096, -3, 0), near(4096, 2, 3)),
                format!("{} {}", near(4096, 20, 21), near(4096, 1, -4096)),
                format!("{} {}", near(4096, 64, 60), near(4096, 0, 1)),
                "000".to_owned(),
            ];
            let data = written(&text.join(" "));
            let mut bits = Bits::new(&data);
            let own = motions(&mut bits, &before, fine).unwrap();
            assert!(is_at_end(&mut bits));
            let along = [11 << shift, -most << shift, ONE, 0, 0, ONE];
            let turned = [-8 << 10, 4000 << 10, ONE + 8192, -60, 60, ONE + 8192];
            let affine = [60 << 10, 1 << 10, ONE, 6, 42, ONE - 8192];
            let not = Motion::default();
            let of = |kind: Moved, by: [i32; 6]| Motion { kind, by };
            assert_eq!(
                own,
                [
                    not,
                    not,
                    of(Moved::Along, along),
                    of(Moved::Turned, turned),
                    of(Moved::Affine, affine),
                    not,
                    not,
                    not
                ]
            );
        }
    }
}
