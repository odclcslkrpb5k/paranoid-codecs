//! What `RealVideo` 1 and 2 say of a film and of its pictures. Nothing is published of it: it is written after what `FFmpeg` makes of such films. What it
//! has of ITU-T H.263 is written after that.

use crate::Error;
use crate::bits::Bits;
use crate::header::{Head, Kind, PLAIN, SHORT, Sequence, Told};

/// Where in what the container has of a film's pictures their size is, and what the codec says itself.
const SIZE_AT: usize = 12;
const OWN_AT: usize = 26;
/// How many sizes a film can have besides its first.
const SIZES: usize = 7;

/// What a film is, of all that H.263 says otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Real {
    pub(crate) form: Form,
    /// Motions go as far as twice what H.263 has.
    pub(crate) has_long: bool,
    /// With how many bits a picture says which size it has.
    pub(crate) size_bits: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    /// `RealVideo` 1, whose first numbers have codes, or not.
    First { has_codes: bool },
    /// `RealVideo` 2, and whether it can have pictures between others.
    Second { is_later: bool },
}

impl Real {
    pub(crate) fn is_second(self) -> bool {
        matches!(self.form, Form::Second { .. })
    }
}

/// What is said of a film once.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Setup {
    real: Real,
    /// That of the film as it is to be seen, and those of its pictures, by number: `None` where it says of none.
    size: (u32, u32),
    sizes: [Option<(u32, u32)>; SIZES],
}

/// The time of the pictures of `RealVideo` 2, in quarters of a thousandth of a second.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Clock {
    now: i32,
    /// When the last was that others are made of, and how long after the one before it.
    last: i32,
    apart: i32,
}

impl Clock {
    /// Goes on to a picture that tells the lowest 15 bits of its time: of one between two others, how long after the first it is, and how far those are apart.
    fn tick(&mut self, low: u32, kind: Kind) -> [i32; 2] {
        /// Half of the time that can be told, after which it begins anew.
        const HALF: i32 = 0x4000;
        let low = i32::try_from(low).unwrap_or(0);
        let mut next = (self.now & !HALF.wrapping_mul(2).wrapping_sub(1)) | low;
        let far = next.wrapping_sub(self.now);
        if far > HALF {
            next = next.wrapping_sub(HALF.wrapping_mul(2));
        } else if far < HALF.wrapping_neg() {
            next = next.wrapping_add(HALF.wrapping_mul(2));
        }
        if kind != Kind::Both {
            if next != self.now {
                self.apart = next.wrapping_sub(self.last);
                self.last = next;
            }
            self.now = next;
            return [1, 2];
        }
        self.now = next;
        let since = self.apart.wrapping_sub(self.last.wrapping_sub(next));
        // (What cannot be is as if it were in the middle.)
        if since > 0 && since < self.apart { [since, self.apart] } else { [1, 2] }
    }
}

/// What a piece of a picture says before its macroblocks.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Piece {
    pub(crate) kind: Kind,
    pub(crate) scale: i32,
    pub(crate) rounds_down: bool,
    /// The first numbers of the three planes, if they are told here.
    pub(crate) firsts: Option<[i32; 3]>,
    /// The macroblock it begins with, and how many it has at most.
    pub(crate) first: usize,
    pub(crate) count: usize,
    pub(crate) data_at: u32,
    /// The time, and the number of the size.
    time: u32,
    size: usize,
}

/// The pieces of a sample: before them there is how many they are, less one, and of each four bytes that say nothing here, and four that say where it begins.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pieces<'a> {
    heads: &'a [[u8; 8]],
    data: &'a [u8],
}

impl<'a> Pieces<'a> {
    pub(crate) fn new(sample: &'a [u8]) -> Option<Self> {
        let (count, rest) = sample.split_first()?;
        let long = usize::from(*count).saturating_add(1).saturating_mul(8);
        let (heads, data) = rest.split_at_checked(long)?;
        Some(Self { heads: heads.as_chunks::<8>().0, data })
    }

    fn start(&self, number: usize) -> Option<usize> {
        let [_, _, _, _, at @ ..] = *self.heads.get(number)?;
        usize::try_from(u32::from_le_bytes(at)).ok()
    }

