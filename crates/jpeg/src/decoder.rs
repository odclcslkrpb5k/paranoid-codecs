//! Decoding a JPEG's scans into component planes (T.81 Annex F for sequential, Annex G for
//! progressive), each at its DCT-scaled size.
//!
//! A sequential block is complete once decoded, so it goes straight through the scaled IDCT into
//! its plane. A progressive image's coefficients are kept until every scan is read, then go
//! through the IDCT. Each component's IDCT size follows libjpeg's rule (jdmaster.c): the scale's
//! size for the largest components, doubled for smaller ones while that removes upsampling, up
//! to 8, so that our planes are libjpeg-turbo's.

use crate::huffman::{Bits, Table};
use crate::idct;
use crate::markers::{Reader, Segment, code, u16_at};
use crate::usual;
use crate::{Error, Info, Limits, Scale, probe, push, repeated};
use std::sync::atomic::{AtomicBool, Ordering};

/// The zigzag order (T.81 Figure A.6): the natural-order index of each coefficient as coded.
const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// [`ZIGZAG`], and the last coefficient's index for every position past it: a damaged stream's run
/// may carry one there (at most to 63 + 16), and libjpeg's table does the same (jutils.c,
/// `jpeg_natural_order`). 128 entries, so that masking an index costs no bounds check.
const ORDER: [u8; 128] = {
    let mut order = [63u8; 128];
    let mut k = 0usize;
    while k < 64 {
        #[expect(clippy::indexing_slicing, reason = "k < 64, in a const")]
        {
            order[k] = ZIGZAG[k];
        }
        k = k.wrapping_add(1);
    }
    order
};

/// The natural-order index of zigzag position `k`, below 128; past 63, the last ([`ORDER`]).
#[inline]
#[expect(clippy::indexing_slicing, reason = "k & 127 is below 128, ORDER's length")]
fn natural(k: usize) -> usize {
    usize::from(ORDER[k & 127]) & 63
}

/// `a / b` rounded up; 0 for a divisor of 0 (none occurs: the factors are at least 1), so no
/// division by zero is left for the build to check.
pub(crate) fn ceil_div(a: usize, b: usize) -> usize {
    match (a.checked_div(b), a.checked_rem(b)) {
        (Some(q), Some(r)) => q.saturating_add(usize::from(r > 0)),
        _ => 0,
    }
}

/// [`ceil_div`] for `u64`.
pub(crate) fn ceil_u64(a: u64, b: u64) -> u64 {
    match (a.checked_div(b), a.checked_rem(b)) {
        (Some(q), Some(r)) => q.saturating_add(u64::from(r > 0)),
        _ => 0,
    }
}

/// A component as decoded: its frame parameters and its plane.
#[derive(Debug)]
pub(crate) struct Plane {
    pub(crate) h: usize,
    pub(crate) v: usize,
    table: usize,
    /// The IDCT output size of one block, 1, 2, 4 or 8.
    pub(crate) block_size: usize,
    /// Blocks per row and rows of blocks, padded to whole MCUs.
    blocks_x: usize,
    blocks_y: usize,
    /// Blocks per row and rows that hold image data (a non-interleaved scan codes only these).
    used_x: usize,
    used_y: usize,
    /// Samples: `blocks_x × block_size` wide, `blocks_y × block_size` high.
    pub(crate) samples: Vec<u8>,
    pub(crate) stride: usize,
    /// The progressive coefficients, block by block (empty for a sequential image).
    coefficients: Vec<[i16; 64]>,
    /// The DC prediction for the scan in progress.
    pred: i32,
    /// Whether any scan coded this component.
    pub(crate) seen: bool,
    /// The quantisation table in force when the component's first scan began ([`latch`]).
    quant: Option<[u16; 64]>,
}

/// What the scans gave: the planes, and whether every scan's data was there.
#[derive(Debug)]
pub(crate) struct Decoded {
    pub(crate) info: Info,
    pub(crate) planes: Vec<Plane>,
    pub(crate) max_h: usize,
    pub(crate) max_v: usize,
    /// The scale's block size (the largest components'), 1, 2, 4 or 8.
    pub(crate) min_size: usize,
    /// The output's samples, zeroed, when they were made ready beside the scans.
    pub(crate) output: Option<Vec<u8>>,
    pub(crate) complete: bool,
}

/// The decoder's tables, as DHT, DQT and DRI segments set them.
#[derive(Debug, Default)]
struct Tables {
    quant: [Option<[u16; 64]>; 4],
    dc: [Option<Table>; 4],
    ac: [Option<Table>; 4],
    restart_interval: usize,
}

fn read_dqt(payload: &[u8], tables: &mut Tables) -> Result<(), Error> {
    let mut rest = payload;
    while let Some((&pq_tq, after)) = rest.split_first() {
        let (precision, id) = (pq_tq >> 4, usize::from(pq_tq & 0x0F));
        let len = if precision == 0 { 64 } else { 128 };
        let values = after.get(..len).ok_or(Error::Truncated)?;
        let mut table = [0u16; 64];
        for k in 0..64 {
            let v = if precision == 0 {
                values.get(k).map(|&b| u16::from(b))
            } else {
                u16_at(values, k.saturating_mul(2))
            };
            let slot = table.get_mut(natural(k)).ok_or(Error::Corrupt("table"))?;
            *slot = v.ok_or(Error::Truncated)?;
        }
        *tables.quant.get_mut(id).ok_or(Error::Corrupt("a quantisation table number above 3"))? =
            Some(table);
        rest = after.get(len..).unwrap_or_default();
    }
    Ok(())
}

