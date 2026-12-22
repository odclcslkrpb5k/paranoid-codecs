//! Shared by the CCITT tests: a fax encoder of our own that writes every variant PDF allows (TIFF's
//! libtiff writes fewer), test pages, and libtiff as the reference (tools/reference/fax.c,
//! compiled here). The encoder reads the crate's own code tables: that they are T.4's is
//! libtiff's to say, for every run length, in conformance.rs.
#![expect(
    clippy::unwrap_used,
    clippy::unwrap_in_result,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::struct_excessive_bools,
    clippy::disallowed_methods,
    dead_code,
    reason = "test helpers: an encoder and a reference decoder, where a failure is a test failure; each test binary uses some of them"
)]

#[path = "../../src/codes.rs"]
mod codes;

use codes::{BLACK, BLACK_LONG, EXTENDED, WHITE, WHITE_LONG};
use paranoid_ccitt::{Coding, Params};
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// A page: rows of pixels, true for black.
pub(crate) type Page = Vec<Vec<bool>>;

/// Deterministic noise (xorshift32).
pub(crate) struct Random(pub(crate) u32);

impl Random {
    pub(crate) fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 4) % n
    }
}

/// A page of `kind`: 0 white, 1 black, 2 noise, 3 long runs, 4 print (rows much like the one above),
/// 5 a mix, row by row.
pub(crate) fn page(kind: u32, width: usize, height: usize, seed: u32) -> Page {
    let mut random = Random(seed * 2 + 1);
    let mut rows: Page = Vec::new();
    for _ in 0..height {
        let kind = if kind == 5 { random.below(5) } else { kind };
        let runs = |random: &mut Random, longest: u32| {
            let mut row = Vec::new();
            let mut black = random.below(2) == 1;
            while row.len() < width {
                row.extend(vec![black; random.below(longest) as usize]);
                black = !black;
            }
            row.truncate(width);
            row
        };
        let row = match kind {
            0 => vec![false; width],
            1 => vec![true; width],
            2 => (0..width).map(|_| random.below(2) == 1).collect(),
            3 => runs(&mut random, width as u32 + 2),
            _ => match rows.last() {
                Some(above) if random.below(12) > 0 => {
                    // Edges moved a little, now and then.
                    let mut row = above.clone();
                    for x in 1..width {
                        if above[x] != above[x - 1] && random.below(4) == 0 {
                            let to = (x + random.below(4) as usize).min(width - 1);
                            row[x..=to].fill(above[x - 1]);
                        }
                    }
                    row
                }
                _ => runs(&mut random, 40),
            },
        };
        rows.push(row);
    }
    rows
}

/// `page` as packed rows, 1 for black.
pub(crate) fn packed(page: &Page) -> Vec<u8> {
    let pack =
        |bits: &[bool]| (0..8).fold(0u8, |v, i| v << 1 | u8::from(bits.get(i) == Some(&true)));
    page.iter().flat_map(|row| row.chunks(8).map(pack)).collect()
}

/// How the encoder writes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Style {
    pub(crate) coding: Coding,
    /// An end-of-line code before each row (Group 3).
    pub(crate) end_of_line: bool,
    pub(crate) byte_align: bool,
    /// The end-of-block pattern after the last row.
    pub(crate) end_of_block: bool,
    pub(crate) lsb_first: bool,
}

impl Style {
    pub(crate) fn params(self, columns: usize, rows: Option<usize>) -> Params {
        Params {
            coding: self.coding,
            columns: columns as u32,
            rows: rows.map(|rows| rows as u32),
            byte_align: self.byte_align,
            lsb_first: self.lsb_first,
        }
    }
}

/// Every style there is.
pub(crate) fn styles() -> Vec<Style> {
    let mut styles = Vec::new();
    for coding in [Coding::Group3, Coding::Group3TwoD, Coding::Group4] {
        for flags in 0..16 {
            let flag = |bit: u32| flags >> bit & 1 == 1;
            if coding == Coding::Group4 && flag(0) {
                continue;
            }
            styles.push(Style {
                coding,
                end_of_line: flag(0),
                byte_align: flag(1),
                end_of_block: flag(2),
                lsb_first: flag(3),
            });
        }
    }
    styles
}

/// The encoder's output: bits, as text.
#[derive(Default)]
struct Out(String);

impl Out {
    fn align(&mut self) {
        while !self.0.len().is_multiple_of(8) {
            self.0.push('0');
        }
    }

    fn run(&mut self, mut run: usize, black: bool) {
        let (short, long) = if black { (&BLACK, &BLACK_LONG) } else { (&WHITE, &WHITE_LONG) };
        while run >= 2560 {
            self.0 += EXTENDED[12];
            run -= 2560;
        }
        if run >= 1792 {
            self.0 += EXTENDED[(run - 1792) / 64];
            run %= 64;
        }
        if run >= 64 {
            self.0 += long[run / 64 - 1];
            run %= 64;
        }
        self.0 += short[run];
    }

