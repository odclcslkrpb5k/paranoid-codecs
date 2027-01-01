//! What a file says of itself: the boxes round it (Annex A of part 2), the image's header (Annex D) and those of its
//! frames, with where their sections are (Annex F).

use crate::bits::Bits;
use crate::entropy::{Coding, Numbers, order};
use crate::num::{at, byte, long, low, real_size, signed, size};
use crate::{Error, many, push, tables};
use std::borrow::Cow;
use std::ops::Range;

const fn bad(what: &'static str) -> Error {
    Error::Corrupt(what)
}

/// How a file of boxes begins, and one that is only a picture.
const BOXES: &[u8] = b"\0\0\0\x0cJXL \r\n\x87\n";
const BARE: &[u8] = &[0xff, 0x0a];
/// The largest colour profile read, and what one of its bytes is worth in work.
const PROFILE: u64 = 1 << 22;
const PROFILE_WORK: u64 = 24;
/// More extra channels than this are refused. (There may be 4096; files have one or two.)
const EXTRAS: u32 = 64;
/// The most sections a frame may have, as in libjxl.
const SECTIONS: u64 = 65_536;

pub(crate) fn is_boxed(file: &[u8]) -> bool {
    file.starts_with(BOXES)
}

/// Where the picture itself is in a file; or it, put together, if it is in parts.
pub(crate) enum Stream {
    At(Range<usize>),
    Joined(Vec<u8>),
}

/// The picture itself: the file, or what is in its boxes.
pub(crate) fn codestream(file: &[u8]) -> Result<Cow<'_, [u8]>, Error> {
    Ok(match stream(file)? {
        Stream::At(place) => Cow::Borrowed(file.get(place).unwrap_or_default()),
        Stream::Joined(all) => Cow::Owned(all),
    })
}

/// A box of a file: what kind it is, where what is in it lies, and whether that is all there.
pub(crate) struct Boxed {
    pub(crate) kind: [u8; 4],
    pub(crate) place: Range<usize>,
    pub(crate) is_whole: bool,
}

/// Where the first box is after that which says that there are any.
pub(crate) const FIRST_BOX: usize = BOXES.len();

/// The box that begins at a place, which then is where the next one does.
pub(crate) fn next_box(file: &[u8], at: &mut usize) -> Result<Option<Boxed>, Error> {
    let rest = file.get(*at..).unwrap_or_default();
    let Some((head, after)) = rest.split_first_chunk::<8>() else { return Ok(None) };
    let [a, b, c, d, kind @ ..] = *head;
    let (own, after) = match u32::from_be_bytes([a, b, c, d]) {
        0 => (after.len(), after),
        1 => {
            let (long, after) = after.split_first_chunk::<8>().ok_or(Error::Truncated)?;
            let long = u64::from_be_bytes(*long).checked_sub(16).ok_or(bad("a box too small"))?;
            (usize::try_from(long).unwrap_or(usize::MAX), after)
        }
        short => (size(short.checked_sub(8).ok_or(bad("a box too small"))?), after),
    };
    // (What is after its head goes to the end of the file.)
    let start = file.len().saturating_sub(after.len());
    *at = start.saturating_add(own.min(after.len()));
    Ok(Some(Boxed { kind, place: start..*at, is_whole: own <= after.len() }))
}

pub(crate) fn stream(file: &[u8]) -> Result<Stream, Error> {
    if file.starts_with(BARE) {
        return Ok(Stream::At(0..file.len()));
    }
    if !is_boxed(file) {
        let begun = |whole: &[u8]| whole.starts_with(file);
        return Err(if begun(BARE) || begun(BOXES) {
            Error::Truncated
        } else {
            bad("not JPEG XL")
        });
    }
    // The first part, and all of them if there are more.
    let (mut first, mut out) = (0..0, Vec::new());
    let mut at = FIRST_BOX;
    while let Some(Boxed { kind, place, .. }) = next_box(file, &mut at)? {
        let place = match &kind {
            b"jxlc" => place,
            // (Its first four bytes are its number.)
            b"jxlp" => place.start.saturating_add(4).min(place.end)..place.end,
            _ => continue,
        };
        if first.is_empty() {
            first = place;
        } else {
            let of = |place: Range<usize>| file.get(place).unwrap_or_default();
            let (begun, part) = (if out.is_empty() { of(first.clone()) } else { &[] }, of(place));
            out.try_reserve(begun.len().saturating_add(part.len()))
                .map_err(|_e| Error::OutOfMemory)?;
            out.extend_from_slice(begun);
            out.extend_from_slice(part);
        }
        if kind == *b"jxlc" {
            break;
        }
    }
    if first.is_empty() {
        return Err(Error::Truncated);
    }
    Ok(if out.is_empty() { Stream::At(first) } else { Stream::Joined(out) })
}

