//! Shared by the GIF tests: a GIF writer that controls every choice a decoder must handle (code
//! sizes, interlacing, palettes, graphic control, sub-block sizes, LZW table resets), and giflib
//! as the reference (tools/reference/gif-decode.c, compiled here).
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::unwrap_in_result,
    clippy::needless_pass_by_value,
    clippy::manual_is_multiple_of,
    clippy::cast_sign_loss,
    reason = "test helpers: synthetic images and a reference decoder, where a failure is a test failure"
)]

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// GIF's LZW (least significant bit first, no early change), as in paranoid-lzw's own tests:
/// a clear code first, a reset whenever the table fills if `reset`, otherwise the table stays
/// full at 12 bits (a "deferred clear", which decoders must follow).
pub(crate) fn lzw(data: &[u8], min_code_size: u8, reset: bool) -> Vec<u8> {
    let literals = 1u16 << min_code_size;
    let (clear, end) = (literals, literals + 1);
    let fresh = || -> BTreeMap<Vec<u8>, u16> {
        (0..literals).map(|b| (vec![u8::try_from(b).unwrap()], b)).collect()
    };
    let first_width = u32::from(min_code_size) + 1;
    let mut table = fresh();
    let mut next = literals + 2;
    let mut width = first_width;
    let (mut bits, mut nbits, mut out) = (0u64, 0u32, Vec::new());
    let mut emit = |code: u16, width: u32, out: &mut Vec<u8>| {
        bits |= u64::from(code) << nbits;
        nbits += width;
        while nbits >= 8 {
            out.push((bits & 0xff) as u8);
            bits >>= 8;
            nbits -= 8;
        }
    };
    emit(clear, width, &mut out);
    let mut current: Vec<u8> = Vec::new();
    for &b in data {
        let mut candidate = current.clone();
        candidate.push(b);
        if table.contains_key(&candidate) {
            current = candidate;
            continue;
        }
        emit(table[&current], width, &mut out);
        if next < 4096 {
            table.insert(candidate, next);
            next += 1;
            if u32::from(next - 1) >= (1 << width) && width < 12 {
                width += 1;
            }
        }
        if reset && next >= 4094 {
            emit(clear, width, &mut out);
            table = fresh();
            next = literals + 2;
            width = first_width;
        }
        current = vec![b];
    }
    if !current.is_empty() {
        emit(table[&current], width, &mut out);
        if next < 4096 && u32::from(next) >= (1 << width) && width < 12 {
            width += 1;
        }
    }
    emit(end, width, &mut out);
    if nbits > 0 {
        out.push((bits & 0xff) as u8);
    }
    out
}

/// Data cut into sub-blocks of at most `size` bytes, with the terminator.
pub(crate) fn sub_blocks(data: &[u8], size: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for part in data.chunks(size.clamp(1, 255)) {
        out.push(part.len() as u8);
        out.extend_from_slice(part);
    }
    out.push(0);
    out
}

/// One image to write.
#[derive(Clone, Debug)]
pub(crate) struct Image {
    pub(crate) left: u16,
    pub(crate) top: u16,
    pub(crate) width: u16,
    pub(crate) height: u16,
    pub(crate) interlace: bool,
    /// A local palette of `2^(size + 1)` entries.
    pub(crate) local: Option<(u8, Vec<[u8; 3]>)>,
    /// The graphic control: disposal, user input, delay, transparent index.
    pub(crate) control: Option<(u8, bool, u16, Option<u8>)>,
    pub(crate) min_code_size: u8,
    /// Indices in display order.
    pub(crate) indices: Vec<u8>,
    pub(crate) sub_block: usize,
    pub(crate) reset: bool,
}

/// The display rows in the order an image stores them.
pub(crate) fn stored_rows(height: u16, interlace: bool) -> Vec<usize> {
    let h = usize::from(height);
    if !interlace {
        return (0..h).collect();
    }
    [(0, 8), (4, 8), (2, 4), (1, 2)]
        .iter()
        .flat_map(|&(first, step)| (first..h).step_by(step))
        .collect()
}

/// The image's descriptor, palette and data, after any graphic control.
pub(crate) fn image_bytes(image: &Image) -> Vec<u8> {
    let mut out = Vec::new();
    if let Some((dispose, user, delay, transparent)) = image.control {
        let packed = (dispose << 2) | (u8::from(user) << 1) | u8::from(transparent.is_some());
        out.extend([0x21, 0xF9, 4, packed]);
        out.extend(delay.to_le_bytes());
        out.extend([transparent.unwrap_or(0), 0]);
    }
    out.push(0x2C);
    for v in [image.left, image.top, image.width, image.height] {
        out.extend(v.to_le_bytes());
    }
    let mut packed = if image.interlace { 0x40 } else { 0 };
    if let Some((size, _)) = &image.local {
        packed |= 0x80 | size;
    }
    out.push(packed);
    if let Some((size, palette)) = &image.local {
        let entries = 1usize << (size + 1);
        for i in 0..entries {
            out.extend(palette.get(i).copied().unwrap_or([0, 0, 0]));
        }
    }
    let w = usize::from(image.width);
    let stored: Vec<u8> = stored_rows(image.height, image.interlace)
        .into_iter()
        .flat_map(|row| image.indices[row * w..(row + 1) * w].to_vec())
        .collect();
    out.push(image.min_code_size);
    out.extend(sub_blocks(&lzw(&stored, image.min_code_size, image.reset), image.sub_block));
    out
}

