//! Pictures drawn by lot, of kinds that no encoder at hand makes: each code of the tables may come, as the standard lets it. What `FFmpeg` can read of
//! them it has to read the same way; of alpha, which it leaves out, and of colours that it does not turn, this writer knows what has to come out.
#![expect(
    clippy::arithmetic_side_effects,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

use crate::rows::{MIDDLE, QUARTERS};
use crate::tables::{BOOKS, Codes, HAS_MORE, HAS_RUN};
use crate::{Alpha, Chroma, Decoder, Info, Limits, Picture};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Numbers by lot, the same each time.
struct Lot(u64);

impl Lot {
    fn below(&mut self, most: u32) -> u32 {
        // (Knuth's, of 64 bits; its upper half is the better one.)
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        u32::try_from(self.0 >> 32).unwrap() % most
    }
}

/// Bits, the highest of a byte first.
#[derive(Default)]
struct Bits {
    all: Vec<u8>,
    used: usize,
}

impl Bits {
    fn put(&mut self, own: u32, bits: u32) {
        for bit in (0..bits).rev() {
            if self.used.is_multiple_of(8) {
                self.all.push(0);
            }
            let last = self.all.last_mut().unwrap();
            *last |= u8::try_from(own >> bit & 1).unwrap() << (7 - self.used % 8);
            self.used += 1;
        }
    }

    /// What a code stands for, as the standard orders them.
    fn code<const N: usize>(&mut self, codes: &Codes<N>, wanted: u16) {
        let (mut next, mut at) = (0u32, 0);
        for (long, count) in (1u32..).zip(codes.counts) {
            for _ in 0..count {
                if codes.own[at] == wanted {
                    self.put(next >> (16 - long), long);
                    return;
                }
                next += 1 << (16 - long);
                at += 1;
            }
        }
        panic!("no code for {wanted}");
    }
}

/// A kind of picture to draw.
#[derive(Clone, Copy, Debug)]
struct Plan {
    number: u32,
    book: usize,
    /// 1 for 8 bits, 2 for 10 and 3 for 12.
    range: u8,
    /// How many planes' blocks a macroblock has, by which plane each is of.
    blocks: &'static [usize],
    /// The byte that says how colours are stored.
    format: u8,
    /// 1 for alpha, and 3 for alpha as it is.
    alpha: u8,
    size: (u16, u16),
}

const QUARTER: &[usize] = &[0, 0, 1, 2, 0, 0];
const HALF: &[usize] = &[0, 0, 1, 2, 0, 0, 1, 2];
const FULL: &[usize] = &[0, 0, 1, 1, 2, 2, 0, 0, 1, 1, 2, 2];

/// One block by lot. Its numbers together are never too large for a sample: what is then cut off where is not the same everywhere.
fn block(bits: &mut Bits, plan: &Plan, lot: &mut Lot, scale: u32, first: &mut i32) {
    let book = &BOOKS[plan.book];
    let most: i32 = if plan.range > 1 { 4096 } else { 1024 };
    let wanted = i32::try_from(lot.below(most.unsigned_abs() / 2)).unwrap() - most / 4;
    let wanted = if lot.below(3) == 0 { wanted } else { *first };
    let less = wanted - *first;
    *first = wanted;
    let size = 32 - less.unsigned_abs().leading_zeros();
    bits.code(&book.firsts, u16::try_from(size).unwrap());
    let own = if less < 0 { less + (1 << size) - 1 } else { less };
    bits.put(own.unsigned_abs(), size);
    let mut at = 0;
    // (No weight is above 134, and numbers are divided by 32, or by 8.)
    let down = if matches!(plan.book, 0 | 3) && plan.number < 1256 { 8 } else { 32 };
    let mut left = most.unsigned_abs() / 4;
    while at < 63 && lot.below(8) > 0 {
        let run = if lot.below(2) == 0 { 0 } else { lot.below(63 - at).min(lot.below(62)) };
        // (Mostly small ones, and seldom any at all.)
        let size = match lot.below(40) {
            0 => lot.below(64) + 1,
            1..10 => lot.below(6) + 1,
            _ => 1,
        };
        let times = if lot.below(50) == 0 { lot.below(3) + 1 } else { 0 };
        let Some(rest) = left.checked_sub((size + times * 64 + 1) * scale * 134 / down) else {
            break;
        };
        left = rest;
        let mut own = u16::try_from(size).unwrap();
        own |= if run > 0 { HAS_RUN } else { 0 };
        own |= if times > 0 { HAS_MORE } else { 0 };
        bits.code(&book.sizes, own);
        bits.put(lot.below(2), 1);
        if times > 0 {
            bits.put(times, if plan.range > 1 { 6 } else { 4 });
        }
        if run > 0 {
            bits.code(&book.runs, u16::try_from(run).unwrap());
        }
        at += run + 1;
    }
    bits.code(&book.sizes, 0);
}