/// A height, and a width that is said or is some times as much.
fn sizes(
    bits: &mut Bits<'_>,
    one: impl Fn(&mut Bits<'_>, bool) -> Result<u32, Error>,
) -> Result<(u32, u32), Error> {
    /// Widths to heights that have a number of their own in the format, 1 to 7.
    const RATIOS: [(u64, u64); 7] = [(1, 1), (12, 10), (4, 3), (3, 2), (16, 9), (5, 4), (2, 1)];
    let eights = bits.flag()?;
    let height = one(bits, eights)?;
    let ratio = size(bits.read(3)?);
    let width = match ratio.checked_sub(1).and_then(|r| RATIOS.get(r)) {
        None => one(bits, eights)?,
        Some(&(over, under)) => {
            low(u64::from(height).wrapping_mul(over).checked_div(under).unwrap_or(0))
        }
    };
    Ok((width, height))
}

fn image_size(bits: &mut Bits<'_>) -> Result<(u32, u32), Error> {
    sizes(bits, |bits, eights| {
        if eights {
            Ok(bits.read(5)?.wrapping_add(1).wrapping_mul(8))
        } else {
            bits.number([(9, 1), (13, 1), (18, 1), (30, 1)])
        }
    })
}

fn preview_size(bits: &mut Bits<'_>) -> Result<(u32, u32), Error> {
    sizes(bits, |bits, eights| {
        if eights {
            Ok(bits.number([(0, 16), (0, 32), (5, 1), (9, 33)])?.wrapping_mul(8))
        } else {
            bits.number([(6, 1), (8, 65), (10, 321), (12, 1345)])
        }
    })
}

/// Bits of a sample, and how many of them are its exponent: none, where it is a whole number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Depth {
    pub(crate) bits: u32,
    pub(crate) exponent: u32,
}

impl Depth {
    /// Samples of 8 bits, which a file has unless it says otherwise.
    const EIGHT: Self = Self { bits: 8, exponent: 0 };

    fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        if !bits.flag()? {
            let count = bits.number([(0, 8), (0, 10), (0, 12), (6, 1)])?;
            if count > 31 {
                return Err(bad("too many bits a sample"));
            }
            return Ok(Self { bits: count, exponent: 0 });
        }
        let count = bits.number([(0, 32), (0, 16), (0, 24), (6, 1)])?;
        let exponent = bits.read(4)?.wrapping_add(1);
        let rest = count.checked_sub(exponent).and_then(|v| v.checked_sub(1)).unwrap_or(0);
        if !(2..=8).contains(&exponent) || !(2..=23).contains(&rest) {
            return Err(bad("a kind of number there is none of"));
        }
        Ok(Self { bits: count, exponent })
    }
}

fn skip_name(bits: &mut Bits<'_>) -> Result<(), Error> {
    for _ in 0..bits.number([(0, 0), (4, 0), (5, 16), (10, 48)])? {
        bits.read(8)?;
    }
    Ok(())
}

/// What an extra channel is of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Ink {
    /// Whether colours are mixed with it already.
    Alpha { mixed: bool },
    /// An ink of its own: its red, green and blue, and how much it covers.
    Spot([f32; 4]),
    /// The black of cyan, magenta, yellow and black.
    Black,
    /// Nothing that is shown.
    Other,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Extra {
    pub(crate) ink: Ink,
    pub(crate) depth: Depth,
    /// How often it is halved.
    shift: u32,
}

impl Extra {
    fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        if bits.flag()? {
            return Ok(Self { ink: Ink::Alpha { mixed: false }, depth: Depth::EIGHT, shift: 0 });
        }
        let kind = bits.kind()?;
        let depth = Depth::read(bits)?;
        let shift = bits.number([(0, 0), (0, 3), (0, 4), (3, 1)])?;
        if shift > 3 {
            return Err(bad("an extra channel too small"));
        }
        skip_name(bits)?;
        let ink = match kind {
            0 => Ink::Alpha { mixed: bits.flag()? },
            2 => {
                let mut spot = [0.0; 4];
                bits.halves(&mut spot)?;
                Ink::Spot(spot)
            }
            4 => Ink::Black,
            5 => {
                // (Which way light is filtered through it.)
                bits.number([(0, 1), (2, 0), (4, 3), (8, 19)])?;
                Ink::Other
            }
            1 | 3 | 6 | 15 | 16 => Ink::Other,
            _ => return Err(Error::Unsupported("an extra channel of no known kind")),
        };
        Ok(Self { ink, depth, shift })
    }
}

