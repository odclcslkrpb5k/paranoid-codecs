//! What a file is made of: properties, each with a number and a length, and places where layers are.

use crate::{Error, Meter, push};

/// Units of work a property, and a layer.
const PROPERTY_WORK: u64 = 8;
const LAYER_WORK: u64 = 64;
/// The most properties one thing may have.
const MAX_PROPERTIES: usize = 4096;
/// The first version whose places have eight bytes, and whose numbers of several have the first byte first.
const WIDE: u32 = 11;
const ORDERED: u32 = 12;
/// The first that may have effects on layers.
const EFFECTS: u32 = 20;

/// How a sample is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Number {
    Byte,
    Word,
    Long,
    Half,
    Float,
    Double,
}

impl Number {
    pub(crate) fn bytes(self) -> usize {
        match self {
            Self::Byte => 1,
            Self::Word | Self::Half => 2,
            Self::Long | Self::Float => 4,
            Self::Double => 8,
        }
    }
}

/// How a tile is packed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Packing {
    None,
    Runs,
    Zlib,
}

/// What a layer's pixels are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Colours {
    Rgb,
    Grey,
    Indexed,
}

/// Where a layer is put together with what is under it, or its mode worked out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Space {
    /// As light.
    Linear,
    /// As it is stored in sRGB, about as it is seen.
    Seen,
    /// CIE Lab.
    Lab,
}

/// What is left of a layer and of what is under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keep {
    Both,
    Under,
    Layer,
    /// Only where both are.
    Common,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Layer {
    pub(crate) size: (u32, u32),
    pub(crate) at: (i32, i32),
    pub(crate) colours: Colours,
    pub(crate) alpha: bool,
    /// Nothing if it is hidden.
    pub(crate) opacity: f32,
    pub(crate) mode: u32,
    pub(crate) blend: Space,
    pub(crate) composite: Space,
    pub(crate) keep: Keep,
    pub(crate) group: bool,
    /// Something is done to it that is not done here.
    pub(crate) effects: bool,
    /// Where its pixels are said to be, and its mask's if it is to be used.
    pub(crate) pixels: usize,
    pub(crate) mask: Option<usize>,
    /// How deep it is in groups; and the first after it and all that is in it.
    level: usize,
    pub(crate) end: usize,
}

pub(crate) struct Document<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) size: (u32, u32),
    pub(crate) number: Number,
    /// Colours are stored as they are seen, not as light.
    pub(crate) seen: bool,
    pub(crate) packing: Packing,
    version: u32,
    pub(crate) palette: &'a [u8],
    pub(crate) icc: Option<&'a [u8]>,
    /// The first on top, each group before what is in it.
    pub(crate) layers: Vec<Layer>,
    /// Whether the list of layers was all there.
    pub(crate) whole: bool,
}

/// Reads one thing after the other.
#[derive(Clone, Copy)]
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    wide: bool,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8], at: usize, wide: bool) -> Self {
        Self { data, at, wide }
    }

    pub(crate) fn long(&mut self) -> Option<u32> {
        let four = self.data.get(self.at..)?.first_chunk::<4>()?;
        self.at = self.at.saturating_add(4);
        Some(u32::from_be_bytes(*four))
    }

    pub(crate) fn at(&self) -> usize {
        self.at
    }

    fn len(&mut self) -> Option<usize> {
        usize::try_from(self.long()?).ok()
    }

    /// A place in the file.
    pub(crate) fn place(&mut self) -> Option<usize> {
        if !self.wide {
            return self.len();
        }
        let eight = self.data.get(self.at..)?.first_chunk::<8>()?;
        self.at = self.at.saturating_add(8);
        Some(usize::try_from(u64::from_be_bytes(*eight)).unwrap_or(usize::MAX))
    }

    fn bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(len)?;
        let own = self.data.get(self.at..end)?;
        self.at = end;
        Some(own)
    }

    /// The next property: its number and what it is; `None` after the last.
    fn property(&mut self) -> Option<(u32, &'a [u8])> {
        let (number, len) = (self.long()?, self.len()?);
        if number == 0 { None } else { Some((number, self.bytes(len)?)) }
    }
}