fn read_dht(payload: &[u8], tables: &mut Tables, meter: &mut Meter<'_>) -> Result<(), Error> {
    let mut rest = payload;
    while let Some((&tc_th, after)) = rest.split_first() {
        meter.spend(TABLE_WORK)?;
        let (class, id) = (tc_th >> 4, usize::from(tc_th & 0x0F));
        let counts: &[u8; 16] = after.first_chunk().ok_or(Error::Truncated)?;
        let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
        let values = after.get(16..16usize.saturating_add(total)).ok_or(Error::Truncated)?;
        let table = Table::new(counts, values)?;
        let slot = match class {
            0 => tables.dc.get_mut(id),
            1 => tables.ac.get_mut(id),
            _ => None,
        };
        *slot.ok_or(Error::Corrupt("a Huffman table class or number out of range"))? = Some(table);
        rest = after.get(16usize.saturating_add(total)..).unwrap_or_default();
    }
    Ok(())
}

/// A scan header (T.81 B.2.3): its components (plane index, DC table, AC table) and the
/// progressive parameters.
#[derive(Debug)]
struct Scan {
    components: Vec<(usize, usize, usize)>,
    ss: usize,
    se: usize,
    ah: u32,
    al: u32,
}

fn read_scan(payload: &[u8], info: &Info, progressive: bool) -> Result<Scan, Error> {
    let (&count, rest) = payload.split_first().ok_or(Error::Truncated)?;
    let count = usize::from(count);
    if count == 0 || count > 4 {
        return Err(Error::Corrupt("a scan of other than 1 to 4 components"));
    }
    let specs = rest.get(..count.saturating_mul(2)).ok_or(Error::Truncated)?;
    let mut components = Vec::new();
    for &[id, tables] in specs.as_chunks::<2>().0 {
        let index = info
            .components
            .iter()
            .position(|c| c.id == id)
            .ok_or(Error::Corrupt("a scan names a component the frame does not have"))?;
        if components.iter().any(|&(i, _, _)| i == index) {
            return Err(Error::Corrupt("a scan names a component twice"));
        }
        push(&mut components, (index, usize::from(tables >> 4), usize::from(tables & 0x0F)))?;
    }
    let params = rest.get(count.saturating_mul(2)..).unwrap_or_default();
    let [ss, se, a, ..] = params else { return Err(Error::Truncated) };
    let (ss, se) = (usize::from(*ss), usize::from(*se));
    let (ah, al) = (u32::from(a >> 4), u32::from(a & 0x0F));
    if progressive {
        // G.1.1.1.1: DC scans are 0..0; AC scans are one component, within 1..63.
        let dc = ss == 0 && se == 0;
        let ac = ss >= 1 && se >= ss && se <= 63 && components.len() == 1;
        if !(dc || ac) || al > 13 || ah > 13 {
            return Err(Error::Corrupt("a progressive scan's parameters are out of range"));
        }
        return Ok(Scan { components, ss, se, ah, al });
    }
    // Table B.3 has 0, 63 and 0 for a sequential scan. Some files say something else (0, 0 and 0, as of a DC scan), and
    // have all 64 coefficients all the same: libjpeg does not go by them either (jdhuff.c), nor do browsers.
    Ok(Scan { components, ss: 0, se: 63, ah: 0, al: 0 })
}

/// Each component's IDCT size at `min` (the scale's), libjpeg's rule (jdmaster.c,
/// `jpeg_core_output_dimensions`).
fn block_size(min: usize, h: usize, v: usize, max_h: usize, max_v: usize) -> usize {
    let mut size = min;
    while size < 8
        && max_h.saturating_mul(min).is_multiple_of(h.saturating_mul(size).saturating_mul(2).max(1))
        && max_v.saturating_mul(min).is_multiple_of(v.saturating_mul(size).saturating_mul(2).max(1))
    {
        size = size.saturating_mul(2);
    }
    size
}

/// The planes for `info` at `scale`, sized before anything is decoded.
fn planes(
    info: &Info,
    scale: Scale,
    limits: Limits,
) -> Result<(Vec<Plane>, usize, usize, usize), Error> {
    let max_h = info.components.iter().map(|c| usize::from(c.h)).max().unwrap_or(1);
    let max_v = info.components.iter().map(|c| usize::from(c.v)).max().unwrap_or(1);
    let (width, height) =
        (usize::try_from(info.width).unwrap_or(0), usize::try_from(info.height).unwrap_or(0));
    // MCUs across and down (A.2.4): of 8·max_h × 8·max_v pixels each.
    let mcus_x = ceil_div(width, max_h.saturating_mul(8));
    let mcus_y = ceil_div(height, max_v.saturating_mul(8));
    let min = scale.eighths();
    let too_large = Error::TooLarge { width: info.width, height: info.height };
    let mut planes = Vec::new();
    let mut total = 0usize;
    for c in &info.components {
        let (h, v) = (usize::from(c.h), usize::from(c.v));
        let size = block_size(min, h, v, max_h, max_v);
        let (blocks_x, blocks_y) = (mcus_x.saturating_mul(h), mcus_y.saturating_mul(v));
        // A component's own size (A.1.1), and its blocks.
        let used_x = ceil_div(ceil_div(width.saturating_mul(h), max_h), 8);
        let used_y = ceil_div(ceil_div(height.saturating_mul(v), max_v), 8);
        let stride = blocks_x.checked_mul(size).ok_or(too_large)?;
        let len =
            stride.checked_mul(blocks_y.checked_mul(size).ok_or(too_large)?).ok_or(too_large)?;
        total = total.saturating_add(len);
        let plane = Plane {
            h,
            v,
            table: usize::from(c.table),
            block_size: size,
            blocks_x,
            blocks_y,
            used_x,
            used_y,
            samples: Vec::new(),
            stride,
            coefficients: Vec::new(),
            pred: 0,
            seen: false,
            quant: None,
        };
        push(&mut planes, plane)?;
    }
    // Every plane together is at most a few times the image: refused past the pixel limit's
    // worth of samples for four components (the padding to whole MCUs adds a little).
    let cap = usize::try_from(limits.max_pixels.saturating_mul(4).saturating_add(1 << 20))
        .unwrap_or(usize::MAX);
    if total > cap {
        return Err(too_large);
    }
    Ok((planes, max_h, max_v, min))
}

