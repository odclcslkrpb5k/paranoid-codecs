//! DWA (`DreamWorks` Animation's): colours as JPEG has them, in squares of 8 by 8, but as halves; alpha in runs; and
//! what is neither as it is, packed.

use crate::half::{from_half, to_half};
use crate::head::Kind;
use crate::unpack::{Block, Plane, Room, inflate, mend, runs};
use crate::{Error, Meter, many, piz, push};

/// Units of work a channel's square of colours, and one of the numbers bent back to light, once for each.
const SQUARE_WORK: u64 = 256;
const BEND_WORK: u64 = 12;
/// A byte put in its place.
const BYTE_WORK: u64 = 2;

/// How a channel is packed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    /// Not in any way there is a name for.
    Other,
    /// As colours in squares; which of red, green and blue it is, if it may be one of three.
    Colour(Option<usize>),
    Runs,
}

/// A rule: channels whose names end so, of this kind, are packed so.
struct Rule<'a> {
    name: &'a [u8],
    kind: Option<Kind>,
    any_case: bool,
    how: How,
}

/// The rules of the first version, which are not in its files.
const OLD: [(&[u8], Option<usize>); 11] = [
    (b"r", Some(0)),
    (b"red", Some(0)),
    (b"g", Some(1)),
    (b"grn", Some(1)),
    (b"green", Some(1)),
    (b"b", Some(2)),
    (b"blu", Some(2)),
    (b"blue", Some(2)),
    (b"y", None),
    (b"by", None),
    (b"ry", None),
];

fn rules(data: &[u8]) -> Result<Vec<Rule<'_>>, Error> {
    let mut all = Vec::new();
    let mut rest = data;
    while let Some(end) = rest.iter().zip(0..usize::MAX).find_map(|(&v, at)| (v == 0).then_some(at))
    {
        let (Some(name), Some(&[how, kind])) =
            (rest.get(..end), rest.get(end.saturating_add(1)..).and_then(<[u8]>::first_chunk))
        else {
            break;
        };
        rest = rest.get(end.saturating_add(3)..).unwrap_or_default();
        // Which colour and one more; how; whether large letters are as small ones.
        let which = usize::from(how.wrapping_shr(4)).checked_sub(1);
        let packed = match how.wrapping_shr(2) & 3 {
            1 => How::Colour(which.filter(|&which| which < 3)),
            2 => How::Runs,
            _ => How::Other,
        };
        push(
            &mut all,
            Rule { name, kind: Kind::of(kind.into()), any_case: how & 1 == 1, how: packed },
        )?;
    }
    Ok(all)
}

/// What is before a name's last dot, and what is after it.
fn split(name: &[u8]) -> (&[u8], &[u8]) {
    let at = name.iter().rposition(|&v| v == b'.').map_or(0, |at| at.saturating_add(1));
    name.split_at_checked(at).unwrap_or((&[], name))
}

fn how(rules: &[Rule<'_>], old: bool, name: &[u8], kind: Kind) -> How {
    let (_, own) = split(name);
    if old {
        if own.eq_ignore_ascii_case(b"a") {
            return How::Runs;
        }
        let found = OLD.iter().find(|(name, _)| own.eq_ignore_ascii_case(name));
        return match found {
            Some(&(_, which)) if kind != Kind::Whole => How::Colour(which),
            _ => How::Other,
        };
    }
    let is = |rule: &&Rule<'_>| {
        rule.kind == Some(kind)
            && (rule.name == own || rule.any_case && rule.name.eq_ignore_ascii_case(own))
    };
    rules.iter().find(is).map_or(How::Other, |rule| rule.how)
}

/// Where each of a square's 64 numbers is, from the coarsest to the finest.
const ORDER: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

type Square = [f32; 64];

/// Waves of a row of 8 to what they are together.
fn wave([a0, a1, a2, a3, a4, a5, a6, a7]: [f32; 8]) -> [f32; 8] {
    // Half the cosines of 1 to 7 of 16 parts of half a turn.
    const C: [f32; 7] = [
        0.490_392_64,
        0.461_939_77,
        0.415_734_8,
        0.353_553_39,
        0.277_785_12,
        0.191_341_72,
        0.097_545_16,
    ];
    let [c1, c2, c3, c4, c5, c6, c7] = C;
    let (sum, less) = (c4 * (a0 + a4), c4 * (a0 - a4));
    let (wide, slim) = (c2 * a2 + c6 * a6, c6 * a2 - c2 * a6);
    let even = [sum + wide, less + slim, less - slim, sum - wide];
    let odd = [
        c1 * a1 + c3 * a3 + c5 * a5 + c7 * a7,
        c3 * a1 - c7 * a3 - c1 * a5 - c5 * a7,
        c5 * a1 - c1 * a3 + c7 * a5 + c3 * a7,
        c7 * a1 - c5 * a3 + c3 * a5 - c1 * a7,
    ];
    let ([e0, e1, e2, e3], [o0, o1, o2, o3]) = (even, odd);
    [e0 + o0, e1 + o1, e2 + o2, e3 + o3, e3 - o3, e2 - o2, e1 - o1, e0 - o0]
}

