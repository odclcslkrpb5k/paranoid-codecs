#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
//! CCITT fax images held to the Paranoid standard (docs/plan.md): Group 3, one- and two-dimensional
//! (ITU-T T.4), and Group 4 (ITU-T T.6), as PDF's `CCITTFaxDecode` and TIFF's compressions 2, 3
//! and 4 carry them. No `unsafe`, no panics, every limit enforced, all work metered.
//!
//! [`decode`] gives packed rows, one bit a pixel, **1 for black**, most significant bit first,
//! each row starting on a byte. (PDF's default, `BlackIs1` false, is the inverse: the caller's to
//! make.)
//!
//! Parsing an image isn't all-or-nothing. A damaged row keeps what decoded of it, the rest white.
//! Group 3 data then takes hold again at the next end-of-line code; Group 4 has none, and ends
//! there. [`Image::complete`] says whether anything was wrong, [`Image::rows`] how many rows are
//! there.

mod codes;

use codes::{BLACK_RUNS, LONGEST, Lookup, WHITE_RUNS};
use std::fmt;

/// Why no image could be given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not one row of the data decodes, nor any part of one.
    Corrupt,
    /// Larger than the [`Limits`] allow: the size asked for, or, with the height unknown, the rows
    /// found.
    TooLarge { width: u32, height: u32 },
    /// The decode would do more work than [`Limits::max_work`] allows.
    WorkLimit,
    /// Memory for the decode could not be had.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Corrupt => f.write_str("fax data of which nothing decodes"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} fax image is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the fax image needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the fax image"),
        }
    }
}

impl std::error::Error for Error {}

/// How rows are coded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coding {
    /// Group 3, one-dimensional (T.4 §4.1): each row its own runs. PDF's `K` 0; TIFF's compression
    /// 2, and 3 without the two-dimensional option.
    Group3,
    /// Group 3, two-dimensional (T.4 §4.2): a tag bit before each row says whether it is coded
    /// alone or against the row above. PDF's `K` above 0; TIFF's compression 3 with the option.
    Group3TwoD,
    /// Group 4 (T.6): every row against the one above. PDF's `K` below 0; TIFF's compression 4.
    Group4,
}

/// What the container says of the data. End-of-line codes and the end-of-block pattern are
/// recognised wherever they stand, so there is nothing to say of them: no row's code can begin as
/// they do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Params {
    pub coding: Coding,
    /// Pixels a row. PDF's `Columns` (1728 when not given).
    pub columns: u32,
    /// Rows, when known; `None` to read on to the end of the data or its end-of-block pattern
    /// (PDF's `Rows` 0). Rows the data does not give are white.
    pub rows: Option<u32>,
    /// Each row begins on a whole byte (PDF's `EncodedByteAlign`; TIFF's compression 2).
    pub byte_align: bool,
    /// The data's bits are least significant first (TIFF's `FillOrder` 2).
    pub lsb_first: bool,
}

/// Caps on what a decode may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The largest width or height.
    pub max_side: u32,
    /// The most pixels.
    pub max_pixels: u64,
    /// The most work, in units of about a nanosecond: rows made, however short their codes, and
    /// bits read. Each row is charged as it is decoded, its bits just after they are read; past
    /// the allowance the decode fails with [`Error::WorkLimit`].
    pub max_work: u64,
}