/// Writes a block through the IDCT of `plane`'s size at block (`bx`, `by`).
fn put_block(plane: &mut Plane, block: &[i32; 64], bx: usize, by: usize) {
    let s = plane.block_size;
    let (x, y) = (bx.saturating_mul(s), by.saturating_mul(s));
    idct_into(s, block, &mut plane.samples, plane.stride, x, y);
}

/// The inverse DCT of `block` at its scale's size `s`, into `samples` at (`x`, `y`).
#[inline]
fn idct_into(s: usize, block: &[i32; 64], samples: &mut [u8], stride: usize, x: usize, y: usize) {
    // Direct calls, so each IDCT can be inlined here.
    match s {
        8 => idct::islow(block, samples, stride, x, y),
        4 => idct::reduced4(block, samples, stride, x, y),
        2 => idct::reduced2(block, samples, stride, x, y),
        _ => idct::reduced1(block, samples, stride, x, y),
    }
}

/// A progressive plane's inverse DCTs, after its scans, for its rows of blocks in bands (on
/// threads, when the caller asked for them). A sequential image's are done in its scan:
/// deferring them for threads cost more in memory traffic than the threads gave back
/// (measured 2026-12-20: 89 ms against 74 ms at half scale).
struct Finish<'a> {
    size: usize,
    stride: usize,
    blocks_x: usize,
    coefficients: &'a [[i16; 64]],
    quant: [u16; 64],
}

impl Finish<'_> {
    /// The rows of blocks from `first` that `samples` holds (whole rows of blocks only).
    fn rows(&self, first: usize, samples: &mut [u8]) {
        let row_bytes = self.stride.saturating_mul(self.size).max(1);
        let rows = samples.len().checked_div(row_bytes).unwrap_or(0);
        let mut dequantised = [0i32; 64];
        // Counted by hand: `enumerate` and open ranges carry overflow panics.
        let mut y = 0usize;
        for by in first..first.saturating_add(rows) {
            for bx in 0..self.blocks_x {
                let at = by.saturating_mul(self.blocks_x).saturating_add(bx);
                let Some(c) = self.coefficients.get(at) else { continue };
                for ((d, &c), &q) in dequantised.iter_mut().zip(c).zip(&self.quant) {
                    *d = i32::from(c).wrapping_mul(i32::from(q));
                }
                let x = bx.saturating_mul(self.size);
                idct_into(self.size, &dequantised, samples, self.stride, x, y);
            }
            y = y.saturating_add(self.size);
        }
    }
}

/// Runs every plane's deferred inverse DCTs, in up to `threads` bands of rows each.
fn finish(planes: &mut [Plane], threads: usize) {
    for p in planes.iter_mut() {
        let coefficients = std::mem::take(&mut p.coefficients);
        // No table: no scan coded the component, and it is filled with grey instead.
        let Some(quant) = p.quant.filter(|_| !coefficients.is_empty()) else { continue };
        let job = Finish {
            size: p.block_size,
            stride: p.stride,
            blocks_x: p.blocks_x.max(1),
            coefficients: &coefficients,
            quant,
        };
        let band_rows = p.blocks_y.div_ceil(threads.max(1)).max(1);
        let band = band_rows.saturating_mul(p.block_size).saturating_mul(p.stride);
        crate::bands(&mut p.samples, band, |index, samples| {
            job.rows(index.saturating_mul(band_rows), samples);
        });
    }
}

/// Fills block (`bx`, `by`) of `plane` with mid-grey (128), as libjpeg shows a block no data
/// reached.
fn grey_block(plane: &mut Plane, bx: usize, by: usize) {
    let s = plane.block_size;
    let (x, y) = (bx.saturating_mul(s), by.saturating_mul(s));
    for row in 0..s {
        let at = y.saturating_add(row).saturating_mul(plane.stride).saturating_add(x);
        if let Some(dst) = plane.samples.get_mut(at..at.saturating_add(s)) {
            dst.fill(128);
        }
    }
}

/// Writes `value × quant` at zigzag position `k` ([`natural`]) of `block`.
#[inline]
fn store(block: &mut [i32; 64], quant: &[u16; 64], k: usize, value: i16) {
    let n = natural(k);
    if let (Some(slot), Some(&q)) = (block.get_mut(n), quant.get(n)) {
        *slot = i32::from(value).wrapping_mul(i32::from(q));
    }
}

/// A DC difference, by symbol and bits. 8-bit samples need at most 11 (F.1.2.1.1); more is
/// damage, read as it stands.
fn dc_difference(bits: &mut Bits<'_>, dc: &Table) -> i32 {
    let s = bits.symbol(dc);
    if s > 11 {
        bits.damage();
    }
    bits.receive_extend(s)
}

