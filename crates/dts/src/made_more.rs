//! What the tests put after a core: more channels, more bits, and twice as many samples a second.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::needless_for_each,
    reason = "tests stop where a number does not fit; and a line for each thing that is written is easier to read"
)]

use crate::core::speakers;
use crate::head::EIGHT;
use crate::made::{
    Band, COUNTS, Channel, Lot, WAYS, Wish, Writer, book, channel, fill, level, put_levels,
    put_scale, write_parts, write_plan,
};
use crate::made_exact::{patch, seal};

fn small(own: usize) -> u32 {
    u32::try_from(own).unwrap()
}

fn long(own: u32) -> usize {
    usize::try_from(own).unwrap()
}

/// Channels to come after those of a core. Some have the waves of one that is given.
fn channels(lot: &mut Lot, wish: &Wish, count: usize, sources: &[(u32, usize)]) -> Vec<Channel> {
    let mut all = Vec::new();
    for _ in 0..count {
        let mut own = channel(lot, 0, wish.parts.len());
        let mut last = 0;
        if lot.one_of(2) {
            let which = long(lot.up_to(small(sources.len() - 1)));
            (own.source, last) = sources[which];
        }
        fill(lot, &mut own, &wish.parts, last);
        all.push(own);
    }
    all
}

/// Ends bytes that go to the end of a frame, whose size is after the mark.
fn end(mut to: Writer, bits: u32) -> Vec<u8> {
    to.align(4);
    while to.bytes.len() < 96 {
        to.put(0, 32);
    }
    let size = small(to.bytes.len() - 1);
    patch(&mut to, 32, bits, size);
    to.bytes
}

/// One more channel, behind.
pub(crate) fn behind(lot: &mut Lot, wish: &Wish) -> Vec<u8> {
    let mut to = Writer::default();
    to.put(0x5A5A_5A5A, 32);
    to.put(0, 10);
    to.put(8, 7);
    let own = wish.channels.iter().zip(1..).map(|(own, at)| (at, own.bands));
    let all = channels(lot, wish, 1, &own.collect::<Vec<_>>());
    write_plan(&mut to, &all);
    to.put(0, if wish.has_sums { 16 } else { 0 });
    write_parts(&mut to, &all, wish, false);
    end(to, 10)
}

/// Two more channels, or one if `is_one`. If `is_far`, those at the sides are the ones that are farther to the side.
pub(crate) fn two(lot: &mut Lot, wish: &Wish, (is_one, is_far): (bool, bool)) -> Vec<u8> {
    let has_sum = lot.one_of(2);
    let mut mask = speakers(wish.mode).iter().fold(0, |all, own| {
        let own = if is_far && (3..=4).contains(own) { own + 6 } else { *own };
        all | 1 << own
    });
    if wish.low > 0 {
        mask |= 1 << 5;
    }
    let mut head = Writer::default();
    head.put(0x4700_4A03, 32);
    head.put(0, 6);
    head.flag(has_sum);
    head.put(31, 5);
    head.put(0, 2);
    let size = head.count;
    head.put(0, 14);
    head.put(mask, 32);

    let mut to = Writer::default();
    to.put(0, 7);
    let more: &[u32] = if is_one { &[6] } else { &[7, 8] };
    to.put(small(more.len() - 1), 3);
    to.put(more.iter().fold(0, |all, own| all | 1 << (own - 6)), 26);
    let is_mixed = lot.one_of(2);
    to.flag(is_mixed);
    if is_mixed {
        to.flag(!lot.one_of(4));
        to.put(40 + lot.up_to(20), 6);
        let own = more.iter().map(|_| mask & lot.up_to(0x7FF)).collect::<Vec<_>>();
        own.iter().for_each(|own| to.put(*own, 32));
        for _ in 0..own.iter().map(|own| own.count_ones()).sum() {
            to.put(lot.up_to(1), 1);
            to.put(lot.up_to(61), 6);
        }
    }
    let last = wish.channels.last().unwrap().bands;
    let all = channels(lot, wish, more.len(), &[(1, last)]);
    write_plan(&mut to, &all);
    seal(&mut to, 0, 0, (0, 7));
    write_parts(&mut to, &all, wish, false);
    to.align(4);
    patch(&mut head, size, 14, small(to.bytes.len() - 1));
    seal(&mut head, 0, 4, (32, 6));
    head.bytes.extend(to.bytes);
    head.bytes
}

