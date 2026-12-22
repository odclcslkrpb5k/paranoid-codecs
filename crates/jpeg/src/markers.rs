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
    /// The last application segment (they run from APP0, 0xE0), and a comment.
    pub(crate) const APP15: u8 = 0xEF;
    pub(crate) const COM: u8 = 0xFE;
    /// Define number of lines (a frame whose height comes after its first scan).
    pub(crate) const DNL: u8 = 0xDC;
}

/// A segment: its marker and its payload (after the two length bytes).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Segment<'a> {
    pub(crate) marker: u8,
    pub(crate) payload: &'a [u8],
    /// Bytes that belong to no segment were passed over before it.
    pub(crate) stray: bool,
}

/// Whether `marker` ends a scan's data: the segments that may follow a scan (T.81 B.2.1, B.2.5).
/// Any other marker inside a scan is damage, and what follows it is still the scan's: a restart
/// marker further on is a place to go on from.
fn ends_scan(marker: u8) -> bool {
    matches!(
        marker,
        code::DHT | code::DQT | code::DRI | code::SOS | code::EOI | code::DNL | 0xE0
            ..=code::APP15 | code::COM
    )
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

    /// Whether nothing is left to read.
    pub(crate) fn at_end(&self) -> bool {
        self.at >= self.data.len()
    }

    /// The bytes from `at` to the end.
    pub(crate) fn rest(&self) -> &'a [u8] {
        self.data.get(self.at..).unwrap_or_default()
    }

    /// The next segment. Fill bytes (0xFF runs) before a marker are skipped (B.1.1.2), and so are
    /// bytes that are no marker, as libjpeg skips them (jdmarker.c, `next_marker`). A marker with
    /// no length comes back with an empty payload.
    ///
    /// # Errors
    /// [`Error::Truncated`] at the end of the data, or inside a segment; [`Error::Corrupt`] for a
    /// length below 2. After an error the reader is past the marker it failed at, so a caller
    /// that goes on makes progress.
    pub(crate) fn next_segment(&mut self) -> Result<Segment<'a>, Error> {
        let Some((marker, stray)) = self.next_marker() else {
            self.at = self.data.len();
            return Err(Error::Truncated);
        };
        if standalone(marker) {
            return Ok(Segment { marker, payload: &[], stray });
        }
        let rest = self.rest();
        let len_bytes = rest.get(..2).ok_or(Error::Truncated)?;
        let len = match len_bytes {
            [hi, lo] => usize::from(u16::from_be_bytes([*hi, *lo])),
            _ => return Err(Error::Truncated),
        };
        if len < 2 {
            return Err(Error::Corrupt("a segment length below 2"));
        }
        let payload = rest.get(2..len).ok_or(Error::Truncated)?;
        self.at = self.at.saturating_add(len);
        Ok(Segment { marker, payload, stray })
    }

    /// Moves past the next marker: its code, and whether bytes other than fill came before it.
    /// `None` when the data holds no more.
    fn next_marker(&mut self) -> Option<(u8, bool)> {
        let mut stray = false;
        loop {
            let rest = self.rest();
            let skipped = rest.iter().take_while(|&&b| b != 0xFF).count();
            let fill = rest.iter().skip(skipped).take_while(|&&b| b == 0xFF).count();
            let code = skipped.saturating_add(fill);
            let marker = *rest.get(code)?;
            self.at = self.at.saturating_add(code).saturating_add(1);
            // A stuffed zero is a byte of some lost scan's data, not a marker.
            stray |= skipped > 0 || marker == 0;
            if marker != 0 {
                return Some((marker, stray));
            }
        }
    }

    /// Skips entropy-coded data: moves `at` to the next marker that can follow a scan
    /// ([`ends_scan`]), and returns the bytes skipped (the scan's data).
    pub(crate) fn skip_entropy(&mut self) -> &'a [u8] {
        let rest = self.rest();
        let mut i = 0usize;
        while let Some(&b) = rest.get(i) {
            if b == 0xFF {
                match rest.get(i.saturating_add(1)) {
                    Some(&marker) if ends_scan(marker) => break,
                    None => break,
                    // Fill: what follows it decides.
                    Some(0xFF) => {
                        i = i.saturating_add(1);
                        continue;
                    }
                    // A stuffed zero, a restart marker, or damage: still scan data.
                    Some(_) => {
                        i = i.saturating_add(2);
                        continue;
                    }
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