    pub(crate) fn len(&self) -> usize {
        self.heads.len()
    }

    /// A piece, with the one after it, and how long it is without that: some are cut within a macroblock, and what comes next has no head then.
    pub(crate) fn get(&self, number: usize) -> Option<(&'a [u8], usize)> {
        let start = self.start(number)?;
        let end = |after: usize| {
            let own = self.start(number.saturating_add(after)).unwrap_or(self.data.len());
            own.min(self.data.len())
        };
        let (one, two) = (end(1), end(2));
        let own = self.data.get(start..two.max(one))?;
        let long = one.checked_sub(start).filter(|own| *own > 0)?;
        Some((own, long))
    }
}

impl Setup {
    pub(crate) fn read(data: &[u8]) -> Result<Self, Error> {
        let cut = Error::Truncated;
        let own = data.get(OWN_AT..).ok_or(cut)?;
        let [_, sizes, _, flags, version @ ..] = *own.first_chunk::<8>().ok_or(cut)?;
        let version = u32::from_be_bytes(version);
        let size = data.get(SIZE_AT..).and_then(<[u8]>::first_chunk::<4>).ok_or(cut)?;
        let [a, b, c, d] = *size;
        let size = (u16::from_be_bytes([a, b]).into(), u16::from_be_bytes([c, d]).into());
        let form = match version.wrapping_shr(28) {
            1 => match version.wrapping_shr(12) & 0xFF {
                2 => return Err(Error::Unsupported("motions that overlap")),
                own => Form::First { has_codes: own > 0 },
            },
            2 => Form::Second { is_later: version.wrapping_shr(20) & 0xFF >= 2 },
            _ => return Err(Error::Unsupported("another version of RealVideo")),
        };
        let mut all = [None; SIZES];
        let more = own.get(8..).unwrap_or_default().as_chunks::<2>().0;
        for (to, [wide, high]) in all.iter_mut().zip(more) {
            // (In fours.)
            let four = |own: u8| u32::from(own).wrapping_mul(4);
            *to = Some((four(*wide), four(*high)));
        }
        let sizes = u32::from(sizes & 7);
        Ok(Self {
            real: Real {
                form,
                has_long: flags & 1 == 1,
                size_bits: 32u32.wrapping_sub(sizes.leading_zeros()),
            },
            size,
            sizes: all,
        })
    }

    /// What a sample says of its picture: all pieces say the same of it.
    pub(crate) fn told(&self, sample: &[u8], clock: &mut Clock) -> Result<(Told, Sequence), Error> {
        let (data, _) = Pieces::new(sample).and_then(|own| own.get(0)).ok_or(Error::Truncated)?;
        let mut bits = Bits::new(data);
        let real = self.real;
        // (That of RealVideo 2 says its size before where it begins, for which that is needed.)
        let film = Sequence { size: self.size, real: Some(real), ..SHORT };
        let size = match real.form {
            Form::First { .. } => self.size,
            Form::Second { is_later } => {
                let own = second(&mut bits, is_later, real.size_bits)?;
                match own.size.checked_sub(1) {
                    None => self.size,
                    Some(own) => {
                        let own = self.sizes.get(own).copied().flatten();
                        own.ok_or(Error::Corrupt("a size that is not told"))?
                    }
                }
            }
        };
        // (Pictures of all sizes are to be seen as large as the first.)
        let pixel = (size != self.size && size.0 > 0 && size.1 > 0)
            .then(|| (self.size.0.saturating_mul(size.1), self.size.1.saturating_mul(size.0)));
        let film = Sequence { size, pixel, ..film };
        let piece = Piece::read(data, &film, true)?;
        let times = match real.form {
            Form::First { .. } => [1, 2],
            Form::Second { .. } => clock.tick(piece.time, piece.kind),
        };
        let head = Head {
            kind: piece.kind,
            scale: piece.scale,
            rounds_down: piece.rounds_down && piece.kind == Kind::Forward,
            firsts_until: 0,
            times,
            ..PLAIN
        };
        let own = Told { head: Some(head), kind: piece.kind, seconds: 0, moment: 0 };
        Ok((own, film))
    }
}