/// Alpha of a macroblock as it is, in one of the ways there are; what it is goes to `all`, in the order in which it is stored.
fn alpha(bits: &mut Bits, depth: u32, lot: &mut Lot, all: &mut Vec<u16>) {
    let mask = (1 << depth) - 1;
    if lot.below(4) == 0 {
        bits.put(0, 4);
        for _ in 0..256 {
            let own = lot.below(mask + 1);
            bits.put(own, depth);
            all.push(u16::try_from(own).unwrap());
        }
        return;
    }
    bits.put(1, 4);
    let (mut last, mut before) = (mask >> 1, mask >> 1);
    let mut left = 256;
    while left > 0 {
        let is_steady = lot.below(2);
        bits.put(is_steady, 1);
        let run = if lot.below(4) == 0 { left } else { lot.below(left) + 1 };
        let long = run.ilog2();
        bits.put(1, long + 1);
        bits.put(run - (1 << long), long);
        let code = if lot.below(2) == 0 { lot.below(mask + 1) } else { lot.below(40) };
        let rest = depth / 2 - 2;
        // (Long ones are shorter as they are.)
        if code >> rest < 12 {
            bits.put(1, 1);
            for _ in 0..code >> rest {
                bits.put(1, 1);
            }
            bits.put(0, 1);
            bits.put(code & ((1 << rest) - 1), rest);
        } else {
            bits.put(0, 1);
            bits.put(code, depth);
        }
        let change = if code & 1 == 1 { mask - (code >> 1) } else { code >> 1 };
        for _ in 0..run {
            let from = if is_steady == 1 { last * 2 + mask + 1 - before } else { last };
            (before, last) = (last, (from + change) & mask);
            all.push(u16::try_from(last).unwrap());
        }
        left -= run;
    }
}