fn turned(own: &Square) -> Square {
    let mut out = [0.0; 64];
    for (i, row) in out.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        for (slot, &v) in row.iter_mut().zip(own.iter().skip(i).step_by(8)) {
            *slot = v;
        }
    }
    out
}

fn unwave(own: &Square) -> Square {
    let mut own = *own;
    for _ in 0..2 {
        for row in own.as_chunks_mut::<8>().0 {
            *row = wave(*row);
        }
        own = turned(&own);
    }
    own
}

/// A square's numbers after the first, with runs of 0 left out. Whether they were there.
fn numbers(ac: &mut &[u16], own: &mut Square) -> bool {
    let mut at = 1usize;
    while at < 64 {
        let Some((&v, rest)) = ac.split_first() else { return false };
        *ac = rest;
        if v & 0xFF00 == 0xFF00 {
            // (None is all that are left.)
            let count = usize::from(v & 0xFF);
            at = at.saturating_add(if count == 0 { 64 } else { count });
            continue;
        }
        let place = ORDER.get(at).map_or(0, |&place| usize::from(place));
        if let Some(slot) = own.get_mut(place) {
            *slot = from_half(v);
        }
        at = at.saturating_add(1);
    }
    true
}

/// Numbers that were bent, so that steps are about as they are seen, back to light.
fn unbent(v: u16) -> u16 {
    let own = from_half(v);
    if !own.is_finite() {
        return 0;
    }
    let size = own.abs();
    let light = if size <= 1.0 {
        size.powf(2.2)
    } else {
        // (e to the power of 2.2, to the power of what is more than 1.)
        (2.2 * (size - 1.0)).exp()
    };
    to_half(light.copysign(own))
}

impl Room {
    fn bend(&mut self, meter: &mut Meter) -> Result<(), Error> {
        if self.light.is_empty() {
            meter.spend(BEND_WORK.saturating_mul(1 << 16))?;
            self.light = many(1 << 16, 0)?;
            for (slot, v) in self.light.iter_mut().zip(0..=u16::MAX) {
                *slot = unbent(v);
            }
        }
        Ok(())
    }
}

/// Eight numbers put in their places, brought back to light if there is a table for that.
fn place(slots: &mut [u8], kind: Kind, own: &[f32; 8], light: &[u16]) {
    let own = own.iter().map(|&v| {
        let v = to_half(v);
        light.get(usize::from(v)).copied().unwrap_or(v)
    });
    if kind == Kind::Half {
        for (slot, v) in slots.as_chunks_mut::<2>().0.iter_mut().zip(own) {
            *slot = v.to_le_bytes();
        }
    } else {
        for (slot, v) in slots.as_chunks_mut::<4>().0.iter_mut().zip(own) {
            *slot = from_half(v).to_le_bytes();
        }
    }
}

