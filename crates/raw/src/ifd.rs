//! Raw files that are TIFF by their form: directories of what is where, one leading to others.

use crate::{Error, Search};

/// The most directories gone through.
const MAX_DIRECTORIES: usize = 64;

/// Numbers as a file has them.
#[derive(Clone, Copy)]
struct Order {
    big: bool,
}

impl Order {
    fn word(self, data: &[u8], at: usize) -> Option<u16> {
        let two = *data.get(at..)?.first_chunk::<2>()?;
        Some(if self.big { u16::from_be_bytes(two) } else { u16::from_le_bytes(two) })
    }

    fn long(self, data: &[u8], at: usize) -> Option<usize> {
        let four = *data.get(at..)?.first_chunk::<4>()?;
        let v = if self.big { u32::from_be_bytes(four) } else { u32::from_le_bytes(four) };
        usize::try_from(v).ok()
    }
}

/// One thing a directory says.
#[derive(Clone, Copy)]
struct Entry {
    tag: u16,
    kind: u16,
    count: usize,
    /// Where its values are.
    at: usize,
}

impl Entry {
    fn read(order: Order, data: &[u8], at: usize) -> Option<Self> {
        let place = |by: usize| at.saturating_add(by);
        let (tag, kind) = (order.word(data, at)?, order.word(data, place(2))?);
        let count = order.long(data, place(4))?;
        let size: usize = match kind {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 13 => 4,
            _ => 8,
        };
        let inside = count.saturating_mul(size) <= 4;
        let at = if inside { place(8) } else { order.long(data, place(8))? };
        Some(Self { tag, kind, count, at })
    }

    /// Its value of this number, if it is a whole one.
    fn value(&self, order: Order, data: &[u8], i: usize) -> Option<usize> {
        if i >= self.count {
            return None;
        }
        let at = |size: usize| self.at.saturating_add(i.saturating_mul(size));
        match self.kind {
            1 | 7 => data.get(at(1)).map(|&v| v.into()),
            3 => order.word(data, at(2)).map(Into::into),
            4 | 13 => order.long(data, at(4)),
            _ => None,
        }
    }
}

/// The order of a file's numbers and its first directory; and whether its beginning alone says it is raw.
fn begin(data: &[u8]) -> Option<(Order, usize, bool)> {
    let four = data.first_chunk::<4>()?;
    let (big, own) = match four {
        b"II*\0" => (false, false),
        b"MM\0*" => (true, false),
        // Olympus's and Panasonic's.
        b"IIRO" | b"IIRS" | b"IIU\0" => (false, true),
        b"MMOR" => (true, true),
        _ => return None,
    };
    let order = Order { big };
    // Canon's second and Phase One's say so after that.
    let own = own || data.get(8..10) == Some(b"CR") || data.get(8..12) == Some(b"IIII");
    Some((order, order.long(data, 4)?, own))
}

/// The turn a picture's EXIF says it needs.
pub(crate) fn orientation(exif: &[u8]) -> Option<u8> {
    let (order, first, _) = begin(exif)?;
    let count = usize::from(order.word(exif, first)?).min(256);
    let mut all = (0..count).filter_map(|i| {
        Entry::read(order, exif, first.saturating_add(2).saturating_add(i.saturating_mul(12)))
    });
    turn(all.find(|entry| entry.tag == 0x112)?.value(order, exif, 0))
}

fn turn(value: Option<usize>) -> Option<u8> {
    u8::try_from(value?).ok().filter(|turn| (1..=8).contains(turn))
}

/// What of a directory's matters.
#[derive(Default)]
struct Directory {
    packing: Option<usize>,
    /// A picture in one piece: where, and how long.
    strips: usize,
    strip: Option<usize>,
    strip_len: Option<usize>,
    jpeg: Option<usize>,
    jpeg_len: Option<usize>,
}

/// Goes through all directories, for previews and for a word that the file is raw.
pub(crate) fn walk(search: &mut Search<'_>) -> Result<(), Error> {
    let data = search.data;
    let Some((order, first, raw)) = begin(data) else { return Ok(()) };
    search.raw = raw;
    let mut left = [0usize; MAX_DIRECTORIES];
    let mut count = 0usize;
    let mut add = |left: &mut [usize; MAX_DIRECTORIES], at: Option<usize>| {
        // (Each once: one may lead back to another.)
        if let Some(at) = at.filter(|&at| at > 0)
            && !left.iter().take(count).any(|&known| known == at)
            && let Some(slot) = left.get_mut(count)
        {
            *slot = at;
            count = count.saturating_add(1);
        }
    };
    add(&mut left, Some(first));
    for i in 0..MAX_DIRECTORIES {
        let Some(own) = left.get(i).copied().filter(|&at| at > 0) else { break };
        let Some(entries) = order.word(data, own) else { continue };
        let mut directory = Directory::default();
        let place = |i: usize| own.saturating_add(2).saturating_add(i.saturating_mul(12));
        for k in 0..usize::from(entries) {
            search.step()?;
            let Some(entry) = Entry::read(order, data, place(k)) else { break };
            let value = |i: usize| entry.value(order, data, i);
            match entry.tag {
                0x103 => directory.packing = value(0),
                0x111 => (directory.strips, directory.strip) = (entry.count, value(0)),
                0x117 => directory.strip_len = value(0),
                0x112 if i == 0 => search.orientation = turn(value(0)),
                0x201 => directory.jpeg = value(0),
                0x202 => directory.jpeg_len = value(0),
                // What a colour filter saw, or linear light of a sensor; and a DNG's version.
                0x106 if matches!(value(0), Some(32_803 | 34_892)) => search.raw = true,
                // (Or the filter's pattern, which is all that Samsung's say.)
                0xC612 | 0x828E => search.raw = true,
                // Panasonic's preview, among its values.
                0x2E if entry.kind == 7 => {
                    search.preview(entry.at, Some(entry.count))?;
                }
                // Directories within this one; and EXIF's.
                0x14A => {
                    for k in 0..entry.count.min(16) {
                        search.step()?;
                        add(&mut left, value(k));
                    }
                }
                0x8769 => add(&mut left, value(0)),
                _ => {}
            }
        }
        // Sony's, Nikon's and Pentax's ways to pack what a sensor saw.
        search.raw |= matches!(directory.packing, Some(32_767 | 34_713 | 65_535));
        if let Some(at) = directory.jpeg {
            search.preview(at, directory.jpeg_len.filter(|&len| len > 0))?;
        }
        if let Some(at) = directory.strip.filter(|_| directory.strips == 1)
            && matches!(directory.packing, Some(6 | 7))
        {
            search.preview(at, directory.strip_len.filter(|&len| len > 0))?;
        }
        add(&mut left, order.long(data, place(entries.into())));
    }
    Ok(())
}