/// A picture by lot; and its alpha, if that is stored as it is: macroblock after macroblock.
fn draw(plan: &Plan, lot: &mut Lot) -> (Vec<u8>, Vec<u16>) {
    let (width, height) = plan.size;
    let (across, rows) = (width.div_ceil(16), height.div_ceil(16));
    let long = 640 + usize::from(rows.saturating_sub(68)) * 4;
    let mut head = vec![0; long];
    head[2..4].copy_from_slice(&u16::try_from(long).unwrap().to_be_bytes());
    head[4] = if plan.number < 1261 { 2 } else { 3 };
    let is_mixed = plan.number == 1260;
    head[5..8].copy_from_slice(&[1, if is_mixed { 0xA0 } else { 0x80 }, 0xA0 | plan.alpha]);
    head[0x18..0x1A].copy_from_slice(&height.to_be_bytes());
    head[0x1A..0x1C].copy_from_slice(&width.to_be_bytes());
    head[0x1D..0x1F].copy_from_slice(&height.to_be_bytes());
    head[0x21] = plan.range << 5 | 0x18;
    head[0x22] = if is_mixed { 0x8C } else { 0x88 };
    head[0x28..0x2C].copy_from_slice(&plan.number.to_be_bytes());
    head[0x2C] = 0x80 | plan.format;
    head[0x167] = 2;
    head[0x16A..0x16C].copy_from_slice(&(rows * 4 + 4).to_be_bytes());
    head[0x16C..0x16E].copy_from_slice(&rows.to_be_bytes());
    head[0x16F] = 0x10;
    let mut bits = Bits::default();
    let mut known = Vec::new();
    for row in 0..usize::from(rows) {
        while !bits.used.is_multiple_of(32) {
            bits.put(0, 1);
        }
        let place = u32::try_from(bits.used / 8).unwrap();
        head[0x170 + row * 4..][..4].copy_from_slice(&place.to_be_bytes());
        let mut firsts = [0; 4];
        // (Small ones, or nearly all would be cut off.)
        let scale = |lot: &mut Lot| {
            if lot.below(20) == 0 { lot.below(1023) + 1 } else { lot.below(12) + 1 }
        };
        for _ in 0..across {
            let field = if is_mixed { lot.below(2) << 10 } else { 0 };
            let own = scale(lot);
            bits.put((field | own) << 1, 12);
            for plane in plan.blocks {
                block(&mut bits, plan, lot, own, &mut firsts[*plane]);
            }
        }
        for _ in 0..if plan.alpha > 0 { across } else { 0 } {
            if plan.alpha == 3 {
                alpha(&mut bits, if plan.range == 2 { 10 } else { 12 }, lot, &mut known);
            } else {
                let own = scale(lot);
                bits.put(own << 1, 12);
                for _ in 0..4 {
                    block(&mut bits, plan, lot, own, &mut firsts[3]);
                }
            }
        }
    }
    while !bits.used.is_multiple_of(32) {
        bits.put(0, 1);
    }
    head.extend(bits.all);
    // (Of this kind all take as many bytes.)
    head.resize(head.len().max(if is_mixed { 417_788 } else { 0 }), 0);
    head.extend([0x60, 0x0D, 0xC0, 0xDE]);
    (head, known)
}

fn picture(frame: &[u8]) -> Picture {
    Decoder::new(Limits::default()).picture(frame, &AtomicBool::new(false)).unwrap()
}

#[expect(clippy::disallowed_methods, reason = "a program that is known to be good, for a test")]
fn ffmpeg(before: &str, input: &[u8], after: &str) -> Vec<u8> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let at = |end| std::env::temp_dir().join(format!("dnx-{}-{own}.{end}", std::process::id()));
    let (from, to) = (at("in"), at("out"));
    std::fs::write(&from, input).unwrap();
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(before.replace("INPUT", from.to_str().unwrap()).split_whitespace())
        .args(after.split_whitespace())
        .arg(&to)
        .output()
        .unwrap();
    let out = std::fs::read(&to).unwrap_or_default();
    let _gone = std::fs::remove_file(&from);
    let _gone = std::fs::remove_file(&to);
    assert!(ended.status.success(), "{after}: {}", String::from_utf8_lossy(&ended.stderr));
    out
}

/// A picture of this size, encoded so; of two that follow each other, if it has fields.
fn one(size: &str, rate: &str, how: &str) -> Vec<u8> {
    let source = format!("-f lavfi -i testsrc2=s={size}:r={rate},noise=alls=12:allf=t");
    let fields = if how.contains("ildct") { "-vf tinterlace=interleave_top" } else { "-vf null" };
    ffmpeg(&source, &[], &format!("{fields} -frames:v 1 -c:v dnxhd {how} -f rawvideo"))
}

/// What `FFmpeg` makes of a picture: its samples, plane after plane.
fn theirs(frame: &[u8], format: &str) -> Vec<u16> {
    // (In a film of its own: as bare data its parser takes sizes of its own for granted.)
    let all = ffmpeg("-i INPUT", &avi(frame), &format!("-pix_fmt {format} -f rawvideo"));
    if format.contains("le") {
        all.as_chunks::<2>().0.iter().map(|own| u16::from_le_bytes(*own)).collect()
    } else {
        all.into_iter().map(u16::from).collect()
    }
}