/// The coarsest number of each square comes first, for all channels; and then the others, square by square.
fn squares(
    planes: &[(Plane, usize)],
    out: &mut [u8],
    (ac, dc): (&mut &[u16], &mut &[u16]),
    light: &[u16],
) -> bool {
    let Some(&(first, _)) = planes.first() else { return true };
    let (across, down) = (first.columns.div_ceil(8), first.rows.div_ceil(8));
    let count = across.saturating_mul(down);
    let mut good = true;
    for number in 0..count {
        let (Some(x), Some(y)) = (number.checked_rem(across), number.checked_div(across)) else {
            return good;
        };
        let mut three = [[0.0f32; 64]; 3];
        for (which, own) in three.iter_mut().enumerate().take(planes.len()) {
            let at = which.saturating_mul(count).saturating_add(number);
            own[0] = dc.get(at).copied().map_or(0.0, from_half);
            good &= numbers(ac, own);
            *own = unwave(own);
        }
        if planes.len() == 3 {
            let [red, green, blue] = &mut three;
            for ((r, g), b) in red.iter_mut().zip(green).zip(blue) {
                // How light it is, and how far blue and red are from that.
                let (light, to_blue, to_red) = (*r, *g, *b);
                *r = light + 1.5747 * to_red;
                *g = light - 0.1873 * to_blue - 0.4682 * to_red;
                *b = light + 1.8556 * to_blue;
            }
        }
        for (&(plane, start), own) in planes.iter().zip(&three) {
            let size = plane.kind.bytes();
            for (row, own) in own.as_chunks::<8>().0.iter().enumerate() {
                let row = y.saturating_mul(8).saturating_add(row);
                if row >= plane.rows {
                    break;
                }
                let from = x.saturating_mul(8);
                let at = row.saturating_mul(plane.columns).saturating_add(from);
                let at = start.saturating_add(at.saturating_mul(size));
                let len = plane.columns.saturating_sub(from).min(8).saturating_mul(size);
                let slots = out.get_mut(at..at.saturating_add(len)).unwrap_or_default();
                // (Channels in proportion to what is seen are not bent.)
                let light = if plane.even && planes.len() < 3 { &[] } else { light };
                place(slots, plane.kind, own, light);
            }
        }
    }
    *dc = dc.get(count.saturating_mul(planes.len())..).unwrap_or_default();
    good
}

fn halves(data: &[u8]) -> Result<Vec<u16>, Error> {
    let mut out = many(data.len() / 2, 0u16)?;
    for (slot, two) in out.iter_mut().zip(data.as_chunks::<2>().0) {
        *slot = u16::from_le_bytes(*two);
    }
    Ok(out)
}

/// What a piece has in it: how channels are packed, and what each way has.
struct Parts<'a> {
    rules: Vec<Rule<'a>>,
    old: bool,
    /// The coarsest numbers of squares, and all others.
    dc: Vec<u16>,
    ac: Vec<u16>,
    runs: Vec<u8>,
    other: Vec<u8>,
    good: bool,
}

impl<'a> Parts<'a> {
    /// What there is of a piece of so many bytes; `None` if it cannot be read.
    fn read(data: &'a [u8], size: usize, meter: &mut Meter) -> Result<Option<Self>, Error> {
        // Eleven numbers: what version it is, and how long each of what follows is.
        let Some((head, mut rest)) = data.split_at_checked(88) else { return Ok(None) };
        let mut all = [0usize; 11];
        for (slot, own) in all.iter_mut().zip(head.as_chunks::<8>().0) {
            *slot = usize::try_from(u64::from_le_bytes(*own)).unwrap_or(usize::MAX);
        }
        let [version, other_len, other, ac, dc, run, run_len, run_raw, ac_count, dc_count, plain] =
            all;
        let most = size.saturating_mul(2).saturating_add(1024);
        if [other_len, run_len, run_raw, ac_count.saturating_mul(2), dc_count.saturating_mul(2)]
            .iter()
            .any(|&len| len > most)
        {
            return Ok(None);
        }
        let mut list = Vec::new();
        if version >= 2 {
            let len = rest.first_chunk().map_or(0, |two| usize::from(u16::from_le_bytes(*two)));
            list = rules(rest.get(2..len).unwrap_or_default())?;
            rest = rest.get(len..).unwrap_or_default();
        }
        let mut next = |len: usize| {
            let (own, after) = rest.split_at_checked(len).unwrap_or((rest, &[]));
            rest = after;
            own
        };
        let (other, ac, dc, run) = (next(other), next(ac), next(dc), next(run));
        let (other, mut good) = inflate(other, other_len, meter)?;
        let ac = if plain == 1 {
            let (own, all) = inflate(ac, ac_count.saturating_mul(2), meter)?;
            good &= all;
            halves(&own)?
        } else {
            let mut own = many(ac_count, 0u16)?;
            good &= ac_count == 0 || piz::huffman(ac, &mut own, meter)?;
            own
        };
        let (mut packed, all) = inflate(dc, dc_count.saturating_mul(2), meter)?;
        good &= all;
        let mut mended = many(packed.len(), 0u8)?;
        mend(&mut packed, &mut mended);
        let dc = halves(&mended)?;
        let (packed, all) = inflate(run, run_len, meter)?;
        let mut run = many(run_raw, 0u8)?;
        good &= all && runs(&packed, &mut run) == run_raw;
        Ok(Some(Self { rules: list, old: version < 2, dc, ac, runs: run, other, good }))
    }
}