/// A place in the plane of colours, in millionths.
type Place = (i32, i32);

/// What the colours are, by numbers.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Colour {
    /// There is a profile, that says it instead.
    pub(crate) profile: bool,
    /// 0 is red, green and blue, 1 grey, 2 XYB, 3 something else.
    pub(crate) space: u32,
    pub(crate) white: u32,
    pub(crate) primaries: u32,
    /// The power light is stored as, in ten-millionths, if it is one.
    pub(crate) gamma: Option<u32>,
    pub(crate) transfer: u32,
    /// White, red, green and blue, where the file says itself where they are.
    pub(crate) own: [Place; 4],
}

impl Colour {
    /// sRGB, which a file's colours are unless it says otherwise.
    pub(crate) const SRGB: Self = Self {
        profile: false,
        space: 0,
        white: 1,
        primaries: 1,
        gamma: None,
        transfer: 13,
        own: [(0, 0); 4],
    };

    fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        let mut c = Self::SRGB;
        if bits.flag()? {
            return Ok(c);
        }
        c.profile = bits.flag()?;
        c.space = bits.kind()?;
        if c.space > 3 {
            return Err(bad("colours of no known kind"));
        }
        if c.profile {
            return Ok(c);
        }
        let place = |bits: &mut Bits<'_>| {
            let ways = [(19, 0), (19, 524_288), (20, 1_048_576), (21, 2_097_152)];
            Ok::<_, Error>((signed(bits.number(ways)?), signed(bits.number(ways)?)))
        };
        let [white, inks @ ..] = &mut c.own;
        if c.space != 2 {
            c.white = bits.kind()?;
            if c.white == 2 {
                *white = place(bits)?;
            }
            if c.space != 1 {
                c.primaries = bits.kind()?;
                if c.primaries == 2 {
                    for ink in inks {
                        *ink = place(bits)?;
                    }
                }
            }
            if bits.flag()? {
                c.gamma = Some(bits.read(24)?);
            } else {
                c.transfer = bits.kind()?;
            }
        }
        // (How colours are to be made to fit elsewhere.)
        let intent = bits.kind()?;
        let known = matches!(c.white, 1 | 2 | 10 | 11)
            && matches!(c.primaries, 1 | 2 | 9 | 11)
            && matches!(c.transfer, 1 | 2 | 8 | 13 | 16..=18)
            && c.gamma.is_none_or(|g| (1..=10_000_000).contains(&g));
        if intent > 3 || !known {
            return Err(bad("colours of no known kind"));
        }
        Ok(c)
    }
}

/// How often an animation plays, and whether its frames say what time it is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Clock {
    /// 0 is for ever.
    pub(crate) plays: u32,
    /// So many ticks in so many seconds.
    ticks: (u32, u32),
    coded: bool,
}

impl Clock {
    /// So many ticks in milliseconds, the nearest whole number.
    pub(crate) fn time(&self, count: u32) -> u32 {
        let (ticks, seconds) = (u64::from(self.ticks.0.max(1)), u64::from(self.ticks.1));
        // (32, 10 and 11 bits: less than 64 together.)
        let all = u64::from(count).saturating_mul(seconds).saturating_mul(1000);
        let own = all.saturating_add(ticks / 2).checked_div(ticks).unwrap_or(0);
        u32::try_from(own).unwrap_or(u32::MAX)
    }
}

#[derive(Debug)]
pub(crate) struct Image {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// As Exif has it: 1 is upright.
    pub(crate) orientation: u8,
    pub(crate) preview: Option<(u32, u32)>,
    pub(crate) clock: Option<Clock>,
    pub(crate) depth: Depth,
    pub(crate) extras: Vec<Extra>,
    /// Whether colours are stored as XYB.
    pub(crate) xyb: bool,
    pub(crate) colour: Colour,
    /// The profile as it is packed.
    pub(crate) packed: Vec<u8>,
    /// How bright white is, in candelas a square metre.
    pub(crate) intensity: f32,
    /// From what cones see to light; what was added to it; and how rounded numbers lean to 0.
    pub(crate) opsin: [f32; 9],
    pub(crate) bias: [f32; 3],
    pub(crate) lean: [f32; 4],
    /// How frames are made 2, 4 and 8 times as large.
    pub(crate) larger: [Vec<f32>; 3],
}