/// One block of a sequential scan (F.2.2): DC difference, then AC run/size pairs, each stored
/// dequantised into `block` (which the caller has zeroed). Nothing here fails: damaged data
/// decodes to something, as in libjpeg, and `bits` remembers it.
fn sequential_block(
    bits: &mut Bits<'_>,
    dc: &Table,
    ac: &Table,
    quant: &[u16; 64],
    pred: &mut i32,
    block: &mut [i32; 64],
) {
    // The DC difference: in one lookup when its code and bits fit (a DC symbol is a size with
    // run 0: Table::for_dc), else by symbol and bits.
    let diff = match bits.fast_ac(dc) {
        Some((_, value)) => i32::from(value),
        None => dc_difference(bits, dc),
    };
    *pred = pred.wrapping_add(diff);
    store(block, quant, 0, low16(*pred));
    // k stays below 64 + 16: each step adds at most 16.
    let mut k = 1usize;
    while k < 64 {
        if let Some((run, value)) = bits.fast_ac(ac) {
            k = k.wrapping_add(usize::from(run));
            store(block, quant, k, value);
            k = k.wrapping_add(1);
            continue;
        }
        let rs = bits.symbol(ac);
        let (r, s) = (usize::from(rs >> 4), rs & 0x0F);
        if s == 0 {
            if r != 15 {
                break;
            }
            k = k.wrapping_add(16);
            continue;
        }
        k = k.wrapping_add(r);
        store(block, quant, k, low16(bits.receive_extend(s)));
        k = k.wrapping_add(1);
    }
    // A block ends at 64 exactly, or by its end code: a run past it is damage. (libjpeg does not
    // say so; it is often the only sign.)
    if k > 64 {
        bits.damage();
    }
}

/// An i32 as a coefficient: a valid stream's always fits; a damaged one's keeps its low 16 bits,
/// as libjpeg's cast does.
fn low16(v: i32) -> i16 {
    let [a, b, _, _] = v.to_le_bytes();
    i16::from_le_bytes([a, b])
}

/// The blocks a scan visits, in order, as (component in the scan, block x, block y), MCU by MCU: an
/// interleaved scan's MCU holds h×v blocks of each component; a single-component scan's holds
/// one block, over the component's own blocks only (A.2.2).
fn mcu_blocks(
    scan: &Scan,
    planes: &[Plane],
    mcu: usize,
    mcus_x: usize,
    out: &mut Vec<(usize, usize, usize)>,
) {
    out.clear();
    if let [(index, _, _)] = scan.components.as_slice() {
        if let Some(p) = planes.get(*index) {
            let per_row = p.used_x.max(1);
            out.push((
                0,
                mcu.checked_rem(per_row).unwrap_or(0),
                mcu.checked_div(per_row).unwrap_or(0),
            ));
        }
        return;
    }
    let (mx, my) = (mcu.checked_rem(mcus_x).unwrap_or(0), mcu.checked_div(mcus_x).unwrap_or(0));
    for (slot, &(index, _, _)) in (0..scan.components.len()).zip(&scan.components) {
        let Some(p) = planes.get(index) else { continue };
        for by in 0..p.v {
            for bx in 0..p.h {
                out.push((
                    slot,
                    mx.saturating_mul(p.h).saturating_add(bx),
                    my.saturating_mul(p.v).saturating_add(by),
                ));
            }
        }
    }
}

/// The work of an inverse DCT of one block of `block_size` × `block_size` output samples.
fn idct_work(block_size: usize) -> u64 {
    let samples = u64::try_from(block_size.saturating_mul(block_size)).unwrap_or(u64::MAX);
    samples.saturating_mul(IDCT_SAMPLE_WORK)
}

/// The work of a scan: each block it visits, plus the inverse DCT of each in a sequential
/// image (a progressive one's come at the end), plus refinement's coefficient corrections.
fn scan_work(scan: &Scan, planes: &[Plane], mcus: (usize, usize), progressive: bool) -> u64 {
    let blocks = scan_blocks(scan, planes, mcus);
    let largest = scan
        .components
        .iter()
        .filter_map(|&(index, _, _)| planes.get(index).map(|p| p.block_size))
        .max()
        .unwrap_or(8);
    let per_block = if !progressive {
        VISIT_WORK.saturating_add(idct_work(largest))
    } else if scan.ss > 0 && scan.ah > 0 {
        REFINE_VISIT_WORK
    } else {
        VISIT_WORK
    };
    blocks.saturating_mul(per_block)
}

/// The blocks a scan visits: its MCUs times the blocks in each.
fn scan_blocks(scan: &Scan, planes: &[Plane], (mcus_x, mcus_y): (usize, usize)) -> u64 {
    let mcus = u64::try_from(mcu_count(scan, planes, mcus_x, mcus_y)).unwrap_or(u64::MAX);
    if scan.components.len() == 1 {
        return mcus;
    }
    let per_mcu: usize = scan
        .components
        .iter()
        .map(|&(index, _, _)| planes.get(index).map_or(0, |p| p.h.saturating_mul(p.v)))
        .fold(0, usize::saturating_add);
    mcus.saturating_mul(u64::try_from(per_mcu).unwrap_or(u64::MAX))
}

/// The MCUs a scan holds.
fn mcu_count(scan: &Scan, planes: &[Plane], mcus_x: usize, mcus_y: usize) -> usize {
    if let [(index, _, _)] = scan.components.as_slice() {
        planes.get(*index).map_or(0, |p| p.used_x.saturating_mul(p.used_y))
    } else {
        mcus_x.saturating_mul(mcus_y)
    }
}

/// The progressive state carried between blocks of a scan.
struct Progress {
    eobrun: u32,
}

/// One block of a progressive scan (G.1.2), updating its coefficients.
fn progressive_block(
    bits: &mut Bits<'_>,
    scan: &Scan,
    dc: Option<&Table>,
    ac: Option<&Table>,
    coef: &mut [i16; 64],
    pred: &mut i32,
    state: &mut Progress,
) {
    let al = scan.al;
    if scan.ss == 0 {
        // DC: the first scan codes the difference, a refinement one more bit (G.1.2.1).
        if scan.ah == 0 {
            // `begin` refused a scan without its tables.
            let Some(dc) = dc else { return };
            *pred = pred.wrapping_add(dc_difference(bits, dc));
            coef[0] = low16(pred.wrapping_shl(al));
        } else if bits.bit() == 1 {
            coef[0] = low16(i32::from(coef[0]) | 1i32.wrapping_shl(al));
        }
        return;
    }
    let Some(ac) = ac else { return };
    if scan.ah == 0 {
        ac_first(bits, scan, ac, coef, state);
    } else {
        ac_refine(bits, scan, ac, coef, state);
    }
}