/// Finds red, green and blue whose names begin the same, for the first channel that is one of them and not `done`.
fn three(
    block: &Block<'_>,
    planes: &[(Plane, usize)],
    hows: &[How],
    done: &[bool],
    first: usize,
) -> Option<[usize; 3]> {
    let channel = block.channels.get(first)?;
    if done.get(first) != Some(&false) || !matches!(hows.get(first), Some(How::Colour(Some(_)))) {
        return None;
    }
    let (begin, _) = split(channel.name);
    // (Channels with one beginning are next to each other, as they are in order.)
    let mut found = [None; 3];
    let own = (0..usize::MAX).zip(block.channels.iter().zip(hows)).skip(first);
    for (at, (other, how)) in own.take_while(|(_, (other, _))| other.name.starts_with(begin)) {
        if let How::Colour(Some(which)) = *how
            && split(other.name).0 == begin
            && let Some(slot) = found.get_mut(which)
        {
            *slot = Some(at);
        }
    }
    let [red, green, blue] = found;
    let three = [red?, green?, blue?];
    let size = |at: usize| planes.get(at).map(|(plane, _)| (plane.columns, plane.rows));
    three.iter().all(|&at| size(at) == size(first)).then_some(three)
}

/// A piece packed so, into its channels, one after the other.
pub(crate) fn unpack(
    data: &[u8],
    block: &Block<'_>,
    (out, room): (&mut [u8], &mut Room),
    meter: &mut Meter,
) -> Result<bool, Error> {
    let Some(parts) = Parts::read(data, out.len(), meter)? else { return Ok(false) };
    let mut good = parts.good;
    // Which channel is packed how, and where it is.
    let mut planes: Vec<(Plane, usize)> = Vec::new();
    let mut hows = Vec::new();
    let mut start = 0usize;
    for (channel, plane) in block.channels.iter().zip(block.planes()) {
        push(&mut planes, (plane, start))?;
        push(&mut hows, how(&parts.rules, parts.old, channel.name, plane.kind))?;
        start = start.saturating_add(plane.len());
        let squares = plane.columns.div_ceil(8).saturating_mul(plane.rows.div_ceil(8));
        meter.each(squares, SQUARE_WORK)?;
    }
    meter.each(out.len(), BYTE_WORK)?;
    room.bend(meter)?;
    let light = &room.light;
    let (mut ac, mut dc) = (&parts.ac[..], &parts.dc[..]);
    // Red, green and blue whose names begin the same go together, and come first.
    let mut done = many(planes.len(), false)?;
    meter.each(planes.len().saturating_mul(planes.len()), 1)?;
    for first in 0..planes.len() {
        let Some(own) = three(block, &planes, &hows, &done, first) else { continue };
        let none = (Plane { kind: Kind::Half, even: false, columns: 0, rows: 0 }, 0);
        let three = own.map(|at| planes.get(at).copied().unwrap_or(none));
        good &= squares(&three, out, (&mut ac, &mut dc), light);
        for at in own {
            if let Some(done) = done.get_mut(at) {
                *done = true;
            }
        }
    }
    let (mut other, mut run) = (&parts.other[..], &parts.runs[..]);
    for ((&(plane, start), how), _) in
        planes.iter().zip(&hows).zip(&done).filter(|(_, done)| !**done)
    {
        let end = start.saturating_add(plane.len());
        match how {
            How::Colour(_) => {
                good &= squares(&[(plane, start)], out, (&mut ac, &mut dc), light);
            }
            How::Runs => {
                // All first bytes, then all second, and so on.
                let slots = out.get_mut(start..end).unwrap_or_default();
                let (own, after) = run.split_at_checked(plane.len()).unwrap_or((run, &[]));
                good &= own.len() == plane.len();
                run = after;
                let size = plane.kind.bytes();
                let count = plane.columns.saturating_mul(plane.rows);
                for (at, own) in (0..size).zip(own.chunks(count.max(1))) {
                    for (slot, &v) in slots.iter_mut().skip(at).step_by(size).zip(own) {
                        *slot = v;
                    }
                }
            }
            How::Other => {
                let slots = out.get_mut(start..end).unwrap_or_default();
                let (own, after) = other.split_at_checked(plane.len()).unwrap_or((other, &[]));
                good &= own.len() == plane.len();
                other = after;
                slots.iter_mut().zip(own).for_each(|(slot, &v)| *slot = v);
            }
        }
    }
    Ok(good)
}
