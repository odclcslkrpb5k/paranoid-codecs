//! WOFF2: all tables as one Brotli stream, outlines and metrics taken apart before (§4 and §5).

use crate::glyphs::{self, Loca};
use crate::sfnt::Sfnt;
use crate::{Bytes, Error, Meter};

/// Work for an entry of the directory, which may be a table with nothing in it.
const ENTRY_WORK: u64 = 200;

/// The table of outlines, which WOFF2 may take apart (§5.1).
const GLYF: [u8; 4] = *b"glyf";
/// Where each outline begins: made anew with the outlines (§5.3).
const LOCA: [u8; 4] = *b"loca";
/// How wide each outline is and how far in it begins, some of which WOFF2 may leave out (§5.4).
const HMTX: [u8; 4] = *b"hmtx";

/// The names that an entry can give by a number (§4.1). 63 is any other.
const KNOWN: [&[u8; 4]; 63] = [
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm",
    b"glyf", b"loca", b"prep", b"CFF ", b"VORG", b"EBDT", b"EBLC", b"gasp", b"hdmx", b"kern",
    b"LTSH", b"PCLT", b"VDMX", b"vhea", b"vmtx", b"BASE", b"GDEF", b"GPOS", b"GSUB", b"EBSC",
    b"JSTF", b"MATH", b"CBDT", b"CBLC", b"COLR", b"CPAL", b"SVG ", b"sbix", b"acnt", b"avar",
    b"bdat", b"bloc", b"bsln", b"cvar", b"fdsc", b"feat", b"fmtx", b"fvar", b"gvar", b"hsty",
    b"just", b"lcar", b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat",
    b"Gloc", b"Feat", b"Sill",
];

/// A table as the directory has it.
#[derive(Clone, Copy)]
struct Entry {
    tag: [u8; 4],
    is_changed: bool,
    /// How long the table was, and how much of the stream is its.
    plain: usize,
    length: usize,
}

impl Bytes<'_> {
    /// A number in groups of seven bits (`UIntBase128`).
    fn base128(&mut self) -> Result<usize, Error> {
        let mut number = 0u32;
        for i in 0..5 {
            let byte = self.u8()?;
            // No group that says nothing may come first, nor may bits be lost.
            if (i == 0 && byte == 0x80) || number & 0xFE00_0000 != 0 {
                break;
            }
            number = number.wrapping_shl(7) | u32::from(byte & 0x7F);
            if byte & 0x80 == 0 {
                return Ok(crate::size(number));
            }
        }
        Err(Error::Wrong("a length is not one"))
    }

    fn entry(&mut self) -> Result<Entry, Error> {
        let flags = self.u8()?;
        let tag = match KNOWN.get(usize::from(flags & 63)) {
            Some(tag) => **tag,
            None => self.array()?,
        };
        let plain = self.base128()?;
        // How a table was changed: outlines and their places may be left as they are, as number 3.
        let is_changed = match (tag, flags >> 6) {
            (GLYF | LOCA, 0) | (HMTX, 1) => true,
            (GLYF | LOCA, 3) => false,
            (GLYF | LOCA, _) => {
                return Err(Error::Wrong("a table is changed in a way nobody knows"));
            }
            (_, 0) => false,
            _ => return Err(Error::Wrong("a table is changed in a way nobody knows")),
        };
        let length = if is_changed { self.base128()? } else { plain };
        Ok(Entry { tag, is_changed, plain, length })
    }
}

/// `head` is what follows the first four bytes of the file.
pub(crate) fn unpack(
    mut head: Bytes<'_>,
    max: usize,
    meter: &mut Meter<'_>,
) -> Result<Vec<u8>, Error> {
    /// What is read of the file up to its length, and that.
    const READ: usize = 12;
    let flavour = head.u32()?;
    if flavour == u32::from_be_bytes(*b"ttcf") {
        return Err(Error::Collection);
    }
    // What stands behind the font is none of it, but nothing may be missing.
    if head.length()? > head.0.len().saturating_add(READ) {
        return Err(Error::Cut);
    }
    let count = head.u16()?;
    // Reserved, and the font's size as it was, which nobody may go by.
    head.take(2 + 4)?;
    let packed = head.length()?;
    // Versions; where notes and private things are.
    head.take(4 + 12 + 8)?;
    let mut entries: Vec<Entry> = Vec::new();
    entries.try_reserve_exact(count.into()).map_err(|_e| Error::OutOfMemory)?;
    let mut whole = 0usize;
    for _ in 0..count {
        meter.spend(ENTRY_WORK)?;
        let entry = head.entry()?;
        whole = whole.saturating_add(entry.length);
        entries.push(entry);
    }
    if whole > max {
        return Err(Error::TooLarge);
    }
    let packed = head.take(packed)?;
    meter.bytes(whole.saturating_add(packed.len()))?;
    let mut work = 0;
    let stream = paranoid_brotli::decode_metered(packed, whole, meter.left, &mut work);
    meter.spend(work)?;
    if stream.problem.is_some() || stream.data.len() != whole {
        return Err(Error::Wrong("the tables do not unpack to their size"));
    }
    build(flavour, count, &entries, Bytes(&stream.data), max, meter)
}

fn build(
    flavour: u32,
    count: u16,
    entries: &[Entry],
    mut stream: Bytes<'_>,
    max: usize,
    meter: &mut Meter<'_>,
) -> Result<Vec<u8>, Error> {
    let mut font = Sfnt::new(flavour, count, max)?;
    // The places of outlines that were put together, until their table comes; and metrics that wait for all others.
    let mut loca: Option<Loca> = None;
    let mut is_long = None;
    let mut metrics = None;
    for entry in entries {
        let data = stream.take(entry.length)?;
        if entry.is_changed && entry.tag == HMTX {
            metrics = Some(data);
            continue;
        }
        font.begin(entry.tag)?;
        if !entry.is_changed {
            if entry.tag == LOCA && loca.is_some() {
                return Err(Error::Wrong("outlines were changed, and their places not"));
            }
            meter.bytes(data.len())?;
            font.write(data)?;
        } else if entry.tag == GLYF {
            loca = Some(glyphs::outlines(Bytes(data), &mut font, meter)?);
        } else {
            let places = loca.take().ok_or(Error::Wrong("places of outlines without them"))?;
            if !data.is_empty() || entry.plain != places.plain() {
                return Err(Error::Wrong("the places of outlines are too many or too few"));
            }
            is_long = Some(places.write(&mut font, meter)?);
        }
    }
    if loca.is_some() {
        return Err(Error::Wrong("outlines without their places"));
    }
    if let Some(data) = metrics {
        font.begin(HMTX)?;
        glyphs::metrics(Bytes(data), is_long, &mut font, meter)?;
    }
    if let Some(is_long) = is_long {
        /// Where `head` says how places of outlines are written (`indexToLocFormat`).
        const FORMAT: usize = 50;
        font.end_table()?;
        font.set(*b"head", FORMAT, &u16::from(is_long).to_be_bytes())?;
    }
    font.finish(meter)
}