/// The first AC scan of a band (G.1.2.2): run/size pairs, and end-of-band runs across blocks.
fn ac_first(
    bits: &mut Bits<'_>,
    scan: &Scan,
    ac: &Table,
    coef: &mut [i16; 64],
    state: &mut Progress,
) {
    if state.eobrun > 0 {
        state.eobrun = state.eobrun.saturating_sub(1);
        return;
    }
    let mut k = scan.ss;
    while k <= scan.se {
        if let Some((run, value)) = bits.fast_ac(ac) {
            k = k.saturating_add(usize::from(run));
            if let Some(slot) = coef.get_mut(natural(k)) {
                *slot = low16(i32::from(value).wrapping_shl(scan.al));
            }
            k = k.saturating_add(1);
            continue;
        }
        let rs = bits.symbol(ac);
        let (r, s) = (u32::from(rs >> 4), rs & 0x0F);
        if s == 0 {
            if r < 15 {
                // EOBr: this block and the next 2^r + extra - 1 end here.
                state.eobrun = 1u32.wrapping_shl(r).wrapping_add(bits.bits(r)).wrapping_sub(1);
                break;
            }
            k = k.saturating_add(16);
            continue;
        }
        k = k.saturating_add(usize::try_from(r).unwrap_or(0));
        let value = low16(bits.receive_extend(s).wrapping_shl(scan.al));
        if let Some(slot) = coef.get_mut(natural(k)) {
            *slot = value;
        }
        k = k.saturating_add(1);
    }
    // As in a sequential block: a run past the band's end is damage.
    if k > scan.se.saturating_add(1) {
        bits.damage();
    }
}

/// A refinement bit for a coefficient already non-zero (G.1.2.3): away from zero by 2^al.
fn refine(bits: &mut Bits<'_>, coef: &mut i16, p1: i32) {
    if *coef != 0 && bits.bit() == 1 {
        let c = i32::from(*coef);
        if c & p1 == 0 {
            *coef = low16(if c >= 0 { c.wrapping_add(p1) } else { c.wrapping_sub(p1) });
        }
    }
}

/// An AC refinement scan (G.1.2.3), as libjpeg's `decode_mcu_AC_refine`.
fn ac_refine(
    bits: &mut Bits<'_>,
    scan: &Scan,
    ac: &Table,
    coef: &mut [i16; 64],
    state: &mut Progress,
) {
    let p1 = 1i32.wrapping_shl(scan.al);
    let mut k = scan.ss;
    // k is at most Se (63) wherever a coefficient is read below.
    let at = natural;
    if state.eobrun == 0 {
        while k <= scan.se {
            let rs = bits.symbol(ac);
            let (mut r, s) = (i32::from(rs >> 4), rs & 0x0F);
            let mut value = 0i32;
            if s != 0 {
                // A newly non-zero coefficient is ±2^al. Its size must be 1: another is damage,
                // and read as 1.
                if s != 1 {
                    bits.damage();
                }
                value = if bits.bit() == 1 { p1 } else { p1.wrapping_neg() };
            } else if r != 15 {
                state.eobrun = 1u32
                    .wrapping_shl(u32::try_from(r).unwrap_or(0))
                    .wrapping_add(bits.bits(u32::try_from(r).unwrap_or(0)));
                break;
            }
            // Past r zero coefficients, refining the non-zero ones on the way.
            while k <= scan.se {
                let Some(c) = coef.get_mut(at(k)) else { break };
                if *c != 0 {
                    refine(bits, c, p1);
                } else {
                    if r == 0 {
                        break;
                    }
                    r = r.saturating_sub(1);
                }
                k = k.saturating_add(1);
            }
            // Damaged data may have carried k past the band: written there, as libjpeg does.
            if value != 0
                && let Some(c) = coef.get_mut(natural(k))
            {
                *c = low16(value);
            }
            k = k.saturating_add(1);
        }
    }
    if state.eobrun > 0 {
        // Within an end-of-band run: only refinement bits for the non-zero coefficients.
        while k <= scan.se {
            if let Some(c) = coef.get_mut(at(k)) {
                refine(bits, c, p1);
            }
            k = k.saturating_add(1);
        }
        state.eobrun = state.eobrun.saturating_sub(1);
    }
}

/// A scan component, its tables resolved.
struct ScanPart<'a> {
    index: usize,
    dc: Option<&'a Table>,
    ac: Option<&'a Table>,
    /// The component's latched table: a copy, since its plane is written meanwhile.
    quant: [u16; 64],
}

/// Fixes the quantisation table of each component `scan` is the first to code, as libjpeg does
/// (jdinput.c, `latch_quant_tables`): a table slot may be redefined between scans for another
/// component (T.81 B.2.4.1), which must not change the ones already begun.
fn latch(scan: &Scan, tables: &Tables, planes: &mut [Plane]) -> Result<(), Error> {
    for &(index, _, _) in &scan.components {
        if let Some(p) = planes.get_mut(index)
            && p.quant.is_none()
        {
            p.quant = tables.quant.get(p.table).copied().flatten();
            if p.quant.is_none() {
                return Err(Error::Corrupt("a component uses a quantisation table never defined"));
            }
        }
    }
    Ok(())
}