impl Image {
    /// Up to where the first frame begins.
    pub(crate) fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        if bits.read(16)? != 0x0aff {
            return Err(bad("not JPEG XL"));
        }
        let (width, height) = image_size(bits)?;
        let mut image = Self {
            width,
            height,
            orientation: 1,
            preview: None,
            clock: None,
            depth: Depth::EIGHT,
            extras: Vec::new(),
            xyb: true,
            colour: Colour::SRGB,
            packed: Vec::new(),
            intensity: 255.0,
            opsin: tables::OPSIN,
            bias: [tables::BIAS; 3],
            lean: tables::LEAN,
            larger: [copy(&tables::UP2)?, copy(&tables::UP4)?, copy(&tables::UP8)?],
        };
        if !bits.flag()? {
            image.read_more(bits)?;
        }
        // How colours come back from XYB, and how frames are made larger.
        if !bits.flag()? {
            if image.xyb && !bits.flag()? {
                bits.halves(&mut image.opsin)?;
                bits.halves(&mut image.bias)?;
                bits.halves(&mut image.lean)?;
            }
            let which = bits.read(3)?;
            for (bit, weights) in [1, 2, 4].into_iter().zip(&mut image.larger) {
                if which & bit != 0 {
                    bits.halves(weights)?;
                }
            }
        }
        if image.colour.profile {
            image.packed = packed_profile(bits)?;
        }
        bits.align()?;
        Ok(image)
    }

    fn read_more(&mut self, bits: &mut Bits<'_>) -> Result<(), Error> {
        let more = bits.flag()?;
        if more {
            self.orientation = byte(bits.read(3)?.wrapping_add(1));
            if bits.flag()? {
                // (The size it is meant to be shown at; those who show it decide.)
                image_size(bits)?;
            }
            if bits.flag()? {
                self.preview = Some(preview_size(bits)?);
            }
            if bits.flag()? {
                let ticks = bits.number([(0, 100), (0, 1000), (10, 1), (30, 1)])?;
                let seconds = bits.number([(0, 1), (0, 1001), (8, 1), (10, 1)])?;
                self.clock = Some(Clock {
                    ticks: (ticks, seconds),
                    plays: bits.number([(0, 0), (3, 0), (16, 0), (32, 0)])?,
                    coded: bits.flag()?,
                });
            }
        }
        self.depth = Depth::read(bits)?;
        // (Whether 16 bits are enough for the numbers on the way: 32 are used always.)
        bits.flag()?;
        let count = bits.number([(0, 0), (0, 1), (4, 2), (12, 1)])?;
        if count > EXTRAS {
            return Err(Error::Unsupported("so many extra channels"));
        }
        for _ in 0..count {
            push(&mut self.extras, Extra::read(bits)?)?;
        }
        self.xyb = bits.flag()?;
        self.colour = Colour::read(bits)?;
        if more && !bits.flag()? {
            self.intensity = bits.half()?;
            if self.intensity <= 0.0 {
                return Err(bad("a white of no light"));
            }
            // (The darkest there is, and how to show it on worse screens.)
            bits.half()?;
            bits.flag()?;
            bits.half()?;
        }
        bits.extensions()
    }

    /// Where the alpha to show is among the extra channels, and whether colours are mixed with it.
    pub(crate) fn alpha(&self) -> Option<(usize, bool)> {
        (0usize..usize::MAX).zip(&self.extras).find_map(|(i, e)| match e.ink {
            Ink::Alpha { mixed } => Some((i, mixed)),
            Ink::Spot(_) | Ink::Black | Ink::Other => None,
        })
    }

    /// Where the black of cyan, magenta, yellow and black is.
    pub(crate) fn black(&self) -> Option<usize> {
        self.extras.iter().position(|e| e.ink == Ink::Black)
    }

    pub(crate) fn is_grey(&self) -> bool {
        self.colour.space == 1
    }
}

fn copy(v: &[f32]) -> Result<Vec<f32>, Error> {
    let mut own = many(v.len(), 0.0)?;
    own.iter_mut().zip(v).for_each(|(slot, v)| *slot = *v);
    Ok(own)
}

