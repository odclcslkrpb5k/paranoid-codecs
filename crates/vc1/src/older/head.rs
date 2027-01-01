//! What a picture says of itself before its macroblocks.

use super::Version;
use super::cut::Cut;
use crate::bits::Bits;
use crate::{Error, many};

/// What a picture that is made of nothing else says for those after it too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Lasting {
    /// How many rows of macroblocks are read without regard to those above them.
    pub(super) rows: usize,
    /// How many thousand bits a second has.
    pub(super) rate: u32,
    /// Means are rounded in the other way in every other picture.
    pub(super) alternates: bool,
}

impl Lasting {
    /// Version 7 has it with its other headers, and those before it after the last macroblock.
    pub(super) fn read(&mut self, version: Version, bits: &mut Bits<'_>) {
        // (How many pictures a second has.)
        bits.skip(5);
        self.rate = bits.read(11);
        self.alternates = version >= Version::Third && bits.flag();
    }
}

/// What a picture says of itself.
#[derive(Clone, Debug)]
pub(super) struct Head {
    /// It is made of nothing else.
    pub(super) is_alone: bool,
    pub(super) scale: i32,
    pub(super) lasting: Lasting,
    /// Each macroblock says whether there is nothing to it.
    pub(super) has_skips: bool,
    /// Which codes the numbers of blocks have: those of brightness, and all others; or each macroblock says it.
    pub(super) sets: Option<[usize; 2]>,
    /// And their first ones, and motions.
    pub(super) firsts: usize,
    pub(super) moves: usize,
    /// Of version 8: which macroblocks have nothing to them, if any; which table their kinds are of; whether motions are of quarters; and how all blocks
    /// are cut, or nothing if each macroblock says it.
    pub(super) skips: Vec<bool>,
    pub(super) kinds: usize,
    pub(super) has_quarters: bool,
    pub(super) cut: Option<Cut>,
}

/// What is said of a whole film of version 8, apart from its pictures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "the bits that a film has")]
pub(super) struct Film {
    pub(super) lasting: Lasting,
    /// Motions can be of quarters of a sample across.
    has_quarters: bool,
    /// Edges of blocks are made smooth, as ITU-T H.263 has it in annex J.
    pub(super) is_smoothed: bool,
    /// Blocks can be cut in two.
    has_cuts: bool,
    /// Pictures can be of the other kind that is made of nothing else.
    has_others: bool,
    /// A motion far from those beside it says which of them it goes by.
    pub(super) has_choice: bool,
    /// Each macroblock can say which codes its numbers have.
    is_apart: bool,
}

impl Film {
    /// Reads the four bytes that containers have of it.
    pub(super) fn read(data: &[u8], down: usize) -> Result<Self, Error> {
        let mut bits = Bits::new(data);
        let mut lasting = Lasting::default();
        lasting.read(Version::Eight, &mut bits);
        // (That bit was whether there are quarters. Means are rounded in the other way in every other picture of all these films.)
        let has_quarters = std::mem::replace(&mut lasting.alternates, true);
        let [is_smoothed, has_cuts, has_others, has_choice, is_apart] =
            [(); 5].map(|()| bits.flag());
        let slices = usize::try_from(bits.read(3)).unwrap_or(0);
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        lasting.rows = down.checked_div(slices).unwrap_or(0);
        if lasting.rows == 0 {
            return Err(Error::Corrupt("slices of no height"));
        }
        Ok(Self { lasting, has_quarters, is_smoothed, has_cuts, has_others, has_choice, is_apart })
    }
}

/// Which macroblocks have nothing to them, in pictures of version 8.
fn skips(bits: &mut Bits<'_>, (across, down): (usize, usize)) -> Result<Vec<bool>, Error> {
    let way = bits.read(2);
    let all = across.saturating_mul(down);
    let mut own = many(if way == 0 { 0 } else { all }, false)?;
    match way {
        0 => {}
        1 => own.fill_with(|| bits.flag()),
        2 => {
            for row in own.chunks_mut(across.max(1)) {
                let is_all = bits.flag();
                row.fill_with(|| is_all || bits.flag());
            }
        }
        _ => {
            for x in 0..across {
                let is_all = bits.flag();
                for to in own.iter_mut().skip(x).step_by(across.max(1)) {
                    *to = is_all || bits.flag();
                }
            }
        }
    }
    Ok(own)
}

