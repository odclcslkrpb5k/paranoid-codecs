//! Puts the layers together, a band of rows after the other: what is worked on at once is small.

use crate::blend::{How, Noise, is_known, part_way, put};
use crate::file::{Document, Keep, Layer, Space};
use crate::tiles::{Band, Part, Pixel, Room, SIDE, part_of};
use crate::{Error, Meter, Missing, many};
use paranoid_pixels::{Look, Shade};
use std::ops::Range;

/// The mode of a layer that hides what is under it; that of a group whose layers go on what is under the
/// group; and that of pixels that are there or not.
const NORMAL: u32 = 28;
const PASS: u32 = 61;
const DISSOLVE: u32 = 1;
/// Groups in groups, at most; and how many pixels the places they are worked on in may have together (256 MB),
/// so that a wide picture may have fewer.
const MAX_DEPTH: usize = 64;
const MAX_ROOM: usize = 1 << 24;
/// Units of work a layer in a band; a pixel of a place to work in; and one put on another plainly, in a mode
/// that works on light, on colours as they are stored, or in Lab.
const LAYER_WORK: u64 = 32;
const ROOM_WORK: u64 = 1;
const PLAIN_WORK: u64 = 4;
const LINEAR_WORK: u64 = 8;
const SEEN_WORK: u64 = 32;
const LAB_WORK: u64 = 24;
/// And of noise: what begins it, a row of it, a pixel.
const NOISE_WORK: u64 = 1 << 14;
const ROW_WORK: u64 = 2048;
const DOT_WORK: u64 = 4;

struct Painter<'a, 'm> {
    document: &'a Document<'a>,
    meter: &'m mut Meter,
    room: Room,
    noise: Option<Noise>,
    band: Band,
    missing: Missing,
}

/// All layers put together, RGBA; and what of it is not as GIMP has it.
pub(crate) fn picture(
    document: &Document<'_>,
    meter: &mut Meter,
) -> Result<(Vec<u8>, Missing), Error> {
    let size = |v: u32| usize::try_from(v).map_err(|_e| Error::OutOfMemory);
    let (width, height) = (size(document.size.0)?, size(document.size.1)?);
    let row = width.checked_mul(4).ok_or(Error::OutOfMemory)?;
    let mut out = many(row.checked_mul(height).ok_or(Error::OutOfMemory)?, 0u8)?;
    let mut canvas = many(width.saturating_mul(SIDE.min(height)), [0.0; 4])?;
    let shade = Shade::new(Look::default());
    let band = Band { top: 0, rows: 0, width };
    let mut missing = Missing::default();
    missing.damage(!document.whole);
    let mut painter = Painter { document, meter, room: Room::new()?, noise: None, band, missing };
    for (rows, top) in out.chunks_mut(row.saturating_mul(SIDE)).zip((0..height).step_by(SIDE)) {
        painter.band = Band { top, rows: SIDE.min(height.saturating_sub(top)), width };
        canvas.fill([0.0; 4]);
        match painter.stack(0..document.layers.len(), &mut canvas, &mut true, 0) {
            // What is done is shown.
            Err(Error::WorkLimit) if top > 0 => {
                painter.missing.limit(true);
                break;
            }
            other => other?,
        }
        for (slot, &[r, g, b, alpha]) in rows.as_chunks_mut::<4>().0.iter_mut().zip(&canvas) {
            let alpha = Shade::alpha(alpha);
            // (What is not seen has no colour.)
            *slot = if alpha == 0 {
                [0; 4]
            } else {
                [shade.byte(r), shade.byte(g), shade.byte(b), alpha]
            };
        }
    }
    Ok((out, painter.missing))
}

impl Painter<'_, '_> {
    /// How deep groups may be in others.
    fn deepest(&self) -> usize {
        let pixels = self.band.width.saturating_mul(self.band.rows);
        MAX_ROOM.checked_div(pixels).unwrap_or(0).min(MAX_DEPTH)
    }

    /// A place to work in, with nothing there.
    fn clear(&mut self) -> Result<Vec<Pixel>, Error> {
        let pixels = self.band.width.saturating_mul(self.band.rows);
        self.meter.each(pixels, ROOM_WORK)?;
        many(pixels, [0.0; 4])
    }

    /// Puts some layers, those in the same group, on a canvas, from the lowest up. `bare` is whether nothing
    /// is there yet.
    fn stack(
        &mut self,
        range: Range<usize>,
        canvas: &mut [Pixel],
        bare: &mut bool,
        depth: usize,
    ) -> Result<(), Error> {
        let document = self.document;
        // The list is from the top down, and what is in a group is only found from its start.
        let mut own = Vec::new();
        let mut at = range.start;
        while let Some(layer) = document.layers.get(at).filter(|_| at < range.end) {
            self.meter.spend(LAYER_WORK)?;
            if layer.opacity > 0.0 {
                crate::push(&mut own, (at, layer))?;
            }
            at = layer.end.max(at.saturating_add(1));
        }
        for (at, layer) in own.into_iter().rev() {
            self.missing.leave_out(layer.effects || !is_known(layer.mode));
            let first = std::mem::replace(bare, false);
            let inside = at.saturating_add(1)..layer.end;
            if layer.group && depth >= self.deepest() {
                self.missing.limit(true);
            } else if layer.group && layer.mode == PASS {
                self.pass(layer, inside, canvas, (first, depth))?;
            } else {
                self.one(layer, inside, canvas, (first, depth))?;
            }
        }
        Ok(())
    }