    fn alone(&mut self, row: &[bool]) {
        let (mut at, mut black) = (0, false);
        while at < row.len() {
            let run = row[at..].iter().take_while(|&&b| b == black).count();
            self.run(run, black);
            at += run;
            black = !black;
        }
    }

    /// T.6 §2.2.5, by pixels rather than by lists of changes, so that it shares nothing with the
    /// decoder.
    fn against(&mut self, above: &[bool], row: &[bool]) {
        let width = row.len();
        let pixel = |line: &[bool], x: isize| usize::try_from(x).is_ok_and(|x| line[x]);
        // The first changing element of `line` right of `x`.
        let next = |line: &[bool], x: isize| {
            ((x + 1) as usize..width)
                .find(|&x| line[x] != pixel(line, x as isize - 1))
                .unwrap_or(width)
        };
        let mut a0 = -1isize;
        let mut black = false;
        while a0 < width as isize {
            let from = usize::try_from(a0).unwrap_or(0);
            let a1 = (from..width).find(|&x| row[x] != black).unwrap_or(width);
            let mut b1 = next(above, a0);
            if b1 < width && above[b1] == black {
                b1 = next(above, b1 as isize);
            }
            let b2 = if b1 < width { next(above, b1 as isize) } else { width };
            if b2 < a1 {
                self.0 += "0001";
                a0 = b2 as isize;
                continue;
            }
            let vertical = match a1 as isize - b1 as isize {
                0 => "1",
                1 => "011",
                2 => "000011",
                3 => "0000011",
                -1 => "010",
                -2 => "000010",
                -3 => "0000010",
                _ => {
                    let a2 = (a1..width).find(|&x| row[x] == black).unwrap_or(width);
                    self.0 += "001";
                    self.run(a1 - from, black);
                    self.run(a2 - a1, !black);
                    a0 = a2 as isize;
                    continue;
                }
            };
            self.0 += vertical;
            a0 = a1 as isize;
            black = !black;
        }
    }
}

/// `page` in `style`, and the bit each row starts at (its end-of-line code, if it has one).
pub(crate) fn encode(page: &Page, style: Style) -> (Vec<u8>, Vec<usize>) {
    // T.4 §4.1.2.
    const EOL: &str = "000000000001";
    let mut out = Out::default();
    let mut starts = Vec::new();
    let two_d = style.coding == Coding::Group3TwoD;
    let white = vec![false; page[0].len()];
    for (y, row) in page.iter().enumerate() {
        if style.byte_align {
            out.align();
        }
        starts.push(out.0.len());
        if style.end_of_line {
            out.0 += EOL;
        }
        let above = if y == 0 { &white } else { &page[y - 1] };
        // Every fourth row alone, as T.4's K = 4 has it.
        let alone = style.coding == Coding::Group3 || (two_d && y % 4 == 0);
        if two_d {
            out.0.push(if alone { '1' } else { '0' });
        }
        if alone { out.alone(row) } else { out.against(above, row) }
    }
    if style.end_of_block {
        if style.byte_align {
            out.align();
        }
        let times = if style.coding == Coding::Group4 { 2 } else { 6 };
        for _ in 0..times {
            out.0 += EOL;
            if two_d {
                out.0.push('1');
            }
        }
    }
    out.align();
    let byte = |bits: &[u8]| {
        let byte = bits.iter().fold(0u8, |v, &b| v << 1 | u8::from(b == b'1'));
        if style.lsb_first { byte.reverse_bits() } else { byte }
    };
    (out.0.as_bytes().chunks(8).map(byte).collect(), starts)
}

/// The libtiff reference, compiled once per test binary.
fn reference() -> &'static PathBuf {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    BINARY.get_or_init(|| {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/reference/fax.c");
        let out =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("fax-{}", std::process::id()));
        let mut cc = Command::new("cc");
        let status = cc.arg("-O1").arg("-o").arg(&out).arg(&source).arg("-ltiff").status().unwrap();
        assert!(status.success(), "the libtiff reference did not compile");
        out
    })
}

/// libtiff's `verb` (encode or decode) of `input`, with TIFF's own names for the variant;
/// `None` when it complains.
pub(crate) fn libtiff(
    verb: &str,
    (compression, options, order): (u32, u32, u32),
    (width, height): (usize, usize),
    input: &[u8],
) -> Option<Vec<u8>> {
    let mut child = Command::new(reference())
        .arg(verb)
        .args([compression, options, order].map(|n| n.to_string()))
        .args([width, height].map(|n| n.to_string()))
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
            assert_eq!(code, Some(2), "the reference failed");
            None
        }
    }
}
