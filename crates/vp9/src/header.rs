//! What is said before a frame's numbers, as plain bits (§6.2), and what of those before it that needs.

use crate::bits::Bits;
use crate::{Error, Format, Limits, size};

/// How many frames are kept for others.
pub(crate) const KEPT: usize = 8;
/// How many of them a frame may be made of; blocks count these from 1.
pub(crate) const USED: usize = 3;
/// How many sets of probabilities are kept.
pub(crate) const SETS: usize = 4;
/// How many parts of a frame may have ways of their own.
pub(crate) const SEGMENTS: usize = 8;
/// The bytes that a frame begins with that is made of no others (§7.2.1).
const SYNC: u32 = 0x49_83_42;
/// The narrowest tile, and the widest, in squares of 64.
const TILE_WIDTHS: (u32, u32) = (4, 64);
/// The colours that are stored as they are shown (`CS_RGB`).
const RGB: u8 = 7;

/// What is different in a part of a frame (§7.2.10).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Segment {
    /// How coarse its steps are, and how strong the filter of its edges is: as [`Header::absolute`] says.
    pub step: Option<i16>,
    pub level: Option<i16>,
    /// The frame that all its blocks are made of: 0 for none, or one of the three.
    pub from: Option<u8>,
    /// Its blocks have no numbers, and do not move.
    pub skip: bool,
}

/// How parts are told (§6.2.11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Told {
    /// Probabilities of the bits of a part's number, and of its being the same as before.
    pub tree: [u8; 7],
    pub same: [u8; 3],
    /// It is told whether it is the same as before.
    pub over_time: bool,
}

/// What a frame begins with.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "tools that are used or not, as the header has them"
)]
pub struct Header {
    pub profile: u8,
    /// It is made of no others, and all after it begins with it.
    pub key: bool,
    /// It is made of no others (so are all [`Self::key`] ones).
    pub intra: bool,
    pub shown: bool,
    /// It can be read without those before it (`error_resilient_mode`).
    pub sound: bool,
    pub format: Format,
    pub width: u32,
    pub height: u32,
    /// How large it is to be shown (`render_size`).
    pub render: (u32, u32),
    /// Which of the eight that are kept it takes the place of, a bit for each.
    pub takes: u8,
    /// Which of them it is made of, and which of these are after it (`ref_frame_sign_bias`).
    pub uses: [usize; USED],
    pub later: [bool; USED],
    /// Vectors have eighths, and not only quarters.
    pub fine: bool,
    /// The filter between samples: 0 usual, 1 smooth, 2 sharp, 3 of two samples; or each block says.
    pub filter: Option<u8>,
    /// Which sets of probabilities are as at the beginning, a bit for each; which is used; whether that is replaced by what this frame leaves,
    /// and whether it learns from what it has.
    pub fresh: u8,
    pub set: usize,
    pub keeps: bool,
    pub learns: bool,
    /// The filter of edges.
    pub level: u8,
    pub sharpness: u8,
    /// How much its level changes, if it does: by which frame a block is made of, and by whether it moves.
    pub by_frame: Option<[i8; 4]>,
    pub by_way: [i8; 2],
    /// How coarse steps are; and how far that of the first number of light is off, of the first of colours, and of all others of these.
    pub step: u8,
    pub off: [i8; 3],
    /// What is different in parts, if there are parts; whether that is instead of what is said of the frame; and how it is told which part a
    /// block is of, if that is not as before.
    pub segments: Option<[Segment; SEGMENTS]>,
    pub absolute: bool,
    pub told: Option<Told>,
    /// How many tiles there are, as powers of two.
    pub columns: u8,
    pub rows: u8,
    /// How many bytes this is, and how many what follows it, before the tiles.
    pub long: usize,
    pub second: usize,
    /// The vectors of the frame before it are used.
    pub old_vectors: bool,
}

impl Header {
    /// All is stored without loss.
    #[must_use]
    pub fn is_exact(&self) -> bool {
        self.step == 0 && self.off == [0; 3]
    }
}

/// A frame that is kept, as far as others must know of it to be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Kept {
    pub(crate) size: (u32, u32),
    pub(crate) format: Format,
}

/// What headers leave for those after them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct State {
    pub(crate) kept: [Option<Kept>; KEPT],
    by_frame: [i8; 4],
    by_way: [i8; 2],
    segments: [Segment; SEGMENTS],
    absolute: bool,
    /// How large the last frame was, and whether it was shown.
    last: Option<((u32, u32), bool)>,
}

impl Default for State {
    fn default() -> Self {
        let mut own = Self {
            kept: [None; KEPT],
            by_frame: [0; 4],
            by_way: [0; 2],
            segments: [Segment::default(); SEGMENTS],
            absolute: false,
            last: None,
        };
        own.begin();
        own
    }
}

/// What a header says.
#[derive(Debug)]
pub(crate) enum Said {
    /// One that is kept is shown.
    Again(usize),
    Frame(Header),
}