/// The colour profile as it is packed: [`crate::icc`] makes one of it.
fn packed_profile(bits: &mut Bits<'_>) -> Result<Vec<u8>, Error> {
    let all = bits.long()?;
    if all > PROFILE {
        return Err(Error::Unsupported("so large a colour profile"));
    }
    bits.work.spend(all.saturating_mul(PROFILE_WORK))?;
    let first = |b: u8| match b {
        b'a'..=b'z' | b'A'..=b'Z' => 0usize,
        b'0'..=b'9' | b'.' | b',' => 1,
        0 => 2,
        1 => 3,
        2..=15 => 4,
        255 => 6,
        241..=254 => 5,
        _ => 7,
    };
    let second = |b: u8| match b {
        b'a'..=b'z' | b'A'..=b'Z' => 0usize,
        b'0'..=b'9' | b'.' | b',' => 1,
        0..=15 => 2,
        241..=255 => 3,
        _ => 4,
    };
    let coding = Coding::read(bits, 41)?;
    let mut numbers = Numbers::new(&coding, bits, 0)?;
    let mut out = Vec::new();
    let (mut last, mut before) = (0u8, 0u8);
    for i in 0..all {
        let own = first(last).wrapping_add(second(before).wrapping_mul(8)).wrapping_add(1);
        let v = byte(numbers.next(bits, if i > 128 { own } else { 0 })?);
        push(&mut out, v)?;
        (before, last) = (last, v);
    }
    numbers.end()?;
    Ok(out)
}

/// What a frame is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Picture,
    /// The low frequencies of one that comes later.
    Low,
    /// Only to be used by others.
    Reference,
    /// A picture that is not to be shown while it loads.
    Quiet,
}

/// How a frame is put over another.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Blend {
    /// 0 replaces, 1 adds, 2 covers, 3 adds as much as alpha says, 4 multiplies.
    pub(crate) mode: u32,
    pub(crate) alpha: usize,
    pub(crate) clamp: bool,
    /// Which of the frames kept is under it.
    pub(crate) source: usize,
}

/// How frames are made smooth where they were rounded.
#[derive(Clone, Debug)]
pub(crate) struct Filter {
    /// Whether they are first sharpened less than they were (named for a Swiss bread), and how much, by the next and
    /// those across, for X, Y and B.
    pub(crate) gaborish: Option<[(f32, f32); 3]>,
    /// How often edges are kept and the rest smoothed.
    pub(crate) passes: u32,
    pub(crate) sharp: [f32; 8],
    pub(crate) scale: [f32; 3],
    pub(crate) quant: f32,
    pub(crate) first: f32,
    pub(crate) last: f32,
    pub(crate) border: f32,
    pub(crate) sigma: f32,
}

#[derive(Debug)]
#[expect(clippy::struct_excessive_bools, reason = "as the header has them")]
pub(crate) struct Frame {
    pub(crate) kind: Kind,
    /// Of whole numbers predicted, not of frequencies.
    pub(crate) modular: bool,
    pub(crate) noise: bool,
    pub(crate) patches: bool,
    pub(crate) splines: bool,
    /// Its low frequencies are a frame before it.
    pub(crate) from_low: bool,
    /// Low frequencies are not to be made smooth.
    pub(crate) rough: bool,
    pub(crate) ycbcr: bool,
    /// How often each colour is halved, across and down.
    pub(crate) halved: [(u32, u32); 3],
    /// By how many halvings blocks are made whole.
    whole: (u32, u32),
    pub(crate) upsampling: u32,
    pub(crate) extra_upsampling: Vec<u32>,
    /// Samples a group has across and down.
    pub(crate) group: usize,
    /// For each pass by how many bits its numbers are shifted, and how small channels are that come after it.
    pub(crate) passes: Vec<(u32, u32)>,
    pub(crate) level: u32,
    pub(crate) origin: (i32, i32),
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// For how many ticks it is shown.
    pub(crate) duration: u32,
    pub(crate) last: bool,
    pub(crate) save: usize,
    pub(crate) before_colours: bool,
    /// How much finer or coarser X and B are than Y.
    pub(crate) scales: (u32, u32),
    pub(crate) filter: Filter,
    /// How the colours are blended, and then each extra channel.
    pub(crate) blends: Vec<Blend>,
    /// Not all of the image, or beyond it.
    pub(crate) partial: bool,
}