/// Which of the tables of kinds is meant, by what a picture says and its scale: up to 10, up to 20, and above that. Measured.
fn kinds(said: usize, scale: i32) -> usize {
    let more = match scale {
        ..=10 => 0,
        11..=20 => 2,
        _ => 1usize,
    };
    said.wrapping_add(more).wrapping_rem(3)
}

/// Version 1 begins with these 32 bits, as MPEG-1 begins its pictures; and after them are 5 that count.
const START: u32 = 0x100;
/// What the number of slices is added to.
const SLICES: u32 = 0x16;
/// Up to so many thousand bits a second all macroblocks have the same codes.
const SLOW: u32 = 50;

/// A 0, or a 1 and another bit: 0 to 2.
#[inline]
pub(super) fn three(bits: &mut Bits<'_>) -> usize {
    match bits.ones(2) {
        0 => 0,
        1 => 1,
        _ => 2,
    }
}

/// Whether a picture is made of nothing else, and its scale: all that is to be known of it before those it is made of are there.
pub(super) fn begin(
    version: Version,
    film: &Film,
    bits: &mut Bits<'_>,
) -> Result<(bool, i32), Error> {
    if version == Version::First {
        if bits.read(32) != START {
            return Err(Error::Corrupt("no picture"));
        }
        bits.skip(5);
    }
    let kind = bits.read(if version == Version::Eight { 1 } else { 2 });
    if version == Version::Eight && kind == 0 {
        bits.skip(7);
    }
    let scale = bits.number(5);
    if bits.is_over() {
        return Err(Error::Truncated);
    }
    if kind > 1 || scale == 0 {
        return Err(Error::Corrupt("no picture"));
    }
    if kind == 0 && film.has_others && bits.flag() {
        return Err(Error::Unsupported("pictures of the other kind"));
    }
    Ok((kind == 0, scale))
}

impl Head {
    /// `past` is what the last picture had for this one, and `down` how many rows of macroblocks it has.
    pub(super) fn read(
        version: Version,
        bits: &mut Bits<'_>,
        film: &Film,
        past: Lasting,
        (across, down): (usize, usize),
    ) -> Result<Self, Error> {
        let (is_alone, scale) = begin(version, film, bits)?;
        let mut own = Self {
            is_alone,
            scale,
            lasting: past,
            has_skips: false,
            sets: Some([2, 2]),
            firsts: 0,
            moves: 0,
            skips: Vec::new(),
            kinds: 0,
            has_quarters: false,
            cut: Some(Cut::Whole),
        };
        if version == Version::Eight {
            own.lasting = film.lasting;
            if !is_alone {
                own.skips = skips(bits, (across, down))?;
                own.kinds = kinds(three(bits), scale);
                own.has_quarters = film.has_quarters && bits.flag();
                if film.has_cuts {
                    own.cut = if bits.flag() { Some(Cut::of(three(bits))) } else { None };
                }
            }
        } else if is_alone {
            let slices = bits.read(5);
            own.lasting = Lasting::default();
            own.lasting.rows = if version == Version::First {
                usize::try_from(slices).unwrap_or(0)
            } else {
                let count = slices.checked_sub(SLICES).and_then(|own| usize::try_from(own).ok());
                count.and_then(|own| down.checked_div(own)).unwrap_or(0)
            };
            if own.lasting.rows == 0 {
                return Err(Error::Corrupt("slices of no height"));
            }
            if version == Version::Seven {
                own.lasting.read(version, bits);
            }
        } else {
            own.has_skips = version == Version::First || bits.flag();
        }
        if version >= Version::Third {
            let is_apart = match version {
                Version::Eight => film.is_apart,
                Version::Seven => own.lasting.rate > SLOW,
                Version::First | Version::Second | Version::Third => false,
            } && bits.flag();
            own.sets = if is_apart {
                None
            } else {
                // (Of colour first. Where pictures are made of others, both are the same.)
                let colour = three(bits);
                Some([if is_alone { three(bits) } else { colour }, colour])
            };
            own.firsts = bits.flag().into();
            if !is_alone {
                own.moves = bits.flag().into();
            }
        }
        if bits.is_over() { Err(Error::Truncated) } else { Ok(own) }
    }
}
