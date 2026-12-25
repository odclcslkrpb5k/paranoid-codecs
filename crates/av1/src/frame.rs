//! What is said before a frame's tiles (§5.9), and what of those before it that needs.

use crate::bits::Bits;
use crate::refs::{self, Deltas, KEPT, Kind, Known, Known8, Motions, USED};
use crate::sequence::{Choice, Sequence};
use crate::{Error, Limits};

/// The most tiles across and down, and how large one may be, in samples.
const MAX_TILES: usize = 64;
const MAX_TILE_WIDTH: u32 = 4096;
const MAX_TILE_AREA: u32 = 4096 * 2304;
/// How many parts of a frame may have ways of their own, and in how many things.
pub(crate) const SEGMENTS: usize = 8;
const FEATURES: usize = 8;
/// For each part what is different in it.
pub(crate) type Segments = [[Option<i32>; FEATURES]; SEGMENTS];

/// How a plane is mended after all else (§5.9.20).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Mending {
    #[default]
    None,
    /// Each square says which.
    Switched,
    Wiener,
    Guided,
}

/// How far the steps of a plane's coarsest number and of its others are from those of the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Steps {
    pub(crate) first: i32,
    pub(crate) others: i32,
}

/// The filter along the edges of squares (§5.9.11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Edges {
    /// Of how light it is, up and down and from side to side, and of the two colours.
    pub(crate) levels: [u8; 4],
    pub(crate) sharpness: u8,
    /// How much more where nothing of another frame is used: 0 if that is not looked at.
    pub(crate) more: i32,
    /// Levels are changed by where a block is from.
    pub(crate) by_use: bool,
}

/// The filter that goes along lines there are (§5.9.19). Of each pair the first strength is along the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Lines {
    pub(crate) damping: u8,
    pub(crate) bits: u8,
    pub(crate) light: [(u8, u8); 8],
    pub(crate) colour: [(u8, u8); 8],
}

/// As many of a thing as there are, up to `N`: they need no memory of their own, which might not be had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Few<T, const N: usize> {
    all: [T; N],
    count: usize,
}

impl<T: Copy + Default, const N: usize> Default for Few<T, N> {
    fn default() -> Self {
        Self { all: [T::default(); N], count: 0 }
    }
}

impl<T, const N: usize> Few<T, N> {
    /// One more; there is never one after `N`.
    fn push(&mut self, one: T) {
        if let Some(slot) = self.all.get_mut(self.count) {
            *slot = one;
            self.count = self.count.wrapping_add(1);
        }
    }
}

impl<T, const N: usize> std::ops::Deref for Few<T, N> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        self.all.get(..self.count).unwrap_or_default()
    }
}

/// Film grain (§5.9.30), which is put on what is shown.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Grain {
    pub(crate) seed: u16,
    /// How much of it there is at some levels: of light, and of the two colours.
    pub(crate) points: [Few<(u8, u8), 14>; 3],
    pub(crate) as_light: bool,
    pub(crate) scale: u8,
    pub(crate) lag: u8,
    /// What each number of it has of those before it.
    pub(crate) from: [Few<i8, 25>; 3],
    pub(crate) from_shift: u8,
    pub(crate) shift: u8,
    /// By how much the colours, light and one are multiplied, for how much there is of it in the two colours.
    pub(crate) mix: [(u8, u8, u16); 2],
    pub(crate) overlap: bool,
    pub(crate) within: bool,
}

/// Which filter is used between samples: one for all, or each block says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Between {
    Always(u8),
    Each,
}

/// How a frame uses others.
#[derive(Debug, Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "tools that are used or not, as the header has them"
)]
pub(crate) struct Uses {
    /// For each it uses, which it is of those kept; and when each is shown (of the first, itself, there is nothing).
    pub(crate) which: [usize; USED],
    pub(crate) orders: [u32; KEPT],
    /// Vectors are of whole samples; or have eighths, and not only quarters.
    pub(crate) whole: bool,
    pub(crate) fine: bool,
    pub(crate) between: Between,
    /// Blocks may be moved in other ways than along.
    pub(crate) ways: bool,
    pub(crate) old_vectors: bool,
    /// Blocks may be of two frames.
    pub(crate) two: bool,
    /// Two that need not be said.
    pub(crate) skip: Option<(u8, u8)>,
    pub(crate) warps: bool,
}