fn long(data: &[u8], at: usize) -> Option<u32> {
    Reader::new(data, at, false).long()
}

fn signed(data: &[u8], at: usize) -> Option<i32> {
    long(data, at).map(u32::cast_signed)
}

/// A mode's own ways, where a file says nothing of them: what GIMP writes for it.
fn ways(mode: u32) -> (Space, Space, Keep) {
    match mode {
        // Those from before 2.10.
        0..=2 => (Space::Seen, Space::Seen, Keep::Both),
        3..=22 => (Space::Seen, Space::Seen, Keep::Under),
        24..=27 => (Space::Lab, Space::Linear, Keep::Under),
        28 | 29 | 58..=63 => (Space::Linear, Space::Linear, Keep::Both),
        30 | 33 | 34 | 41 | 54..=57 => (Space::Linear, Space::Linear, Keep::Under),
        _ => (Space::Seen, Space::Linear, Keep::Under),
    }
}

/// A space by its number, which is less than nothing where GIMP chose it and not the one who drew.
fn space(value: Option<i32>, own: Space) -> Space {
    match value.map(i32::unsigned_abs) {
        Some(1) => Space::Linear,
        Some(2 | 4) => Space::Seen,
        Some(3) => Space::Lab,
        _ => own,
    }
}

impl<'a> Document<'a> {
    /// Whether places have eight bytes.
    pub(crate) fn wide(&self) -> bool {
        self.version >= WIDE
    }

    /// Whether a layer that is seen has to do with sRGB's curve pixel by pixel. (Bytes have a table of their own.)
    pub(crate) fn needs_curves(&self) -> bool {
        let words = self.seen && self.number != Number::Byte;
        let both = |own: &Layer| own.blend == Space::Seen || own.composite == Space::Seen;
        self.layers.iter().any(|own| own.opacity > 0.0 && (words || both(own)))
    }

    /// How many groups a layer is in, at most.
    pub(crate) fn depth(&self) -> usize {
        self.layers.iter().map(|layer| layer.level).max().unwrap_or(0)
    }

    /// Whether numbers of several bytes have the first first.
    pub(crate) fn ordered(&self) -> bool {
        self.version >= ORDERED
    }

    pub(crate) fn read(data: &'a [u8], meter: &mut Meter) -> Result<Self, Error> {
        /// What each begins with, before its version.
        const MARK: &[u8] = b"gimp xcf ";
        let Some((head, _)) = data.split_first_chunk::<14>() else {
            let short = data.starts_with(MARK) || MARK.starts_with(data);
            return Err(if short {
                Error::Truncated
            } else {
                Error::Corrupt("it does not begin as one")
            });
        };
        let version = match head.strip_prefix(MARK) {
            Some(b"file\0") => 0,
            Some(&[b'v', a @ b'0'..=b'9', b @ b'0'..=b'9', c @ b'0'..=b'9', 0]) => {
                [a, b, c].iter().fold(0u32, |all, &digit| {
                    all.wrapping_mul(10).wrapping_add(u32::from(digit.wrapping_sub(b'0')))
                })
            }
            _ => return Err(Error::Corrupt("it does not begin as one")),
        };
        let wide = version >= WIDE;
        let mut reader = Reader::new(data, 14, wide);
        let mut next = || reader.long().ok_or(Error::Truncated);
        let size = (next()?, next()?);
        if next()? > 2 {
            return Err(Error::Corrupt("colours of no kind there is"));
        }
        let precision = if version >= 4 { next()? } else { 150 };
        let (number, seen) = Self::precision(version, precision)
            .ok_or(Error::Unsupported("samples of a kind that is not known"))?;
        let mut own = Self {
            data,
            size,
            number,
            seen,
            packing: Packing::None,
            version,
            palette: &[],
            icc: None,
            layers: Vec::new(),
            whole: true,
        };
        for _ in 0..MAX_PROPERTIES {
            meter.spend(PROPERTY_WORK)?;
            let Some((property, inside)) = reader.property() else { break };
            match property {
                // (After how many it has.)
                1 => own.palette = inside.get(4..).unwrap_or_default(),
                17 => {
                    own.packing = match inside.first() {
                        Some(0) => Packing::None,
                        Some(1) => Packing::Runs,
                        Some(2) => Packing::Zlib,
                        _ => return Err(Error::Unsupported("a packing that is not known")),
                    }
                }
                21 => own.icc = own.icc.or(Self::profile(inside, meter)?),
                _ => {}
            }
        }
        own.whole = false;
        let mut lost = false;
        while let Some(at) = reader.place() {
            if at == 0 {
                own.whole = true;
                break;
            }
            meter.spend(LAYER_WORK)?;
            match Self::layer(Reader::new(data, at, wide), version, meter)? {
                Some(layer) => push(&mut own.layers, layer)?,
                // (One that cannot be read is left out.)
                None => lost = true,
            }
        }
        own.whole &= !lost;
        own.nest();
        Ok(own)
    }

