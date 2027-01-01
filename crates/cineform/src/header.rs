//! What a sample says of itself: pairs of a tag and a value, of 16 bits each, between which the bands lie (SMPTE ST 2073-1, 8, and the tags of `GoPro`'s
//! own `cineform-sdk`, which films have in place of the standard's).

use crate::codes::Set;
use crate::{Colour, Error, Info, Kind, Limits};

/// The most channels: red, green, blue and alpha, or the four of a camera's sensor.
pub(crate) const CHANNELS: usize = 4;
/// How many bands a channel has beside the lowest: three of each of three levels; and so many if two pictures are together.
const PAIRED: usize = 16;
/// The bands lie at a multiple of so many bytes.
const WORD: usize = 4;
/// What comes before a level of bands, before a band, and after all of a level.
const PLACES: [u16; 2] = [0x0E0E, 0x0C0C];
/// The tag after which the lowest band comes, and its value.
const LOW: (u16, u16) = (4, 0x0F0F);
/// How many times as wide and as high as its lowest band a channel is.
pub(crate) const LARGER: usize = 8;
/// The smallest lowest band: the transform looks at three numbers at each edge.
const LEAST: usize = 3;

/// A band of differences, as it is stored.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Band<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) step: i32,
    pub(crate) set: Set,
    /// Each number is how far it is from the one before it in its line.
    pub(crate) is_beside: bool,
    /// From which size on numbers are given in another place, and that.
    pub(crate) large: (i32, &'a [u8]),
}

/// A channel: its lowest band, of 16 bits a number, how wide and high that is, and the others.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Channel<'a> {
    pub(crate) low: &'a [u8],
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) bands: [Option<Band<'a>>; PAIRED],
}

/// All that is said before the channels.
#[derive(Debug, Clone, Copy)]
struct Said {
    transform: u16,
    pictures: u16,
    channels: u16,
    width: u16,
    height: u16,
    shown: (u16, u16),
    format: u16,
    depth: u16,
    shifts: Option<u16>,
    colours: u16,
    is_progressive: bool,
    is_second: bool,
}

/// Where in a channel the next thing is, and what was said of the next band.
#[derive(Debug, Clone, Copy)]
struct Next<'a> {
    channel: usize,
    band: u16,
    step: u16,
    set: u16,
    size: Option<usize>,
    /// From where on so many bytes later the large numbers lie, and from which size on they do.
    place: (usize, u32),
    large: (i32, &'a [u8]),
}

/// A sample, with all its bands.
#[derive(Debug)]
pub(crate) struct Header<'a> {
    pub(crate) info: Info,
    pub(crate) channels: [Channel<'a>; CHANNELS],
    pub(crate) count: usize,
    /// How far numbers are shifted up after each level: the three of a picture alone, or the one before the last of a pair's and its last two.
    pub(crate) shifts: [u32; 4],
}

/// What is said of sizes of bands is in 24 bits, of which the upper 8 are in the tag, and counts words.
fn size_of(tag: u16, value: u16) -> usize {
    let words = u32::from(tag & 0xFF).wrapping_shl(16) | u32::from(value);
    usize::try_from(words).unwrap_or(usize::MAX).saturating_mul(WORD)
}

impl Said {
    fn new() -> Self {
        Self {
            transform: 0,
            pictures: 1,
            channels: 3,
            width: 0,
            height: 0,
            shown: (0, 0),
            format: 0,
            depth: 8,
            shifts: None,
            colours: 0,
            is_progressive: false,
            is_second: false,
        }
    }

    fn hear(&mut self, tag: u16, value: u16) {
        match tag {
            10 => self.transform = value,
            11 => self.pictures = value,
            12 => self.channels = value,
            // (Of what kind a picture is: 2 is one that came with the one before it.)
            19 => self.is_second = value == 2,
            20 => self.width = value,
            21 => self.height = value,
            68 => self.is_progressive = value & 1 > 0,
            70 => self.depth = value,
            83 => self.shifts = Some(value),
            84 => self.format = value,
            85 => self.shown.1 = value,
            86 => self.shown.0 = value,
            91 => self.colours = value,
            _ => {}
        }
    }