/// What a header says.
#[derive(Debug)]
#[expect(clippy::large_enum_variant, reason = "a `Box` ends the program where there is no memory")]
pub(crate) enum Header {
    /// One that was kept is shown.
    Again(usize),
    Frame(Frame),
}

#[derive(Debug, Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "tools that are used or not, as the header has them"
)]
pub(crate) struct Frame {
    /// As it is stored, and as wide as it is to be in the end.
    pub(crate) size: (u32, u32),
    pub(crate) full_width: u32,
    /// So many eighths of what is stored it is to be wide.
    pub(crate) stretch: u32,
    pub(crate) kind: Kind,
    pub(crate) shown: bool,
    /// It may be shown later.
    pub(crate) showable: bool,
    pub(crate) id: u32,
    pub(crate) order: u32,
    /// Which of those kept it takes the place of, a bit for each.
    pub(crate) takes: u8,
    /// What it has of others, if it uses any.
    pub(crate) uses: Option<Uses>,
    /// Which of those used had the codes it begins with.
    pub(crate) codes_of: Option<usize>,
    pub(crate) still_codes: bool,
    /// The codes at the end of a tile are kept for other frames: of that one.
    pub(crate) codes_last: Option<u32>,
    pub(crate) deltas: Deltas,
    pub(crate) motions: Motions,
    pub(crate) screen: bool,
    /// Squares may be copied from what there is of the frame already.
    pub(crate) copies: bool,
    /// Where tiles begin, in fours of samples, and at last where the frame ends.
    pub(crate) columns: Vec<u32>,
    pub(crate) rows: Vec<u32>,
    /// How many bytes say how long a tile is.
    pub(crate) length_bytes: u8,
    pub(crate) tile_bits: u32,
    pub(crate) step: u8,
    pub(crate) steps: [Steps; 3],
    /// Tables of how fine each step is, one for each plane, if they are used.
    pub(crate) matrices: Option<[u8; 3]>,
    /// For each part of the frame what is different in it, if it has parts.
    pub(crate) segments: Option<Segments>,
    /// Whether parts are said for blocks, and whether by what they were in another frame.
    pub(crate) segments_said: bool,
    pub(crate) segments_as_before: bool,
    pub(crate) last_segment: u8,
    pub(crate) segment_first: bool,
    /// How much a change of steps on the way counts, in bits, if there are any; and of the filter's levels, and
    /// whether each of the four has its own.
    pub(crate) step_changes: Option<u8>,
    pub(crate) level_changes: Option<(u8, bool)>,
    /// Which parts are stored without loss, and whether all are.
    pub(crate) exact: [bool; SEGMENTS],
    pub(crate) all_exact: bool,
    pub(crate) edges: Edges,
    pub(crate) lines: Lines,
    pub(crate) mending: [Mending; 3],
    /// How large the squares are that have a mending of their own, for each plane, as a power of two.
    pub(crate) mending_size: [u32; 3],
    /// Squares say themselves how their transforms are split.
    pub(crate) transforms_said: bool,
    pub(crate) fewer_transforms: bool,
    pub(crate) grain: Option<Grain>,
}

/// §5.9.16.
fn log2(from: u32, to: u32) -> u32 {
    (0..32).find(|&k| u64::from(from).wrapping_shl(k) >= u64::from(to)).unwrap_or(32)
}

