//! Shared by the TIFF tests: libtiff, as the writer and the reference (tools/reference/tiff.c,
//! compiled here); and a small writer of our own, for files libtiff does not make.
#![expect(
    clippy::unwrap_used,
    clippy::unwrap_in_result,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::disallowed_methods,
    reason = "test helpers: writers and a reference decoder, where a failure is a test failure; each test binary uses some of them"
)]

use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// A page to write: `libtiff`'s keys and values (tools/reference/tiff.c), and the samples.
#[derive(Clone, Debug)]
pub(crate) struct Spec {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) bits: usize,
    pub(crate) samples: usize,
    /// The rest, as `key=value`.
    pub(crate) keys: Vec<String>,
}

/// Deterministic samples: smooth runs with noise in them, `bits` bits each.
pub(crate) fn samples(count: usize, bits: usize, seed: u32) -> Vec<u16> {
    let mut state = seed * 2 + 1;
    (0..count)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let v = if state.is_multiple_of(3) { state >> 9 } else { (i as u32 / 9) * 1031 };
            (v & ((1 << bits) - 1)) as u16
        })
        .collect()
}

/// `values` packed as TIFF packs them, a row at a time; 16-bit ones in this machine's order.
pub(crate) fn pack(values: &[u16], bits: usize, a_row: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for row in values.chunks(a_row) {
        match bits {
            16 => out.extend(row.iter().flat_map(|v| v.to_ne_bytes())),
            8 => out.extend(row.iter().map(|&v| v as u8)),
            _ => {
                for byte in row.chunks(8 / bits) {
                    let shift = |i: usize| 8 - bits * (i + 1);
                    out.push(byte.iter().enumerate().map(|(i, &v)| (v as u8) << shift(i)).sum());
                }
            }
        }
    }
    out
}

fn reference() -> &'static PathBuf {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    BINARY.get_or_init(|| {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/reference/tiff.c");
        let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("tiff-reference-{}", std::process::id()));
        let mut cc = Command::new("cc");
        let status = cc.arg("-O1").arg("-o").arg(&out).arg(&source).arg("-ltiff").status().unwrap();
        assert!(status.success(), "the libtiff reference did not compile");
        out
    })
}

fn run(args: &[String], input: &[u8]) -> Option<Vec<u8>> {
    let mut child = Command::new(reference())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input).is_ok());
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    match out.status.code() {
        Some(0) => Some(out.stdout),
        code => {
            assert_eq!(code, Some(2), "the reference failed: {args:?}");
            None
        }
    }
}

/// `spec` with these samples, written by libtiff; `None` when it will not.
pub(crate) fn write(spec: &Spec, values: &[u16]) -> Option<Vec<u8>> {
    let mut args = vec!["write".to_owned()];
    args.push(format!("width={}", spec.width));
    args.push(format!("height={}", spec.height));
    args.push(format!("bits={}", spec.bits));
    args.push(format!("samples={}", spec.samples));
    args.extend(spec.keys.iter().cloned());
    run(&args, &pack(values, spec.bits, spec.width * spec.samples))
}

/// libtiff's RGBA of `tiff`, colours multiplied by alpha; `None` when it refuses it.
pub(crate) fn read(tiff: &[u8]) -> Option<Vec<u8>> {
    let out = run(&["read".to_owned()], tiff)?;
    let end = out.iter().position(|&b| b == b'\n').unwrap();
    Some(out[end + 1..].to_vec())
}

/// A field for [`file`]: its tag, type and values.
#[derive(Clone, Debug)]
pub(crate) enum Values {
    Short(Vec<u16>),
    Long(Vec<u32>),
    Rational(Vec<(u32, u32)>),
    Bytes(Vec<u8>),
}
pub(crate) type Entry = (u16, Values);

/// How [`file`] writes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Form {
    pub(crate) little: bool,
    pub(crate) big: bool,
}

/// A TIFF of `pages`, each its fields and its strips or tiles. Their offsets (tag 273, or 324 when
/// the page has a tile width) are added, and their lengths (279 or 325) when `counts`.
pub(crate) fn file(form: Form, pages: &[(Vec<Entry>, Vec<Vec<u8>>)], counts: bool) -> Vec<u8> {
    let n = |v: u64, size: usize| -> Vec<u8> {
        if form.little {
            v.to_le_bytes()[..size].to_vec()
        } else {
            v.to_be_bytes()[8 - size..].to_vec()
        }
    };
    let word = if form.big { 8 } else { 4 };
    let mut out = if form.little { b"II".to_vec() } else { b"MM".to_vec() };
    if form.big {
        out.extend([n(43, 2), n(8, 2), n(0, 2)].concat());
    } else {
        out.extend(n(42, 2));
    }
    // Where the next directory's offset is to be written.
    let mut link = out.len();
    out.extend(vec![0; word]);
    for (fields, chunks) in pages {
        let mut offsets = Vec::new();
        for chunk in chunks {
            offsets.push(out.len() as u32);
            out.extend(chunk);
        }
        let mut fields = fields.clone();
        let tiled = fields.iter().any(|(tag, _)| *tag == 322);
        let (at, len) = if tiled { (324, 325) } else { (273, 279) };
        fields.push((at, Values::Long(offsets)));
        if counts {
            fields.push((len, Values::Long(chunks.iter().map(|c| c.len() as u32).collect())));
        }
        fields.sort_by_key(|(tag, _)| *tag);
        let mut table = n(fields.len() as u64, if form.big { 8 } else { 2 });
        for (tag, values) in &fields {
            let (kind, count, bytes) = match values {
                Values::Short(v) => (3, v.len(), v.iter().flat_map(|&v| n(v.into(), 2)).collect()),
                Values::Long(v) => (4, v.len(), v.iter().flat_map(|&v| n(v.into(), 4)).collect()),
                Values::Rational(v) => {
                    let both = |&(a, b): &(u32, u32)| [n(a.into(), 4), n(b.into(), 4)].concat();
                    (5, v.len(), v.iter().flat_map(both).collect::<Vec<u8>>())
                }
                Values::Bytes(v) => (7, v.len(), v.clone()),
            };
            table.extend([n((*tag).into(), 2), n(kind, 2), n(count as u64, word)].concat());
            if bytes.len() <= word {
                table.extend(&bytes);
                table.extend(vec![0; word - bytes.len()]);
            } else {
                table.extend(n(out.len() as u64, word));
                out.extend(&bytes);
            }
        }
        let here = n(out.len() as u64, word);
        out[link..link + word].copy_from_slice(&here);
        link = out.len() + table.len();
        out.extend(table);
        out.extend(vec![0; word]);
    }
    out
}

/// The fields of a plain page.
pub(crate) fn plain(width: u32, height: u32, bits: &[u16], photometric: u16) -> Vec<Entry> {
    vec![
        (256, Values::Long(vec![width])),
        (257, Values::Long(vec![height])),
        (258, Values::Short(bits.to_vec())),
        (259, Values::Short(vec![1])),
        (262, Values::Short(vec![photometric])),
        (277, Values::Short(vec![bits.len() as u16])),
        (278, Values::Long(vec![height])),
    ]
}

/// `fields` with `tag` set to `values`.
pub(crate) fn with(mut fields: Vec<Entry>, tag: u16, values: Values) -> Vec<Entry> {
    fields.retain(|(t, _)| *t != tag);
    fields.push((tag, values));
    fields
}