impl Default for Limits {
    /// libtiff's and PDF's own fields go past any real page: a million a side (as paranoid-png
    /// has it), 200 MP and 2^34 units of work (about 17 seconds), as the family's other codecs.
    fn default() -> Self {
        Self { max_side: 1_000_000, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// A decoded image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    /// [`Params::rows`], or as many as the data held.
    pub height: u32,
    /// Bytes a row: the width in bits, rounded up to whole bytes.
    pub stride: usize,
    /// `height` rows of `stride` bytes: 1 for black, most significant bit first, the bits past the
    /// width 0.
    pub data: Vec<u8>,
    /// Rows the data gave, damaged ones included; those after them are white.
    pub rows: u32,
    /// Nothing was damaged, and no row that was asked for is missing (rows an end-of-block pattern
    /// says are not there are not missing).
    pub complete: bool,
    /// The bytes of the data read, the end-of-block pattern included: where whatever follows begins
    /// (JBIG2 puts more after its Group 4 data).
    pub consumed: usize,
}

/// Units of work a row, however short its code: a Group 4 row equal to the one above is one bit.
/// (These three measured by tests/meter.rs, which holds them.)
const ROW_WORK: u64 = 16;
/// Output bytes to a unit of work: a row's bytes are cleared, and its black runs filled.
const BYTES_PER_WORK: u64 = 32;
/// Units of work a bit read: a one-bit code moves a changing element into the new row.
const BIT_WORK: u64 = 4;

/// End of line (T.4 §4.1.2): eleven zeros and a one, or more zeros (fill, §4.1.3).
const EOL_ZEROS: u32 = 11;
/// Group 4's end of block (T.6 §2.4.1.1): two end-of-line codes, 24 bits.
const EOFB: u32 = 0x00_1001;

/// The data's bits, first to last, zeros past its end.
#[derive(Clone, Copy)]
struct Bits<'a> {
    data: &'a [u8],
    /// The next byte to load.
    at: usize,
    /// Bits loaded and not yet read, the next one at bit 63.
    buffer: u64,
    /// How many of them there are, zeros past the end apart.
    count: u32,
    lsb_first: bool,
    /// More bits were read than there are.
    overrun: bool,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8], lsb_first: bool) -> Self {
        Self { data, at: 0, buffer: 0, count: 0, lsb_first, overrun: false }
    }

    /// Loads whole bytes while they fit.
    #[inline]
    fn fill(&mut self) {
        while self.count <= 56 {
            let Some(&byte) = self.data.get(self.at) else { return };
            let byte = if self.lsb_first { byte.reverse_bits() } else { byte };
            self.buffer |= u64::from(byte).wrapping_shl(56u32.saturating_sub(self.count));
            self.count = self.count.saturating_add(8);
            self.at = self.at.saturating_add(1);
        }
    }

    /// The next `n` bits (1 to 32), not read yet: zeros past the end.
    #[inline]
    fn peek(&mut self, n: u32) -> u32 {
        if self.count < n {
            self.fill();
        }
        u32::try_from(self.buffer.wrapping_shr(64u32.saturating_sub(n))).unwrap_or(0)
    }

    /// Reads `n` bits (at most 32) already seen by [`Bits::peek`].
    #[inline]
    fn skip(&mut self, n: u32) {
        self.buffer = self.buffer.wrapping_shl(n);
        self.overrun |= n > self.count;
        self.count = self.count.saturating_sub(n);
    }

    /// Bits read so far.
    fn position(&self) -> u64 {
        let loaded = u64::try_from(self.at).unwrap_or(u64::MAX).saturating_mul(8);
        loaded.saturating_sub(u64::from(self.count))
    }

    /// Moves to the next whole byte.
    fn align(&mut self) {
        // Bytes are loaded whole, so what is past the last whole one is in the count.
        self.skip(self.count % 8);
    }

    /// Reads zeros up to the next one: how many. Stops at the end of the data.
    fn zeros(&mut self) -> u32 {
        let mut zeros = 0u32;
        loop {
            self.fill();
            let here = self.buffer.leading_zeros().min(self.count);
            // Below 64: a shift by 64 would do nothing.
            let step = here.min(32);
            self.skip(step);
            zeros = zeros.saturating_add(step);
            if step == 0 {
                return zeros;
            }
        }
    }

    /// Reads an end-of-line code, with any fill before it, if one is next.
    fn end_of_line(&mut self) -> bool {
        if self.peek(EOL_ZEROS) != 0 {
            return false;
        }
        self.zeros();
        if self.count == 0 {
            return false;
        }
        self.skip(1);
        true
    }

    /// Moves to the next end-of-line code and reads it; false when there is none.
    fn find_end_of_line(&mut self) -> bool {
        loop {
            let zeros = self.zeros();
            if self.count == 0 {
                return false;
            }
            self.skip(1);
            if zeros >= EOL_ZEROS {
                return true;
            }
        }
    }
}