impl Frame {
    /// The header, and how it ended. `known` are the frames kept, of which some may be found to be of no use.
    #[expect(clippy::too_many_lines, reason = "a header, one thing after the other")]
    pub(crate) fn read(
        bits: &mut Bits<'_>,
        sequence: &Sequence,
        (temporal, spatial): (u32, u32),
        known: &mut Known8,
        limits: Limits,
    ) -> Result<Header, Error> {
        let id_bits = sequence.ids.unwrap_or(0);
        let (mut shown, mut showable, mut kind, mut sound) = (true, false, Kind::Key, true);
        if !sequence.reduced {
            let time = |bits: &mut Bits<'_>| {
                if let (false, Some((time, _))) = (sequence.even, sequence.times) {
                    bits.number(time)?;
                }
                Ok::<_, Error>(())
            };
            if bits.flag()? {
                let which = usize::from(bits.small(3)?);
                time(bits)?;
                let id = bits.number(id_bits)?;
                let own = known.get(which)?;
                if own.id != id || !own.showable {
                    return Err(Error::Corrupt("a frame to be shown that is not to be"));
                }
                return Ok(Header::Again(which));
            }
            kind = match bits.number(2)? {
                0 => Kind::Key,
                1 => Kind::Inter,
                2 => Kind::Alone,
                _ => Kind::Switch,
            };
            shown = bits.flag()?;
            if shown {
                time(bits)?;
            }
            showable = if shown { kind != Kind::Key } else { bits.flag()? };
            sound = kind == Kind::Switch || (kind == Kind::Key && shown) || bits.flag()?;
        }
        let first = kind == Kind::Key && shown;
        if first {
            known.clear();
        }
        let still_codes = bits.flag()?;
        let each = |choice: Choice, bits: &mut Bits<'_>| match choice {
            Choice::Always(v) => Ok(v),
            Choice::Each => bits.flag(),
        };
        let screen = each(sequence.screen, bits)?;
        let whole = screen && each(sequence.whole_vectors, bits)?;
        let id = bits.number(id_bits)?;
        if sequence.ids.is_some() {
            known.mark(id, id_bits, sequence.far_bits);
        }
        let own_size = kind == Kind::Switch || !sequence.reduced && bits.flag()?;
        let order = bits.number(sequence.order_bits)?;
        let codes_of = if kind.is_intra() || sound { 7 } else { usize::from(bits.small(3)?) };
        if let Some((_, done)) = sequence.times
            && bits.flag()?
        {
            for &(layers, own) in sequence.points.iter().flatten() {
                let within = layers.wrapping_shr(temporal)
                    & layers.wrapping_shr(spatial.wrapping_add(8))
                    & 1;
                if own && (layers == 0 || within == 1) {
                    bits.number(done)?;
                }
            }
        }
        let takes = if first || kind == Kind::Switch { 0xFF } else { bits.small(8)? };
        if kind == Kind::Alone && takes == 0xFF {
            return Err(Error::Corrupt("a frame that may not take the place of all"));
        }
        if (!kind.is_intra() || takes != 0xFF) && sound && sequence.order_bits > 0 {
            known.check_orders(bits, sequence.order_bits)?;
        }
        let mut which = [0usize; USED];
        if !kind.is_intra() {
            let short = sequence.order_bits > 0 && bits.flag()?;
            if short {
                let both = (usize::from(bits.small(3)?), usize::from(bits.small(3)?));
                which = refs::chosen(sequence, known, order, both)?;
            }
            for slot in &mut which {
                if !short {
                    *slot = usize::from(bits.small(3)?);
                }
                if sequence.ids.is_some() {
                    let far = bits.number(sequence.far_bits)?.wrapping_add(1);
                    let own = id.wrapping_sub(far) & 1u32.wrapping_shl(id_bits).wrapping_sub(1);
                    if known.get(*slot)?.id != own {
                        return Err(Error::Corrupt("a frame that needs another than there is"));
                    }
                }
            }
        }
        let mut found = None;
        if !kind.is_intra() && own_size && !sound {
            for &slot in &which {
                if bits.flag()? {
                    let own = known.get(slot)?;
                    found = Some((own.full_width, own.size.1));
                    break;
                }
            }
        }
        let (mut width, mut height) = found.unwrap_or(sequence.most);
        if own_size && found.is_none() {
            width = bits.number(sequence.bits.0)?.wrapping_add(1);
            height = bits.number(sequence.bits.1)?.wrapping_add(1);
        }
        let stretch =
            if sequence.superres && bits.flag()? { bits.number(3)?.wrapping_add(9) } else { 8 };
        if width.max(height) > limits.max_side
            || u64::from(width).saturating_mul(height.into()) > limits.max_pixels
        {
            return Err(Error::TooLarge { width, height });
        }
        let full_width = width;
        let width =
            width.wrapping_mul(8).wrapping_add(stretch / 2).checked_div(stretch).unwrap_or(1);
        if width == 0 {
            return Err(Error::Corrupt("a picture of no pixels"));
        }
        if found.is_none() && bits.flag()? {
            // How large it is to be shown, which a file around it says better.
            bits.number(16)?;
            bits.number(16)?;
        }
        let copies = kind.is_intra() && screen && full_width == width && bits.flag()?;
        let mut uses = None;
        if !kind.is_intra() {
            let mut orders = [0; KEPT];
            for (slot, &which) in orders.iter_mut().skip(1).zip(&which) {
                let own = known.get(which)?;
                *slot = own.order;
                // (§6.8.6: no more than twice as large, or 16 times smaller.)
                let far = |own: u32, their: u32| {
                    own.wrapping_mul(2) < their || own > their.wrapping_mul(16)
                };
                if far(width, own.full_width) || far(height, own.size.1) {
                    return Err(Error::Corrupt("a frame that needs one of a size too far off"));
                }
                if (own.format.depth, own.format.grey, own.format.halved)
                    != (sequence.format.depth, sequence.format.grey, sequence.format.halved)
                {
                    return Err(Error::Corrupt("a frame that needs one of other colours"));
                }
            }
            let fine = !whole && bits.flag()?;
            let between =
                if bits.flag()? { Between::Each } else { Between::Always(bits.small(2)?) };
            let ways = bits.flag()?;
            let old_vectors = !sound && sequence.tools.old_vectors && bits.flag()?;
            uses = Some(Uses {
                which,
                orders,
                whole,
                fine,
                between,
                ways,
                old_vectors,
                two: false,
                skip: None,
                warps: false,
            });
        }
        let codes_kept = !(sequence.reduced || still_codes || bits.flag()?);
        // What the frame whose codes it begins with leaves.
        let codes_of = which.get(codes_of).copied().filter(|_| !kind.is_intra());
        let before: Option<Known> = codes_of.map(|which| known.get(which).cloned()).transpose()?;
        let mut frame = Self {
            size: (width, height),
            full_width,
            stretch,
            kind,
            shown,
            showable,
            id,
            order,
            takes,
            uses,
            codes_of,
            still_codes,
            codes_last: None,
            deltas: before.as_ref().map(|own| own.deltas).unwrap_or_default(),
            motions: Motions::default(),
            screen,
            copies,
            columns: Vec::new(),
            rows: Vec::new(),
            length_bytes: 0,
            tile_bits: 0,
            step: 0,
            steps: [Steps::default(); 3],
            matrices: None,
            segments: None,
            segments_said: false,
            segments_as_before: false,
            last_segment: 0,
            segment_first: false,
            step_changes: None,
            level_changes: None,
            exact: [false; SEGMENTS],
            all_exact: false,
            edges: Edges::default(),
            lines: Lines::default(),
            mending: [Mending::None; 3],
            mending_size: [8; 3],
            transforms_said: false,
            fewer_transforms: false,
            grain: None,
        };
        let last = frame.tiles(bits, sequence.large)?;
        frame.codes_last = codes_kept.then_some(last);
        frame.quantizers(bits, sequence)?;
        frame.parts(bits, before.as_ref())?;
        if frame.step > 0 && bits.flag()? {
            frame.step_changes = Some(bits.small(2)?);
            if !copies && bits.flag()? {
                frame.level_changes = Some((bits.small(2)?, bits.flag()?));
            }
        }
        for (which, exact) in frame.exact.iter_mut().enumerate() {
            let own = frame.segments.as_ref().and_then(|all| all.get(which)).and_then(|own| own[0]);
            let step = i32::from(frame.step).saturating_add(own.unwrap_or(0)).clamp(0, 255);
            *exact = step == 0 && frame.steps == [Steps::default(); 3];
        }
        frame.all_exact = frame.exact == [true; SEGMENTS];
        let grey = sequence.format.grey;
        frame.filters(bits, sequence, grey)?;
        frame.transforms_said = !frame.all_exact && bits.flag()?;
        if let Some(uses) = &mut frame.uses {
            uses.two = bits.flag()?;
            if uses.two && sequence.order_bits > 0 {
                let both = refs::nearest(sequence, uses.orders, order);
                uses.skip = if both.is_some() && bits.flag()? { both } else { None };
            }
            uses.warps = !sound && sequence.tools.warps && bits.flag()?;
        }
        frame.fewer_transforms = bits.flag()?;
        if let Some(uses) = &frame.uses {
            let old = before.as_ref().map(|own| own.motions).unwrap_or_default();
            frame.motions = refs::motions(bits, &old, uses.fine)?;
        }
        if sequence.grain && (shown || showable) && bits.flag()? {
            let seed = u16::try_from(bits.number(16)?).unwrap_or(0);
            let mut own = if kind == Kind::Inter && !bits.flag()? {
                // As another's.
                let which = usize::from(bits.small(3)?);
                if !frame.uses.is_some_and(|uses| uses.which.contains(&which)) {
                    return Err(Error::Corrupt("grain of a frame that is not used"));
                }
                known.get(which)?.grain.clone().unwrap_or_default()
            } else {
                Grain::read(bits, grey, sequence.format.halved)?
            };
            own.seed = seed;
            frame.grain = Some(own);
        }
        Ok(Header::Frame(frame))
    }

    /// What is kept of it for others (§7.20).
    pub(crate) fn known(&self, sequence: &Sequence) -> Known {
        Known {
            kind: self.kind,
            showable: self.showable,
            id: self.id,
            order: self.order,
            orders: self.uses.map(|own| own.orders).unwrap_or_default(),
            size: self.size,
            full_width: self.full_width,
            format: sequence.format,
            motions: self.motions,
            deltas: self.deltas,
            segments: self.segments,
            grain: self.grain.clone(),
        }
    }

    /// `tile_info` (§5.9.15); and the tile whose codes are kept for others.
    fn tiles(&mut self, bits: &mut Bits<'_>, large: bool) -> Result<u32, Error> {
        let shift = if large { 5u32 } else { 4 };
        let fours = |v: u32| v.wrapping_add(7).wrapping_shr(3).wrapping_mul(2);
        let all = (fours(self.size.0), fours(self.size.1));
        let squares = |v: u32| v.div_ceil(1u32.wrapping_shl(shift));
        let (across, down) = (squares(all.0), squares(all.1));
        let side = shift.wrapping_add(2);
        let widest = MAX_TILE_WIDTH.wrapping_shr(side);
        let area = MAX_TILE_AREA.wrapping_shr(side.wrapping_mul(2));
        let least_across = log2(widest, across);
        let count = across.saturating_mul(down);
        let least = least_across.max(log2(area, count));
        let (most_across, most_down) = (log2(1, across.min(64)), log2(1, down.min(64)));
        let grown = |bits: &mut Bits<'_>, from: u32, most: u32| {
            let mut v = from;
            while v < most && bits.flag()? {
                v = v.wrapping_add(1);
            }
            Ok::<u32, Error>(v)
        };
        let (cols, rows);
        if bits.flag()? {
            // All as large as each other.
            cols = grown(bits, least_across, most_across)?;
            let wide = |squares: u32, bits: u32| {
                squares
                    .wrapping_add(1u32.wrapping_shl(bits))
                    .wrapping_sub(1)
                    .wrapping_shr(bits)
                    .max(1)
            };
            starts(&mut self.columns, (across, shift, all.0), |_| Ok(wide(across, cols)))?;
            rows = grown(bits, least.saturating_sub(cols), most_down)?;
            starts(&mut self.rows, (down, shift, all.1), |_| Ok(wide(down, rows)))?;
            // (As they come out, there may be fewer than were asked for.)
        } else {
            let mut own_widest = 1;
            starts(&mut self.columns, (across, shift, all.0), |left| {
                let wide = bits.below(left.min(widest))?.wrapping_add(1);
                own_widest = wide.max(own_widest);
                Ok(wide)
            })?;
            cols = log2(1, u32::try_from(self.columns.len()).unwrap_or(0).wrapping_sub(1));
            let area = if least > 0 { count.wrapping_shr(least.wrapping_add(1)) } else { count };
            let highest = area.checked_div(own_widest).unwrap_or(1).max(1);
            starts(&mut self.rows, (down, shift, all.1), |left| {
                Ok(bits.below(left.min(highest))?.wrapping_add(1))
            })?;
            rows = log2(1, u32::try_from(self.rows.len()).unwrap_or(0).wrapping_sub(1));
        }
        self.tile_bits = cols.wrapping_add(rows);
        let mut kept = 0;
        if self.tile_bits > 0 {
            kept = bits.number(self.tile_bits)?;
            self.length_bytes = bits.small(2)?.wrapping_add(1);
        }
        Ok(kept)
    }

    /// `quantization_params` (§5.9.12).
    fn quantizers(&mut self, bits: &mut Bits<'_>, sequence: &Sequence) -> Result<(), Error> {
        let far = |bits: &mut Bits<'_>| if bits.flag()? { bits.signed(7) } else { Ok(0) };
        self.step = bits.small(8)?;
        self.steps[0].first = far(bits)?;
        if !sequence.format.grey {
            let apart = sequence.apart && bits.flag()?;
            let first = Steps { first: far(bits)?, others: far(bits)? };
            let second =
                if apart { Steps { first: far(bits)?, others: far(bits)? } } else { first };
            [self.steps[1], self.steps[2]] = [first, second];
        }
        if bits.flag()? {
            let (light, first) = (bits.small(4)?, bits.small(4)?);
            let second = if sequence.apart { bits.small(4)? } else { first };
            self.matrices = Some([light, first, second]);
        }
        Ok(())
    }

    /// `segmentation_params` (§5.9.14). `before`: the parts of the frame whose codes it begins with, if there is one.
    fn parts(&mut self, bits: &mut Bits<'_>, before: Option<&Known>) -> Result<(), Error> {
        /// For each thing that may be different how many bits it has, the most it may be, and whether it may be
        /// less than nothing: steps, four levels of the filter, and three that are of other frames.
        const KINDS: [(u32, i32, bool); FEATURES] = [
            (8, 255, true),
            (6, 63, true),
            (6, 63, true),
            (6, 63, true),
            (6, 63, true),
            (3, 7, false),
            (0, 0, false),
            (0, 0, false),
        ];
        if !bits.flag()? {
            return Ok(());
        }
        self.segments_said = before.is_none() || bits.flag()?;
        self.segments_as_before = before.is_some() && self.segments_said && bits.flag()?;
        let mut all = [[None; FEATURES]; SEGMENTS];
        if let Some(before) = before
            && !bits.flag()?
        {
            let all = before.segments.unwrap_or(all);
            self.segments = Some(all);
            for (own, which) in all.iter().zip(0..u8::MAX) {
                if own.iter().any(Option::is_some) {
                    self.last_segment = which;
                }
                self.segment_first |= own.iter().skip(5).any(Option::is_some);
            }
            return Ok(());
        }
        for (own, which) in all.iter_mut().zip(0..u8::MAX) {
            for ((slot, (count, most, sign)), kind) in own.iter_mut().zip(KINDS).zip(0..u8::MAX) {
                if bits.flag()? {
                    *slot = Some(if sign {
                        bits.signed(count.wrapping_add(1))?.max(most.wrapping_neg()).min(most)
                    } else {
                        bits.number(count)?.cast_signed().max(0).min(most)
                    });
                    self.last_segment = which;
                    self.segment_first |= kind >= 5;
                }
            }
        }
        self.segments = Some(all);
        Ok(())
    }

    /// The three filters (§5.9.11, §5.9.19, §5.9.20).
    fn filters(
        &mut self,
        bits: &mut Bits<'_>,
        sequence: &Sequence,
        grey: bool,
    ) -> Result<(), Error> {
        self.lines.damping = 3;
        self.edges.more = 1;
        if self.all_exact || self.copies {
            self.deltas = Deltas::default();
        } else {
            let edges = &mut self.edges;
            [edges.levels[0], edges.levels[1]] = [bits.small(6)?, bits.small(6)?];
            if !grey && (edges.levels[0] > 0 || edges.levels[1] > 0) {
                [edges.levels[2], edges.levels[3]] = [bits.small(6)?, bits.small(6)?];
            }
            edges.sharpness = bits.small(3)?;
            let used = bits.flag()?;
            if used && bits.flag()? {
                let all = self.deltas.refs.iter_mut().chain(&mut self.deltas.modes);
                for slot in all {
                    if bits.flag()? {
                        *slot = i8::try_from(bits.signed(7)?).unwrap_or(0);
                    }
                }
            }
            edges.more = i32::from(self.deltas.refs[0]);
            edges.by_use = true;
            if !used {
                edges.more = 0;
                edges.by_use = false;
            }
            if sequence.cdef {
                let strength = |bits: &mut Bits<'_>| {
                    let (along, across) = (bits.small(4)?, bits.small(2)?);
                    Ok::<_, Error>((along, if across == 3 { 4 } else { across }))
                };
                let lines = &mut self.lines;
                lines.damping = bits.small(2)?.wrapping_add(3);
                lines.bits = bits.small(2)?;
                let count = 1usize.wrapping_shl(lines.bits.into());
                for (light, colour) in lines.light.iter_mut().zip(&mut lines.colour).take(count) {
                    *light = strength(bits)?;
                    if !grey {
                        *colour = strength(bits)?;
                    }
                }
            }
        }
        let exact = self.all_exact && self.size.0 == self.full_width;
        if exact || self.copies || !sequence.restoration {
            return Ok(());
        }
        let planes = if grey { 1 } else { 3 };
        for own in self.mending.iter_mut().take(planes) {
            *own = match bits.number(2)? {
                0 => Mending::None,
                1 => Mending::Switched,
                2 => Mending::Wiener,
                _ => Mending::Guided,
            };
        }
        if self.mending == [Mending::None; 3] {
            return Ok(());
        }
        // From 64 to 256 samples.
        let more = bits.flag()?;
        let shift = match (sequence.large, more) {
            (true, more) => 7u32.wrapping_add(more.into()),
            (false, true) => 7u32.wrapping_add(bits.flag()?.into()),
            (false, false) => 6,
        };
        let colours = self.mending.iter().skip(1).any(|own| *own != Mending::None);
        let smaller = sequence.format.halved == (true, true) && colours && bits.flag()?;
        let own = shift.wrapping_sub(smaller.into());
        self.mending_size = [shift, own, own];
        Ok(())
    }
}