/// A whole GIF.
pub(crate) fn gif(
    screen: (u16, u16),
    global: Option<(u8, Vec<[u8; 3]>)>,
    background: u8,
    loops: Option<u16>,
    images: &[Image],
) -> Vec<u8> {
    let mut out = b"GIF89a".to_vec();
    out.extend(screen.0.to_le_bytes());
    out.extend(screen.1.to_le_bytes());
    let packed = global.as_ref().map_or(0, |(size, _)| 0x80 | 0x70 | size);
    out.extend([packed, background, 0]);
    if let Some((size, palette)) = &global {
        for i in 0..(1usize << (size + 1)) {
            out.extend(palette.get(i).copied().unwrap_or([0, 0, 0]));
        }
    }
    if let Some(n) = loops {
        out.extend([0x21, 0xFF, 11]);
        out.extend(b"NETSCAPE2.0");
        out.extend([3, 1]);
        out.extend(n.to_le_bytes());
        out.push(0);
    }
    for image in images {
        out.extend(image_bytes(image));
    }
    out.push(0x3B);
    out
}

/// A deterministic palette of `n` entries.
pub(crate) fn palette(n: usize, seed: u32) -> Vec<[u8; 3]> {
    (0..n)
        .map(|i| {
            let v = (i as u32).wrapping_mul(2_654_435_761) ^ seed.wrapping_mul(40_503);
            [(v >> 8) as u8, (v >> 16) as u8, (v >> 24) as u8]
        })
        .collect()
}

/// Deterministic indices below `colours`: runs (which LZW compresses into long strings) mixed
/// with noise (which fills the table).
pub(crate) fn indices(count: usize, colours: usize, seed: u32) -> Vec<u8> {
    let mut s = seed.wrapping_mul(2_654_435_761) | 1;
    (0..count)
        .map(|i| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let v = if s % 4 == 0 { s as usize >> 9 } else { i / 11 };
            (v % colours) as u8
        })
        .collect()
}

/// What giflib read: the screen line's fields, and each image's.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Reference {
    pub(crate) width: u16,
    pub(crate) height: u16,
    pub(crate) background: u8,
    pub(crate) loops: Option<u16>,
    pub(crate) images: Vec<RefImage>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RefImage {
    pub(crate) rect: (u16, u16, u16, u16),
    pub(crate) interlaced: bool,
    pub(crate) palette: Vec<[u8; 3]>,
    pub(crate) transparent: Option<u8>,
    pub(crate) delay: u16,
    pub(crate) dispose: u8,
    pub(crate) indices: Vec<u8>,
}

/// giflib, compiled once per test binary.
fn reference() -> &'static PathBuf {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    BINARY.get_or_init(|| {
        let source =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/reference/gif-decode.c");
        let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("gif-decode-{}", std::process::id()));
        let status = Command::new("cc")
            .arg("-O1")
            .arg("-o")
            .arg(&out)
            .arg(&source)
            .arg("-lgif")
            .status()
            .unwrap_or_else(|e| panic!("cannot run cc (the build container has it): {e}"));
        assert!(status.success(), "the giflib reference did not compile");
        out
    })
}

/// giflib's reading of `data`; `None` when it fails.
pub(crate) fn giflib(data: &[u8]) -> Option<Reference> {
    let mut child = Command::new(reference())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = data.to_vec();
    #[expect(clippy::disallowed_methods, reason = "a test feeding the reference's pipe")]
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output().unwrap();
    let _ignored = writer.join().unwrap();
    if !out.status.success() {
        assert_eq!(out.status.code(), Some(2), "the reference crashed");
        return None;
    }
    let mut at = 0;
    let line = |at: &mut usize| -> Vec<i64> {
        let end = *at + out.stdout[*at..].iter().position(|&b| b == b'\n').unwrap();
        let text = std::str::from_utf8(&out.stdout[*at..end]).unwrap();
        *at = end + 1;
        text.split(' ').skip(1).map(|f| f.parse().unwrap()).collect()
    };
    let s = line(&mut at);
    let mut images = Vec::new();
    for _ in 0..s[3] {
        let f = line(&mut at);
        let colours = f[5] as usize;
        let palette = out.stdout[at..at + colours * 3].as_chunks::<3>().0.to_vec();
        at += colours * 3;
        let count = f[2] as usize * f[3] as usize;
        let indices = out.stdout[at..at + count].to_vec();
        at += count;
        images.push(RefImage {
            rect: (f[0] as u16, f[1] as u16, f[2] as u16, f[3] as u16),
            interlaced: f[4] == 1,
            palette,
            transparent: u8::try_from(f[6]).ok(),
            delay: f[7] as u16,
            dispose: f[8] as u8,
            indices,
        });
    }
    Some(Reference {
        width: s[0] as u16,
        height: s[1] as u16,
        background: s[2] as u8,
        loops: u16::try_from(s[4]).ok(),
        images,
    })
}