/// As `FFmpeg` has it, which adds more to numbers than the standard.
fn like_theirs(frame: &[u8]) -> Picture {
    QUARTERS.set(3);
    let own = picture(frame);
    QUARTERS.set(MIDDLE);
    own
}

/// The least that is a film of one picture, in AVI.
fn avi(frame: &[u8]) -> Vec<u8> {
    let list = |name: &[u8; 4], kind: &[u8], all: &[u8]| {
        let mut own = name.to_vec();
        own.extend(u32::try_from(kind.len() + all.len()).unwrap().to_le_bytes());
        own.extend_from_slice(kind);
        own.extend_from_slice(all);
        own.resize(own.len().next_multiple_of(2), 0);
        own
    };
    let numbers = |own: &[u32]| own.iter().flat_map(|own| own.to_le_bytes()).collect::<Vec<_>>();
    let side = |at: usize| u32::from(u16::from_be_bytes([frame[at], frame[at + 1]]));
    let (width, height) = (side(0x1A), side(0x18));
    let head = numbers(&[40_000, 0, 0, 0, 1, 0, 1, 0, width, height, 0, 0, 0, 0]);
    let mut stream = b"vidsAVdn".to_vec();
    stream.extend(numbers(&[0, 0, 0, 1, 25, 0, 1, 0, 0, 0, 0, 0]));
    let mut format = numbers(&[40, width, height]);
    format.extend([1, 0, 24, 0]);
    format.extend(b"AVdn");
    format.extend(numbers(&[0, 0, 0, 0, 0]));
    let both = [list(b"strh", &[], &stream), list(b"strf", &[], &format)].concat();
    let all = [list(b"avih", &[], &head), list(b"LIST", b"strl", &both)].concat();
    let frames = list(b"00dc", &[], frame);
    let all = [list(b"LIST", b"hdrl", &all), list(b"LIST", b"movi", &frames)].concat();
    list(b"RIFF", b"AVI ", &all)
}

/// The two transforms round each in its own way: so samples may be this far apart: 1, and 4 of 12 bits, of which one is a sixteenth of one of 8.
/// (How near ours is to the formula is tested in `paranoid-dct`.)
fn compare(plan: &Plan, own: &Picture, theirs: &[u16], most: u16) {
    let all = own.planes.iter().flat_map(|own| own.samples.iter());
    assert_eq!(all.clone().count(), theirs.len(), "{plan:?}");
    let far = all.zip(theirs).map(|(own, theirs)| own.abs_diff(*theirs)).max().unwrap();
    assert!(far <= most, "{plan:?}: {far}");
}

/// How far samples are from others at the most, and on average, in thousandths.
fn apart(own: &[u16], theirs: &[u16]) -> (i32, i64) {
    assert_eq!(own.len(), theirs.len());
    let (mut most, mut sum) = (0, 0i64);
    for (own, theirs) in own.iter().zip(theirs) {
        let off = i32::from(*own) - i32::from(*theirs);
        most = most.max(off.abs());
        sum += i64::from(off);
    }
    (most, sum * 1000 / i64::try_from(own.len()).unwrap())
}

/// Light and two colours of 10 bits as red, green and blue (formula 9.2).
fn turned(all: &mut [u16]) {
    let (light, others) = all.split_at_mut(all.len() / 3);
    let (blue, red) = others.split_at_mut(light.len());
    for ((light, blue), red) in light.iter_mut().zip(blue).zip(red) {
        let [own, first, second] =
            [f64::from(*light), f64::from(*blue) - 512.0, f64::from(*red) - 512.0];
        let made = |own: f64| (0..1024).find(|to| f64::from(*to) + 0.5 > own).unwrap_or(1023);
        *light = made(1.5748f64.mul_add(second, own));
        *blue = made(own - 0.187_324 * first - 0.468_124 * second);
        *red = made(1.8556f64.mul_add(first, own));
    }
}