/// Adds the changing element at `at` to a row's. Two at one place are none: a run of no pixels.
#[inline]
fn change(row: &mut Vec<u32>, at: u32, columns: u32) -> Result<(), Error> {
    if at >= columns {
        return Ok(());
    }
    if row.last() == Some(&at) {
        row.pop();
        return Ok(());
    }
    row.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    row.push(at);
    Ok(())
}

/// The next run of `table`'s colour: make-up codes and the terminating code after them. `None` for
/// a code there is not.
#[inline]
fn run(bits: &mut Bits<'_>, table: &Lookup) -> Option<u32> {
    let mut total = 0u32;
    loop {
        let next = usize::try_from(bits.peek(LONGEST)).unwrap_or(0);
        let entry = u32::from(table.get(next).copied().unwrap_or(0));
        if entry == 0 {
            return None;
        }
        bits.skip(entry & 0x0F);
        let run = entry >> 4;
        total = total.saturating_add(run);
        if run < 64 {
            return Some(total);
        }
    }
}

/// How a row ended: whole, or damaged with its pixels before `at` decoded.
enum Row {
    Whole,
    Damaged { at: u32 },
}

/// A row coded alone (T.4 §4.1): runs of white and black in turn, white first, to its width.
fn one_dimensional(bits: &mut Bits<'_>, row: &mut Vec<u32>, columns: u32) -> Result<Row, Error> {
    let mut at = 0u32;
    let mut black = false;
    while at < columns {
        let Some(run) = run(bits, if black { &BLACK_RUNS } else { &WHITE_RUNS }) else {
            return Ok(Row::Damaged { at });
        };
        let end = at.saturating_add(run);
        if end > columns || bits.overrun {
            return Ok(Row::Damaged { at });
        }
        at = end;
        change(row, at, columns)?;
        black = !black;
    }
    Ok(Row::Whole)
}

/// What a two-dimensional code says (T.4 §4.2.1.3, Table 4; T.6 Table 1).
enum Mode {
    Pass,
    Horizontal,
    /// The changing element is this far right of the one above (left when negative).
    Vertical(i32),
}

/// The next mode code, read; `None` for none, the extensions (uncompressed mode) included.
#[inline]
fn mode(bits: &mut Bits<'_>) -> Option<Mode> {
    let next = bits.peek(7);
    let (mode, length) = match next {
        0b100_0000.. => (Mode::Vertical(0), 1),
        0b011_0000.. => (Mode::Vertical(1), 3),
        0b010_0000.. => (Mode::Vertical(-1), 3),
        0b001_0000.. => (Mode::Horizontal, 3),
        0b000_1000.. => (Mode::Pass, 4),
        0b000_0110.. => (Mode::Vertical(2), 6),
        0b000_0100.. => (Mode::Vertical(-2), 6),
        0b000_0011 => (Mode::Vertical(3), 7),
        0b000_0010 => (Mode::Vertical(-3), 7),
        _ => return None,
    };
    bits.skip(length);
    Some(mode)
}

/// A row coded against `above`, the changing elements of the row before (T.4 §4.2, T.6 §2.2). The
/// names are the Recommendations': `a0` the element the code starts from, `b1` the first one above
/// to its right that changes to the colour `a0` does not have, `b2` the next after that.
fn two_dimensional(
    bits: &mut Bits<'_>,
    above: &[u32],
    row: &mut Vec<u32>,
    columns: u32,
) -> Result<Row, Error> {
    let mut a0 = 0u32;
    // The first code starts from before the first pixel: an element above it, at 0, is to its right.
    let mut start = true;
    let mut black = false;
    // Where `b1` was. Elements above alternate: to black at even places, to white at odd ones.
    let mut i = 0usize;
    while a0 < columns {
        let Some(mode) = mode(bits) else { return Ok(Row::Damaged { at: a0 }) };
        // `a0` never moves left, so the next `b1` is at most one place before the last.
        i = (i.saturating_sub(2) & !1) | usize::from(black);
        while above.get(i).is_some_and(|&b| b < a0 || (b == a0 && !start)) {
            i = i.saturating_add(2);
        }
        let b1 = above.get(i).copied().unwrap_or(columns);
        match mode {
            Mode::Pass => a0 = above.get(i.saturating_add(1)).copied().unwrap_or(columns),
            Mode::Vertical(offset) => {
                let a1 = b1.checked_add_signed(offset).filter(|&a1| a1 >= a0 && a1 <= columns);
                let Some(a1) = a1.filter(|_| !bits.overrun) else {
                    return Ok(Row::Damaged { at: a0 });
                };
                a0 = a1;
                change(row, a0, columns)?;
                black = !black;
            }
            Mode::Horizontal => {
                let tables =
                    if black { [&BLACK_RUNS, &WHITE_RUNS] } else { [&WHITE_RUNS, &BLACK_RUNS] };
                for table in tables {
                    let end = run(bits, table).map(|run| a0.saturating_add(run));
                    let Some(end) = end.filter(|&end| end <= columns && !bits.overrun) else {
                        return Ok(Row::Damaged { at: a0 });
                    };
                    a0 = end;
                    change(row, a0, columns)?;
                }
            }
        }
        start = false;
    }
    Ok(Row::Whole)
}

