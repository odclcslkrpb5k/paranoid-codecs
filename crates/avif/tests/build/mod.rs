//! Files put together here, of items and what is said of them, for what `avifenc` does not make.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    reason = "a test: small files made here, where a failure is a test failure"
)]
#![allow(dead_code, reason = "each test uses some of it")]

pub(crate) fn boxed(kind: &str, data: &[u8]) -> Vec<u8> {
    let len = u32::try_from(data.len() + 8).unwrap();
    [&len.to_be_bytes()[..], kind.as_bytes(), data].concat()
}

/// An item: what kind it is, its data, what is said of it (kind and data), and the items it is linked to.
#[derive(Clone, Default)]
pub(crate) struct Item {
    pub(crate) kind: &'static str,
    pub(crate) data: Vec<u8>,
    pub(crate) said: Vec<(&'static str, Vec<u8>)>,
    pub(crate) links: Vec<(&'static str, Vec<u16>)>,
}

fn short(v: usize) -> [u8; 2] {
    u16::try_from(v).unwrap().to_be_bytes()
}

/// A file of items 1, 2, 3..., the first of which is the picture. Their data comes last, each in `parts` parts.
pub(crate) fn file(items: &[Item], parts: usize) -> Vec<u8> {
    let head = boxed("ftyp", b"avif\0\0\0\0avifmif1miaf");
    let make = |from: usize| {
        let mut at = from;
        let (mut iloc, mut iinf) = (vec![0, 0, 0, 0, 0x44, 0], vec![0; 4]);
        iloc.extend(short(items.len()));
        iinf.extend(short(items.len()));
        let (mut iref, mut ipco) = (vec![0; 4], Vec::new());
        // (One box for each item, as some files have it.)
        let mut ipma = Vec::new();
        let mut properties = 0u8;
        for (id, item) in (1..).zip(items) {
            let mut infe = vec![2, 0, 0, 0];
            infe.extend(short(id));
            infe.extend([0, 0]);
            infe.extend([item.kind.as_bytes(), b"\0"].concat());
            iinf.extend(boxed("infe", &infe));
            iloc.extend(short(id));
            iloc.extend([0, 0]);
            iloc.extend(short(parts));
            let each = item.data.len().div_ceil(parts).max(1);
            for part in 0..parts {
                let len = item.data.len().saturating_sub(part * each).min(each);
                iloc.extend(u32::try_from(at).unwrap().to_be_bytes());
                iloc.extend(u32::try_from(len).unwrap().to_be_bytes());
                at += len;
            }
            let mut own = vec![0, 0, 0, 0, 0, 0, 0, 1];
            own.extend(short(id));
            own.push(u8::try_from(item.said.len()).unwrap());
            for (kind, data) in &item.said {
                // (All have to be known.)
                properties += 1;
                own.push(properties | 0x80);
                ipco.extend(boxed(kind, data));
            }
            ipma.extend(boxed("ipma", &own));
            for (kind, to) in &item.links {
                let mut own = short(id).to_vec();
                own.extend(short(to.len()));
                own.extend(to.iter().flat_map(|to| to.to_be_bytes()));
                iref.extend(boxed(kind, &own));
            }
        }
        let iprp = [boxed("ipco", &ipco), ipma].concat();
        let all = [
            vec![0; 4],
            boxed("pitm", &[0, 0, 0, 0, 0, 1]),
            boxed("iloc", &iloc),
            boxed("iinf", &iinf),
            boxed("iref", &iref),
            boxed("iprp", &iprp),
        ];
        [head.clone(), boxed("meta", &all.concat())].concat()
    };
    // (How long all this is does not depend on where data is.)
    let from = make(0).len() + 8;
    let data: Vec<u8> = items.iter().flat_map(|item| item.data.clone()).collect();
    [make(from), boxed("mdat", &data)].concat()
}

/// The frame of a file with one picture.
pub(crate) fn frame(file: &[u8]) -> Vec<u8> {
    let at = file.windows(4).position(|own| own == b"mdat").unwrap();
    file.get(at + 4..).unwrap().to_vec()
}