fn check(kind: u32, size: &str, rate: &str, how: &str) {
    let frame = one(size, rate, how);
    let own = like_theirs(&frame);
    assert!(own.complete, "{kind}");
    assert_eq!(own.info.kind, kind);
    assert_eq!(format!("{}x{}", own.info.width, own.info.height), size);
    assert_eq!(own.info.is_progressive, !how.contains("ildct"));
    let format = how.split(' ').skip_while(|own| *own != "-pix_fmt").nth(1).unwrap();
    assert_eq!(own.info.chroma == Chroma::Full, format.contains("444"));
    let mut theirs = theirs(&frame, format);
    if own.info.is_rgb {
        // (What is stored as light and two colours `FFmpeg` gives as that.)
        turned(&mut theirs);
    }
    let mut rest = &theirs[..];
    for (number, plane) in own.planes.iter().enumerate() {
        let (wanted, more) = rest.split_at(plane.samples.len());
        rest = more;
        let (far, mean) = apart(&plane.samples, wanted);
        // (On average an eighth at the most: so many flat blocks are just between two samples, and `FFmpeg` rounds these down.)
        // (One off in light and 1.86 times one in a colour, with what each of both rounds.)
        let most = if own.info.is_rgb { 4 } else { 1 };
        assert!(far <= most && mean.abs() <= 125, "{kind} {size}: {number}: {far} {mean}");
    }
    assert_eq!(rest.len(), 0);
}

/// Of every kind that `FFmpeg` encodes.
#[test]
fn of_discs_and_broadcasts() {
    for (kind, size, rate, how) in [
        (1235, "1920x1080", "25", "-b:v 185M -pix_fmt yuv422p10le"),
        (1237, "1920x1080", "25", "-b:v 120M -pix_fmt yuv422p"),
        (1238, "1920x1080", "25", "-b:v 185M -pix_fmt yuv422p"),
        (1250, "1280x720", "25", "-b:v 90M -pix_fmt yuv422p10le"),
        (1251, "1280x720", "25", "-b:v 90M -pix_fmt yuv422p"),
        (1252, "1280x720", "25", "-b:v 60M -pix_fmt yuv422p"),
        (1253, "1920x1080", "25", "-b:v 36M -pix_fmt yuv422p"),
    ] {
        check(kind, size, rate, how);
    }
}

#[test]
fn of_fields() {
    for (kind, how) in [
        (1241, "-b:v 185M -pix_fmt yuv422p10le -flags +ildct"),
        (1242, "-b:v 120M -pix_fmt yuv422p -flags +ildct"),
        (1243, "-b:v 185M -pix_fmt yuv422p -flags +ildct"),
    ] {
        check(kind, "1920x1080", "50", how);
    }
}

#[test]
fn of_any_size() {
    for size in ["256x120", "274x186", "1998x1080", "300x2000"] {
        for (kind, how) in [
            (1274, "-profile:v dnxhr_lb -pix_fmt yuv422p"),
            (1273, "-profile:v dnxhr_sq -pix_fmt yuv422p"),
            (1272, "-profile:v dnxhr_hq -pix_fmt yuv422p"),
            (1271, "-profile:v dnxhr_hqx -pix_fmt yuv422p10le"),
            (1270, "-profile:v dnxhr_444 -pix_fmt yuv444p10le"),
        ] {
            check(kind, size, "25", how);
        }
    }
}

/// What the standard adds is nearer to what was encoded than what `FFmpeg` adds.
#[test]
fn numbers_are_in_the_middle_of_their_steps() {
    let source = "-f lavfi -i testsrc2=s=640x360:r=25,noise=alls=12:allf=t -frames:v 1";
    let source = ffmpeg(source, &[], "-pix_fmt yuv422p -f rawvideo");
    let how = "-profile:v dnxhr_hq -c:v dnxhd -f rawvideo";
    let frame = ffmpeg("-f rawvideo -s 640x360 -pix_fmt yuv422p -i INPUT", &source, how);
    let off = |own: &Picture| {
        let all = own.planes.iter().flat_map(|own| &own.samples).zip(&source);
        all.map(|(own, source)| u64::from(own.abs_diff(u16::from(*source))).pow(2)).sum::<u64>()
    };
    let (ours, theirs) = (off(&picture(&frame)), off(&like_theirs(&frame)));
    assert!(ours * 20 < theirs * 19, "{ours} {theirs}");
}