/// Blackens pixels `from..to` of `row`, whose bits are white.
fn blacken(row: &mut [u8], from: u32, to: u32) {
    let byte = |pixel: u32| usize::try_from(pixel / 8).unwrap_or(usize::MAX);
    // The bits from `from` on in its byte, and those before `to` in its.
    let head = 0xFFu8.wrapping_shr(from % 8);
    let tail = !0xFFu8.wrapping_shr(to % 8);
    let (first, last) = (byte(from), byte(to));
    if first == last {
        if let Some(b) = row.get_mut(first) {
            *b |= head & tail;
        }
        return;
    }
    if let Some(b) = row.get_mut(first) {
        *b |= head;
    }
    if let Some(middle) = row.get_mut(first.saturating_add(1)..last) {
        middle.fill(0xFF);
    }
    // None when `to` is the end of a row of whole bytes.
    if let Some(b) = row.get_mut(last) {
        *b |= tail;
    }
}

/// Decodes `data`.
///
/// # Errors
/// [`Error::TooLarge`] past `limits`, before anything is allocated when the height is known;
/// [`Error::WorkLimit`]; [`Error::OutOfMemory`]; [`Error::Corrupt`] when nothing decodes. Data
/// that ends early or is damaged is no error once some of it decodes.
pub fn decode(data: &[u8], params: Params, limits: Limits) -> Result<Image, Error> {
    decode_metered(data, params, limits, &mut 0)
}

/// [`decode`], adding the work it did to `work` (units of about a nanosecond, see
/// [`Limits::max_work`]) whether it succeeds or fails.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(
    data: &[u8],
    params: Params,
    limits: Limits,
    work: &mut u64,
) -> Result<Image, Error> {
    let mut decoder = Decoder::new(data, params, limits)?;
    let result = decoder.run();
    *work = work.saturating_add(decoder.spent);
    let complete = result?;
    decoder.finish(complete)
}

struct Decoder<'a> {
    bits: Bits<'a>,
    params: Params,
    limits: Limits,
    spent: u64,
    stride: usize,
    out: Vec<u8>,
    /// Rows made.
    rows: u32,
    /// The changing elements of the row above, and of the one being decoded.
    above: Vec<u32>,
    row: Vec<u32>,
    /// Some pixel decoded.
    any: bool,
    marks: Marks,
    /// Nothing was damaged so far.
    whole: bool,
}

/// The end-of-line codes of a Group 3 image.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Marks {
    /// The last row had none before it.
    None,
    /// It had: the next row must.
    Rows,
    /// The next row's is read already, its tag bit not.
    Read,
}

/// What stands where a row would begin.
enum Next {
    /// A row, coded alone or not.
    Row { alone: bool },
    /// The end-of-block pattern.
    EndOfBlock,
    /// Nothing but zeros.
    Nothing,
    /// Group 4 data that begins no code.
    Damage,
}

