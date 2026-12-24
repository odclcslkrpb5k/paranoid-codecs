//! Canon's third raw format: boxes within boxes, as films have them (ISO 14496-12).

use crate::{Error, Search, ifd};

/// The most boxes gone through, and how deep.
const MAX_BOXES: usize = 1024;
const MAX_DEPTH: u8 = 8;
/// How far into its own box a preview may begin.
const HEADER: usize = 64;

/// Where the pieces of a track are.
#[derive(Default)]
struct Track {
    at: Option<usize>,
    len: Option<usize>,
}

fn long(data: &[u8], at: usize) -> Option<usize> {
    let four = *data.get(at..)?.first_chunk::<4>()?;
    usize::try_from(u32::from_be_bytes(four)).ok()
}

fn longer(data: &[u8], at: usize) -> Option<usize> {
    let eight = *data.get(at..)?.first_chunk::<8>()?;
    usize::try_from(u64::from_be_bytes(eight)).ok()
}

pub(crate) fn walk(search: &mut Search<'_>) -> Result<(), Error> {
    let (to, mut left) = (search.data.len(), MAX_BOXES);
    within(search, (0, to), 0, &mut left, &mut Track::default())
}

/// Goes through the boxes from one place to another.
fn within(
    search: &mut Search<'_>,
    (mut at, end): (usize, usize),
    depth: u8,
    left: &mut usize,
    track: &mut Track,
) -> Result<(), Error> {
    let data = search.data;
    while at < end && *left > 0 {
        *left = left.saturating_sub(1);
        search.step()?;
        let (Some(size), Some(name)) = (
            long(data, at),
            data.get(at.saturating_add(4)..).and_then(|rest| rest.first_chunk::<4>()),
        ) else {
            break;
        };
        let (head, size) = match size {
            0 => (8, end.saturating_sub(at)),
            1 => (16, longer(data, at.saturating_add(8)).unwrap_or(0)),
            size => (8, size),
        };
        if size < head {
            break;
        }
        let inside = at.saturating_add(head);
        let to = at.saturating_add(size).min(end);
        match name {
            b"moov" | b"mdia" | b"minf" | b"stbl" if depth < MAX_DEPTH => {
                within(search, (inside, to), depth.saturating_add(1), left, track)?;
            }
            b"trak" if depth < MAX_DEPTH => {
                let mut own = Track::default();
                within(search, (inside, to), depth.saturating_add(1), left, &mut own)?;
                if let Some(at) = own.at {
                    search.preview(at, own.len.filter(|&len| len > 0))?;
                }
            }
            // One of Canon's, after its name of sixteen bytes; or the one with the preview, eight further.
            b"uuid" if depth < MAX_DEPTH => {
                let own = inside.saturating_add(16);
                let own = if depth == 0 { own.saturating_add(8) } else { own };
                within(search, (own, to), depth.saturating_add(1), left, track)?;
            }
            b"PRVW" | b"THMB" => {
                let head = data.get(inside..to).unwrap_or_default();
                let mut starts = (0..HEADER).filter(|&i| {
                    head.get(i..).is_some_and(|rest| rest.starts_with(&[0xFF, 0xD8, 0xFF]))
                });
                if let Some(from) = starts.next().map(|i| inside.saturating_add(i)) {
                    search.preview(from, Some(to.saturating_sub(from)))?;
                }
            }
            // EXIF's first directory, a small TIFF.
            b"CMT1" => {
                let own = data.get(inside..to).unwrap_or_default();
                search.orientation = ifd::orientation(own);
            }
            // The size of a track's pieces, all alike or each its own; and where they are.
            b"stsz" => {
                let all = long(data, inside.saturating_add(4)).filter(|&size| size > 0);
                track.len = all.or_else(|| long(data, inside.saturating_add(12)));
            }
            b"stco" => track.at = long(data, inside.saturating_add(8)),
            b"co64" => track.at = longer(data, inside.saturating_add(8)),
            _ => {}
        }
        at = at.saturating_add(size);
    }
    Ok(())
}