const PLAIN: Plan =
    Plan { number: 1271, book: 0, range: 2, blocks: HALF, format: 0, alpha: 0, size: (50, 38) };

#[test]
fn of_every_kind_of_samples() {
    let of =
        |number, book, range, blocks, format| Plan { number, book, range, blocks, format, ..PLAIN };
    for (plan, format) in [
        (PLAIN, "yuv422p10le"),
        (of(1271, 0, 3, HALF, 0), "yuv422p12le"),
        (of(1270, 0, 2, FULL, 0x40), "gbrp10le"),
        (of(1270, 0, 3, FULL, 0x40), "gbrp12le"),
        (of(1272, 2, 1, HALF, 0), "yuv422p"),
        (of(1273, 1, 1, HALF, 0), "yuv422p"),
        (of(1274, 1, 1, HALF, 0), "yuv422p"),
    ] {
        let mut lot = Lot(u64::from(plan.number));
        for size in [(50, 38), (16, 16), (128, 2000), (2, 2), (34, 1096)] {
            let plan = Plan { size, ..plan };
            let (frame, _) = draw(&plan, &mut lot);
            let own = like_theirs(&frame);
            assert!(own.complete, "{plan:?}");
            // (Of red, green and blue, which `FFmpeg` takes all without a turn for, its first plane, green, has what is first here.)
            let theirs = theirs(&frame, format);
            compare(&plan, &own, &theirs, if plan.range > 2 { 4 } else { 1 });
        }
    }
}

/// Macroblocks of two fields, and those that are not, each by its own word.
#[test]
fn of_mixed_fields() {
    let plan = Plan { number: 1260, book: 1, range: 1, size: (1440, 1080), ..PLAIN };
    let (frame, _) = draw(&plan, &mut Lot(9));
    let own = like_theirs(&frame);
    assert!(own.complete && !own.info.is_progressive);
    compare(&plan, &own, &theirs(&frame, "yuv422p"), 1);
}

/// 4:2:0, which `FFmpeg` does not read: its planes are as those of 4:2:2 whose lower blocks of colour are left out.
#[test]
fn of_a_quarter_of_the_colours() {
    let plan = Plan { blocks: QUARTER, format: 0x20, ..PLAIN };
    let (frame, _) = draw(&plan, &mut Lot(4));
    let own = picture(&frame);
    assert!(own.complete);
    assert_eq!(own.info.chroma, Chroma::Quarter);
    let sizes = own.planes.each_ref().map(|own| (own.width, own.height, own.samples.len()));
    assert_eq!(sizes, [(50, 38, 1900), (25, 19, 475), (25, 19, 475)]);
    // Drawn again with the blocks that 4:2:2 has more, as they come: none of the others changes.
    let mut frame = frame;
    frame[0x2C] = 0x80;
    assert!(!picture(&frame).complete);
}

/// What is as it was comes out so, and waves of alpha as those of light; and the picture is as it is without.
#[test]
fn of_alpha() {
    for (range, depth) in [(2, 10), (3, 12)] {
        let plan = Plan { number: 1270, range, blocks: FULL, format: 0x40, alpha: 3, ..PLAIN };
        for lot in 0..20 {
            let (frame, known) = draw(&plan, &mut Lot(lot));
            let own = picture(&frame);
            assert!(own.complete);
            assert_eq!((own.info.depth, own.info.alpha), (depth, Some(Alpha::Plain)));
            let alpha = own.alpha.unwrap();
            for (at, block) in known.chunks(256).enumerate() {
                let (left, top) = (at % 4 * 16, at / 4 * 16);
                for (number, wanted) in block.iter().enumerate() {
                    let (x, y) = (number % 16, number / 16);
                    // (To the right, and back.)
                    let (x, y) = (left + if y % 2 == 1 { 15 - x } else { x }, top + y);
                    if x < 50 && y < 38 {
                        assert_eq!(alpha.samples[y * 50 + x], *wanted, "{lot}: {x} {y}");
                    }
                }
            }
        }
    }
    for plan in [
        Plan { alpha: 5, ..PLAIN },
        Plan { number: 1272, book: 2, range: 1, alpha: 1, ..PLAIN },
        Plan { alpha: 1, blocks: QUARTER, format: 0x20, ..PLAIN },
    ] {
        let (frame, _) = draw(&plan, &mut Lot(3));
        let own = picture(&frame);
        assert!(own.complete, "{plan:?}");
        let wanted = if plan.alpha > 1 { Alpha::Multiplied } else { Alpha::Plain };
        assert_eq!(own.info.alpha, Some(wanted));
        let alpha = own.alpha.as_ref().unwrap();
        assert!(alpha.samples.iter().any(|own| *own != alpha.samples[0]));
        // Without the word that it has alpha the picture is the same: that is stored after it in each row.
        let mut frame = frame;
        frame[7] &= 0xF8;
        let other = picture(&frame);
        assert_eq!((other.complete, &other.planes, other.alpha), (true, &own.planes, None));
    }
}

