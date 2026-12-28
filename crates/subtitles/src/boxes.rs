//! Texts in MP4: 3GPP's (`tx3g`, and `QuickTime`'s `text`, which it was made from), and `WebVTT` in boxes (`wvtt`).

use crate::cut::lines;
use crate::file::settings;
use crate::pen::Pen;
use crate::{Error, Place, Style, Text, letters, reserve, tags};

/// Runs of letters that look alike, of one text, at the most.
const RUNS: usize = 1 << 10;
/// Texts at the same time at the most, of one sample.
const TEXTS: usize = 64;

/// The boxes in these bytes: name and inside.
fn boxes(own: &[u8]) -> impl Iterator<Item = (&[u8; 4], &[u8])> {
    let mut rest = own;
    std::iter::from_fn(move || {
        let (size, after) = rest.split_first_chunk::<4>()?;
        let (name, _) = after.split_first_chunk::<4>()?;
        let size = usize::try_from(u32::from_be_bytes(*size)).ok()?;
        let inside = rest.get(8..size)?;
        rest = rest.get(size..)?;
        Some((name, inside))
    })
}

fn two(own: &[u8], at: usize) -> Option<usize> {
    own.get(at..)?.first_chunk().map(|own| usize::from(u16::from_be_bytes(*own)))
}

/// How a run looks: a face, a size, and a colour with how much is seen of it.
fn style(own: &[u8]) -> Style {
    let &[face, _, red, green, blue, _] = own.first_chunk().unwrap_or(&[0, 0, 255, 255, 255, 255]);
    let colour = Some([red, green, blue]).filter(|own| *own != [255; 3]);
    Style { is_bold: face & 1 != 0, is_italic: face & 2 != 0, colour }
}

/// What the description of a track of 3GPP's says of all its texts, from its flags on.
pub(crate) fn described(own: &[u8]) -> (Style, Place) {
    // Flags, how it is set, the colour behind it, its box, and then a run without its end: 4, 2, 4, 8, and 6 of 12 before the face.
    let place = match own.get(5) {
        Some(0) => Place::Top,
        Some(1) => Place::Middle,
        _ => Place::Bottom,
    };
    (own.get(24..).map_or_else(Style::default, style), place)
}

/// A sample of 3GPP's text.
pub(crate) fn timed(own: &[u8], (first, place): (Style, Place)) -> Result<Option<Text>, Error> {
    let Some(size) = two(own, 0) else { return Ok(None) };
    let own = own.get(2..).unwrap_or_default();
    let (text, more) = own.split_at_checked(size).unwrap_or((own, &[]));
    let text = letters::read(text, None)?.0;
    let mut pen = Pen::new(first, place);
    // (Runs come one after the other, so each is only looked for from the one before on.)
    let mut runs =
        boxes(more).find(|own| own.0 == b"styl").and_then(|own| own.1.get(2..)).unwrap_or_default();
    let mut left = RUNS;
    for (at, letter) in (0..usize::MAX).zip(text.chars()) {
        while left > 0 && two(runs, 2).is_some_and(|end| end <= at) && runs.len() >= 12 {
            runs = runs.get(12..).unwrap_or_default();
            left = left.saturating_sub(1);
        }
        let is_in = left > 0 && runs.len() >= 12 && two(runs, 0).is_some_and(|from| from <= at);
        pen.style = if is_in { runs.get(6..).map_or(first, style) } else { first };
        pen.push(if letter == '\r' { '\n' } else { letter })?;
    }
    Ok(pen.done())
}

/// Whether a sample has `WebVTT` in boxes, and is not its bare text.
pub(crate) fn is_boxed(own: &[u8]) -> bool {
    boxes(own).next().is_some_and(|own| matches!(own.0, b"vttc" | b"vtte" | b"vtta" | b"vttx"))
}

/// A sample of `WebVTT` in boxes: any number of texts at once, or none.
pub(crate) fn boxed(own: &[u8], to: &mut Vec<Text>) -> Result<(), Error> {
    for (_, own) in boxes(own).filter(|own| own.0 == b"vttc").take(TEXTS) {
        let of = |name: &[u8; 4]| boxes(own).find(|own| own.0 == name).map_or(&[][..], |own| own.1);
        let place = settings(&letters::read(of(b"sttg"), None)?.0);
        let text = letters::read(of(b"payl"), None)?.0;
        if let Some(text) = tags::read(lines(&text), place)? {
            reserve(to)?;
            to.push(text);
        }
    }
    Ok(())
}