fn blending(bits: &mut Bits<'_>, extras: usize, partial: bool) -> Result<Blend, Error> {
    let mut b = Blend { mode: bits.number([(0, 0), (0, 1), (0, 2), (2, 3)])?, ..Blend::default() };
    if b.mode > 4 {
        return Err(bad("a way of blending there is none of"));
    }
    let by_alpha = extras > 0 && matches!(b.mode, 2 | 3);
    if by_alpha {
        b.alpha = size(bits.number([(0, 0), (0, 1), (0, 2), (3, 3)])?);
        if b.alpha >= extras {
            return Err(bad("blending by a channel there is none of"));
        }
    }
    if by_alpha || b.mode == 4 {
        b.clamp = bits.flag()?;
    }
    if b.mode != 0 || partial {
        b.source = size(bits.read(2)?);
    }
    Ok(b)
}

impl Frame {
    pub(crate) fn read(bits: &mut Bits<'_>, image: &Image, preview: bool) -> Result<Self, Error> {
        let whole = image.preview.filter(|_| preview).unwrap_or((image.width, image.height));
        let extras = image.extras.len();
        let mut f = Self {
            kind: Kind::Picture,
            modular: false,
            noise: false,
            patches: false,
            splines: false,
            from_low: false,
            rough: false,
            ycbcr: false,
            halved: [(0, 0); 3],
            whole: (0, 0),
            upsampling: 1,
            extra_upsampling: many(extras, 1)?,
            group: 256,
            passes: many(1, (0, 0))?,
            level: 0,
            origin: (0, 0),
            width: whole.0,
            height: whole.1,
            duration: 0,
            last: true,
            save: 0,
            before_colours: false,
            scales: if image.xyb { (3, 2) } else { (2, 2) },
            filter: Filter::usual(),
            blends: many(extras.saturating_add(1), Blend::default())?,
            partial: false,
        };
        for (slot, e) in f.extra_upsampling.iter_mut().zip(&image.extras) {
            *slot = 1u32.wrapping_shl(e.shift);
        }
        if bits.flag()? {
            return Ok(f);
        }
        f.read_way(bits, image, preview)?;
        if f.kind != Kind::Reference {
            f.read_passes(bits)?;
        }
        f.read_place(bits, whole)?;
        let shown = f.is_shown();
        if shown {
            for b in &mut f.blends {
                *b = blending(bits, extras, f.partial)?;
            }
            if let Some(clock) = image.clock {
                f.duration = bits.number([(0, 0), (0, 1), (8, 0), (32, 0)])?;
                if clock.coded {
                    bits.read(32)?;
                }
            }
        }
        f.last = shown && bits.flag()?;
        if f.kind != Kind::Low && !f.last {
            f.save = size(bits.read(2)?);
        }
        f.before_colours = f.kind == Kind::Low;
        let replaces = f.blends.first().is_none_or(|b| b.mode == 0) && !f.partial;
        if f.kind == Kind::Reference || (shown && f.is_kept() && replaces) {
            f.before_colours = bits.flag()?;
        }
        skip_name(bits)?;
        f.filter.read(bits, f.modular)?;
        bits.extensions()?;
        Ok(f)
    }

    /// How it is stored.
    fn read_way(&mut self, bits: &mut Bits<'_>, image: &Image, preview: bool) -> Result<(), Error> {
        self.kind = match bits.read(2)? {
            0 => Kind::Picture,
            1 => Kind::Low,
            2 => Kind::Reference,
            _ => Kind::Quiet,
        };
        if preview && self.kind != Kind::Picture {
            return Err(bad("a preview that is no picture"));
        }
        self.modular = bits.flag()?;
        let flags = bits.long()?;
        let flag = |bit: u64| flags & bit != 0;
        self.noise = flag(1);
        self.patches = flag(2);
        self.splines = flag(16);
        self.from_low = flag(32);
        self.rough = flag(128);
        self.ycbcr = !image.xyb && bits.flag()?;
        if self.from_low {
            if self.modular {
                return Err(bad("low frequencies of a frame that has none"));
            }
        } else {
            if self.ycbcr {
                self.read_halved(bits)?;
            }
            let ways = [(0, 1), (0, 2), (0, 4), (0, 8)];
            self.upsampling = bits.number(ways)?;
            for (slot, e) in self.extra_upsampling.iter_mut().zip(&image.extras) {
                *slot = bits.number(ways)?.wrapping_shl(e.shift);
                if *slot < self.upsampling || *slot > 8 {
                    return Err(bad("an extra channel's size"));
                }
            }
        }
        self.scales = (2, 2);
        if self.modular {
            self.group = 128usize.wrapping_shl(bits.read(2)?);
        } else if image.xyb {
            self.scales = (bits.read(3)?, bits.read(3)?);
        }
        Ok(())
    }