    /// A group whose layers go on what is under it.
    fn pass(
        &mut self,
        layer: &Layer,
        inside: Range<usize>,
        canvas: &mut [Pixel],
        (mut first, depth): (bool, usize),
    ) -> Result<(), Error> {
        let depth = depth.saturating_add(1);
        if layer.opacity >= 1.0 && layer.mask.is_none() {
            return self.stack(inside, canvas, &mut first, depth);
        }
        let mut made = self.clear()?;
        for (slot, &pixel) in made.iter_mut().zip(canvas.iter()) {
            *slot = pixel;
        }
        self.stack(inside, &mut made, &mut first, depth)?;
        let mut much = self.clear()?;
        self.meter.each(much.len(), LINEAR_WORK)?;
        let part = part_of(layer, self.band);
        if layer.mask.is_some() {
            for row in rows_of(&mut much, self.band, part) {
                row.fill([1.0; 4]);
            }
            self.mask(layer, part, &mut much)?;
        } else {
            much.fill([1.0; 4]);
        }
        part_way(canvas, &made, much.iter().map(|one| one[3] * layer.opacity));
        Ok(())
    }

    fn mask(&mut self, layer: &Layer, part: Part, out: &mut [Pixel]) -> Result<(), Error> {
        let Some(at) = layer.mask else { return Ok(()) };
        let tools = (&mut self.room, &mut *self.meter);
        let there = self.document.mask((layer, at), (self.band, part), out, tools)?;
        self.missing.damage(!there);
        Ok(())
    }

    /// A layer, or a group as one.
    fn one(
        &mut self,
        layer: &Layer,
        inside: Range<usize>,
        canvas: &mut [Pixel],
        (first, depth): (bool, usize),
    ) -> Result<(), Error> {
        let (band, part) = (self.band, part_of(layer, self.band));
        let mut how = How {
            mode: layer.mode,
            blend: layer.blend,
            composite: layer.composite,
            keep: layer.keep,
            opacity: layer.opacity,
        };
        // The lowest is as it is, as there is nothing for its mode to work with.
        if first && !matches!(how.mode, 0 | DISSOLVE | NORMAL) || !is_known(how.mode) {
            let (blend, composite) = (Space::Linear, Space::Linear);
            how = How { mode: NORMAL, blend, composite, keep: Keep::Both, ..how };
        }
        // Outside of it there is nothing to do, unless what is there is to go.
        let all = Part { left: 0, right: band.width, first: 0, last: band.rows };
        let within = if matches!(how.keep, Keep::Both | Keep::Under) { part } else { all };
        if within.pixels() == 0 {
            return Ok(());
        }
        let mut own = self.clear()?;
        if layer.group {
            self.stack(inside, &mut own, &mut true, depth.saturating_add(1))?;
        } else {
            let tools = (&mut self.room, &mut *self.meter);
            let there = self.document.pixels(layer, (band, part), &mut own, tools)?;
            self.missing.damage(!there);
        }
        self.mask(layer, part, &mut own)?;
        if how.mode == DISSOLVE {
            self.dissolve(&mut how, part, &mut own)?;
        }
        let units = match (how.mode, how.blend, how.composite) {
            (0 | DISSOLVE | NORMAL, _, Space::Linear) => PLAIN_WORK,
            (3..=21, ..) | (_, Space::Seen, _) | (_, _, Space::Seen) => SEEN_WORK,
            (_, Space::Lab, _) | (_, _, Space::Lab) => LAB_WORK,
            _ => LINEAR_WORK,
        };
        self.meter.each(within.pixels(), units)?;
        for (under, over) in rows_of(canvas, band, within).zip(rows_of(&mut own, band, within)) {
            put(how, under, over);
        }
        Ok(())
    }

    fn dissolve(&mut self, how: &mut How, part: Part, own: &mut [Pixel]) -> Result<(), Error> {
        if self.noise.is_none() {
            self.meter.spend(NOISE_WORK)?;
            self.noise = Some(Noise::new()?);
        }
        // (Each row's noise is from the picture's left edge on.)
        let from_edge = Part { left: 0, ..part };
        self.meter.each(part.last.saturating_sub(part.first), ROW_WORK)?;
        self.meter.each(from_edge.pixels(), DOT_WORK)?;
        let top = self.band.top.saturating_add(part.first);
        if let Some(noise) = &self.noise {
            for (y, row) in (top..usize::MAX).zip(rows_of(own, self.band, from_edge)) {
                noise.dissolve(y, row, how.opacity);
            }
        }
        how.opacity = 1.0;
        Ok(())
    }
}

/// The rows of a part of a band.
fn rows_of(all: &mut [Pixel], band: Band, part: Part) -> impl Iterator<Item = &mut [Pixel]> {
    all.chunks_exact_mut(band.width.max(1))
        .take(part.last)
        .skip(part.first)
        .map(move |row| row.get_mut(part.left..part.right).unwrap_or_default())
}
