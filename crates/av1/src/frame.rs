//! What is said before a frame's tiles (§5.9), of frames that need no other.

use crate::bits::Bits;
use crate::sequence::{Choice, Sequence};
use crate::{Error, Limits};

/// The most tiles across and down, and how large one may be, in samples.
const MAX_TILES: usize = 64;
const MAX_TILE_WIDTH: u32 = 4096;
const MAX_TILE_AREA: u32 = 4096 * 2304;
/// How many parts of a frame may have ways of their own, and in how many things.
pub(crate) const SEGMENTS: usize = 8;
const FEATURES: usize = 8;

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
}

/// The filter that goes along lines there are (§5.9.19). Of each pair the first strength is along the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Lines {
    pub(crate) damping: u8,
    pub(crate) bits: u8,
    pub(crate) light: [(u8, u8); 8],
    pub(crate) colour: [(u8, u8); 8],
}

/// Film grain (§5.9.30), which is put on what is shown.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Grain {
    pub(crate) seed: u16,
    /// How much of it there is at some levels: of light, and of the two colours.
    pub(crate) points: [Vec<(u8, u8)>; 3],
    pub(crate) as_light: bool,
    pub(crate) scale: u8,
    pub(crate) lag: u8,
    /// What each number of it has of those before it.
    pub(crate) from: [Vec<i8>; 3],
    pub(crate) from_shift: u8,
    pub(crate) shift: u8,
    /// By how much the colours, light and one are multiplied, for how much there is of it in the two colours.
    pub(crate) mix: [(u8, u8, u16); 2],
    pub(crate) overlap: bool,
    pub(crate) within: bool,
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
    pub(crate) still_codes: bool,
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
    pub(crate) segments: Option<[[Option<i32>; FEATURES]; SEGMENTS]>,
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
    /// The header, and how it ended.
    #[expect(clippy::too_many_lines, reason = "a header, one thing after the other")]
    pub(crate) fn read(
        bits: &mut Bits<'_>,
        sequence: &Sequence,
        (temporal, spatial): (u32, u32),
        limits: Limits,
    ) -> Result<Self, Error> {
        let other = Error::Unsupported("a frame that needs another");
        let id_bits = sequence.ids.unwrap_or(0);
        let (mut shown, mut showable, mut key) = (true, false, true);
        if !sequence.reduced {
            if bits.flag()? {
                return Err(other);
            }
            let kind = bits.number(2)?;
            if !matches!(kind, 0 | 2) {
                return Err(other);
            }
            key = kind == 0;
            shown = bits.flag()?;
            if let (true, false, Some((time, _))) = (shown, sequence.even, sequence.times) {
                bits.number(time)?;
            }
            showable = if shown { !key } else { bits.flag()? };
            if !(key && shown) {
                // Whether it does without what is known of others.
                bits.flag()?;
            }
        }
        let still_codes = bits.flag()?;
        let each = |choice: Choice, bits: &mut Bits<'_>| match choice {
            Choice::Always(v) => Ok(v),
            Choice::Each => bits.flag(),
        };
        let screen = each(sequence.screen, bits)?;
        if screen {
            each(sequence.whole_vectors, bits)?;
        }
        bits.number(id_bits)?;
        let own_size = !sequence.reduced && bits.flag()?;
        bits.number(sequence.order_bits)?;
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
        if !(key && shown) {
            // Which of those kept it takes the place of.
            let kept = bits.number(8)?;
            if !key && kept == 0xFF {
                return Err(Error::Corrupt("a frame that may not take the place of all"));
            }
        }
        // (What follows for one that needs no other is as if it were by itself.)
        let (mut width, mut height) = sequence.most;
        if own_size {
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
        if bits.flag()? {
            // How large it is to be shown, which a file around it says better.
            bits.number(16)?;
            bits.number(16)?;
        }
        let copies = screen && full_width == width && bits.flag()?;
        if !(sequence.reduced || still_codes) {
            // Whether the codes are kept for other frames.
            bits.flag()?;
        }
        let mut frame = Self {
            size: (width, height),
            full_width,
            stretch,
            still_codes,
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
        frame.tiles(bits, sequence.large)?;
        frame.quantizers(bits, sequence)?;
        frame.parts(bits)?;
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
        frame.fewer_transforms = bits.flag()?;
        if sequence.grain && (shown || showable) && bits.flag()? {
            frame.grain = Some(Grain::read(bits, grey, sequence.format.halved)?);
        }
        Ok(frame)
    }

    /// `tile_info` (§5.9.15).
    fn tiles(&mut self, bits: &mut Bits<'_>, large: bool) -> Result<(), Error> {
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
        if self.tile_bits > 0 {
            // Which tile's codes are kept for others.
            bits.number(self.tile_bits)?;
            self.length_bytes = bits.small(2)?.wrapping_add(1);
        }
        Ok(())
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

    /// `segmentation_params` (§5.9.14).
    fn parts(&mut self, bits: &mut Bits<'_>) -> Result<(), Error> {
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
        let mut all = [[None; FEATURES]; SEGMENTS];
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
        if !self.all_exact && !self.copies {
            let edges = &mut self.edges;
            [edges.levels[0], edges.levels[1]] = [bits.small(6)?, bits.small(6)?];
            if !grey && (edges.levels[0] > 0 || edges.levels[1] > 0) {
                [edges.levels[2], edges.levels[3]] = [bits.small(6)?, bits.small(6)?];
            }
            edges.sharpness = bits.small(3)?;
            let used = bits.flag()?;
            if used && bits.flag()? {
                // The first of eight is for what uses no other frame; then two for ways to use one.
                for which in 0..10 {
                    if bits.flag()? {
                        let own = bits.signed(7)?;
                        if which == 0 {
                            edges.more = own;
                        }
                    }
                }
            }
            if !used {
                edges.more = 0;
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
    /// `film_grain_params` (§5.9.30), of a frame that needs no other.
    fn read(bits: &mut Bits<'_>, grey: bool, halved: (bool, bool)) -> Result<Self, Error> {
        let mut own =
            Self { seed: u16::try_from(bits.number(16)?).unwrap_or(0), ..Self::default() };
        let points = |bits: &mut Bits<'_>, most: u32| {
            let count = bits.number(4)?;
            if count > most {
                return Err(Error::Corrupt("more levels of grain than there may be"));
            }
            let mut all: Vec<(u8, u8)> = Vec::new();
            all.try_reserve_exact(14).map_err(|_e| Error::OutOfMemory)?;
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
            slot.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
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