/// More bits for the channels of a core.
pub(crate) fn finer(lot: &mut Lot, wish: &Wish) -> Vec<u8> {
    let has_late = lot.one_of(2);
    let all = &wish.channels;
    let mut head = Writer::default();
    head.put(0x655E_315E, 32);
    head.put(0, 6);
    head.put(0, 2);
    let size = head.count;
    head.put(0, 14);
    head.flag(has_late);
    head.put(small(all.len() - 1), 3);
    head.put(0, 2);
    let bands: Vec<usize> = all.iter().map(|_| 1 + long(lot.up_to(31))).collect();
    bands.iter().for_each(|own| head.put(small(own - 1), 5));
    let mut to = Writer::default();
    for (part, count) in wish.parts.iter().enumerate() {
        let longs: Vec<u32> = all.iter().map(|_| 2 + lot.up_to(3)).collect();
        longs.iter().for_each(|own| to.put(own - 2, 2));
        let mut sizes = Vec::new();
        for (long, bands) in longs.iter().zip(&bands) {
            let most = ((1 << long) - 1).min(if lot.one_of(8) { 20 } else { 9 });
            sizes.push((0..*bands).map(|_| lot.up_to(most)).collect::<Vec<_>>());
            sizes.last().unwrap().iter().for_each(|own| to.put(*own, *long));
        }
        let longs: Vec<u32> = all.iter().map(|_| 1 + lot.up_to(5)).collect();
        longs.iter().for_each(|own| to.put(*own, 3));
        for ((sizes, long), own) in sizes.iter().zip(&longs).zip(all) {
            for (band, _) in sizes.iter().enumerate().filter(|own| *own.1 > 0) {
                let known = &own.parts[part][band];
                let is_late = band < own.vectors && known.size > 0 && known.change > 0;
                for _ in 0..=u32::from(has_late && is_late && *count > 1) {
                    to.put(lot.up_to(((1 << long) - 1).min(62)), *long);
                }
            }
        }
        for eight in 0..*count {
            for sizes in &sizes {
                for size in sizes.iter().filter(|own| **own > 0) {
                    blocks(lot, &mut to, *size);
                }
            }
            if wish.has_marks || eight + 1 == *count {
                to.put(0xFFFF, 16);
            }
        }
    }
    to.align(4);
    patch(&mut head, size, 14, small(to.bytes.len() - 1));
    seal(&mut head, 0, 4, (32, 6));
    head.bytes.extend(to.bytes);
    head.bytes
}

/// Writes eight levels without codes, any that a size has.
fn blocks(lot: &mut Lot, to: &mut Writer, size: u32) {
    let all = if size < 8 { COUNTS[long(size) - 1] } else { 1 << (size - 3) };
    let own = Channel { ways: WAYS, ..Channel::default() };
    let band = Band { size: long(size), ..Band::default() };
    let levels: Vec<i32> = (0..EIGHT).map(|_| level(lot, all)).collect();
    put_levels(to, &own, &band, &levels);
}

