//! What is said of a block that is from other frames (§5.11.18 to §5.11.32).

use crate::field::Vector;
use crate::frame::Between;
use crate::refs::{BACKWARD, GOLDEN, Moved, OTHER, SECOND_OTHER};
use crate::tables::{COMPOUND_MODE_CTX_MAP, SIZE_GROUP, WEDGE_BITS};
use crate::tile::{BLOCK_8X8, Block, Cell, Tile, at, at_row, size};
use crate::vectors::{
    GLOBAL, GLOBAL_GLOBAL, Likely, Moves, NEAR, NEAR_NEAR, NEAR_NEW, NEAREST, NEAREST_NEAREST,
    NEAREST_NEW, NEW, NEW_NEAR, NEW_NEAREST, NEW_NEW, Samples,
};

/// The number of blocks of 32 by 32 (§6.10.4), the largest that are mixed with what is round them, or by a wedge.
const BLOCK_32X32: u8 = 9;
/// Both parts of a vector are less than this, in eighths of a sample.
const FURTHEST: i32 = 1 << 14;
/// The names of frames by what a block says, as it stores them.
const LAST: i8 = 1;
const BACK: i8 = 5;
const LATEST: i8 = 7;

/// How samples of two frames, or of one and of what is predicted from the frame itself, become one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Mix {
    #[default]
    Mean,
    /// The nearer frame counts for more.
    ByTime,
    /// Which wedge, and whether it is the other way round.
    Wedge(u8, bool),
    /// Where they differ most the first counts for more, or the second.
    ByDifference(bool),
}

/// How a block moved.
#[derive(Debug, Clone, Default)]
pub(crate) enum Way {
    #[default]
    Along,
    /// Along, and near its edges as its neighbours did.
    WithNeighbours,
    /// By a warp made of what its neighbours did.
    Warped(Samples),
}

/// Of the blocks above and before: from which frames they are; and whether there are such blocks.
#[derive(Clone, Copy)]
struct Around {
    above: Moves,
    before: Moves,
    up: bool,
    left: bool,
}

fn is_back(from: i8) -> bool {
    from >= BACK
}

impl Around {
    fn count(self, names: &[usize]) -> u32 {
        let is = |own: i8| usize::try_from(own).is_ok_and(|own| names.contains(&own));
        let one = |own: Moves| {
            own.from.into_iter().map(|own| u32::from(is(own))).fold(0, u32::wrapping_add)
        };
        // (Where there is no block it is from the frame itself, which is no name.)
        one(self.above).wrapping_add(one(self.before))
    }

    /// `ref_count_ctx`: which of two kinds there are more of.
    fn more(self, first: &[usize], second: &[usize]) -> usize {
        match self.count(first).cmp(&self.count(second)) {
            std::cmp::Ordering::Less => 0,
            std::cmp::Ordering::Equal => 1,
            std::cmp::Ordering::Greater => 2,
        }
    }

    /// Which code says whether a block is from other frames.
    fn inter(self) -> usize {
        let (above, before) = (self.above.from[0] <= 0, self.before.from[0] <= 0);
        match (self.up, self.left) {
            (true, true) if above && before => 3,
            (true, true) => usize::from(above || before),
            (true, false) => usize::from(above).wrapping_mul(2),
            (false, true) => usize::from(before).wrapping_mul(2),
            (false, false) => 0,
        }
    }

    /// Whether it is from two.
    fn two(self) -> usize {
        let single = |own: Moves| own.from[1] <= 0;
        let back = |own: Moves| is_back(own.from[0]);
        let odd = |own: Moves| usize::from(back(own) || own.from[0] <= 0).wrapping_add(2);
        let lone = |own: Moves| if single(own) { usize::from(back(own)) } else { 3 };
        match (self.up, self.left) {
            (true, true) => match (single(self.above), single(self.before)) {
                (true, true) => usize::from(back(self.above) != back(self.before)),
                (true, false) => odd(self.above),
                (false, true) => odd(self.before),
                (false, false) => 4,
            },
            (true, false) => lone(self.above),
            (false, true) => lone(self.before),
            (false, false) => 1,
        }
    }