/// What a piece of `RealVideo` 2 says up to its size.
fn second(bits: &mut Bits<'_>, is_later: bool, size_bits: u32) -> Result<Piece, Error> {
    let kind = match bits.read(2) {
        0 | 1 => Kind::Intra,
        2 => Kind::Forward,
        _ => Kind::Both,
    };
    if bits.flag() || (kind == Kind::Both && !is_later) {
        return Err(Error::Corrupt("no picture"));
    }
    let scale = bits.number(5);
    if scale == 0 {
        return Err(Error::Corrupt("a scale of 0"));
    }
    let time = if is_later {
        // (And whether edges are made smooth: they are in any case.)
        bits.skip(1);
        bits.read(13).wrapping_mul(4)
    } else {
        bits.read(8).wrapping_mul(128)
    };
    let size = if size_bits > 0 { bits.read(size_bits) } else { 0 };
    let size = usize::try_from(size).unwrap_or(0);
    let (first, count, data_at) = (0, 0, 0);
    Ok(Piece { kind, scale, rounds_down: false, firsts: None, first, count, data_at, time, size })
}

/// With how many bits the place of a macroblock is told, by the highest there is (ITU-T H.263, table K.2).
fn place_bits(all: usize) -> u32 {
    match all.saturating_sub(1) {
        0..=47 => 6,
        48..=98 => 7,
        99..=395 => 9,
        396..=1583 => 11,
        1584..=6335 => 13,
        _ => 14,
    }
}

impl Piece {
    /// `is_first` if no macroblock of the picture was read yet.
    pub(crate) fn read(data: &[u8], film: &Sequence, is_first: bool) -> Result<Self, Error> {
        let mut bits = Bits::new(data);
        let (across, down) = film.blocks();
        let all = across.saturating_mul(down);
        let real = film.real.ok_or(Error::Corrupt("no film of this kind"))?;
        let mut own = match real.form {
            Form::First { has_codes } => first(&mut bits, has_codes, (across, all), is_first)?,
            Form::Second { is_later } => {
                let mut own = second(&mut bits, is_later, real.size_bits)?;
                own.first = usize::try_from(bits.read(place_bits(all))).unwrap_or(0);
                own.count = all.saturating_sub(own.first);
                own.rounds_down = bits.flag();
                own
            }
        };
        own.data_at = bits.at();
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        if own.first >= all || own.count > all.saturating_sub(own.first) {
            return Err(Error::Corrupt("macroblocks outside the picture"));
        }
        Ok(own)
    }
}

/// What a piece of `RealVideo` 1 says.
fn first(
    bits: &mut Bits<'_>,
    has_codes: bool,
    (across, all): (usize, usize),
    is_first: bool,
) -> Result<Piece, Error> {
    // (A mark.)
    bits.skip(1);
    let kind = if bits.flag() { Kind::Forward } else { Kind::Intra };
    if bits.flag() {
        return Err(Error::Unsupported("two pictures in one"));
    }
    let scale = bits.number(5);
    if scale == 0 {
        return Err(Error::Corrupt("a scale of 0"));
    }
    let has_firsts = has_codes && kind == Kind::Intra;
    let firsts = has_firsts.then(|| [bits.number(8), bits.number(8), bits.number(8)]);
    let (mut first, mut count) = (0, all);
    if !is_first || bits.next().leading_zeros() >= 12 {
        let mut six = || usize::try_from(bits.read(6)).unwrap_or(0);
        let (x, y) = (six(), six());
        if x >= across {
            return Err(Error::Corrupt("macroblocks outside the picture"));
        }
        first = y.saturating_mul(across).saturating_add(x);
        count = usize::try_from(bits.read(12)).unwrap_or(0);
    }
    // (Three bits that say nothing here.)
    bits.skip(3);
    let (rounds_down, data_at, time, size) = (false, 0, 0, 0);
    Ok(Piece { kind, scale, rounds_down, firsts, first, count, data_at, time, size })
}