/// Puts the usual tables in place of those that a sequential scan names and the file never gave. (Of progressive ones there are none that fit.)
fn complement(scan: &Scan, tables: &mut Tables, meter: &mut Meter<'_>) -> Result<(), Error> {
    for &(_, dc, ac) in &scan.components {
        let slots = [
            (tables.dc.get_mut(dc), usual::DC.get(dc)),
            (tables.ac.get_mut(ac), usual::AC.get(ac)),
        ];
        for (slot, usual) in slots {
            let (Some(slot @ None), Some((counts, values))) = (slot, usual) else { continue };
            meter.spend(TABLE_WORK)?;
            *slot = Some(Table::new(counts, values)?);
        }
    }
    Ok(())
}

/// The scan `payload` heads, once nothing about it is refused; its components' quantisation tables
/// latched.
///
/// # Errors
/// [`Error::Truncated`] or [`Error::Corrupt`] for a header [`read_scan`] refuses, a table it needs
/// and does not have, or a sequential scan of a component already coded: each is coded once
/// (T.81 F.1), so a second scan comes from damage, and would write over good blocks.
fn begin(
    payload: &[u8],
    info: &Info,
    tables: &mut Tables,
    planes: &mut [Plane],
    meter: &mut Meter<'_>,
) -> Result<Scan, Error> {
    let scan = read_scan(payload, info, info.progressive)?;
    if !info.progressive {
        complement(&scan, tables, meter)?;
    }
    let (first_dc, bands) =
        if info.progressive { (scan.ss == 0 && scan.ah == 0, scan.ss > 0) } else { (true, true) };
    for &(index, dc, ac) in &scan.components {
        let dc = tables.dc.get(dc).and_then(Option::as_ref);
        let ac = tables.ac.get(ac).and_then(Option::as_ref);
        if (first_dc && dc.is_none()) || (bands && ac.is_none()) {
            return Err(Error::Corrupt("a scan uses a Huffman table never defined"));
        }
        if first_dc && !dc.is_some_and(Table::for_dc) {
            return Err(Error::Corrupt("a DC table with a symbol that is no size"));
        }
        if !info.progressive && planes.get(index).is_some_and(|p| p.seen) {
            return Err(Error::Corrupt("a sequential image codes a component twice"));
        }
    }
    latch(&scan, tables, planes)?;
    Ok(scan)
}

/// Decodes one scan's entropy-coded data: true when nothing was wrong with it. Damage never stops
/// it: as in libjpeg, a bad code reads as zero, blocks past the data are left mid-grey (or, in a
/// progressive image, as earlier scans left them), and decoding takes hold again at the next
/// restart marker.
///
/// # Errors
/// [`Error::OutOfMemory`], and [`Error::WorkLimit`] when it is stopped.
fn decode_scan(
    data: &[u8],
    scan: &Scan,
    tables: &Tables,
    planes: &mut [Plane],
    mcus: (usize, usize),
    progressive: bool,
    meter: &Meter<'_>,
) -> Result<bool, Error> {
    let (mcus_x, mcus_y) = mcus;
    let total = mcu_count(scan, planes, mcus_x, mcus_y);
    let mut bits = Bits::new(data);
    let mut state = Progress { eobrun: 0 };
    for &(index, _, _) in &scan.components {
        if let Some(p) = planes.get_mut(index) {
            p.pred = 0;
            p.seen = true;
        }
    }
    // An MCU's blocks: at most 10 (B.2.3), so filling it below never grows it.
    let mut blocks = Vec::new();
    blocks.try_reserve_exact(10).map_err(|_e| Error::OutOfMemory)?;
    let interval = tables.restart_interval;
    // Each scan component's tables, resolved once.
    let mut parts = Vec::new();
    for &(index, dc, ac) in &scan.components {
        let part = ScanPart {
            index,
            dc: tables.dc.get(dc).and_then(Option::as_ref),
            ac: tables.ac.get(ac).and_then(Option::as_ref),
            quant: planes
                .get(index)
                .and_then(|p| p.quant)
                .ok_or(Error::Corrupt("a scan of a component with no table"))?,
        };
        push(&mut parts, part)?;
    }
    // MCUs a row: a single-component scan's own blocks across, else the frame's MCUs.
    let per_row = match parts.as_slice() {
        [part] => planes.get(part.index).map_or(1, |p| p.used_x.max(1)),
        _ => mcus_x.max(1),
    };
    let (mut cx, mut cy) = (0usize, 0usize);
    // The number of the restart marker due next (F.1.1.5.2: 0 to 7, in turn).
    let mut due = 0u8;
    for mcu in 0..total {
        if cx == 0 {
            meter.go_on()?;
        }

        if mcu > 0 && mcu.checked_rem(interval) == Some(0) {
            bits.restart(due);
            due = due.wrapping_add(1) & 7;
            state.eobrun = 0;
            for &(index, _, _) in &scan.components {
                if let Some(p) = planes.get_mut(index) {
                    p.pred = 0;
                }
            }
        }
        // Past the data: this MCU's blocks are mid-grey, as libjpeg leaves them (a progressive
        // image's keep what earlier scans gave them), and so are the rest when no restart marker
        // can bring more.
        if bits.insufficient() {
            if !progressive {
                let last = if interval == 0 { total } else { mcu.saturating_add(1) };
                for rest in mcu..last {
                    mcu_blocks(scan, planes, rest, mcus_x, &mut blocks);
                    for &(slot, bx, by) in &blocks {
                        if let Some(plane) = parts.get(slot).and_then(|p| planes.get_mut(p.index)) {
                            grey_block(plane, bx, by);
                        }
                    }
                }
            }
            if interval == 0 {
                break;
            }
            (cx, cy) = next_mcu(cx, cy, per_row);
            continue;
        }
        if let [part] = parts.as_slice() {
            decode_block(&mut bits, scan, part, planes, &mut state, progressive, cx, cy);
        } else {
            for part in &parts {
                let (h, v) = planes.get(part.index).map_or((0, 0), |p| (p.h, p.v));
                for by in 0..v {
                    for bx in 0..h {
                        let (x, y) = (
                            cx.wrapping_mul(h).wrapping_add(bx),
                            cy.wrapping_mul(v).wrapping_add(by),
                        );
                        decode_block(&mut bits, scan, part, planes, &mut state, progressive, x, y);
                    }
                }
            }
        }
        (cx, cy) = next_mcu(cx, cy, per_row);
    }
    Ok(!bits.damaged())
}

