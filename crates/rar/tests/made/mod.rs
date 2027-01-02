//! Archives that no program makes: heads with right sums, and packed data of chosen symbols.

use paranoid_inflate::crc32;

/// A number as RAR 5 has it.
pub(crate) fn number(mut own: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while own > 127 {
        out.push((own & 127) as u8 | 128);
        own >>= 7;
    }
    out.push(own as u8);
    out
}

/// A file of RAR 5: its name, packing (0 for none, else solid or not, and the steps of the window), size and packed data.
pub(crate) fn file(name: &str, packing: u64, size: u64, data: &[u8]) -> Vec<u8> {
    let head = [
        &number(2)[..],
        &number(2),
        &number(data.len() as u64),
        &number(0),
        &number(size),
        &number(0o100_644),
        &number(packing),
        &number(1),
        &number(name.len() as u64),
        name.as_bytes(),
    ]
    .concat();
    let all = [number(head.len() as u64), head].concat();
    [&crc32(&[&all]).to_le_bytes()[..], &all, data].concat()
}

/// An archive of RAR 5.
pub(crate) fn archive(files: &[Vec<u8>]) -> Vec<u8> {
    [&b"Rar!\x1A\x07\x01\0"[..], &files.concat()].concat()
}

/// A file of RAR 3 as [`file`], and its checksum.
pub(crate) fn old_file(name: &str, is_solid: bool, size: u32, sum: u32, data: &[u8]) -> Vec<u8> {
    let flags = 0x8000 | if is_solid { 0x10 } else { 0u16 };
    let head = [
        &[0x74][..],
        &flags.to_le_bytes(),
        &(32 + name.len() as u16).to_le_bytes(),
        &(data.len() as u32).to_le_bytes(),
        &size.to_le_bytes(),
        &[3],
        &sum.to_le_bytes(),
        &[0; 4],
        &[29, 0x33],
        &(name.len() as u16).to_le_bytes(),
        &0o100_644u32.to_le_bytes(),
        name.as_bytes(),
    ]
    .concat();
    [&crc32(&[&head]).to_le_bytes()[..2], &head, data].concat()
}

/// An archive of RAR 3.
pub(crate) fn old_archive(files: &[Vec<u8>]) -> Vec<u8> {
    [&b"Rar!\x1A\x07\0"[..], &files.concat()].concat()
}

/// A block of RAR 5, the last one or not, with its own codes or without, of which the last byte has so many bits.
pub(crate) fn block(data: &[u8], bits: u8, is_last: bool, has_codes: bool) -> Vec<u8> {
    let flags = 2 << 3 | (bits - 1) | u8::from(is_last) << 6 | u8::from(has_codes) << 7;
    let size = (data.len() as u32).to_le_bytes();
    let sum = 0x5A ^ flags ^ size[0] ^ size[1] ^ size[2];
    [&[flags, sum][..], &size[..3], data].concat()
}

/// Bits from the highest on, and codes that are written with them.
#[derive(Default)]
pub(crate) struct Writer {
    pub(crate) bytes: Vec<u8>,
    free: u32,
    /// For each table, the symbols with their codes and lengths.
    tables: Vec<Vec<(usize, u32, u32)>>,
    is_old: bool,
}

impl Writer {
    /// Tables in which each of these symbols has a code of so many bits; for RAR 3 with what says that they are codes.
    pub(crate) fn new(symbols: [&[usize]; 4], len: u32, is_old: bool) -> Self {
        let mut out = Self { is_old, ..Self::default() };
        if is_old {
            out.put(0, 2);
        }
        // Sixteen codes of four bits, which are the lengths themselves.
        for _ in 0..16 {
            out.put(4, 4);
        }
        out.put(0, 16);
        let sizes = if is_old { [299, 60, 17, 28] } else { [306, 64, 16, 44] };
        for (own, size) in symbols.iter().zip(sizes) {
            for symbol in 0..size {
                out.put(if own.contains(&symbol) { len } else { 0 }, 4);
            }
            let mut own = own.to_vec();
            own.sort_unstable();
            out.tables.push(own.iter().zip(0..).map(|(&own, code)| (own, code, len)).collect());
        }
        out
    }

    pub(crate) fn put(&mut self, own: u32, count: u32) {
        for at in (0..count).rev() {
            if self.free == 0 {
                self.bytes.push(0);
                self.free = 8;
            }
            self.free -= 1;
            *self.bytes.last_mut().unwrap() |= ((own >> at & 1) as u8) << self.free;
        }
    }

    /// How many bits of the last byte are of use.
    pub(crate) fn bits(&self) -> u8 {
        8 - self.free as u8
    }

    pub(crate) fn symbol(&mut self, table: usize, symbol: usize) {
        let own = self.tables[table].iter().find(|own| own.0 == symbol);
        let &(_, code, len) = own.unwrap();
        self.put(code, len);
    }

    /// The shortest copy, or for RAR 5 also the longest, from `far` bytes before.
    pub(crate) fn copy(&mut self, far: u32, is_long: bool) {
        self.symbol(
            0,
            if self.is_old {
                271
            } else if is_long {
                305
            } else {
                262
            },
        );
        if is_long && !self.is_old {
            self.put(511, 9);
        }
        let own = far - 1;
        let (slot, count, more) = match own {
            0..4 => (own, 0, 0),
            0x4_0000.. if self.is_old => (32 + (own >> 16), 16, own & 0xFFFF),
            _ => {
                let count = own.ilog2() - 1;
                (2 * count + (own >> count), count, own & ((1 << count) - 1))
            }
        };
        self.symbol(1, slot as usize);
        if count < 4 {
            self.put(more, count);
        } else {
            self.put(more >> 4, count - 4);
            self.symbol(2, (more & 15) as usize);
        }
    }
}

/// An archive of 2 MB from a few bytes: the longest copies, and filters in their middle, each of 1 MB with so many lots.
pub(crate) fn long(filters: &[u32]) -> Vec<u8> {
    let all: Vec<usize> = (0..64).collect();
    let mut writer = Writer::new([&[7, 256, 262, 305], &all, &all[..16], &[]], 6, false);
    writer.symbol(0, 7);
    for at in 0..512 {
        if at == 256 {
            for &lots in filters {
                writer.symbol(0, 256);
                // From here on, in one byte; and the length in three.
                writer.put(0, 10);
                writer.put(2, 2);
                writer.put(0x10, 24);
                writer.put(0, 3);
                writer.put(lots - 1, 5);
            }
        }
        writer.copy(1, true);
    }
    let data = block(&writer.bytes, writer.bits(), true, true);
    archive(&[file("a", 1 << 7 | 3 << 10, 1 + 512 * 4097, &data)])
}