/// Where tiles begin along one side: each is as many squares long as is said by `next` of those left.
fn starts(
    all: &mut Vec<u32>,
    (squares, shift, end): (u32, u32, u32),
    mut next: impl FnMut(u32) -> Result<u32, Error>,
) -> Result<(), Error> {
    all.try_reserve_exact(MAX_TILES.saturating_add(1)).map_err(|_e| Error::OutOfMemory)?;
    let mut at = 0u32;
    while at < squares {
        if all.len() >= MAX_TILES {
            return Err(Error::Corrupt("more tiles than there may be"));
        }
        all.push(at.wrapping_shl(shift));
        at = at.saturating_add(next(squares.saturating_sub(at))?);
    }
    all.push(end);
    Ok(())
}

impl Grain {
    /// `film_grain_params` (§5.9.30), after the seed and where they are not another's.
    fn read(bits: &mut Bits<'_>, grey: bool, halved: (bool, bool)) -> Result<Self, Error> {
        let mut own = Self::default();
        let points = |bits: &mut Bits<'_>, most: u32| {
            let count = bits.number(4)?;
            if count > most {
                return Err(Error::Corrupt("more levels of grain than there may be"));
            }
            let mut all = Few::<(u8, u8), 14>::default();
            for _ in 0..count {
                let next = (bits.small(8)?, bits.small(8)?);
                if all.last().is_some_and(|last| last.0 >= next.0) {
                    return Err(Error::Corrupt("levels of grain that are not in order"));
                }
                all.push(next);
            }
            Ok(all)
        };
        own.points[0] = points(bits, 14)?;
        own.as_light = !grey && bits.flag()?;
        if !(grey || own.as_light || halved == (true, true) && own.points[0].is_empty()) {
            own.points[1] = points(bits, 10)?;
            own.points[2] = points(bits, 10)?;
            if halved == (true, true) && own.points[1].is_empty() != own.points[2].is_empty() {
                return Err(Error::Corrupt("grain in one colour and not the other"));
            }
        }
        own.scale = bits.small(2)?.wrapping_add(8);
        own.lag = bits.small(2)?;
        let lag = usize::from(own.lag);
        let count = lag.wrapping_mul(2).wrapping_mul(lag.wrapping_add(1));
        let light = !own.points[0].is_empty();
        for (which, slot) in own.from.iter_mut().enumerate() {
            let used = own.points.get(which).is_some_and(|own| !own.is_empty());
            if !(used || which > 0 && own.as_light) {
                continue;
            }
            // (Colours have one more: of the light there.)
            let count = count.wrapping_add(usize::from(which > 0 && light));
            for _ in 0..count {
                slot.push(bits.small(8)?.wrapping_sub(128).cast_signed());
            }
        }
        own.from_shift = bits.small(2)?.wrapping_add(6);
        own.shift = bits.small(2)?;
        for (mix, points) in own.mix.iter_mut().zip(own.points.iter().skip(1)) {
            if !points.is_empty() {
                let (colour, light) = (bits.small(8)?, bits.small(8)?);
                *mix = (colour, light, u16::try_from(bits.number(9)?).unwrap_or(0));
            }
        }
        own.overlap = bits.flag()?;
        own.within = bits.flag()?;
        Ok(own)
    }
}
