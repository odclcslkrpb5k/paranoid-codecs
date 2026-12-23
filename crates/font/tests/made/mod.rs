//! Fonts made for a test: a small real one with tables of its own.

use std::path::Path;

pub(crate) fn data(name: &str) -> Vec<u8> {
    std::fs::read(Path::new("/opt/resvg-fonts").join(name)).unwrap()
}

/// Big-endian words.
pub(crate) fn words(all: &[u16]) -> Vec<u8> {
    all.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// A small real font, with these tables in the place of its own or added.
pub(crate) fn with(own: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let font = data("NotoSansNoOS2.subset.ttf");
    // 63 glyphs of no width, at U+E001 and after.
    let mut cmap = words(&[0, 1, 3, 10, 0, 12, 12, 0]);
    cmap.extend([28u32, 0, 1, 0xE001, 0xE03F, 1].map(u32::to_be_bytes).concat());
    let known: [(&[u8; 4], Vec<u8>); 4] = [
        (b"cmap", cmap),
        (b"maxp", [&[0, 0, 0x50, 0][..], &[0, 64]].concat()),
        (b"hhea", table(36, &[(34, 1)])),
        (b"hmtx", vec![0; 4]),
    ];
    let asked = |tag: &[u8; 4]| own.iter().any(|(new, _)| *new == tag);
    let own: Vec<(&[u8; 4], Vec<u8>)> =
        own.iter().cloned().chain(known.into_iter().filter(|(tag, _)| !asked(tag))).collect();
    let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
    let number = |at: usize| u32::from_be_bytes(font[at..at + 4].try_into().unwrap()) as usize;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..count)
        .map(|i| 12 + 16 * i)
        .map(|at| {
            let start = number(at + 8);
            (font[at..at + 4].try_into().unwrap(), font[start..start + number(at + 12)].to_vec())
        })
        .filter(|(tag, _)| {
            !own.iter().any(|(new, _)| *new == tag) && tag != b"GPOS" && tag != b"GSUB"
        })
        .collect();
    tables.extend(own.iter().map(|(tag, table)| (**tag, table.clone())));
    tables.sort();
    let mut out =
        [&[0, 1, 0, 0][..], &u16::try_from(tables.len()).unwrap().to_be_bytes(), &[0; 6]].concat();
    let mut at = 12 + 16 * tables.len();
    for (tag, table) in &tables {
        let place = [at, table.len()].map(|v| u32::try_from(v).unwrap().to_be_bytes()).concat();
        out.extend([&tag[..], &[0; 4], &place].concat());
        at += table.len();
    }
    for (_, table) in tables {
        out.extend(table);
    }
    out
}

/// Words put at places of a table of `len` bytes.
pub(crate) fn table(len: usize, words: &[(usize, i16)]) -> Vec<u8> {
    let mut out = vec![0; len];
    for &(at, v) in words {
        out.splice(at..at + 2, v.to_be_bytes());
    }
    out
}
