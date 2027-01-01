//! The file's structure: its header, its chain of directories (IFDs), and their fields (TIFF 6.0 §2,
//! and `BigTIFF`), read without trusting any offset or count.

use crate::{Error, Meter};

/// Units of work a directory entry: its tag looked at.
const ENTRY_WORK: u64 = 4;
/// Units of work a directory, however few its entries.
const DIRECTORY_WORK: u64 = 64;
/// The most directories followed: far past any real file's pages. A chain that loops ends here.
const MAX_DIRECTORIES: u32 = 4096;

/// How the file writes numbers.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Order {
    little: bool,
}

impl Order {
    pub(crate) fn u16(self, b: [u8; 2]) -> u16 {
        if self.little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) }
    }

    /// `v` as the file writes it.
    pub(crate) fn bytes(self, v: u16) -> [u8; 2] {
        if self.little { v.to_le_bytes() } else { v.to_be_bytes() }
    }

    pub(crate) fn is_little(self) -> bool {
        self.little
    }

    /// `v` as the file writes it.
    pub(crate) fn long(self, v: u32) -> [u8; 4] {
        if self.little { v.to_le_bytes() } else { v.to_be_bytes() }
    }

    fn u32(self, b: [u8; 4]) -> u32 {
        if self.little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) }
    }

    fn u64(self, b: [u8; 8]) -> u64 {
        if self.little { u64::from_le_bytes(b) } else { u64::from_be_bytes(b) }
    }
}

/// The `N` bytes at `at`.
fn bytes<const N: usize>(data: &[u8], at: usize) -> Option<[u8; N]> {
    data.get(at..)?.first_chunk::<N>().copied()
}

/// A field's values, where they lie in the file: as many as its count says, or as the file holds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Field<'a> {
    data: &'a [u8],
    /// Bytes a value.
    size: usize,
    order: Order,
}

impl<'a> Field<'a> {
    /// The values there are.
    pub(crate) fn len(&self) -> usize {
        self.data.len().checked_div(self.size).unwrap_or(0)
    }

    /// Value `i`, for the unsigned integer types.
    pub(crate) fn get(&self, i: usize) -> Option<u64> {
        let at = i.checked_mul(self.size)?;
        match self.size {
            1 => self.data.get(at).map(|&b| u64::from(b)),
            2 => bytes(self.data, at).map(|b| u64::from(self.order.u16(b))),
            4 => bytes(self.data, at).map(|b| u64::from(self.order.u32(b))),
            _ => bytes(self.data, at).map(|b| self.order.u64(b)),
        }
    }

    /// Value `i` of a RATIONAL field: numerator and denominator.
    pub(crate) fn rational(&self, i: usize) -> Option<(u32, u32)> {
        let at = i.checked_mul(8)?;
        let above = bytes(self.data, at)?;
        Some((self.order.u32(above), self.order.u32(bytes(self.data, at.checked_add(4)?)?)))
    }

    /// The bytes as they are (`BYTE` and `UNDEFINED` fields).
    pub(crate) fn raw(&self) -> &'a [u8] {
        self.data
    }
}

/// The fields this decoder reads, by the names TIFF 6.0 gives them.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Fields<'a> {
    pub(crate) new_subfile_type: Option<Field<'a>>,
    pub(crate) width: Option<Field<'a>>,
    pub(crate) length: Option<Field<'a>>,
    pub(crate) bits: Option<Field<'a>>,
    pub(crate) compression: Option<Field<'a>>,
    pub(crate) photometric: Option<Field<'a>>,
    pub(crate) fill_order: Option<Field<'a>>,
    pub(crate) strip_offsets: Option<Field<'a>>,
    pub(crate) orientation: Option<Field<'a>>,
    pub(crate) samples: Option<Field<'a>>,
    pub(crate) rows_per_strip: Option<Field<'a>>,
    pub(crate) strip_byte_counts: Option<Field<'a>>,
    pub(crate) x_resolution: Option<Field<'a>>,
    pub(crate) y_resolution: Option<Field<'a>>,
    pub(crate) planar: Option<Field<'a>>,
    pub(crate) t4_options: Option<Field<'a>>,
    pub(crate) resolution_unit: Option<Field<'a>>,
    pub(crate) predictor: Option<Field<'a>>,
    pub(crate) color_map: Option<Field<'a>>,
    pub(crate) tile_width: Option<Field<'a>>,
    pub(crate) tile_length: Option<Field<'a>>,
    pub(crate) tile_offsets: Option<Field<'a>>,
    pub(crate) tile_byte_counts: Option<Field<'a>>,
    pub(crate) ink_set: Option<Field<'a>>,
    pub(crate) extra_samples: Option<Field<'a>>,
    pub(crate) sample_format: Option<Field<'a>>,
    pub(crate) jpeg_tables: Option<Field<'a>>,
    pub(crate) ycbcr_coefficients: Option<Field<'a>>,
    pub(crate) ycbcr_subsampling: Option<Field<'a>>,
    pub(crate) reference_black_white: Option<Field<'a>>,
    pub(crate) xmp: Option<Field<'a>>,
    pub(crate) icc: Option<Field<'a>>,
}