/// The MCU after the one at (`cx`, `cy`), of `per_row` to a row.
#[inline]
fn next_mcu(cx: usize, cy: usize, per_row: usize) -> (usize, usize) {
    let next = cx.wrapping_add(1);
    if next >= per_row { (0, cy.wrapping_add(1)) } else { (next, cy) }
}

/// One block of a scan at block (`bx`, `by`) of `part`'s plane.
#[inline]
#[expect(
    clippy::too_many_arguments,
    reason = "the scan's state, passed apart so each borrow is its own"
)]
fn decode_block(
    bits: &mut Bits<'_>,
    scan: &Scan,
    part: &ScanPart<'_>,
    planes: &mut [Plane],
    state: &mut Progress,
    progressive: bool,
    bx: usize,
    by: usize,
) {
    let Some(plane) = planes.get_mut(part.index) else { return };
    if progressive {
        let at = by.saturating_mul(plane.blocks_x).saturating_add(bx);
        let Some(coef) = plane.coefficients.get_mut(at) else { return };
        progressive_block(bits, scan, part.dc, part.ac, coef, &mut plane.pred, state);
        return;
    }
    let (Some(dc), Some(ac)) = (part.dc, part.ac) else { return };
    let mut block = [0i32; 64];
    sequential_block(bits, dc, ac, &part.quant, &mut plane.pred, &mut block);
    if bx < plane.blocks_x && by < plane.blocks_y {
        put_block(plane, &block, bx, by);
    }
}

/// Work a decode may do, in units of about a nanosecond, counted before each step is taken:
/// whatever the outcome, `spent` says what was done, so a caller that pays for work can always
/// pay it.
pub(crate) struct Meter<'w> {
    spent: &'w mut u64,
    max: u64,
    /// Set by another thread when the image is wanted no more.
    stop: Option<&'w AtomicBool>,
}

impl<'w> Meter<'w> {
    pub(crate) fn new(spent: &'w mut u64, max: u64) -> Self {
        Self { spent, max, stop: None }
    }

    /// The same, that also ends once `stop` is set.
    pub(crate) fn until(spent: &'w mut u64, max: u64, stop: &'w AtomicBool) -> Self {
        Self { spent, max, stop: Some(stop) }
    }

    /// Whether to go on; [`Error::WorkLimit`] if nobody wants the image any more.
    fn go_on(&self) -> Result<(), Error> {
        if self.stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
            return Err(Error::WorkLimit);
        }
        Ok(())
    }

    /// Counts `units`; past the allowance, [`Error::WorkLimit`].
    pub(crate) fn spend(&mut self, units: u64) -> Result<(), Error> {
        *self.spent = self.spent.saturating_add(units);
        if *self.spent > self.max { Err(Error::WorkLimit) } else { Ok(()) }
    }
}

/// Work per byte of data walked: once by the probe, once by the segment reader.
const BYTE_WORK: u64 = 1;
/// Work per Huffman table built: two 2048-entry lookahead tables filled.
const TABLE_WORK: u64 = 4096;
/// Work per block a scan visits, before any inverse DCT: reading its coefficients.
const VISIT_WORK: u64 = 16;
/// Work per block an AC refinement scan visits: up to 63 coefficients corrected, even inside
/// an end-of-band run.
const REFINE_VISIT_WORK: u64 = 64;
/// Work per output sample of an inverse DCT (and its store): a full-scale 8×8 block is 256.
const IDCT_SAMPLE_WORK: u64 = 4;
/// Bytes allocated per unit of work: zeroed memory costs little until it is touched.
const BYTES_PER_WORK: u64 = 64;

/// A vector of `len` copies of `value`, or [`Error::OutOfMemory`] when it cannot be had.
fn filled<T: Clone>(len: usize, value: T, meter: &mut Meter<'_>) -> Result<Vec<T>, Error> {
    let bytes = len.saturating_mul(std::mem::size_of::<T>());
    meter.spend(u64::try_from(bytes).unwrap_or(u64::MAX) / BYTES_PER_WORK)?;
    repeated(len, value)
}

/// Reads every scan of `data` into `planes`: true when nothing was missing or damaged.
///
/// Once a scan has decoded, damage to a later segment costs that segment only: it is passed over,
/// and the next marker looked for. (libjpeg gives up there; for a progressive image that would
/// lose every scan already read.)
fn read_scans(
    data: &[u8],
    info: &Info,
    planes: &mut [Plane],
    mcus: (usize, usize),
    meter: &mut Meter<'_>,
) -> Result<bool, Error> {
    let mut reader = Reader::new(data)?;
    let mut tables = Tables::default();
    let mut complete = true;
    let mut scans = 0usize;
    loop {
        let read = match reader.next_segment() {
            Ok(Segment { marker: code::EOI, stray, .. }) => {
                complete &= !stray;
                break;
            }
            Ok(segment) => {
                // Before the first scan, stray bytes cost nothing; after it, they are likely
                // what is left of a scan whose header was lost.
                complete &= !segment.stray || scans == 0;
                read_segment(segment, &mut reader, info, &mut tables, planes, mcus, meter)
            }
            Err(e) => Err(e),
        };
        match read {
            Ok(Read::Scan { whole }) => {
                complete &= whole;
                scans = scans.saturating_add(1);
            }
            Ok(Read::Other) => {}
            Err(e @ (Error::OutOfMemory | Error::WorkLimit | Error::TooLarge { .. })) => {
                return Err(e);
            }
            // Data ending without EOI, or damage: what was decoded stands.
            Err(e @ (Error::Truncated | Error::Corrupt(_) | Error::Unsupported(_))) => {
                complete = false;
                if reader.at_end() {
                    break;
                }
                if scans == 0 {
                    return Err(e);
                }
            }
        }
    }
    if scans == 0 {
        return Err(Error::Corrupt("an image with no scan"));
    }
    Ok(complete)
}