impl<'a> Decoder<'a> {
    fn new(data: &'a [u8], params: Params, limits: Limits) -> Result<Self, Error> {
        let (width, height) = (params.columns, params.rows.unwrap_or(1));
        let too_large = Error::TooLarge { width, height: params.rows.unwrap_or(0) };
        if width == 0 || height == 0 {
            return Err(Error::Corrupt);
        }
        if width.max(height) > limits.max_side
            || u64::from(width).saturating_mul(u64::from(height)) > limits.max_pixels
        {
            return Err(too_large);
        }
        let stride = usize::try_from(width.div_ceil(8)).map_err(|_e| too_large)?;
        Ok(Self {
            bits: Bits::new(data, params.lsb_first),
            params,
            limits,
            spent: 0,
            stride,
            out: Vec::new(),
            rows: 0,
            above: Vec::new(),
            row: Vec::new(),
            any: false,
            marks: Marks::None,
            whole: true,
        })
    }

    fn spend(&mut self, units: u64) -> Result<(), Error> {
        self.spent = self.spent.saturating_add(units);
        if self.spent > self.limits.max_work { Err(Error::WorkLimit) } else { Ok(()) }
    }

    /// Decodes every row there is: true when nothing was damaged or missing.
    fn run(&mut self) -> Result<bool, Error> {
        loop {
            if self.params.rows == Some(self.rows) {
                self.trailer();
                return Ok(self.whole);
            }
            let before = self.bits.position();
            let next = self.next();
            // The bits read so far, however many fill bits or end-of-line codes they were.
            self.spend_bits(before)?;
            let alone = match next {
                Next::Row { alone } => alone,
                Next::EndOfBlock => return Ok(self.whole),
                Next::Nothing => return Ok(self.whole && self.params.rows.is_none()),
                Next::Damage => return Ok(false),
            };
            self.begin_row()?;
            let before = self.bits.position();
            let ended = self.decode_row(alone)?;
            self.spend_bits(before)?;
            if let Row::Damaged { at } = ended {
                self.whole = false;
                if !self.keep_part(at)? {
                    return Ok(false);
                }
            } else {
                self.any = true;
                self.draw();
            }
            std::mem::swap(&mut self.above, &mut self.row);
        }
    }

    fn spend_bits(&mut self, before: u64) -> Result<(), Error> {
        self.spend(self.bits.position().saturating_sub(before).saturating_mul(BIT_WORK))
    }

    /// What comes next, its end-of-line codes and tag bit read.
    fn next(&mut self) -> Next {
        if self.params.byte_align {
            self.bits.align();
        }
        if self.params.coding == Coding::Group4 {
            return match self.bits.peek(24) {
                EOFB => {
                    self.bits.skip(24);
                    Next::EndOfBlock
                }
                // No code begins with so many: padding, or damage.
                0 => {
                    self.bits.zeros();
                    if self.bits.count == 0 { Next::Nothing } else { Next::Damage }
                }
                _ => Next::Row { alone: false },
            };
        }
        let two_d = self.params.coding == Coding::Group3TwoD;
        let mut alone = !two_d;
        let mut ends = 0u32;
        if self.marks == Marks::Read {
            ends = 1;
            alone = alone || self.tag();
        }
        while self.bits.end_of_line() {
            ends = ends.saturating_add(1);
            if two_d {
                alone = self.tag();
            }
        }
        // Return to control is six of them (T.4 §4.1.4). Three make no row between them either;
        // two may be a row lost to damage.
        if ends >= 3 {
            return Next::EndOfBlock;
        }
        if self.bits.peek(LONGEST) == 0 {
            // end_of_line found no one after the zeros.
            return Next::Nothing;
        }
        if ends == 0 && self.marks == Marks::Rows {
            // The row before ended early: read against a damaged one, it may. What is left of it is
            // no row. Where no end-of-line code follows at all, the rows go on without them.
            self.whole = false;
            let here = self.bits;
            if self.bits.find_end_of_line() {
                ends = 1;
                alone = !two_d || self.tag();
            } else {
                self.bits = here;
            }
        }
        self.marks = if ends > 0 { Marks::Rows } else { Marks::None };
        // Without an end-of-line code, the tag still comes before the row.
        if two_d && ends == 0 {
            alone = self.tag();
        }
        Next::Row { alone }
    }