    /// Whether those are of both sides in time.
    fn two_ways(self) -> usize {
        let is_two = |there: bool, own: Moves| there && own.from[0] > 0 && own.from[1] > 0;
        let same = |a: i8, b: i8| is_back(a) == is_back(b);
        let (above, before) = (self.above, self.before);
        let (two_above, two_before) = (is_two(self.up, above), is_two(self.left, before));
        let one_above = two_above && same(above.from[0], above.from[1]);
        let one_before = two_before && same(before.from[0], before.from[1]);
        let inter = self.up && self.left && above.from[0] > 0 && before.from[0] > 0;
        if inter {
            let alike = usize::from(same(above.from[0], before.from[0]));
            return match (two_above, two_before) {
                (false, false) => alike.wrapping_mul(2).wrapping_add(1),
                (false, true) if one_before => alike.wrapping_add(3),
                (true, false) if one_above => alike.wrapping_add(3),
                (true, true) => match (one_above, one_before) {
                    (false, false) => 0,
                    (true, true) => {
                        let first = |own: Moves| own.from[0] == BACK;
                        usize::from(first(above) == first(before)).wrapping_add(3)
                    }
                    _ => 2,
                },
                _ => 1,
            };
        }
        let one = match (two_above, two_before) {
            (true, _) => one_above,
            (_, true) => one_before,
            _ => return 2,
        };
        if self.up && self.left {
            usize::from(one).wrapping_mul(2).wrapping_add(1)
        } else {
            usize::from(one).wrapping_mul(4)
        }
    }
}

