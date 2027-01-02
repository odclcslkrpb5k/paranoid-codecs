//! Unpacks a block: files that are packed one after the other.

use crate::list::{List, Packed, Packing};
use crate::{Error, Meter, filters, lz3, lz5};
use paranoid_window::Out;
use std::borrow::Cow;

/// Units for a byte that is only copied, and for one that is made.
const COPY_WORK: u64 = 1;

pub(crate) fn block(
    list: &List<'_>,
    at: usize,
    most: usize,
    meter: &mut Meter,
) -> (Vec<u8>, Option<Error>) {
    let Some(block) = list.blocks.get(at) else {
        return (Vec::new(), Some(Error::Damaged("there is no such block")));
    };
    let mut out = Out::new(most);
    let mut filters = Vec::new();
    let mut problem = all(list, block.first, &mut out, &mut filters, meter).err();
    let mut data = out.into_data();
    if let Err(why) = filters::apply(&mut data, &filters, meter) {
        problem = problem.or(Some(why));
    }
    (data, problem)
}

fn all(
    list: &List<'_>,
    first: usize,
    out: &mut Out,
    filters: &mut Vec<filters::Filter>,
    meter: &mut Meter,
) -> Result<(), Error> {
    let (mut new, mut old) = (lz5::State::new(), lz3::State::new());
    let mut next = list.packed.get(first);
    // (The window may become larger from one file to the next: the largest is right for all.)
    let mut window = 0;
    while let Some(packed) = next {
        window = window.max(packed.window);
        next = packed.next.and_then(|at| list.packed.get(at));
    }
    out.begin_frame(window, None, 0);
    next = list.packed.get(first);
    while let Some(packed) = next {
        // (What is wrong with a file that is not all there, is that.)
        let made = file(list, packed, (&mut new, &mut old), out, filters, meter);
        if is_cut(list, packed) && matches!(made, Err(Error::Damaged(_) | Error::Sum)) {
            return Err(Error::CutShort);
        }
        made?;
        next = packed.next.and_then(|at| list.packed.get(at));
    }
    Ok(())
}

fn file(
    list: &List<'_>,
    packed: &Packed,
    (new, old): (&mut lz5::State, &mut lz3::State),
    out: &mut Out,
    filters: &mut Vec<filters::Filter>,
    meter: &mut Meter,
) -> Result<(), Error> {
    let data = data(list, packed, meter)?;
    // (More than can be had here is found out when it is made.)
    let size = usize::try_from(packed.size).unwrap_or(usize::MAX);
    let end = out.len().saturating_add(size);
    meter.spend(data.len(), COPY_WORK)?;
    match packed.packing {
        Packing::None => {
            out.begin_block(data.len().min(size))?;
            out.push(data.get(..size).unwrap_or(&data))?;
        }
        Packing::New => new.unpack(&data, size, out, filters, meter)?,
        Packing::Old => old.unpack(&data, size, out, filters, meter)?,
        Packing::Unknown(what) => return Err(Error::Unsupported(what)),
    }
    if out.len() == end { Ok(()) } else { Err(Error::Sum) }
}

fn is_cut(list: &List<'_>, packed: &Packed) -> bool {
    list.items.get(packed.item).is_some_and(|item| item.odd.has(crate::Oddity::CutShort))
}

/// The data of a file, put together if it is in more than one volume.
fn data<'a>(list: &List<'a>, packed: &Packed, meter: &mut Meter) -> Result<Cow<'a, [u8]>, Error> {
    let parts = list.parts.get(packed.parts.0..packed.parts.1).unwrap_or_default();
    if let [one] = parts {
        return Ok(Cow::Borrowed(one));
    }
    let mut out = Vec::new();
    for part in parts {
        meter.spend(part.len(), COPY_WORK)?;
        out.try_reserve(part.len()).map_err(|_e| Error::OutOfMemory)?;
        out.extend_from_slice(part);
    }
    Ok(Cow::Owned(out))
}
