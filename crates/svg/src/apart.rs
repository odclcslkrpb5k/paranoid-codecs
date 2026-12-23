//! What is drawn apart from the rest and then put on it: opacity, blending, clip paths and masks
//! (CSS Masking 1).

use crate::blend::Blend;
use crate::canvas::{Area, Canvas, How, Mask, part};
use crate::colour::byte;
use crate::document::Tag;
use crate::draw::{Bounds, Drawing, Place, TOLERANCE};
use crate::filter::Wanted;
use crate::gradient::to_light;
use crate::keys::{ByKey, Key};
use crate::missing::Missing;
use crate::shapes::shape;
use crate::style::{Style, url};
use crate::values::{Measure, Of, Values, transform};
use crate::{Error, push};
use paranoid_vector::{Outline, Path, Point, Rule, Transform, fill};

/// Units of work an element looked at for its style, for each around it.
const STYLE_WORK: u64 = 256;

/// The painting of an element, which may be done more than once.
pub(crate) type Paint<'p, 's> =
    &'p dyn for<'c> Fn(&mut Drawing<'s>, &Place<'s, 'c>) -> Result<(), Error>;

/// What an element's `clip-path` or `mask` comes to.
enum Through {
    /// It has none, or one that is not there, or that leads back to itself.
    All,
    /// Nothing of the element shows.
    Nothing,
    Mask(Mask),
}

impl<'s> Drawing<'s> {
    /// Draws an element by `paint`, on a layer of its own if what it is `given` asks for one. One that is
    /// `simple` is painted once, and may be clipped as it is.
    pub(crate) fn apart(
        &mut self,
        given: &ByKey<&'s str>,
        place: &Place<'s, '_>,
        simple: bool,
        paint: Paint<'_, 's>,
    ) -> Result<(), Error> {
        if self.measured.is_some() {
            return paint(self, place);
        }
        let opacity = byte(place.style.opacity);
        if opacity == 0 {
            return Ok(());
        }
        let filters = match self.filters(given, place, paint)? {
            Wanted::None => None,
            Wanted::Nothing => return Ok(()),
            Wanted::Steps(steps) => Some(steps),
        };
        let mut clip = match self.clip_path(given, place, paint)? {
            Through::All => None,
            Through::Nothing => return Ok(()),
            Through::Mask(mask) => Some(mask),
        };
        let mask = match self.mask(given, place, paint)? {
            Through::All => None,
            Through::Nothing => return Ok(()),
            Through::Mask(mask) => Some(mask),
        };
        let blend = given.get(Key::MixBlendMode).and_then(|v| Blend::named(v.trim()));
        let blend = blend.unwrap_or_default();
        let isolated = given.get(Key::Isolation).map(str::trim) == Some("isolate");
        let plain = opacity == 255
            && mask.is_none()
            && blend == Blend::Normal
            && !isolated
            && filters.is_none();
        let full = self.layers.len() > self.limits.max_layers;
        if (plain && (simple || clip.is_none())) || full {
            self.missing.add(Missing::LIMITED.when(!plain));
            let mut inner = *place;
            if let Some(mask) = &mask {
                inner.clip = Some(mask);
            }
            if let Some(clip) = &mut clip {
                for around in [place.clip, mask.as_ref()].into_iter().flatten() {
                    clip.narrow(around, &mut self.meter)?;
                }
                inner.clip = Some(clip);
            }
            return paint(self, &inner);
        }
        let through = [clip.as_ref(), mask.as_ref(), place.clip];
        if let Some(steps) = filters {
            if let Some(layer) = self.filtered(&steps, place, paint)?
                && let Some(under) = self.layers.last_mut()
            {
                under.put(&layer, &How { opacity, blend, through }, &mut self.meter)?;
            }
            return Ok(());
        }
        let mut area = self.layers.last().map_or(Area::new(self.side), Canvas::area);
        for mask in through.into_iter().flatten() {
            area = area.within(&mask.area());
        }
        let layer = Canvas::new(area, &mut self.meter)?;
        push(&mut self.layers, layer)?;
        let result = paint(self, &Place { clip: None, ..*place });
        let layer = self.layers.pop();
        if let (Some(layer), Some(under)) = (layer, self.layers.last_mut()) {
            under.put(&layer, &How { opacity, blend, through }, &mut self.meter)?;
        }
        result
    }

    /// The box around all that `paint` draws, in the element's own space; `None` when it has no size
    /// one way.
    pub(crate) fn bounds(
        &mut self,
        place: &Place<'s, '_>,
        paint: Paint<'_, 's>,
    ) -> Result<Option<Transform>, Error> {
        let inner = Place { to_pixels: Transform::IDENTITY, clip: None, ..*place };
        let around = self.measured.replace(Bounds(None));
        let result = paint(self, &inner);
        let found = std::mem::replace(&mut self.measured, around).and_then(|found| found.0);
        result?;
        Ok(found.and_then(|(low, high)| {
            let size = (high.x - low.x, high.y - low.y);
            let good = size.0 > 0.0 && size.1 > 0.0;
            good.then(|| Transform::new([size.0, 0.0, 0.0, size.1, low.x, low.y]))
        }))
    }

    /// The element `key` names, if it is a `tag`; and whether it names one at all.
    fn named(&self, given: &ByKey<&'s str>, key: Key, tag: Tag) -> Option<usize> {
        let id = url(&mut Values::new(given.get(key)?))?;
        let found = self.document.find(id)?;
        self.document.elements.get(found).filter(|e| e.tag == tag).map(|_| found)
    }

    /// The style an element has where it stands in the file.
    pub(crate) fn style_of(
        &mut self,
        element: usize,
        view: (f64, f64),
    ) -> Result<Style<'s>, Error> {
        let mut around = Vec::new();
        let mut at = Some(element);
        while let Some(i) = at {
            self.meter.spend(STYLE_WORK)?;
            push(&mut around, i)?;
            at = self.document.elements.get(i).and_then(|e| e.parent);
        }
        let mut style = Style::default();
        let mut outermost = true;
        for &i in around.iter().rev() {
            style = style.within(&self.given.of(i, &mut self.meter)?, view);
            if std::mem::take(&mut outermost) {
                style.root_font_size = style.font_size;
            }
        }
        Ok(style)
    }

    // Clip paths.

    fn clip_path(
        &mut self,
        given: &ByKey<&'s str>,
        place: &Place<'s, '_>,
        paint: Paint<'_, 's>,
    ) -> Result<Through, Error> {
        let Some(clip) = self.named(given, Key::ClipPath, Tag::ClipPath) else {
            return Ok(Through::All);
        };
        let boxed = self.given.one(clip, Key::ClipPathUnits, &mut self.meter)?.map(str::trim)
            == Some("objectBoundingBox");
        let mut bounds = Transform::IDENTITY;
        if boxed {
            let Some(found) = self.bounds(place, paint)? else { return Ok(Through::Nothing) };
            bounds = found;
        }
        self.cut(clip, &bounds, place)
    }

    /// What a `clipPath` leaves open of an element in `place`, whose units `bounds` are.
    fn cut(
        &mut self,
        clip: usize,
        bounds: &Transform,
        place: &Place<'s, '_>,
    ) -> Result<Through, Error> {
        if self.within.contains(&clip) {
            return Ok(Through::All);
        }
        if self.within.len() >= self.limits.max_depth {
            self.missing.add(Missing::LIMITED);
            return Ok(Through::Nothing);
        }
        push(&mut self.within, clip)?;
        let result = self.cut_once(clip, bounds, place);
        self.within.pop();
        result
    }

    fn cut_once(
        &mut self,
        clip: usize,
        bounds: &Transform,
        place: &Place<'s, '_>,
    ) -> Result<Through, Error> {
        let given = self.given.of(clip, &mut self.meter)?;
        let style = self.style_of(clip, place.view)?;
        let mut around = Place { style, clip: None, ..*place };
        if !Self::turn(&given, &mut around) {
            return Ok(Through::Nothing);
        }
        around.to_pixels = around.to_pixels.after(bounds);
        let mut open: Option<Mask> = None;
        let mut child = self.document.elements.get(clip).and_then(|e| e.first_child);
        while let Some(i) = child {
            self.meter.spend(STYLE_WORK)?;
            child = self.document.elements.get(i).and_then(|e| e.next);
            let part = self.cut_shape(i, &around, true)?;
            open = self.both(open, part)?;
        }
        let Some(mut open) = open else { return Ok(Through::Nothing) };
        // The clip path may be clipped itself.
        if let Some(own) = self.named(&given, Key::ClipPath, Tag::ClipPath) {
            match self.cut(own, bounds, place)? {
                Through::All => {}
                Through::Nothing => return Ok(Through::Nothing),
                Through::Mask(own) => open.narrow(&own, &mut self.meter)?,
            }
        }
        Ok(Through::Mask(open))
    }

    /// The part of a clip path one of its children gives: a shape, or a `use` of one (if it `may`).
    fn cut_shape(
        &mut self,
        i: usize,
        around: &Place<'s, '_>,
        may_use: bool,
    ) -> Result<Option<Mask>, Error> {
        let Some(tag) = self.document.elements.get(i).map(|e| e.tag) else { return Ok(None) };
        let given = self.given.of(i, &mut self.meter)?;
        let mut place = *around;
        place.style = around.style.within(&given, around.view);
        if !place.style.shown || !Self::turn(&given, &mut place) {
            return Ok(None);
        }
        let measure = place.measure();
        let mut open = if tag == Tag::Use && may_use {
            let href = given.get(Key::Href).and_then(|href| href.trim().strip_prefix('#'));
            let Some(target) = href.and_then(|id| self.document.find(id)) else { return Ok(None) };
            let length = |key, of| given.get(key).and_then(|v| measure.length(v.trim(), of));
            let x = length(Key::X, Of::Width).unwrap_or(0.0);
            let y = length(Key::Y, Of::Height).unwrap_or(0.0);
            place.to_pixels = place.to_pixels.after(&Transform::translate(x, y));
            self.cut_shape(target, &place, false)?
        } else {
            if !place.style.visible {
                return Ok(None);
            }
            self.spend_shape(&given)?;
            if tag == Tag::Text {
                self.text_open(i, &place)?
            } else {
                let Some(path) = shape(tag, &given, &measure)? else { return Ok(None) };
                let outline = path.flatten(&place.to_pixels, TOLERANCE, &mut self.meter)?;
                self.open(&outline, place.style.clip_rule)?
            }
        };
        if let (Some(open), Some(own)) =
            (&mut open, self.named(&given, Key::ClipPath, Tag::ClipPath))
        {
            let mut bounds = Transform::IDENTITY;
            if self.given.one(own, Key::ClipPathUnits, &mut self.meter)?.map(str::trim)
                == Some("objectBoundingBox")
            {
                let Some(path) = shape(tag, &given, &measure)? else { return Ok(None) };
                let flat = path.flatten(&Transform::IDENTITY, 0.1, &mut self.meter)?;
                let Some((low, high)) = flat.bounds() else { return Ok(None) };
                let size = Point::new(high.x - low.x, high.y - low.y);
                bounds = Transform::new([size.x, 0.0, 0.0, size.y, low.x, low.y]);
            }
            match self.cut(own, &bounds, &place)? {
                Through::All => {}
                Through::Nothing => return Ok(None),
                Through::Mask(own) => open.narrow(&own, &mut self.meter)?,
            }
        }
        Ok(open)
    }

    /// A mask open where either of two is.
    pub(crate) fn both(
        &mut self,
        one: Option<Mask>,
        other: Option<Mask>,
    ) -> Result<Option<Mask>, Error> {
        let (one, other) = match (one, other) {
            (Some(one), Some(other)) => (one, other),
            (one, other) => return Ok(one.or(other)),
        };
        let mut both = Mask::new(one.area().around_both(&other.area()), &mut self.meter)?;
        both.open_as(&one, &mut self.meter)?;
        both.open_as(&other, &mut self.meter)?;
        Ok(Some(both))
    }

    /// A mask open where `outline` covers the picture; `None` when that is nowhere.
    pub(crate) fn open(&mut self, outline: &Outline, rule: Rule) -> Result<Option<Mask>, Error> {
        let Some((low, high)) = outline.bounds() else { return Ok(None) };
        let area = Area::new(self.side).around(low, high);
        let mut mask = Mask::new(area, &mut self.meter)?;
        fill(outline, rule, self.side, &mut self.meter, |y, x, row, _| {
            mask.open((x, y), row);
            Ok(())
        })?;
        Ok(Some(mask))
    }

    /// Takes an element's own transform into its place; false when that leaves nothing.
    pub(crate) fn turn(given: &ByKey<&'s str>, place: &mut Place<'s, '_>) -> bool {
        if let Some(own) = given.get(Key::Transform).and_then(transform) {
            let own = Self::about(given.get(Key::TransformOrigin), &own, &place.measure());
            place.to_pixels = place.to_pixels.after(&own);
        }
        place.to_pixels.inverse().is_some()
    }

    // Masks.

    fn mask(
        &mut self,
        given: &ByKey<&'s str>,
        place: &Place<'s, '_>,
        paint: Paint<'_, 's>,
    ) -> Result<Through, Error> {
        let Some(mask) = self.named(given, Key::Mask, Tag::Mask) else { return Ok(Through::All) };
        if self.within.contains(&mask) {
            return Ok(Through::All);
        }
        if self.layers.len() > self.limits.max_layers || self.within.len() >= self.limits.max_depth
        {
            self.missing.add(Missing::LIMITED);
            return Ok(Through::Nothing);
        }
        push(&mut self.within, mask)?;
        let result = self.mask_once(mask, place, paint);
        self.within.pop();
        result
    }

    fn mask_once(
        &mut self,
        mask: usize,
        place: &Place<'s, '_>,
        paint: Paint<'_, 's>,
    ) -> Result<Through, Error> {
        let given = self.given.of(mask, &mut self.meter)?;
        let units = |key| given.get(key).map(str::trim);
        let boxed = units(Key::MaskUnits) != Some("userSpaceOnUse");
        let boxed_content = units(Key::MaskContentUnits) == Some("objectBoundingBox");
        let mut bounds = Transform::IDENTITY;
        if boxed || boxed_content {
            let Some(found) = self.bounds(place, paint)? else { return Ok(Through::Nothing) };
            bounds = found;
        }
        let measure = if boxed {
            Measure { width: 1.0, height: 1.0, ..place.measure() }
        } else {
            place.measure()
        };
        let length = |key, of, or: &str| {
            let own = given.get(key).and_then(|v| measure.length(v.trim(), of));
            own.or_else(|| measure.length(or, of)).unwrap_or(0.0)
        };
        let (x, y) = (length(Key::X, Of::Width, "-10%"), length(Key::Y, Of::Height, "-10%"));
        let size = (length(Key::Width, Of::Width, "120%"), length(Key::Height, Of::Height, "120%"));
        if !(size.0 > 0.0 && size.1 > 0.0) {
            return Ok(Through::Nothing);
        }
        let mut region = place.to_pixels;
        if boxed {
            region = region.after(&bounds);
        }
        let frame = frame(size)?;
        let region = region.after(&Transform::translate(x, y));
        let frame = frame.flatten(&region, TOLERANCE, &mut self.meter)?;
        let Some(region) = self.open(&frame, Rule::NonZero)? else { return Ok(Through::Nothing) };
        let style = self.style_of(mask, place.view)?;
        let mut inner = Place { style, clip: None, ..*place };
        inner.depth = place.depth.saturating_add(1);
        if boxed_content {
            inner.to_pixels = inner.to_pixels.after(&bounds);
        }
        let layer = Canvas::new(region.area(), &mut self.meter)?;
        push(&mut self.layers, layer)?;
        let result = if inner.depth < self.limits.max_depth {
            self.children(mask, &inner)
        } else {
            self.missing.add(Missing::LIMITED);
            Ok(())
        };
        let layer = self.layers.pop();
        result?;
        let Some(layer) = layer else { return Ok(Through::Nothing) };
        let alpha = units(Key::MaskType) == Some("alpha");
        let light = units(Key::ColorInterpolation) == Some("linearRGB");
        let mut open = layer.into_mask(
            |[r, g, b, a]| {
                if alpha {
                    return a;
                }
                // Light is of straight colours, and then of what alpha leaves.
                let straight = |v: u8| {
                    let v = f64::from(v) / f64::from(a.max(1));
                    if light { to_light(v) } else { v }
                };
                let seen = 0.2125 * straight(r) + 0.7154 * straight(g) + 0.0721 * straight(b);
                part(byte(seen), a)
            },
            &mut self.meter,
        )?;
        open.narrow(&region, &mut self.meter)?;
        // The mask may be masked itself, for the same element.
        match self.mask(&given, place, paint)? {
            Through::All => {}
            Through::Nothing => return Ok(Through::Nothing),
            Through::Mask(own) => open.narrow(&own, &mut self.meter)?,
        }
        Ok(Through::Mask(open))
    }
}

/// A rectangle from the origin.
pub(crate) fn frame((width, height): (f64, f64)) -> Result<Path, Error> {
    let mut path = Path::new();
    path.move_to(Point::new(0.0, 0.0))?;
    for (x, y) in [(width, 0.0), (width, height), (0.0, height)] {
        path.line_to(Point::new(x, y))?;
    }
    path.close()?;
    Ok(path)
}
