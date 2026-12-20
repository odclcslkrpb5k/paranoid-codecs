//! The marker layer (ITU-T T.81, Annex B): segments read in order, each by its stated length,
//! from hostile bytes. Entropy-coded data is skipped here by scanning for the next marker
//! (B.1.1.5: a 0xFF in entropy-coded data is always followed by 0x00 or a restart marker).

use crate::Error;

/// Marker codes (T.81, Table B.1).
pub(crate) mod code {
    /// Start and end of image.
    pub(crate) const SOI: u8 = 0xD8;
    pub(crate) const EOI: u8 = 0xD9;
    /// Start of frame: baseline, extended sequential and progressive Huffman (the ones decoded).
    pub(crate) const SOF0: u8 = 0xC0;
    pub(crate) const SOF1: u8 = 0xC1;
    pub(crate) const SOF2: u8 = 0xC2;
    /// Huffman tables, quantisation tables, restart interval, start of scan.
    pub(crate) const DHT: u8 = 0xC4;
    pub(crate) const DQT: u8 = 0xDB;
    pub(crate) const DRI: u8 = 0xDD;
    pub(crate) const SOS: u8 = 0xDA;
    /// Arithmetic-coding conditioning (refused with the arithmetic frames).
    pub(crate) const DAC: u8 = 0xCC;
    /// Restart markers RST0..RST7.
    pub(crate) const RST0: u8 = 0xD0;
    pub(crate) const RST7: u8 = 0xD7;
    /// Application segments read: JFIF/EXIF (APP0, APP1), ICC (APP2), Adobe (APP14).
    pub(crate) const APP1: u8 = 0xE1;
    pub(crate) const APP2: u8 = 0xE2;
    pub(crate) const APP14: u8 = 0xEE;
    /// Define number of lines (a frame whose height comes after its first scan).
    pub(crate) const DNL: u8 = 0xDC;
}

/// A segment: its marker and its payload (after the two length bytes).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Segment<'a> {
    pub(crate) marker: u8,
    pub(crate) payload: &'a [u8],
}

/// Reads segments from a JPEG stream; `at` is the offset of the next byte to read.
#[derive(Debug, Clone)]
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pub(crate) at: usize,
}

/// Markers that stand alone, with no length: SOI, EOI, RST0..7 and TEM (T.81 B.1.1.3).
fn standalone(marker: u8) -> bool {
    matches!(marker, code::SOI | code::EOI | code::RST0..=code::RST7 | 0x01)
}

impl<'a> Reader<'a> {
    /// A reader after the SOI marker.
    ///
    /// # Errors
    /// [`Error::Corrupt`] when `data` does not start with SOI.
    pub(crate) fn new(data: &'a [u8]) -> Result<Self, Error> {
        match data {
            [0xFF, code::SOI, ..] => Ok(Self { data, at: 2 }),
            _ => Err(Error::Corrupt("not a JPEG: no start-of-image marker")),
        }
    }

    /// The bytes from `at` to the end.
    pub(crate) fn rest(&self) -> &'a [u8] {
        self.data.get(self.at..).unwrap_or_default()
    }

    /// The next segment. Fill bytes (0xFF runs) before a marker are skipped (B.1.1.2). A marker
    /// with no length comes back with an empty payload.
    ///
    /// # Errors
    /// [`Error::Truncated`] at the end of the data, or inside a segment; [`Error::Corrupt`]
    /// where a marker should be and is not, or a length below 2.
    pub(crate) fn next_segment(&mut self) -> Result<Segment<'a>, Error> {
        let rest = self.rest();
        if rest.is_empty() {
            return Err(Error::Truncated);
        }
        // 0xFF, possibly repeated, then the marker code.
        let fill = rest.iter().take_while(|&&b| b == 0xFF).count();
        if fill == 0 {
            return Err(Error::Corrupt("a byte where a marker should be"));
        }
        let marker = *rest.get(fill).ok_or(Error::Truncated)?;
        let after = fill.checked_add(1).ok_or(Error::Truncated)?;
        if standalone(marker) {
            self.at = self.at.saturating_add(after);
            return Ok(Segment { marker, payload: &[] });
        }
        let len_bytes = rest.get(after..after.saturating_add(2)).ok_or(Error::Truncated)?;
        let len = match len_bytes {
            [hi, lo] => usize::from(u16::from_be_bytes([*hi, *lo])),
            _ => return Err(Error::Truncated),
        };
        if len < 2 {
            return Err(Error::Corrupt("a segment length below 2"));
        }
        let start = after.saturating_add(2);
        let end = after.checked_add(len).ok_or(Error::Truncated)?;
        let payload = rest.get(start..end).ok_or(Error::Truncated)?;
        self.at = self.at.saturating_add(end);
        Ok(Segment { marker, payload })
    }

    /// Skips entropy-coded data: moves `at` to the next marker that is not a stuffed zero or a
    /// restart marker, and returns the bytes skipped (the scan's data).
    pub(crate) fn skip_entropy(&mut self) -> &'a [u8] {
        let rest = self.rest();
        let mut i = 0usize;
        while let Some(&b) = rest.get(i) {
            if b == 0xFF {
                match rest.get(i.saturating_add(1)) {
                    // A stuffed zero, a restart marker, or fill before one: still scan data.
                    Some(&(0x00 | code::RST0..=code::RST7)) => {
                        i = i.saturating_add(2);
                        continue;
                    }
                    Some(0xFF) => {
                        i = i.saturating_add(1);
                        continue;
                    }
                    Some(_) | None => break,
                }
            }
            i = i.saturating_add(1);
        }
        let scan = rest.get(..i).unwrap_or(rest);
        self.at = self.at.saturating_add(i);
        scan
    }
}

/// A big-endian u16 at `at` of `bytes`.
pub(crate) fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    match bytes.get(at..at.checked_add(2)?)? {
        [hi, lo] => Some(u16::from_be_bytes([*hi, *lo])),
        _ => None,
    }
}