    /// What numbers the samples of a file are, and whether colours are as they are seen.
    fn precision(version: u32, precision: u32) -> Option<(Number, bool)> {
        // (Two versions of the time in between had numbers of their own.)
        if version == 4 {
            return match precision {
                0 => Some((Number::Byte, true)),
                1 => Some((Number::Word, true)),
                2 => Some((Number::Long, false)),
                3 => Some((Number::Half, false)),
                4 => Some((Number::Float, false)),
                _ => None,
            };
        }
        let seen = match precision.checked_rem(100)? {
            0 => false,
            50 | 75 => true,
            _ => return None,
        };
        let number = match (precision / 100, version) {
            (1, _) => Number::Byte,
            (2, _) => Number::Word,
            (3, _) => Number::Long,
            (4, 5 | 6) | (5, 7..) => Number::Half,
            (5, 5 | 6) | (6, 7..) => Number::Float,
            (7, 7..) => Number::Double,
            _ => return None,
        };
        Some((number, seen))
    }

    /// The colour profile among what a file has with names.
    fn profile(all: &'a [u8], meter: &mut Meter) -> Result<Option<&'a [u8]>, Error> {
        let mut reader = Reader::new(all, 0, false);
        for _ in 0..MAX_PROPERTIES {
            meter.spend(PROPERTY_WORK)?;
            let mut next = || {
                let len = reader.len()?;
                let name = reader.bytes(len)?;
                reader.long()?;
                let len = reader.len()?;
                Some((name, reader.bytes(len)?))
            };
            let Some((name, inside)) = next() else { break };
            if name == b"icc-profile\0" && !inside.is_empty() {
                return Ok(Some(inside));
            }
        }
        Ok(None)
    }

    fn layer(
        mut reader: Reader<'a>,
        version: u32,
        meter: &mut Meter,
    ) -> Result<Option<Layer>, Error> {
        let mut head = || {
            let (width, height, kind, name) =
                (reader.long()?, reader.long()?, reader.long()?, reader.len()?);
            reader.bytes(name)?;
            Some((width, height, kind))
        };
        let Some((width, height, kind)) = head() else { return Ok(None) };
        let (colours, alpha) = match kind {
            0 | 1 => (Colours::Rgb, kind == 1),
            2 | 3 => (Colours::Grey, kind == 3),
            4 | 5 => (Colours::Indexed, kind == 5),
            _ => return Ok(None),
        };
        let mut layer = Layer {
            size: (width, height),
            at: (0, 0),
            colours,
            alpha,
            opacity: 1.0,
            mode: 0,
            blend: Space::Seen,
            composite: Space::Seen,
            keep: Keep::Both,
            group: false,
            effects: false,
            pixels: 0,
            mask: None,
            level: 0,
            end: 0,
        };
        let (mut blend, mut composite, mut keep) = (None, None, None);
        let (mut masked, mut hidden) = (false, false);
        let mut exact = false;
        for _ in 0..MAX_PROPERTIES {
            meter.spend(PROPERTY_WORK)?;
            let Some((property, inside)) = reader.property() else { break };
            let value = long(inside, 0);
            match property {
                6 if !exact => {
                    let v = value.unwrap_or(255).min(255);
                    layer.opacity = f32::from(u8::try_from(v).unwrap_or(255)) / 255.0;
                }
                // (The same again, more exactly.)
                33 => {
                    exact = true;
                    let v = f32::from_bits(value.unwrap_or(0));
                    layer.opacity = if v >= 0.0 { v.min(1.0) } else { 0.0 };
                }
                7 => layer.mode = value.unwrap_or(0),
                8 => hidden = value == Some(0),
                11 => masked = value != Some(0),
                15 => layer.at = (signed(inside, 0).unwrap_or(0), signed(inside, 4).unwrap_or(0)),
                29 => layer.group = true,
                // Which of each group it is, from the outermost on.
                30 => layer.level = (inside.len() / 4).saturating_sub(1),
                35 => keep = signed(inside, 0),
                36 => composite = signed(inside, 0),
                37 => blend = signed(inside, 0),
                _ => {}
            }
        }
        if hidden {
            layer.opacity = 0.0;
        }
        let own = ways(layer.mode);
        layer.blend = space(blend, own.0);
        layer.composite = space(composite, own.1);
        layer.keep = match keep.map(i32::unsigned_abs) {
            Some(1) => Keep::Both,
            Some(2) => Keep::Under,
            Some(3) => Keep::Layer,
            Some(4) => Keep::Common,
            _ => own.2,
        };
        layer.pixels = reader.place().unwrap_or(0);
        let mask = reader.place().filter(|&at| at > 0 && masked);
        layer.effects = version >= EFFECTS && reader.place().is_some_and(|at| at > 0);
        if let Some(at) = mask {
            // (Its size, its name and more of its own come before its pixels.)
            layer.mask = Some(Self::channel(Reader { at, ..reader }, meter)?.unwrap_or(0));
        }
        Ok(Some(layer))
    }

    /// Where a mask's pixels are said to be.
    fn channel(mut reader: Reader<'a>, meter: &mut Meter) -> Result<Option<usize>, Error> {
        let mut head = || {
            let (_, _, name) = (reader.long()?, reader.long()?, reader.len()?);
            reader.bytes(name)
        };
        if head().is_none() {
            return Ok(None);
        }
        for _ in 0..MAX_PROPERTIES {
            meter.spend(PROPERTY_WORK)?;
            if reader.property().is_none() {
                break;
            }
        }
        Ok(reader.place())
    }

    /// Finds where each group ends. (One is no deeper than the group before it lets it be.)
    fn nest(&mut self) {
        let mut most = 0usize;
        for layer in &mut self.layers {
            layer.level = layer.level.min(most);
            most = if layer.group { layer.level.saturating_add(1) } else { layer.level };
        }
        for i in (0..self.layers.len()).rev() {
            // From one to the next beside it, each of which knows where it ends.
            let Some(level) = self.layers.get(i).map(|layer| layer.level) else { continue };
            let mut end = i.saturating_add(1);
            while let Some(next) = self.layers.get(end).filter(|next| next.level > level) {
                end = next.end;
            }
            if let Some(layer) = self.layers.get_mut(i) {
                layer.end = end;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Keep, Space, space, ways};

    #[test]
    fn a_layer_is_put_as_its_mode_is_unless_it_says_how() {
        // Those from before 2.10 are all in colours as they are stored; the same modes of today are put together in light.
        for mode in 3..=22 {
            assert_eq!(ways(mode), (Space::Seen, Space::Seen, Keep::Under), "{mode}");
        }
        assert_eq!(ways(23), (Space::Seen, Space::Linear, Keep::Under));
        // (Less than nothing is what GIMP chose by itself.)
        for (said, wanted) in [
            (None, Space::Linear),
            (Some(0), Space::Linear),
            (Some(2), Space::Seen),
            (Some(-2), Space::Seen),
            (Some(3), Space::Lab),
            (Some(4), Space::Seen),
            (Some(5), Space::Linear),
        ] {
            assert_eq!(space(said, Space::Linear), wanted, "{said:?}");
        }
        assert_eq!(space(Some(-1), Space::Lab), Space::Linear);
    }
}