fn colours(bits: &mut Bits<'_>, profile: u8) -> Result<Format, Error> {
    let depth = if profile < 2 {
        8
    } else if bits.flag()? {
        12
    } else {
        10
    };
    let space = bits.small(3)?;
    let is_odd = profile & 1 == 1;
    let (mut full, mut halved) = (true, (false, false));
    if space != RGB {
        full = bits.flag()?;
        halved = if is_odd { (bits.flag()?, bits.flag()?) } else { (true, true) };
        if is_odd && halved == (true, true) {
            return Err(Error::Corrupt("colours that another profile is for"));
        }
    } else if !is_odd {
        return Err(Error::Corrupt("colours that another profile is for"));
    }
    if is_odd && bits.flag()? {
        return Err(Error::Corrupt("a bit that is not to be set"));
    }
    // As ITU-T H.273 has them, by the table of §7.2.2.
    let matrix = match space {
        1 => 5,
        2 => 1,
        3 => 6,
        4 => 7,
        5 => 9,
        RGB => 0,
        _ => 2,
    };
    Ok(Format { depth, halved, matrix, full })
}

fn sides(bits: &mut Bits<'_>) -> Result<(u32, u32), Error> {
    let one = |bits: &mut Bits<'_>| Ok::<_, Error>(bits.number(16)?.saturating_add(1));
    Ok((one(bits)?, one(bits)?))
}

fn sync(bits: &mut Bits<'_>) -> Result<(), Error> {
    if bits.number(24)? == SYNC { Ok(()) } else { Err(Error::Corrupt("no VP9 frame")) }
}

impl State {
    /// Nothing is as in frames before (`setup_past_independence`, §7.2).
    fn begin(&mut self) {
        self.segments = [Segment::default(); SEGMENTS];
        self.absolute = false;
        self.by_frame = [1, 0, -1, -1];
        self.by_way = [0; 2];
    }

    /// Reads a header; the state is as before if that is not one.
    pub(crate) fn read(&mut self, data: &[u8], limits: Limits) -> Result<Said, Error> {
        let mut own = *self;
        let said = own.take(&mut Bits::new(data), limits)?;
        *self = own;
        Ok(said)
    }

    #[expect(clippy::too_many_lines, reason = "a header, one thing after the other")]
    fn take(&mut self, bits: &mut Bits<'_>, limits: Limits) -> Result<Said, Error> {
        if bits.number(2)? != 2 {
            return Err(Error::Corrupt("no VP9 frame"));
        }
        let profile = u8::from(bits.flag()?) | u8::from(bits.flag()?).wrapping_shl(1);
        if profile == 3 && bits.flag()? {
            return Err(Error::Unsupported("a profile that is not there yet"));
        }
        if bits.flag()? {
            let which = usize::from(bits.small(3)?);
            let own = self.kept.get(which).copied().flatten();
            return own.map(|_| Said::Again(which)).ok_or(Error::Corrupt("a frame is missing"));
        }
        let key = !bits.flag()?;
        let shown = bits.flag()?;
        let sound = bits.flag()?;
        let intra = key || !shown && bits.flag()?;
        let reset = if key || sound { 0 } else { bits.small(2)? };
        let mut format = Format { depth: 8, halved: (true, true), matrix: 5, full: false };
        let (mut uses, mut later) = ([0; USED], [false; USED]);
        let mut takes = 0xFF;
        let (mut fine, mut filter) = (false, None);
        let (frame, render) = if intra {
            sync(bits)?;
            if key || profile > 0 {
                format = colours(bits, profile)?;
            }
            if !key {
                takes = bits.small(8)?;
            }
            let own = sides(bits)?;
            (own, if bits.flag()? { sides(bits)? } else { own })
        } else {
            takes = bits.small(8)?;
            for (which, later) in uses.iter_mut().zip(&mut later) {
                *which = usize::from(bits.small(3)?);
                *later = bits.flag()?;
            }
            let own = self.others(bits, uses, &mut format)?;
            fine = bits.flag()?;
            if !bits.flag()? {
                filter = [1, 0, 2, 3].get(usize::from(bits.small(2)?)).copied();
            }
            own
        };
        let (width, height) = frame;
        let pixels = u64::from(width).saturating_mul(height.into());
        if width.max(height) > limits.max_side || pixels > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        let (keeps, learns) = if sound { (false, false) } else { (bits.flag()?, !bits.flag()?) };
        let mut set = usize::from(bits.small(2)?);
        let mut fresh = 0;
        if intra || sound {
            self.begin();
            if key || sound || reset == 3 {
                fresh = 0xF;
            } else if reset == 2 {
                fresh = 1u8.wrapping_shl(u32::try_from(set).unwrap_or(0));
            }
            set = 0;
        }
        let old_vectors = !sound && !intra && self.last == Some((frame, true));
        self.last = Some((frame, shown));
        let (level, sharpness) = (bits.small(6)?, bits.small(3)?);
        let by_frame = self.levels(bits)?;
        let step = bits.small(8)?;
        let mut off = [0; 3];
        for off in &mut off {
            if bits.flag()? {
                *off = i8::try_from(bits.signed(4)?).unwrap_or(0);
            }
        }
        let (segments, told) = self.parts(bits)?;
        let across = width.div_ceil(64);
        let (narrow, wide) = TILE_WIDTHS;
        let mut columns = 0u8;
        while wide.wrapping_shl(columns.into()) < across {
            columns = columns.wrapping_add(1);
        }
        while across.wrapping_shr(u32::from(columns).wrapping_add(1)) >= narrow && bits.flag()? {
            columns = columns.wrapping_add(1);
        }
        let mut rows = u8::from(bits.flag()?);
        if rows == 1 {
            rows = rows.wrapping_add(bits.flag()?.into());
        }
        let second = size(bits.number(16)?);
        if second == 0 {
            return Err(Error::Corrupt("a frame with nothing in it"));
        }
        for (slot, i) in self.kept.iter_mut().zip(0u32..) {
            if takes.wrapping_shr(i) & 1 == 1 {
                *slot = Some(Kept { size: frame, format });
            }
        }
        Ok(Said::Frame(Header {
            profile,
            key,
            intra,
            shown,
            sound,
            format,
            width,
            height,
            render,
            takes,
            uses,
            later,
            fine,
            filter,
            fresh,
            set,
            keeps,
            learns,
            level,
            sharpness,
            by_frame,
            by_way: self.by_way,
            step,
            off,
            segments,
            absolute: self.absolute,
            told,
            columns,
            rows,
            long: bits.bytes(),
            second,
            old_vectors,
        }))
    }