    /// Which of Cb, Y and Cr have fewer samples: those have most that are not halved as often as others.
    fn read_halved(&mut self, bits: &mut Bits<'_>) -> Result<(), Error> {
        const MORE: [(u32, u32); 4] = [(0, 0), (1, 1), (1, 0), (0, 1)];
        for slot in &mut self.halved {
            *slot = at(&MORE, size(bits.read(2)?));
        }
        let most = self.halved.iter().fold((0, 0), |m, v| (v.0.max(m.0), v.1.max(m.1)));
        self.whole = most;
        self.halved = self.halved.map(|v| (most.0.wrapping_sub(v.0), most.1.wrapping_sub(v.1)));
        Ok(())
    }

    fn read_passes(&mut self, bits: &mut Bits<'_>) -> Result<(), Error> {
        let count = bits.number([(0, 1), (0, 2), (0, 3), (3, 4)])?;
        if count == 1 {
            return Ok(());
        }
        let steps = size(bits.number([(0, 0), (0, 1), (0, 2), (1, 3)])?);
        if steps >= size(count) {
            return Err(bad("more steps than passes"));
        }
        // (Channels an eighth of the size and smaller are in no pass.)
        self.passes = many(size(count), (0, 3))?;
        let last = size(count).wrapping_sub(1);
        for (shift, _) in self.passes.iter_mut().take(last) {
            *shift = bits.read(2)?;
        }
        let mut scales = [0u32; 4];
        for scale in scales.iter_mut().take(steps) {
            *scale = bits.read(2)?;
        }
        for scale in scales.iter().take(steps) {
            let pass = size(bits.number([(0, 0), (0, 1), (0, 2), (3, 0)])?);
            if let Some((_, least)) = self.passes.get_mut(pass) {
                *least = *scale;
            }
        }
        if let Some((_, least)) = self.passes.last_mut() {
            *least = 0;
        }
        let mut before = 3;
        for (_, least) in &mut self.passes {
            *least = before.min(*least);
            before = *least;
        }
        Ok(())
    }

    fn read_place(&mut self, bits: &mut Bits<'_>, whole: (u32, u32)) -> Result<(), Error> {
        if self.kind == Kind::Low {
            self.level = bits.read(2)?.wrapping_add(1);
            return Ok(());
        }
        if !bits.flag()? {
            return Ok(());
        }
        let ways = [(8, 0), (11, 256), (14, 2304), (30, 18_688)];
        if self.is_shown() {
            self.origin = (signed(bits.number(ways)?), signed(bits.number(ways)?));
        }
        (self.width, self.height) = (bits.number(ways)?, bits.number(ways)?);
        if self.width == 0 || self.height == 0 {
            return Err(bad("a frame of no size"));
        }
        let short = |from: i32, own: u32, whole: u32| {
            from > 0 || i64::from(from).wrapping_add(own.into()) < i64::from(whole)
        };
        self.partial = self.is_shown()
            && (short(self.origin.0, self.width, whole.0)
                || short(self.origin.1, self.height, whole.1));
        Ok(())
    }

    /// Whether it is a picture, or part of one.
    pub(crate) fn is_shown(&self) -> bool {
        matches!(self.kind, Kind::Picture | Kind::Quiet)
    }

    /// Whether what there is after it is to be seen, for however long.
    pub(crate) fn is_end(&self) -> bool {
        self.is_shown() && (self.last || self.duration > 0)
    }

    /// Whether later ones may need it.
    pub(crate) fn is_kept(&self) -> bool {
        !self.last && self.kind != Kind::Low && (self.duration == 0 || self.save != 0)
    }

    /// So much of a side, in a frame that is a smaller picture of others.
    pub(crate) fn side(&self, all: u32) -> usize {
        let smaller = 1usize.wrapping_shl(self.level.wrapping_mul(3));
        size(all).div_ceil(smaller.max(1))
    }

    pub(crate) fn grid(&self) -> Grid {
        let one = |all: u32, shift: u32| {
            let own = self.side(all).div_ceil(size(self.upsampling).max(1));
            let eights = own.div_ceil(8usize.wrapping_shl(shift).max(1)).wrapping_shl(shift);
            let groups = |v: usize| v.div_ceil(self.group.max(1));
            (own, groups(own), groups(eights), eights)
        };
        let (across, down) = (one(self.width, self.whole.0), one(self.height, self.whole.1));
        Grid {
            size: (across.0, down.0),
            groups: (across.1, down.1),
            lows: (across.2, down.2),
            blocks: (across.3, down.3),
        }
    }
}

