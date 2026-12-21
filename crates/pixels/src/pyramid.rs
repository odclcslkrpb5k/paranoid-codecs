//! Copied from <https://github.com/odclcslkrpb5k/cartouche/blob/7f3fd7958595577d9af54cd75482dc94e375c989/crates/pipeline/src/pyramid.rs>
//! (MIT, the same owner), and adapted (docs/provenance.md): rasters of 1 to 4 components, alpha
//! optional, instead of RGB and RGBA only; [`halve`] public; the tests moved to
//! `tests/pyramid.rs`.
//!
//! A mip pyramid: the decoded raster and copies halved again and again, built when first needed.
//! A reduction starts from the smallest level that still covers its target, so a 35% view of a
//! 24 MP image resamples about 6 MP, not 24 (Cartouche's M4d measurement: 34 ms a step).

use crate::{Channels, Raster, Size, sample_len};

/// The base raster and its halvings, largest first; level `i` is about 1/2^i of the base on each
/// axis (rounded up, so a level always covers what the base does).
#[derive(Debug, Clone)]
pub struct Pyramid {
    base: Raster,
    /// Each half the one before (the first, half the base), rounded up.
    halvings: Vec<Raster>,
}

/// One pixel's components averaged over a 2×2 block, rounded; with alpha, the colour weighted by
/// it. Only the first `channels.count()` entries of the result are meaningful.
fn average(pixels: [&[u8]; 4], channels: Channels) -> [u8; 4] {
    let sum = |c: usize| -> u32 {
        pixels
            .iter()
            .map(|p| u32::from(p.get(c).copied().unwrap_or(0)))
            .fold(0, u32::saturating_add)
    };
    // Rounded: (sum + den/2) / den.
    let div = |num: u32, den: u32| num.saturating_add(den / 2).checked_div(den).unwrap_or(0);
    let byte = |v: u32| u8::try_from(v).unwrap_or(u8::MAX);
    let n = channels.count();
    let mut out = [0u8; 4];
    if !channels.alpha() {
        for (c, slot) in (0..n).zip(out.iter_mut()) {
            *slot = byte(div(sum(c), 4));
        }
        return out;
    }
    // Colours weighted by alpha, so a transparent pixel's colour never bleeds into an opaque
    // neighbour (it is invisible, and often black or garbage).
    let a = n.saturating_sub(1);
    let alpha = sum(a);
    if alpha == 0 {
        return out;
    }
    let weighted = |c: usize| -> u32 {
        pixels
            .iter()
            .map(|p| {
                let v = u32::from(p.get(c).copied().unwrap_or(0));
                v.saturating_mul(u32::from(p.get(a).copied().unwrap_or(0)))
            })
            .fold(0, u32::saturating_add)
    };
    for (c, slot) in (0..a).zip(out.iter_mut()) {
        *slot = byte(div(weighted(c), alpha));
    }
    if let Some(slot) = out.get_mut(a) {
        *slot = byte(div(alpha, 4));
    }
    out
}

/// The size of `size` halved, rounded up.
fn half(size: Size) -> Size {
    let up = |v: u32| v.saturating_add(1) / 2;
    Size::new(up(size.width()), up(size.height())).unwrap_or(size)
}

/// Pixel `x` of `row` (`n` components a pixel), clamped to the last of `w`.
fn pixel_at(row: &[u8], x: u32, w: u32, n: usize) -> &[u8] {
    let x = usize::try_from(x.min(w.saturating_sub(1))).unwrap_or(0);
    let at = x.saturating_mul(n);
    row.get(at..at.saturating_add(n)).unwrap_or_default()
}

/// `raster` halved on both axes by a 2×2 box filter (an odd last row or column is averaged with
/// itself); `None` when it is already 1×1, or when there is no memory for the copy.
#[must_use]
pub fn halve(raster: &Raster) -> Option<Raster> {
    let size = raster.size();
    let (w, h) = (size.width(), size.height());
    if w <= 1 && h <= 1 {
        return None;
    }
    let out = half(size);
    let channels = raster.channels();
    let n = channels.count();
    let mut samples = Vec::new();
    samples.try_reserve_exact(sample_len(out, channels).ok()?).ok()?;
    for oy in 0..out.height() {
        let top = raster.row(oy.saturating_mul(2))?;
        let bottom = raster.row(oy.saturating_mul(2).saturating_add(1)).unwrap_or(top);
        for ox in 0..out.width() {
            let (x0, x1) = (ox.saturating_mul(2), ox.saturating_mul(2).saturating_add(1));
            let px = |row, x| pixel_at(row, x, w, n);
            let block = [px(top, x0), px(top, x1), px(bottom, x0), px(bottom, x1)];
            let avg = average(block, channels);
            samples.extend_from_slice(avg.get(..n).unwrap_or_default());
        }
    }
    Raster::new(out, channels, samples).ok()
}

/// Whether `size` is at least `target` on both axes.
fn covers(size: Size, target: Size) -> bool {
    size.width() >= target.width() && size.height() >= target.height()
}

impl Pyramid {
    /// A pyramid of `base` alone; levels are added by [`Pyramid::level_for`].
    #[must_use]
    pub fn new(base: Raster) -> Self {
        Self { base, halvings: Vec::new() }
    }

    /// The full-resolution raster.
    #[must_use]
    pub fn base(&self) -> &Raster {
        &self.base
    }

    /// The smallest level that covers `target` on both axes, halving further first if a smaller
    /// one would still cover it; the base when none smaller does (an enlargement).
    pub fn level_for(&mut self, target: Size) -> &Raster {
        loop {
            let last = self.halvings.last().unwrap_or(&self.base);
            if !covers(half(last.size()), target) {
                break;
            }
            // Out of memory for a smaller level: the ones there are still serve.
            let Some(next) = halve(last) else { break };
            if self.halvings.try_reserve(1).is_err() {
                break;
            }
            self.halvings.push(next);
        }
        self.halvings.iter().rev().find(|l| covers(l.size(), target)).unwrap_or(&self.base)
    }

    /// The bytes all levels hold (for a memory budget).
    #[must_use]
    pub fn bytes(&self) -> usize {
        let halvings = self.halvings.iter().map(|l| l.samples().len());
        halvings.fold(self.base.samples().len(), usize::saturating_add)
    }
}