#[expect(clippy::too_many_lines, reason = "it is one after the other, as in the stream")]
/// Twice as many samples a second: a part of its own if `is_apart`, and the end of a frame if not.
pub(crate) fn higher(lot: &mut Lot, wish: &Wish, is_apart: bool) -> Vec<u8> {
    let count = wish.channels.len();
    let revision = if lot.one_of(3) { 8 } else { 1 + lot.up_to(6) };
    let mut head = Writer::default();
    head.put(0x1D95_F262, 32);
    head.put(0, if is_apart { 6 } else { 12 });
    head.put(revision, 4);
    let mut size = 0;
    let mut to = Writer::default();
    if is_apart {
        head.flag(true);
        head.put(0, 2);
        size = head.count;
        head.put(0, 12);
        head.put(small(count - 1), 3);
        to.put(0, 7);
    } else {
        to = head;
        head = Writer::default();
    }
    let is_large = lot.one_of(2);
    to.flag(is_large);
    let mut first = 32;
    if revision < 8 {
        first = long(lot.up_to(27));
        to.put(small(first), 5);
    }
    let bands: Vec<usize> = (0..count).map(|_| 32 + long(lot.up_to(32))).collect();
    bands.iter().for_each(|own| to.put(small(own - 1), 6));
    let any = |lot: &mut Lot| if lot.one_of(3) { lot.up_to(small(count)) } else { 0 };
    let sources: Vec<u32> = bands.iter().map(|_| any(lot)).collect();
    sources.iter().for_each(|own| to.put(*own, 3));
    let books: Vec<usize> = bands.iter().map(|_| long(lot.up_to(5))).collect();
    books.iter().for_each(|own| to.put(small(*own), 3));
    let size_books: Vec<u32> = bands.iter().map(|_| lot.up_to(7)).collect();
    size_books.iter().for_each(|own| to.put(*own, 3));
    let mut all: Vec<Channel> =
        bands.iter().map(|_| Channel { ways: WAYS, ..Channel::default() }).collect();
    for (kind, ways) in WAYS.iter().enumerate().take(if is_large { 10 } else { 6 }) {
        for own in &mut all {
            own.ways[kind] = lot.up_to(*ways);
            to.put(own.ways[kind], (ways + 1).trailing_zeros());
        }
    }
    if is_apart {
        seal(&mut to, 0, 0, (0, 7));
    } else {
        to.put(0, if wish.has_sums { 16 } else { 0 });
    }
    for parts in &wish.parts {
        let mut foretold = 0;
        for own in &bands {
            for _ in first..*own {
                let is_foretold = lot.one_of(4);
                foretold += u32::from(is_foretold);
                to.flag(is_foretold);
            }
        }
        (0..foretold).for_each(|_| to.put(lot.up_to(4095), 12));
        let mut sizes = Vec::new();
        for (own, way) in bands.iter().zip(&size_books) {
            let mut last = 0;
            let mut now = Vec::new();
            for _ in first..*own {
                // (Large ones are few: a frame has only so many bytes.)
                let is_rare = lot.one_of(6);
                let most = if !is_large {
                    7
                } else if is_rare {
                    15
                } else {
                    8
                };
                let size = lot.up_to(most);
                if *way < 7 {
                    let kind = if is_large { 8 } else { 6 };
                    to.code(book(kind, *way), i32::try_from(size).unwrap() - last);
                } else {
                    to.put(size, if is_large { 4 } else { 3 });
                }
                last = i32::try_from(size).unwrap();
                now.push(size);
            }
            sizes.push(now);
        }
        for (own, way) in bands.iter().zip(&books) {
            let mut last = 0;
            for _ in first..*own {
                let own = i32::try_from(lot.up_to(50)).unwrap();
                put_scale(&mut to, *way, own, &mut last);
            }
        }
        let joint: Vec<usize> = sources.iter().map(|_| long(lot.up_to(6))).collect();
        for (_, way) in sources.iter().zip(&joint).filter(|own| *own.0 > 0) {
            to.put(small(*way), 3);
        }
        for ((source, way), own) in
            sources.iter().zip(&joint).zip(&bands).filter(|own| *own.0.0 > 0)
        {
            for _ in *own..bands[long(*source) - 1] {
                put_scale(&mut to, *way, i32::try_from(lot.up_to(40)).unwrap(), &mut 0);
            }
        }
        to.put(0, if wish.has_sums { 16 } else { 0 });
        for own in sizes.iter().flatten().filter(|own| **own == 1) {
            assert_eq!(*own, 1);
            (0..parts.div_ceil(2)).for_each(|_| to.put(lot.up_to(1023), 10));
        }
        for eight in 0..*parts {
            for (own, sizes) in all.iter().zip(&sizes) {
                for size in sizes.iter().filter(|own| **own > 1) {
                    let size = long(size - 1);
                    let count = if size <= 10 {
                        let is_plain = own.ways[size - 1] == WAYS[size - 1] && size > 7;
                        COUNTS[size - 1] - i32::from(is_plain)
                    } else {
                        1 << (size - 3)
                    };
                    let band = Band { size, ..Band::default() };
                    let levels: Vec<i32> = (0..EIGHT).map(|_| level(lot, count)).collect();
                    put_levels(&mut to, own, &band, &levels);
                }
            }
            if wish.has_marks || eight + 1 == *parts {
                to.put(0xFFFF, 16);
            }
        }
    }
    if !is_apart {
        return end(to, 12);
    }
    to.align(4);
    patch(&mut head, size, 12, small(to.bytes.len() - 1));
    seal(&mut head, 0, 4, (32, 6));
    head.bytes.extend(to.bytes);
    head.bytes
}