impl Tile<'_> {
    fn yes_of(
        &mut self,
        act: impl FnOnce(&mut crate::codes::Codes) -> Option<&mut [u16; 3]>,
    ) -> bool {
        act(&mut self.codes).is_some_and(|code| self.symbols.yes(code))
    }

    fn feature(&self, own: &Block, which: usize) -> Option<i32> {
        let all = self.frame.segments.as_ref()?;
        all.get(usize::from(own.segment))?.get(which).copied().flatten()
    }

    fn around(&self, own: &Block) -> Around {
        let moves = |there: bool, up: u32, left: u32| {
            if there {
                self.map.moves(own.row.wrapping_sub(up), own.col.wrapping_sub(left))
            } else {
                Moves::default()
            }
        };
        Around {
            above: moves(own.up, 1, 0),
            before: moves(own.left, 0, 1),
            up: own.up,
            left: own.left,
        }
    }

    /// `inter_segment_id` (§5.11.19). `first`: before it is known whether anything is left after prediction, which is only asked where
    /// `segment_first` is so.
    fn segment_between(&mut self, own: &mut Block, first: bool) {
        let frame = self.frame;
        if frame.segments.is_none() {
            return;
        }
        // (The least of those the block covers.)
        let mut old = 7;
        for row in own.row..own.row.wrapping_add(own.high).min(self.map.down) {
            for col in own.col..own.col.wrapping_add(own.wide).min(self.map.across) {
                let place = size(row.wrapping_mul(self.map.across).wrapping_add(col));
                old = old.min(at(self.past.segments, place));
            }
        }
        if !frame.segments_said {
            own.segment = old;
            return;
        }
        let mut kept = false;
        if !first && own.skip {
            self.segment(own);
        } else if frame.segments_as_before {
            let which = self.kept.near((own.row, own.col.wrapping_sub(self.cols.0)));
            kept = self.yes_of(|codes| codes.segment_kept.get_mut(which));
            if kept {
                own.segment = old;
            } else {
                self.segment(own);
            }
        } else {
            self.segment(own);
            return;
        }
        let place = (own.row, own.col.wrapping_sub(self.cols.0));
        self.kept.mark(place, (own.high, own.wide), kept);
    }

    /// `inter_frame_mode_info` (§5.11.18).
    pub(crate) fn modes_between(&mut self, own: &mut Block, near: (Option<Cell>, Option<Cell>)) {
        let around = self.around(own);
        if self.frame.segment_first {
            self.segment_between(own, true);
        }
        let skip = self.frame.uses.as_ref().and_then(|own| own.skip);
        let said = [5, 6, 7].into_iter().any(|which| self.feature(own, which).is_some());
        if skip.is_some() && !said && own.wide >= 2 && own.high >= 2 {
            let which = usize::from(own.up && around.above.simple)
                .wrapping_add((own.left && around.before.simple).into());
            own.simple = self.yes_of(|codes| codes.skip_mode.get_mut(which));
        }
        own.skip = own.simple || self.is_skipped(own, near);
        if !self.frame.segment_first {
            self.segment_between(own, false);
        }
        self.read_steps(own);
        own.copied = if own.simple {
            true
        } else if let Some(from) = self.feature(own, 5) {
            from != 0
        } else if self.feature(own, 7).is_some() {
            true
        } else {
            self.yes_of(|codes| codes.inter.get_mut(around.inter()))
        };
        if own.copied {
            self.inter_modes(own, around);
        } else {
            let which = usize::from(at::<u8>(&SIZE_GROUP, own.block));
            let code = self.codes.y_mode_between.get_mut(which);
            own.mode = code.map_or(0, |code| self.symbols.read(code));
            self.intra_modes(own, near);
        }
    }

    /// `read_ref_frames` (§5.11.25).
    fn frames_of(&mut self, own: &mut Block, around: Around) {
        let uses = self.frame.uses.as_ref();
        if let (true, Some((first, second))) = (own.simple, uses.and_then(|own| own.skip)) {
            own.from = [first.cast_signed(), second.cast_signed()];
            return;
        }
        if let Some(from) = self.feature(own, 5) {
            own.from[0] = i8::try_from(from).unwrap_or(0);
            return;
        }
        if self.feature(own, 6).is_some() || self.feature(own, 7).is_some() {
            own.from[0] = LAST;
            return;
        }
        let may_be_two = uses.is_some_and(|own| own.two) && own.wide.min(own.high) >= 2;
        // Which of two groups has more, as many questions ask.
        let sides = around.more(&[1, 2, 3, GOLDEN], &[BACKWARD, SECOND_OTHER, OTHER]);
        let halves = around.more(&[1, 2], &[3, GOLDEN]);
        let lasts = around.more(&[1], &[2]);
        let golds = around.more(&[3], &[GOLDEN]);
        let farthest = around.more(&[BACKWARD, SECOND_OTHER], &[OTHER]);
        let backs = around.more(&[BACKWARD], &[SECOND_OTHER]);
        if !(may_be_two && self.yes_of(|codes| codes.two.get_mut(around.two()))) {
            let mut ask = |context: usize, which: usize| {
                self.yes_of(|codes| codes.one.get_mut(context)?.get_mut(which))
            };
            own.from[0] = if ask(sides, 0) {
                if ask(farthest, 1) { LATEST } else { BACK.wrapping_add(ask(backs, 5).into()) }
            } else if ask(halves, 2) {
                3i8.wrapping_add(ask(golds, 4).into())
            } else {
                LAST.wrapping_add(ask(lasts, 3).into())
            };
            return;
        }
        if self.yes_of(|codes| codes.two_ways.get_mut(around.two_ways())) {
            let mut ask = |context: usize, which: usize| {
                self.yes_of(|codes| codes.first_of_two.get_mut(context)?.get_mut(which))
            };
            own.from[0] = if ask(halves, 0) {
                3i8.wrapping_add(ask(golds, 2).into())
            } else {
                LAST.wrapping_add(ask(lasts, 1).into())
            };
            let mut ask = |context: usize, which: usize| {
                self.yes_of(|codes| codes.second_of_two.get_mut(context)?.get_mut(which))
            };
            own.from[1] =
                if ask(farthest, 0) { LATEST } else { BACK.wrapping_add(ask(backs, 1).into()) };
        } else {
            let seconds = around.more(&[2], &[3, GOLDEN]);
            let mut ask = |context: usize, which: usize| {
                self.yes_of(|codes| codes.one_way.get_mut(context)?.get_mut(which))
            };
            own.from = match () {
                () if ask(sides, 0) => [BACK, LATEST],
                () if !ask(seconds, 1) => [LAST, 2],
                () if !ask(golds, 2) => [LAST, 3],
                () => [LAST, 4],
            };
        }
    }

    /// `inter_block_mode_info` (§5.11.23).
    fn inter_modes(&mut self, own: &mut Block, around: Around) {
        self.frames_of(own, around);
        let two = own.from[1] > 0;
        let likely = self.likely_vectors(own);
        own.mode = if own.simple {
            NEAREST_NEAREST
        } else if self.feature(own, 6).is_some() || self.feature(own, 7).is_some() {
            GLOBAL
        } else if two {
            let row = at_row(&COMPOUND_MODE_CTX_MAP, likely.ref_code / 2);
            let which: u8 = at(&row, likely.new_code.min(4));
            let code = self.codes.two_mode.get_mut(usize::from(which));
            NEAREST_NEAREST.wrapping_add(code.map_or(0, |code| self.symbols.read(code)))
        } else if !self.yes_of(|codes| codes.new_mv.get_mut(likely.new_code)) {
            NEW
        } else if !self.yes_of(|codes| codes.zero_mv.get_mut(likely.zero_code)) {
            GLOBAL
        } else if !self.yes_of(|codes| codes.ref_mv.get_mut(likely.ref_code)) {
            NEAREST
        } else {
            NEAR
        };
        // Which of the list it is, where that is not told by the mode.
        let near = matches!(own.mode, NEAR | NEAR_NEAR | NEAR_NEW | NEW_NEAR);
        let first = usize::from(near);
        let mut which = first;
        if near || matches!(own.mode, NEW | NEW_NEW) {
            for next in first..first.wrapping_add(2) {
                if likely.count <= next.wrapping_add(1) {
                    continue;
                }
                let context = likely.further_code(next);
                if !self.yes_of(|codes| codes.further.get_mut(context)) {
                    which = next;
                    break;
                }
                which = next.wrapping_add(1);
            }
        }
        self.vectors(own, &likely, which);
        if !own.simple {
            self.with_intra(own);
            self.way(own);
            self.mix(own, around);
        }
        self.filters(own, around);
    }

    /// `assign_mv` (§5.11.26).
    fn vectors(&mut self, own: &mut Block, likely: &Likely, which: usize) {
        // How each of the two is said (§5.11.30).
        let modes = match own.mode {
            NEAREST_NEAREST => [NEAREST, NEAREST],
            NEAR_NEAR => [NEAR, NEAR],
            NEAREST_NEW => [NEAREST, NEW],
            NEW_NEAREST => [NEW, NEAREST],
            NEAR_NEW => [NEAR, NEW],
            NEW_NEAR => [NEW, NEAR],
            GLOBAL_GLOBAL => [GLOBAL, GLOBAL],
            NEW_NEW => [NEW, NEW],
            mode => [mode, mode],
        };
        for i in 0..if own.from[1] > 0 { 2usize } else { 1 } {
            let mode = at(&modes, i);
            // (Of the nearest `which` is 0, and so it is of a new one if there are no two to choose from.)
            let from = if mode == GLOBAL { likely.global } else { likely.get(which) };
            let (mut down, mut over) = at(&from, i);
            if mode == NEW {
                let moved = self.new_vector();
                (down, over) = (down.wrapping_add(moved.0), over.wrapping_add(moved.1));
            }
            if down.wrapping_abs().max(over.wrapping_abs()) >= FURTHEST {
                self.broken = true;
            }
            if let Some(slot) = own.vectors.get_mut(i) {
                *slot = (down, over);
            }
        }
    }

    /// `read_mv` (§5.11.31).
    fn new_vector(&mut self) -> Vector {
        let joint = self.symbols.read(&mut self.codes.vectors.joint);
        // Down is in the second and the third, across in the first and the third.
        let down = if joint >= 2 { self.part_of_vector(0) } else { 0 };
        let over = if joint & 1 == 1 { self.part_of_vector(1) } else { 0 };
        (down, over)
    }

    /// `read_mv_component` (§5.11.32).
    fn part_of_vector(&mut self, which: usize) -> i32 {
        let (whole, fine) =
            self.frame.uses.as_ref().map_or((false, false), |own| (own.whole, own.fine));
        let less = self.yes_of(|codes| codes.vectors.sign.get_mut(which));
        let class =
            self.codes.vectors.class.get_mut(which).map_or(0, |code| self.symbols.read(code));
        let short = class == 0;
        let (first, much) = if short {
            (0, i32::from(self.yes_of(|codes| codes.vectors.class0.get_mut(which))))
        } else {
            let mut much = 0i32;
            for i in 0..class {
                let bit =
                    self.yes_of(|codes| codes.vectors.bits.get_mut(which)?.get_mut(usize::from(i)));
                much |= i32::from(bit).wrapping_shl(i.into());
            }
            (2i32.wrapping_shl(u32::from(class).wrapping_add(2)), much)
        };
        let codes = &mut self.codes;
        let quarters = if whole {
            3
        } else {
            let code = if short {
                let near = usize::from(much == 1);
                codes.vectors.class0_part.get_mut(which).and_then(|own| own.get_mut(near))
            } else {
                codes.vectors.part.get_mut(which)
            };
            code.map_or(0, |code| self.symbols.read(code))
        };
        let eighth = !fine
            || self.yes_of(|codes| {
                if short {
                    codes.vectors.class0_fine.get_mut(which)
                } else {
                    codes.vectors.fine.get_mut(which)
                }
            });
        let v = much.wrapping_shl(3) | i32::from(quarters).wrapping_shl(1) | i32::from(eighth);
        let v = first.wrapping_add(v).wrapping_add(1);
        if less { v.wrapping_neg() } else { v }
    }

    /// `read_interintra_mode` (§5.11.28).
    fn with_intra(&mut self, own: &mut Block) {
        if !self.sequence.tools.with_intra
            || own.from[1] > 0
            || !(BLOCK_8X8..=BLOCK_32X32).contains(&own.block)
        {
            return;
        }
        let which = usize::from(at::<u8>(&SIZE_GROUP, own.block)).wrapping_sub(1);
        if !self.yes_of(|codes| codes.with_intra.get_mut(which)) {
            return;
        }
        let code = self.codes.with_intra_mode.get_mut(which);
        own.with_intra = Some(code.map_or(0, |code| self.symbols.read(code)));
        own.from[1] = 0;
        let block = usize::from(own.block);
        if self.yes_of(|codes| codes.with_intra_wedge.get_mut(block)) {
            let code = self.codes.wedge.get_mut(block);
            own.mix = Mix::Wedge(code.map_or(0, |code| self.symbols.read(code)), false);
        }
    }

    /// `read_motion_mode` (§5.11.27).
    fn way(&mut self, own: &mut Block) {
        let Some(uses) = self.frame.uses.as_ref() else { return };
        if !uses.ways || own.wide.min(own.high) < 2 || own.from[1] >= 0 {
            return;
        }
        let from = usize::try_from(own.from[0]).unwrap_or(0);
        let moved = at(&self.frame.motions, from).kind > Moved::Along;
        if !uses.whole && own.mode == GLOBAL && moved || !self.has_moving_neighbours(own) {
            return;
        }
        let samples = self.warp_samples(own);
        let block = usize::from(own.block);
        let way = if uses.whole || samples.count == 0 || !uses.warps || at(&self.past.scaled, from)
        {
            self.yes_of(|codes| codes.obmc.get_mut(block)).into()
        } else {
            self.codes.motion_mode.get_mut(block).map_or(0, |code| self.symbols.read(code))
        };
        own.way = match way {
            0 => Way::Along,
            1 => Way::WithNeighbours,
            _ => Way::Warped(samples),
        };
    }

    /// `read_compound_type` (§5.11.29).
    fn mix(&mut self, own: &mut Block, around: Around) {
        if own.from[1] <= 0 {
            return;
        }
        let context = |two: fn(Moves) -> bool, other: usize| {
            // (Where there is no block it is from the frame itself.)
            let one = |near: Moves| match () {
                () if near.from[1] > 0 => usize::from(two(near)),
                () if near.from[0] == LATEST => other,
                () => 0,
            };
            one(around.above).wrapping_add(one(around.before))
        };
        let tools = &self.sequence.tools;
        if tools.masks {
            let which = context(|own| own.masked, 3).min(5);
            own.masked = self.yes_of(|codes| codes.masked.get_mut(which));
        }
        if own.masked {
            let block = usize::from(own.block);
            let wedges = at::<u8>(&WEDGE_BITS, own.block) > 0;
            if wedges && !self.yes_of(|codes| codes.mask.get_mut(block)) {
                let code = self.codes.wedge.get_mut(block);
                let which = code.map_or(0, |code| self.symbols.read(code));
                own.mix = Mix::Wedge(which, self.symbols.bits(1) == 1);
            } else {
                own.mix = Mix::ByDifference(self.symbols.bits(1) == 1);
            }
        } else if tools.by_time {
            let far = |which: usize| {
                let from = usize::try_from(at(&own.from, which)).unwrap_or(0);
                at(&self.past.frames, from).wrapping_abs()
            };
            let even = if far(0) == far(1) { 3usize } else { 0 };
            let which = context(|own| own.plain, 1).wrapping_add(even);
            own.plain = self.yes_of(|codes| codes.plain_mean.get_mut(which));
            if !own.plain {
                own.mix = Mix::ByTime;
            }
        }
    }

    /// Which filters make samples between samples (the end of §5.11.23): down, and across.
    fn filters(&mut self, own: &mut Block, around: Around) {
        let Some(uses) = self.frame.uses.as_ref() else { return };
        if let Between::Always(which) = uses.between {
            own.filters = [which; 2];
            return;
        }
        let along = |from: i8| {
            at(&self.frame.motions, usize::try_from(from).unwrap_or(0)).kind == Moved::Along
        };
        let large = own.wide.min(own.high) >= 2;
        let needed = match own.mode {
            _ if own.simple || matches!(own.way, Way::Warped(_)) => false,
            GLOBAL if large => along(own.from[0]),
            GLOBAL_GLOBAL if large => along(own.from[0]) || along(own.from[1]),
            _ => true,
        };
        if !needed {
            return;
        }
        let both = self.sequence.tools.two_filters;
        for i in 0..if both { 2usize } else { 1 } {
            let one = |there: bool, near: Moves| {
                if there && near.from.contains(&own.from[0]) { at(&near.filters, i) } else { 3 }
            };
            let (above, before) = (one(around.up, around.above), one(around.left, around.before));
            let own_kind = match (before, above) {
                (a, b) if a == b => a,
                (3, v) | (v, 3) => v,
                _ => 3,
            };
            let which = i
                .wrapping_mul(2)
                .wrapping_add((own.from[1] > 0).into())
                .wrapping_mul(4)
                .wrapping_add(own_kind.into());
            let v = self.codes.interp.get_mut(which).map_or(0, |code| self.symbols.read(code));
            if let Some(slot) = own.filters.get_mut(i) {
                *slot = v;
            }
        }
        if !both {
            own.filters[1] = own.filters[0];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Around;
    use crate::vectors::Moves;

    #[test]
    fn what_two_frames_neighbours_are_from_says_which_code_is_used() {
        // As §8.3.2 has it for `comp_ref_type`; 1 to 4 are of the past, 5 to 7 of the future. One of `[3, 0]` is mixed with what
        // is of this frame, and is not of two others.
        let none = None;
        for (above, before, wanted) in [
            (none, none, 2),
            (Some([1, 5]), none, 0),
            (Some([1, 2]), none, 4),
            (Some([1, -1]), none, 2),
            (Some([3, 0]), none, 2),
            (none, Some([5, 7]), 4),
            (none, Some([4, 7]), 0),
            // One of them is of this frame.
            (Some([0, -1]), Some([0, -1]), 2),
            (Some([0, -1]), Some([1, 5]), 1),
            (Some([1, 2]), Some([0, -1]), 3),
            // Each of one other, on the same side or not.
            (Some([1, -1]), Some([4, -1]), 3),
            (Some([3, 0]), Some([4, 0]), 3),
            (Some([1, -1]), Some([5, -1]), 1),
            // One of one, and one of two.
            (Some([1, -1]), Some([1, 5]), 1),
            (Some([1, -1]), Some([2, 3]), 4),
            (Some([7, 0]), Some([2, 3]), 3),
            (Some([5, 7]), Some([6, -1]), 4),
            (Some([5, 7]), Some([1, -1]), 3),
            // Both of two.
            (Some([1, 5]), Some([1, 5]), 0),
            (Some([1, 5]), Some([1, 2]), 2),
            (Some([5, 7]), Some([1, 7]), 2),
            (Some([1, 2]), Some([1, 4]), 4),
            (Some([5, 7]), Some([1, 4]), 3),
        ] {
            let own = |from: Option<[i8; 2]>| {
                from.map_or_else(Moves::default, |from| Moves { from, ..Moves::default() })
            };
            let around = Around {
                above: own(above),
                before: own(before),
                up: above.is_some(),
                left: before.is_some(),
            };
            assert_eq!(around.two_ways(), wanted, "{above:?} {before:?}");
        }
    }
}