    fn info(&self) -> Result<Info, Error> {
        let kind = match (self.format, self.channels) {
            (0 | 1, 3) => Kind::Half,
            (3 | 4, 3) => Kind::Rgb,
            (0 | 4, 4) => Kind::Rgba,
            (2, 4) => Kind::Sensor,
            _ => return Err(Error::Unsupported("channels of another kind")),
        };
        if !matches!(self.depth, 8 | 10 | 12) {
            return Err(Error::Corrupt("how many bits a sample has"));
        }
        let pictures = match (self.transform, self.pictures) {
            (0, 1) => 1,
            (2, 2) => 2,
            _ => return Err(Error::Unsupported("another transform")),
        };
        let or = |own: u16, other: u16| if own > 0 && own <= other { own } else { other };
        let (width, height) = (or(self.shown.0, self.width), or(self.shown.1, self.height));
        // (A sensor's are of four pixels each.)
        let by = if kind == Kind::Sensor { 2 } else { 1 };
        let is_colour = matches!(kind, Kind::Half);
        Ok(Info {
            width: u32::from(width).saturating_mul(by),
            height: u32::from(height).saturating_mul(by),
            kind,
            depth: self.depth.max(10).into(),
            pictures,
            is_progressive: self.is_progressive,
            colour: Colour {
                // (1 stands for BT.601, and 4 for black at 16 of 255, which light and colours have anyway.)
                matrix: match (is_colour, self.colours & 3) {
                    (false, _) => 0,
                    (true, 1) => 6,
                    (true, _) => 1,
                },
                is_full: !is_colour && self.colours & 4 == 0,
            },
        })
    }

    /// How far to shift after each level, from the largest picture on.
    fn shifts(&self) -> [u32; 4] {
        let is_pair = self.transform == 2;
        if let Some(all) = self.shifts {
            let one = |place: u32| {
                u32::from(all).wrapping_shr(14u32.wrapping_sub(place.wrapping_mul(2))) & 3
            };
            return if is_pair { [0, one(4), one(5), one(3)] } else { [one(0), one(1), one(2), 0] };
        }
        match (self.depth, is_pair) {
            (12, false) => [0, 2, 2, 0],
            (12, true) => [0, 2, 2, 2],
            _ => [0, 2, 0, 0],
        }
    }
}

/// Where the codes of a band end that does not say how long it is: before the tag that says so, and after it that of the next one or of the end of a
/// level.
fn end_of(data: &[u8]) -> Option<usize> {
    let mut at = 0usize;
    loop {
        let [56, 0, 4, place] = tags(data.get(at..)?)? else {
            at = at.saturating_add(WORD);
            continue;
        };
        if PLACES.contains(&place) {
            return Some(at);
        }
        at = at.saturating_add(WORD);
    }
}

/// Two tags with their values.
fn tags(data: &[u8]) -> Option<[u16; 4]> {
    let (all, _) = data.first_chunk::<8>()?.as_chunks::<2>();
    Some([0, 1, 2, 3].map(|own| all.get(own).copied().map_or(0, u16::from_be_bytes)))
}

/// Whether a sample is only there for the time of a picture that came with the one before.
fn is_second(data: &[u8]) -> bool {
    let mut said = Said::new();
    for own in data.as_chunks::<WORD>().0.iter().take(4) {
        said.hear(u16::from_be_bytes([own[0], own[1]]), u16::from_be_bytes([own[2], own[3]]));
    }
    said.is_second
}

impl<'a> Next<'a> {
    fn new() -> Self {
        Self { channel: 0, band: 0, step: 1, set: 0, size: None, place: (0, 0), large: NONE }
    }