impl<'a> Fields<'a> {
    /// The place of `tag`'s field, if it is one of those read, and whether it holds rationals.
    fn slot(&mut self, tag: u16) -> Option<(&mut Option<Field<'a>>, bool)> {
        Some(match tag {
            254 => (&mut self.new_subfile_type, false),
            256 => (&mut self.width, false),
            257 => (&mut self.length, false),
            258 => (&mut self.bits, false),
            259 => (&mut self.compression, false),
            262 => (&mut self.photometric, false),
            266 => (&mut self.fill_order, false),
            273 => (&mut self.strip_offsets, false),
            274 => (&mut self.orientation, false),
            277 => (&mut self.samples, false),
            278 => (&mut self.rows_per_strip, false),
            279 => (&mut self.strip_byte_counts, false),
            282 => (&mut self.x_resolution, true),
            283 => (&mut self.y_resolution, true),
            284 => (&mut self.planar, false),
            292 => (&mut self.t4_options, false),
            296 => (&mut self.resolution_unit, false),
            317 => (&mut self.predictor, false),
            320 => (&mut self.color_map, false),
            322 => (&mut self.tile_width, false),
            323 => (&mut self.tile_length, false),
            324 => (&mut self.tile_offsets, false),
            325 => (&mut self.tile_byte_counts, false),
            332 => (&mut self.ink_set, false),
            338 => (&mut self.extra_samples, false),
            339 => (&mut self.sample_format, false),
            347 => (&mut self.jpeg_tables, false),
            529 => (&mut self.ycbcr_coefficients, true),
            530 => (&mut self.ycbcr_subsampling, false),
            532 => (&mut self.reference_black_white, true),
            700 => (&mut self.xmp, false),
            34675 => (&mut self.icc, false),
            _ => return None,
        })
    }
}

/// Bytes a value of field type `kind`, for the types read: unsigned integers (BYTE, SHORT, LONG,
/// LONG8, IFD, IFD8), UNDEFINED, and RATIONAL when `rational`.
fn value_size(kind: u16, rational: bool) -> Option<usize> {
    match (kind, rational) {
        (1 | 7, false) => Some(1),
        (3, false) => Some(2),
        (4 | 13, false) => Some(4),
        (16 | 18, false) | (5, true) => Some(8),
        _ => None,
    }
}

/// The file's header, read.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Header {
    pub(crate) order: Order,
    /// `BigTIFF`: 8-byte counts and offsets.
    big: bool,
    first: u64,
}

fn header(data: &[u8]) -> Result<Header, Error> {
    let order = match data.first_chunk::<2>() {
        Some(b"II") => Order { little: true },
        Some(b"MM") => Order { little: false },
        Some(_) => return Err(Error::Corrupt("not a TIFF signature")),
        None => return Err(Error::Truncated),
    };
    match bytes(data, 2).map(|b| order.u16(b)) {
        Some(42) => {
            let first = bytes(data, 4).map(|b| u64::from(order.u32(b))).ok_or(Error::Truncated)?;
            Ok(Header { order, big: false, first })
        }
        // BigTIFF: 43, then the bytes of an offset, 8, and a zero.
        Some(43) => {
            if bytes(data, 4).map(|b| order.u16(b)) != Some(8) {
                return Err(Error::Corrupt("a BigTIFF whose offsets are not 8 bytes"));
            }
            let first = bytes(data, 8).map(|b| order.u64(b)).ok_or(Error::Truncated)?;
            Ok(Header { order, big: true, first })
        }
        Some(_) => Err(Error::Corrupt("not a TIFF version number")),
        None => Err(Error::Truncated),
    }
}

/// The entries of a directory, as many as the file holds.
pub(crate) struct Entries<'a> {
    table: &'a [u8],
    there: usize,
    /// Bytes an entry.
    size: usize,
    /// Where the next directory is: 0 for none, or when the file ends first.
    next: u64,
}

impl<'a> Entries<'a> {
    pub(crate) fn read(&self, header: Header) -> impl Iterator<Item = Entry<'a>> + use<'a> {
        let all = self.table.chunks_exact(self.size.max(1)).take(self.there);
        all.filter_map(move |this| Entry::read(this, header))
    }
}

/// An entry of a directory: a field, and how many values of what type it has.
pub(crate) struct Entry<'a> {
    pub(crate) tag: u16,
    pub(crate) kind: u16,
    pub(crate) values: usize,
    /// Its last bytes: the values if they have room there, or else where they are.
    inline: &'a [u8],
}

impl<'a> Entry<'a> {
    fn read(this: &'a [u8], header: Header) -> Option<Self> {
        let order = header.order;
        let (tag, kind) = (order.u16(bytes(this, 0)?), order.u16(bytes(this, 2)?));
        let (values, inline) = if header.big {
            (order.u64(bytes(this, 4)?), this.get(12..)?)
        } else {
            (u64::from(order.u32(bytes(this, 4)?)), this.get(8..)?)
        };
        Some(Self { tag, kind, values: usize::try_from(values).unwrap_or(usize::MAX), inline })
    }