    /// The tag bit: true when the row after it is coded alone (T.4 §4.2.2).
    fn tag(&mut self) -> bool {
        let tag = self.bits.peek(1);
        self.bits.skip(1);
        tag == 1
    }

    /// Pays for a row and adds it, white, to the output.
    fn begin_row(&mut self) -> Result<(), Error> {
        let stride = u64::try_from(self.stride).unwrap_or(u64::MAX);
        self.spend(ROW_WORK.saturating_add(stride / BYTES_PER_WORK))?;
        let height = self.rows.saturating_add(1);
        let pixels = u64::from(self.params.columns).saturating_mul(u64::from(height));
        if height > self.limits.max_side || pixels > self.limits.max_pixels {
            return Err(Error::TooLarge { width: self.params.columns, height });
        }
        self.out.try_reserve(self.stride).map_err(|_e| Error::OutOfMemory)?;
        self.out.resize(self.out.len().saturating_add(self.stride), 0);
        self.rows = height;
        Ok(())
    }

    fn decode_row(&mut self, alone: bool) -> Result<Row, Error> {
        self.row.clear();
        if alone {
            one_dimensional(&mut self.bits, &mut self.row, self.params.columns)
        } else {
            two_dimensional(&mut self.bits, &self.above, &mut self.row, self.params.columns)
        }
    }

    /// Draws the row's black runs on the last row of the output.
    fn draw(&mut self) {
        let start = self.out.len().saturating_sub(self.stride);
        let Some(line) = self.out.get_mut(start..) else { return };
        let (pairs, last) = self.row.as_chunks::<2>();
        for &[from, to] in pairs {
            blacken(line, from, to);
        }
        if let &[from] = last {
            blacken(line, from, self.params.columns);
        }
    }

    /// Keeps the pixels before `at` of a damaged row, and moves on to a row that can be read: false
    /// when there is none.
    fn keep_part(&mut self, at: u32) -> Result<bool, Error> {
        if self.row.len() % 2 == 1 {
            change(&mut self.row, at, self.params.columns)?;
        }
        self.any |= at > 0;
        self.draw();
        let ends = self.params.coding == Coding::Group4;
        if at == 0 && (ends || self.bits.count == 0) {
            // Nothing of a last row: what was left, or damaged, is none.
            self.rows = self.rows.saturating_sub(1);
            self.out.truncate(self.out.len().saturating_sub(self.stride));
        }
        if ends {
            return Ok(false);
        }
        // To the next row. One coded against this damaged row is read all the same: its edges are
        // mostly right, and passing over it would move every row after it up the page.
        let before = self.bits.position();
        let found = self.bits.find_end_of_line();
        self.spend_bits(before)?;
        self.marks = Marks::Read;
        Ok(found)
    }

    /// Reads the end-of-block pattern after the last row, if it is there.
    fn trailer(&mut self) {
        if self.params.coding == Coding::Group4 {
            if self.params.byte_align {
                self.bits.align();
            }
            if self.bits.peek(24) == EOFB {
                self.bits.skip(24);
            }
            return;
        }
        while self.bits.end_of_line() {
            if self.params.coding == Coding::Group3TwoD {
                self.bits.skip(1);
            }
        }
    }

    fn finish(mut self, complete: bool) -> Result<Image, Error> {
        if !self.any {
            return Err(Error::Corrupt);
        }
        let height = self.params.rows.unwrap_or(self.rows);
        let too_large = Error::TooLarge { width: self.params.columns, height };
        let rows = usize::try_from(height).map_err(|_e| too_large)?;
        let len = rows.checked_mul(self.stride).ok_or(too_large)?;
        let missing = len.saturating_sub(self.out.len());
        self.out.try_reserve_exact(missing).map_err(|_e| Error::OutOfMemory)?;
        self.out.resize(len, 0);
        let consumed = usize::try_from(self.bits.position().div_ceil(8)).unwrap_or(usize::MAX);
        Ok(Image {
            width: self.params.columns,
            height,
            stride: self.stride,
            data: self.out,
            rows: self.rows,
            complete,
            consumed,
        })
    }
}