impl Filter {
    fn usual() -> Self {
        let bread = (tables::BREAD_NEXT, tables::BREAD_ACROSS);
        Self {
            gaborish: Some([bread; 3]),
            passes: 2,
            sharp: std::array::from_fn(|i| real_size(i) / 7.0),
            scale: [40.0, 5.0, 3.5],
            quant: 0.46,
            first: 0.9,
            last: 6.5,
            border: 2.0 / 3.0,
            sigma: 1.0,
        }
    }

    fn read(&mut self, bits: &mut Bits<'_>, modular: bool) -> Result<(), Error> {
        if bits.flag()? {
            return Ok(());
        }
        if !bits.flag()? {
            self.gaborish = None;
        } else if bits.flag()? {
            let mut own = [(0.0, 0.0); 3];
            for (next, across) in &mut own {
                (*next, *across) = (bits.half()?, bits.half()?);
                if (1.0 + (*next + *across) * 4.0).abs() < 1e-8 {
                    return Err(bad("a filter that leaves nothing"));
                }
            }
            self.gaborish = Some(own);
        }
        self.passes = bits.read(2)?;
        if self.passes > 0 {
            if !modular && bits.flag()? {
                bits.halves(&mut self.sharp)?;
            }
            if bits.flag()? {
                bits.halves(&mut self.scale)?;
                // (Two that nothing uses.)
                bits.read(32)?;
            }
            if bits.flag()? {
                if !modular {
                    self.quant = bits.half()?;
                }
                self.first = bits.half()?;
                self.last = bits.half()?;
                self.border = bits.half()?;
            }
            if modular {
                self.sigma = bits.half()?;
                if self.sigma < 1e-8 {
                    return Err(bad("a filter too weak"));
                }
            }
        }
        bits.extensions()
    }
}

/// How large a frame is before it is made larger, and how many groups it is in.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Grid {
    pub(crate) size: (usize, usize),
    pub(crate) groups: (usize, usize),
    /// Groups of low frequencies: each is of eight by eight others.
    pub(crate) lows: (usize, usize),
    /// Blocks of eight by eight samples, as many as colours that are halved need.
    pub(crate) blocks: (usize, usize),
}

/// Where the sections of a frame are, and how long.
#[derive(Debug)]
pub(crate) struct Sections {
    places: Vec<(usize, usize)>,
    /// How long all are.
    pub(crate) total: usize,
}

impl Sections {
    /// Read from where the frame's header ended.
    pub(crate) fn read(bits: &mut Bits<'_>, frame: &Frame) -> Result<Self, Error> {
        let grid = frame.grid();
        let all = |(a, b): (usize, usize)| long(a).saturating_mul(long(b));
        let (groups, lows) = (all(grid.groups), all(grid.lows));
        let passes = long(frame.passes.len());
        let count = if groups == 1 && passes == 1 {
            1
        } else {
            groups.saturating_mul(passes).saturating_add(lows).saturating_add(2)
        };
        if count > SECTIONS {
            return Err(bad("too many sections"));
        }
        let count = usize::try_from(count).unwrap_or(usize::MAX);
        let mut moved = None;
        if bits.flag()? {
            let coding = Coding::read(bits, 8)?;
            let mut numbers = Numbers::new(&coding, bits, 0)?;
            moved = Some(order(bits, &mut numbers, count, 0)?);
            numbers.end()?;
        }
        bits.align()?;
        let mut stored = many(count, (0, 0))?;
        let mut total = 0usize;
        for slot in &mut stored {
            let own = size(bits.number([(10, 0), (14, 1024), (22, 17_408), (30, 4_211_712)])?);
            *slot = (total, own);
            total = total.saturating_add(own);
        }
        bits.align()?;
        let places = match moved {
            None => stored,
            Some(order) => {
                let mut places = many(count, (0, 0))?;
                for (slot, &from) in places.iter_mut().zip(&order) {
                    *slot = at(&stored, size(from));
                }
                places
            }
        };
        Ok(Self { places, total })
    }

    /// Whether all is in one.
    pub(crate) fn is_one(&self) -> bool {
        self.places.len() == 1
    }

    /// A section, of the frame's data; as much of it as there is.
    pub(crate) fn get<'a>(&self, data: &'a [u8], which: usize) -> &'a [u8] {
        let (from, own) = at(&self.places, which);
        let rest = data.get(from..).unwrap_or_default();
        rest.get(..own).unwrap_or(rest)
    }
}