    /// Its values, of `size` bytes each; as much of them as the file holds.
    pub(crate) fn held(&self, data: &'a [u8], header: Header, size: usize) -> &'a [u8] {
        let (order, inline) = (header.order, self.inline);
        let len = self.values.saturating_mul(size);
        if len <= inline.len() {
            return inline.get(..len).unwrap_or_default();
        }
        let offset = if header.big {
            bytes(inline, 0).map(|b| order.u64(b))
        } else {
            bytes(inline, 0).map(|b| u64::from(order.u32(b)))
        };
        let from = offset.and_then(|o| usize::try_from(o).ok()).unwrap_or(usize::MAX);
        let rest = data.get(from..).unwrap_or_default();
        rest.get(..len).unwrap_or(rest)
    }

    /// Where the directory is that it leads to.
    pub(crate) fn place(&self, data: &'a [u8], header: Header) -> Option<u64> {
        let size = value_size(self.kind, false)?;
        Field { data: self.held(data, header, size), size, order: header.order }.get(0)
    }
}

/// Finds the directory at `at`, and pays for reading it.
pub(crate) fn entries<'a>(
    data: &'a [u8],
    header: Header,
    at: u64,
    meter: &mut Meter,
) -> Result<Entries<'a>, Error> {
    let order = header.order;
    let at = usize::try_from(at).map_err(|_e| Error::Truncated)?;
    let (count, count_size, size) = if header.big {
        (bytes(data, at).map(|b| order.u64(b)), 8usize, 20usize)
    } else {
        (bytes(data, at).map(|b| u64::from(order.u16(b))), 2, 12)
    };
    let count = usize::try_from(count.ok_or(Error::Truncated)?).unwrap_or(usize::MAX);
    let table = data.get(at.saturating_add(count_size)..).unwrap_or_default();
    // As many entries as the file holds, whatever the count says.
    let there = count.min(table.len().checked_div(size).unwrap_or(0));
    let paid = u64::try_from(there).unwrap_or(u64::MAX);
    meter.spend(DIRECTORY_WORK.saturating_add(paid.saturating_mul(ENTRY_WORK)))?;
    let after = size.checked_mul(count).and_then(|len| table.get(len..)).unwrap_or_default();
    let next = if header.big {
        bytes(after, 0).map(|b| order.u64(b))
    } else {
        bytes(after, 0).map(|b| u64::from(order.u32(b)))
    };
    Ok(Entries { table, there, size, next: next.unwrap_or(0) })
}

/// Reads the directory at `at`: its fields, and where the next one is (0 for none, or when the
/// file ends first).
fn directory<'a>(
    data: &'a [u8],
    header: Header,
    at: u64,
    meter: &mut Meter,
) -> Result<(Fields<'a>, u64), Error> {
    let found = entries(data, header, at, meter)?;
    let mut fields = Fields::default();
    for entry in found.read(header) {
        let Some((slot, rational)) = fields.slot(entry.tag) else { continue };
        let Some(size) = value_size(entry.kind, rational) else { continue };
        let held = entry.held(data, header, size);
        // The first of a repeated tag counts; one with no value is none.
        if slot.is_none() && held.len() >= size {
            *slot = Some(Field { data: held, size, order: header.order });
        }
    }
    Ok((fields, found.next))
}

/// The page to show: the first that is not a reduced copy of another (`NewSubfileType` bit 0),
/// or the first of all when every one is; and the file's byte order.
pub(crate) fn page<'a>(data: &'a [u8], meter: &mut Meter) -> Result<(Fields<'a>, Order), Error> {
    shown(data, meter).map(|(page, header, _)| (page, header.order))
}

/// [`page`], with the file's header, and where that page's directory is.
pub(crate) fn shown<'a>(
    data: &'a [u8],
    meter: &mut Meter,
) -> Result<(Fields<'a>, Header, u64), Error> {
    let header = header(data)?;
    let (first, mut next) = directory(data, header, header.first, meter)?;
    let reduced = |fields: &Fields<'_>| {
        fields.new_subfile_type.and_then(|f| f.get(0)).is_some_and(|kind| kind & 1 == 1)
    };
    let (mut page, mut at) = (first, header.first);
    for _ in 1..MAX_DIRECTORIES {
        if !reduced(&page) {
            return Ok((page, header, at));
        }
        if next == 0 {
            break;
        }
        // A damaged directory ends the chain; what came before it stands.
        match directory(data, header, next, meter) {
            Ok((fields, after)) => (page, at, next) = (fields, next, after),
            Err(Error::WorkLimit) => return Err(Error::WorkLimit),
            Err(_) => break,
        }
    }
    Ok(if reduced(&page) { (first, header, header.first) } else { (page, header, at) })
}