    /// Hears what is said of the next band.
    fn hear(&mut self, (tag, value): (u16, u16), (data, at): (&'a [u8], usize)) {
        match tag {
            51 => self.band = value,
            53 => self.step = value,
            62 => self.channel = value.into(),
            72 => self.set = value,
            74 => {
                let from = usize::try_from(self.place.1).unwrap_or(usize::MAX);
                let own = data.get(self.place.0.saturating_add(from)..).unwrap_or_default();
                self.large = if value > 0 { (value.into(), own) } else { NONE };
            }
            75 => self.place = (at, value.into()),
            76 => self.place.1 |= u32::from(value).wrapping_shl(16),
            0x2000..=0x20FF => self.size = Some(at.saturating_add(size_of(tag, value))),
            _ => {}
        }
    }

    /// The band that comes now, and where it ends.
    fn band(&self, data: &'a [u8], at: usize) -> Result<(Band<'a>, usize), Error> {
        let rest = data.get(at..).unwrap_or_default();
        // (With its size goes the tag after it.)
        let size = self.size.and_then(|end| end.checked_sub(WORD)?.checked_sub(at));
        let size = size.filter(|own| matches!(rest.get(*own..).and_then(tags), Some([56, ..])));
        let size = size.or_else(|| end_of(rest)).unwrap_or(rest.len());
        let set = match self.set & 15 {
            0 => Set::Old,
            1 => Set::Cubic,
            2 => Set::Even,
            _ => return Err(Error::Unsupported("another set of codes")),
        };
        let band = Band {
            data: rest.get(..size).unwrap_or_default(),
            step: self.step.into(),
            set,
            is_beside: self.set & 16 > 0,
            large: self.large,
        };
        Ok((band, at.saturating_add(size)))
    }
}

/// No number is given in another place.
const NONE: (i32, &[u8]) = (i32::MAX, &[]);

impl<'a> Header<'a> {
    /// Reads all tags of a sample, and finds all its bands.
    pub(crate) fn read(data: &'a [u8]) -> Result<Self, Error> {
        if is_second(data) {
            return Err(Error::Second);
        }
        let mut said = Said::new();
        let mut channels = [Channel::default(); CHANNELS];
        let (mut next, mut size) = (Next::new(), (0usize, 0usize));
        let mut at = 0usize;
        while let Some(&[a, b, c, d]) = data.get(at..).and_then(|own| own.first_chunk()) {
            at = at.saturating_add(WORD);
            let (tag, value) = (i16::from_be_bytes([a, b]), u16::from_be_bytes([c, d]));
            // (Less than 0 if it can be passed over.)
            let tag = tag.unsigned_abs();
            said.hear(tag, value);
            next.hear((tag, value), (data, at));
            match tag {
                24 => break,
                27 => size.0 = value.into(),
                28 => size.1 = value.into(),
                35 if value != 16 => return Err(Error::Unsupported("a lowest band of other bits")),
                // A level is counted from its channel, and all of it is there or not.
                55 => {
                    let (band, end) = next.band(data, at)?;
                    let number = usize::from(next.band).checked_sub(1);
                    let channel = channels.get_mut(next.channel);
                    if let Some((own, number)) = channel.zip(number)
                        && let Some(own) = own.bands.get_mut(number)
                    {
                        *own = Some(band);
                    }
                    at = end;
                    next = Next { channel: next.channel, ..Next::new() };
                }
                0x2300..=0x23FF => return Err(Error::Unsupported("a picture that is not coded")),
                0x4000..=0x4FFF => {
                    at = at.saturating_add(usize::from(value).saturating_mul(WORD));
                }
                0x6000..=0x6FFF => at = at.saturating_add(size_of(tag, value)),
                _ => {}
            }
            if (tag, value) == LOW {
                let (width, height) = size;
                let long = width.saturating_mul(height).saturating_mul(2);
                let low = data.get(at..).unwrap_or_default();
                if let Some(own) = channels.get_mut(next.channel) {
                    let low = low.get(..long).unwrap_or(low);
                    *own = Channel { low, width, height, ..*own };
                }
                at = at.saturating_add(long.div_ceil(WORD).saturating_mul(WORD));
                next = Next { channel: next.channel, ..Next::new() };
            }
        }
        if said.width == 0 || said.height == 0 {
            // (Pairs do not say how large they are: only their bands do.)
            let all = [channels[0].width, channels[0].height].map(|own| own.saturating_mul(LARGER));
            [said.width, said.height] = all.map(|own| u16::try_from(own).unwrap_or(u16::MAX));
        }
        if said.width == 0 || said.height == 0 {
            return Err(Error::Truncated);
        }
        let count = usize::from(said.channels);
        let own = Self { info: said.info()?, channels, count, shifts: said.shifts() };
        own.fits()?;
        Ok(own)
    }

    /// How wide and high what is shown of a channel is.
    pub(crate) fn shown(&self, channel: usize) -> (usize, usize) {
        let size = |own: u32| usize::try_from(own).unwrap_or(usize::MAX);
        let (width, height) = (size(self.info.width), size(self.info.height));
        match self.info.kind {
            Kind::Half if channel > 0 => (width.div_ceil(2), height),
            Kind::Half | Kind::Rgb | Kind::Rgba => (width, height),
            Kind::Sensor => (width.div_ceil(2), height.div_ceil(2)),
        }
    }

    /// Whether the channels are as large as the picture, and no larger than they have to be.
    fn fits(&self) -> Result<(), Error> {
        for (number, own) in (0..self.count).zip(&self.channels) {
            let (width, height) = self.shown(number);
            let has = |own: usize, wanted: usize| {
                let all = own.saturating_mul(LARGER);
                // (Programs fill up to 16 of light, and of Avid's old ones to 64.)
                own >= LEAST && all >= wanted && all <= wanted.saturating_add(128)
            };
            if own.width == 0 {
                return Err(Error::Truncated);
            }
            if !has(own.width, width) || !has(own.height, height) {
                return Err(Error::Corrupt("a band of another size than the picture's"));
            }
        }
        Ok(())
    }

    pub(crate) fn check(&self, limits: Limits) -> Result<(), Error> {
        let Info { width, height, .. } = self.info;
        let pixels = u64::from(width).saturating_mul(height.into());
        if width.max(height) > limits.max_side || pixels > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(())
    }
}