/// What a segment was.
enum Read {
    /// A scan, decoded: `whole` when nothing was wrong with its data.
    Scan {
        whole: bool,
    },
    Other,
}

/// Reads one segment into `tables`, or decodes the scan it heads.
fn read_segment(
    Segment { marker, payload, .. }: Segment<'_>,
    reader: &mut Reader<'_>,
    info: &Info,
    tables: &mut Tables,
    planes: &mut [Plane],
    mcus: (usize, usize),
    meter: &mut Meter<'_>,
) -> Result<Read, Error> {
    match marker {
        code::DQT => read_dqt(payload, tables)?,
        code::DHT => read_dht(payload, tables, meter)?,
        code::DRI => {
            tables.restart_interval = usize::from(u16_at(payload, 0).ok_or(Error::Truncated)?);
        }
        code::SOS => {
            let entropy = reader.skip_entropy();
            let scan = begin(payload, info, tables, planes, meter)?;
            // An AC scan whose components are all decoded 1×1 (eighth scale) cannot change the
            // output: the 1×1 IDCT reads the DC coefficient alone. Skipped, unread (its markers
            // were already checked).
            let unread = info.progressive
                && scan.ss > 0
                && scan
                    .components
                    .iter()
                    .all(|&(i, _, _)| planes.get(i).is_some_and(|p| p.block_size == 1));
            if unread {
                return Ok(Read::Scan { whole: true });
            }
            meter.spend(scan_work(&scan, planes, mcus, info.progressive))?;
            let whole = decode_scan(entropy, &scan, tables, planes, mcus, info.progressive, meter)?;
            return Ok(Read::Scan { whole });
        }
        _ => {}
    }
    Ok(Read::Other)
}

/// Decodes every scan of `data` into planes at `scale`, counting its work on `meter`; in the memory of `room` where that is enough.
pub(crate) fn decode(
    data: &[u8],
    scale: Scale,
    limits: Limits,
    meter: &mut Meter<'_>,
    threads: usize,
    room: Vec<Vec<u8>>,
) -> Result<Decoded, Error> {
    let walked = u64::try_from(data.len()).unwrap_or(u64::MAX).saturating_mul(2);
    meter.spend(walked.saturating_mul(BYTE_WORK))?;
    let info = probe(data, limits)?;
    let (mut planes, max_h, max_v, min_size) = planes(&info, scale, limits)?;
    let progressive = info.progressive;
    let mut room = room.into_iter();
    for p in &mut planes {
        let len = p.stride.saturating_mul(p.blocks_y.saturating_mul(p.block_size));
        // Zeroed: every block is then written, by the IDCT, or mid-grey where no scan reached
        // it (`grey_block`).
        p.samples = match room.next() {
            Some(mut own) if own.capacity() >= len => {
                meter.spend(u64::try_from(len).unwrap_or(u64::MAX) / BYTES_PER_WORK)?;
                own.clear();
                own.resize(len, 0);
                own
            }
            _ => filled(len, 0, meter)?,
        };
        if progressive {
            p.coefficients = filled(p.blocks_x.saturating_mul(p.blocks_y), [0i16; 64], meter)?;
        }
    }
    let width = usize::try_from(info.width).unwrap_or(0);
    let height = usize::try_from(info.height).unwrap_or(0);
    let mcus =
        (ceil_div(width, max_h.saturating_mul(8)), ceil_div(height, max_v.saturating_mul(8)));
    // The output, charged like the planes. On threads, a sequential image's is made ready beside
    // its scans: clearing 72 MB (24 MP) on one thread afterwards took 20 ms. A progressive one's
    // waits until its coefficients are freed, so that it holds no more memory than without.
    let (out_w, out_h) = scale.output_size(info.width, info.height);
    let samples = u64::from(out_w)
        .saturating_mul(u64::from(out_h))
        .saturating_mul(u64::try_from(info.components.len()).unwrap_or(u64::MAX));
    meter.spend(samples / BYTES_PER_WORK)?;
    let (output, complete) = if threads > 1 && !progressive {
        let len = usize::try_from(samples).map_err(|_e| Error::OutOfMemory)?;
        let (output, complete) = crate::beside(
            len,
            || repeated(len, 0u8),
            || read_scans(data, &info, &mut planes, mcus, meter),
        );
        (output.map(Some), complete)
    } else {
        (Ok(None), read_scans(data, &info, &mut planes, mcus, meter))
    };
    // What is wrong with the image comes before a want of memory for it.
    let mut complete = complete?;
    let output = output?;
    if progressive {
        for p in &planes {
            let blocks = u64::try_from(p.coefficients.len()).unwrap_or(u64::MAX);
            let per_block = idct_work(p.block_size).saturating_add(VISIT_WORK);
            meter.spend(blocks.saturating_mul(per_block))?;
        }
    }
    finish(&mut planes, threads);
    // A component no scan coded is mid-grey, as libjpeg leaves it.
    for p in planes.iter_mut().filter(|p| !p.seen) {
        p.samples.fill(128);
    }
    complete &= planes.iter().all(|p| p.seen);
    Ok(Decoded { info, planes, max_h, max_v, min_size, output, complete })
}