/// Red, green and blue that are stored as light and two colours, for some macroblocks, are as the standard's formula has them.
#[test]
fn of_red_green_and_blue() {
    let plan = Plan { number: 1270, range: 3, blocks: FULL, format: 0x41, ..PLAIN };
    let (frame, _) = draw(&plan, &mut Lot(11));
    let own = picture(&frame);
    assert!(own.complete && own.info.is_rgb);
    assert_eq!(own.info.colour.matrix, 0);
    let mut turned = frame.clone();
    // (The first macroblock of the first row: the last bit of its head.)
    turned[641] |= 0x10;
    let other = picture(&turned);
    let middle = 2048.0;
    for (at, wanted) in
        (0..50 * 38).map(|at| (at, own.planes.each_ref().map(|own| own.samples[at])))
    {
        let found = other.planes.each_ref().map(|own| own.samples[at]);
        if at % 50 >= 16 || at / 50 >= 16 {
            assert_eq!(found, wanted);
            continue;
        }
        let [light, blue, red] = wanted.map(f64::from);
        let (blue, red) = (blue - middle, red - middle);
        let all = [
            light + 1.5748 * red,
            light - 0.187_324 * blue - 0.468_124 * red,
            light + 1.8556 * blue,
        ];
        for (found, wanted) in found.iter().zip(all) {
            // (Of samples that were rounded before, and may have been cut off.)
            let is_cut =
                [light, blue + middle, red + middle].iter().any(|own| *own < 1.0 || *own > 4094.0);
            let off = (f64::from(*found) - wanted.clamp(0.0, 4095.0)).abs();
            assert!(off < 2.1 || is_cut, "{at}: {found} {wanted}");
        }
    }
}

#[test]
fn a_picture_says_what_it_is() {
    let of = |plan: Plan, pixel: [u8; 3], format: u8| {
        let (mut frame, _) = draw(&plan, &mut Lot(1));
        frame[0x1C] = pixel[0];
        frame[0x1F] = pixel[1];
        frame[0x20] = pixel[2];
        frame[0x2C] |= format;
        Decoder::new(Limits::default()).info(&frame[..640]).unwrap()
    };
    // (256 + 64 to 256 + 32.)
    let own = of(PLAIN, [0b0101, 64, 32], 2);
    assert_eq!((own.pixel, own.colour.primaries, own.colour.matrix), (Some((320, 288)), 9, 9));
    let own: Info = of(PLAIN, [0, 0, 0], 4);
    assert_eq!((own.pixel, own.colour.transfer, own.colour.matrix), (None, 14, 10));
    assert_eq!((own.width, own.height, own.kind, own.depth), (50, 38, 1271, 10));
    assert!(own.is_progressive && !own.is_rgb && own.alpha.is_none());
    assert_eq!(of(PLAIN, [0, 0, 0], 6).colour.primaries, 2);
    assert_eq!(of(PLAIN, [0, 0, 0], 0).colour.primaries, 1);
}