    /// How large a frame is that is made of others, and how large it is to be shown (§6.2.5).
    #[expect(clippy::type_complexity, reason = "two sizes")]
    fn others(
        &self,
        bits: &mut Bits<'_>,
        uses: [usize; USED],
        format: &mut Format,
    ) -> Result<((u32, u32), (u32, u32)), Error> {
        let missing = Error::Corrupt("a frame is missing");
        let mut all = [None; USED];
        for (own, which) in all.iter_mut().zip(uses) {
            *own = self.kept.get(which).copied().flatten();
        }
        let mut frame = None;
        for own in all {
            if bits.flag()? {
                frame = Some(own.ok_or(missing)?.size);
                break;
            }
        }
        let frame = if let Some(own) = frame { own } else { sides(bits)? };
        let render = if bits.flag()? { sides(bits)? } else { frame };
        let first = all[0].ok_or(missing)?;
        *format = first.format;
        let mut is_near = false;
        for own in all {
            let own = own.ok_or(missing)?;
            is_near |= is_scaled_well(frame, own.size);
            if !own.format.is_like(*format) {
                return Err(Error::Corrupt("frames that are not of the same kind"));
            }
        }
        if !is_near {
            return Err(Error::Corrupt("frames that are far too large, or too small"));
        }
        Ok((frame, render))
    }

    /// How levels of the filter of edges change (§6.2.8).
    fn levels(&mut self, bits: &mut Bits<'_>) -> Result<Option<[i8; 4]>, Error> {
        if !bits.flag()? {
            return Ok(None);
        }
        if bits.flag()? {
            for own in self.by_frame.iter_mut().chain(&mut self.by_way) {
                if bits.flag()? {
                    *own = i8::try_from(bits.signed(6)?).unwrap_or(0);
                }
            }
        }
        Ok(Some(self.by_frame))
    }

    /// The parts of a frame (§6.2.11).
    fn parts(
        &mut self,
        bits: &mut Bits<'_>,
    ) -> Result<(Option<[Segment; SEGMENTS]>, Option<Told>), Error> {
        if !bits.flag()? {
            return Ok((None, None));
        }
        let mut told = None;
        if bits.flag()? {
            let mut own = Told { tree: [255; 7], same: [255; 3], over_time: false };
            for prob in &mut own.tree {
                if bits.flag()? {
                    *prob = bits.small(8)?;
                }
            }
            own.over_time = bits.flag()?;
            if own.over_time {
                for prob in &mut own.same {
                    if bits.flag()? {
                        *prob = bits.small(8)?;
                    }
                }
            }
            told = Some(own);
        }
        if bits.flag()? {
            self.absolute = bits.flag()?;
            for own in &mut self.segments {
                let step = if bits.flag()? { Some(bits.signed(8)?) } else { None };
                let level = if bits.flag()? { Some(bits.signed(6)?) } else { None };
                let from = if bits.flag()? { Some(bits.small(2)?) } else { None };
                *own = Segment { step, level, from, skip: bits.flag()? };
            }
        }
        Ok((Some(self.segments), told))
    }
}

/// Whether blocks can be taken from a frame of another size: one no more than twice as large, and no more than 16 times smaller (§8.5.2.3).
pub(crate) fn is_scaled_well(own: (u32, u32), other: (u32, u32)) -> bool {
    let one =
        |own: u32, other: u32| own.saturating_mul(2) >= other && own <= other.saturating_mul(16);
    one(own.0, other.0) && one(own.1, other.1)
}
