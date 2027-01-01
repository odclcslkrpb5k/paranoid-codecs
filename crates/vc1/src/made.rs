//! Films for tests, made without an encoder: what follows the head of a film is chance, and where that makes no sense the reader itself
//! tells at which macroblock, from where on it is drawn again. So they have all that can be said, as often as it is short.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "a test: films made here and a program known to be good, where a failure is a test failure"
)]

use crate::header::Kind;
use crate::{Limits, Picture, Run};
use std::cell::{Cell, RefCell};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// How far the reader came.
#[derive(Clone, Copy, Default)]
pub(crate) struct Trace {
    /// How many slices it began.
    pub(crate) parts: usize,
    /// Where in the last of them the last macroblock began, in bits, or the slice ended.
    pub(crate) at: usize,
    /// It could not read that.
    pub(crate) is_broken: bool,
    /// Where each ended.
    pub(crate) ends: [usize; PARTS],
}

/// The most slices of a picture, those of both its fields together.
const PARTS: usize = 8;

/// Called where a slice begins, and before each of its macroblocks, and where it ends.
pub(crate) fn trace(at: usize, begins: bool, is_broken: bool) {
    let mut own = TRACE.get();
    own.parts += usize::from(begins);
    if !is_broken {
        own.at = at;
        if let Some(to) = own.ends.get_mut(own.parts - 1) {
            *to = at;
        }
    }
    own.is_broken = is_broken;
    TRACE.set(own);
    if !begins && !is_broken {
        PLACES.with_borrow_mut(|own| own.push(at));
    }
}

thread_local! {
    /// Where each macroblock began, and where the last ended.
    static PLACES: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    pub(crate) static TRACE: Cell<Trace> = const { Cell::new(Trace { parts: 0, at: 0, is_broken: false, ends: [0; PARTS] }) };
    /// Pictures are as the standard has them also where `FFmpeg` differs from it.
    pub(crate) static IS_STRICT: Cell<bool> = const { Cell::new(true) };
}

/// Numbers by chance, the same for the same seed (xorshift64*).
pub(crate) struct Chance(u64);

impl Chance {
    /// The seed is not 0.
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// One less than some number.
    pub(crate) fn below(&mut self, most: u64) -> u64 {
        (self.next() >> 32) % most
    }

    pub(crate) fn is(&mut self) -> bool {
        self.below(2) == 1
    }
}

/// Bits, one after the other.
#[derive(Clone, Default)]
pub(crate) struct Bits(Vec<bool>);

impl Bits {
    pub(crate) fn put(&mut self, count: u32, value: u64) {
        self.0.extend((0..count).rev().map(|own| value >> own & 1 == 1));
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// Lets go of all but so many.
    pub(crate) fn cut(&mut self, count: usize) {
        self.0.truncate(count);
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        self.0
            .chunks(8)
            .map(|own| own.iter().zip(0..).map(|(bit, at)| u8::from(*bit) << (7 - at)).sum())
            .collect()
    }

    /// Chance from some bit on.
    pub(crate) fn draw(&mut self, chance: &mut Chance, from: usize) {
        self.0.truncate(from);
        while self.0.len() < PART {
            let own = chance.next();
            self.put(64, own);
        }
    }
}

/// How many bits a slice can have: many more than are read, or it would be drawn again.
const PART: usize = 1 << 16;
/// How often a picture is drawn before another is begun.
const TRIES: usize = 3000;

/// A unit of a film of the advanced profile: with its start code, and with no other in it.
fn unit(kind: u8, data: &Bits) -> Vec<u8> {
    let mut own = vec![0, 0, 1, kind];
    let mut zeros = 0;
    for byte in data.bytes() {
        if zeros >= 2 && byte <= 3 {
            own.push(3);
            zeros = 0;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        own.push(byte);
    }
    own
}

/// What films are asked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Asked {
    Simple,
    Main,
    /// From before the standard.
    Old,
    /// Small ones of the main profile that may have half the contrast, without what `FFmpeg` does otherwise then.
    Flat,
    Advanced,
    Interlaced,
}

impl Asked {
    fn is_short(self) -> bool {
        matches!(self, Self::Simple | Self::Main | Self::Old | Self::Flat)
    }
}

struct Film {
    asked: Asked,
    /// Motions of interlaced pictures can be far from what is expected.
    is_far: bool,
    size: (u32, u32),
    /// What is said before all samples.
    head: Vec<u8>,
    samples: Vec<Vec<u8>>,
}

impl Film {
    fn run(&self) -> Run {
        let mut run = Run::new(Limits::default());
        if self.is_short() {
            run.setup_simple(&self.head, self.size).unwrap();
        } else {
            run.setup(&self.head).unwrap();
        }
        run
    }

    fn is_short(&self) -> bool {
        self.asked.is_short()
    }

    /// As a file.
    fn file(&self) -> Vec<u8> {
        if !self.is_short() {
            return [self.head.clone(), self.samples.concat()].concat();
        }
        let long = |own: usize| u32::try_from(own).unwrap().to_le_bytes();
        let mut own = long(self.samples.len());
        own[3] = 0xC5;
        let mut own = own.to_vec();
        own.extend(long(4));
        own.extend(&self.head);
        own.extend(self.size.1.to_le_bytes());
        own.extend(self.size.0.to_le_bytes());
        own.extend(long(12));
        own.extend([0; 12]);
        for (sample, at) in self.samples.iter().zip(0..) {
            own.extend(long(sample.len()));
            own.extend(long(at * 40));
            own.extend(sample);
        }
        own
    }

    /// All pictures in the order in which they are seen.
    fn pictures(&self) -> Vec<Picture> {
        let mut run = self.run();
        for own in &self.samples {
            assert!(run.push(own).unwrap().sound);
        }
        let mut get = |own: usize| {
            run.picture(own, |own| &self.samples[own], &AtomicBool::new(false)).unwrap().unwrap()
        };
        self.order().into_iter().map(&mut get).collect()
    }

    /// Which picture is seen first, and which next.
    fn order(&self) -> Vec<usize> {
        let mut run = self.run();
        for own in &self.samples {
            run.push(own).unwrap();
        }
        let count = self.samples.len();
        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by_key(|own| (run.place(*own).unwrap_or(count), *own));
        order
    }
}

fn head(chance: &mut Chance, asked: Asked, (width, height): (u32, u32)) -> (Vec<u8>, bool) {
    let mut own = Bits::default();
    let quant = chance.below(3);
    if asked.is_short() {
        let is_flat = asked == Asked::Flat;
        let is_main = asked != Asked::Simple && (asked != Asked::Old || chance.is());
        own.put(4, if is_main { 4 } else { 0 });
        own.put(8, 0);
        own.put(1, u64::from(is_main && !is_flat && chance.is()));
        // (Not full, not shrunk, and final.)
        own.put(3, 1);
        // (The simple profile has colour of half samples, and nothing that is told of motions or scales.)
        own.put(1, u64::from(!is_main || chance.is()));
        own.put(1, u64::from(is_main && chance.is()));
        own.put(2, if is_main { quant } else { 0 });
        own.put(1, chance.below(2));
        own.put(1, 0);
        own.put(1, u64::from(!is_flat && chance.is()));
        // (No markers.)
        own.put(2, is_flat.into());
        own.put(3, if is_main { chance.below(8) } else { 0 });
        own.put(2, chance.below(4));
        own.put(1, chance.below(2));
        own.put(1, u64::from(asked != Asked::Old));
        return (own.bytes(), false);
    }
    own.put(2, 3);
    own.put(3, 3);
    own.put(2, 1);
    own.put(8, 0);
    own.put(1, chance.below(2));
    own.put(12, u64::from(width / 2 - 1));
    own.put(12, u64::from(height / 2 - 1));
    own.put(1, chance.below(2));
    own.put(1, u64::from(asked == Asked::Interlaced));
    own.put(2, chance.below(4));
    // (One that is kept, no fields that are only stored so, nothing on how it is to be shown, no buffers; and the end.)
    own.put(5, 0b1_0001);
    let mut entry = Bits::default();
    entry.put(2, 1);
    // (No windows.)
    entry.put(1, 0);
    entry.put(1, chance.below(2));
    entry.put(2, chance.below(4));
    let has_reach = chance.is();
    entry.put(1, has_reach.into());
    entry.put(2, quant);
    entry.put(2, chance.below(4));
    entry.put(2, chance.below(4));
    entry.put(1, 0);
    let is_far = has_reach && chance.is();
    if has_reach {
        entry.put(1, is_far.into());
    }
    for _ in 0..2 {
        let is = chance.below(3) == 0;
        entry.put(1, is.into());
        if is {
            entry.put(3, chance.below(8));
        }
    }
    entry.put(1, 1);
    ([unit(0x0F, &own), unit(0x0E, &entry)].concat(), is_far)
}

/// A film of some pictures.
fn film(seed: u64, asked: Asked, count: usize) -> Film {
    let mut chance = Chance(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut draw = |most| u32::try_from(chance.below(most) * 2 + 16).unwrap();
    let mut size = (draw(40), draw(40));
    if asked == Asked::Flat {
        size = (draw(4), draw(4));
    } else if asked == Asked::Interlaced {
        // (Fields have whole lines of colour only then.)
        size.1 &= !3;
    }
    let (begin, is_far) = head(&mut chance, asked, size);
    let mut film = Film { asked, is_far, size, head: begin, samples: Vec::new() };
    while film.samples.len() < count {
        while !sample(&mut film, &mut chance) {}
    }
    film
}

/// A part of a picture: its kind, its bits, and how many of them are not chance.
struct Part {
    kind: u8,
    bits: Bits,
    fixed: usize,
}

impl Part {
    fn new(chance: &mut Chance, kind: u8, fixed: &[(u32, u64)]) -> Self {
        let mut bits = Bits::default();
        for (count, value) in fixed {
            bits.put(*count, *value);
        }
        let fixed = bits.0.len();
        bits.draw(chance, fixed);
        Self { kind, bits, fixed }
    }
}

/// The parts of a picture, as chance has it: two fields, or slices.
fn parts(film: &Film, chance: &mut Chance) -> Vec<Part> {
    let is_two = film.asked == Asked::Interlaced && chance.is();
    // (Two fields: that is said by the first two bits.)
    let mut own = vec![Part::new(chance, 0x0D, if is_two { &[(2, 3)] } else { &[] })];
    let rows = u64::from(film.size.1.div_ceil(if is_two { 32 } else { 16 }));
    for later in 0..=u64::from(is_two) {
        if later == 1 {
            own.push(Part::new(chance, 0x0C, &[]));
        }
        if film.is_short() || chance.below(3) > 0 {
            continue;
        }
        let mut row = 0;
        for _ in 0..2 {
            row += 1 + chance.below(3);
            if row < rows {
                // (Which row, and that nothing of the picture is said again.)
                own.push(Part::new(chance, 0x0B, &[(9, row + later * rows), (1, 0)]));
            }
        }
    }
    own
}

/// Draws one more picture: whether it came to something.
fn sample(film: &mut Film, chance: &mut Chance) -> bool {
    let mut parts = parts(film, chance);
    let number = film.samples.len();
    film.samples.push(Vec::new());
    let mut is_done = false;
    for _ in 0..TRIES {
        film.samples[number] = if film.is_short() {
            parts[0].bits.bytes()
        } else {
            parts.iter().flat_map(|own| unit(own.kind, &own.bits)).collect()
        };
        let mut run = film.run();
        for own in &film.samples[..number] {
            run.push(own).unwrap();
        }
        let is_sound = run
            .push(&film.samples[number])
            .is_ok_and(|own| own.sound && (own.begins || number > 0));
        let is_sound =
            is_sound && (number > 1 || run.place(number).is_none()) && run.is_alike(number);
        let get = |own: usize| {
            // (What it is made of was decoded before that.)
            TRACE.set(Trace::default());
            film.samples[own].as_slice()
        };
        let made =
            if is_sound { run.picture(number, get, &AtomicBool::new(false)) } else { Ok(None) };
        let trace = TRACE.get();
        if let Ok(Some(own)) = &made
            && own.complete
            && own.motion.is_progressive
            && film.asked == Asked::Interlaced
            && film.is_far
            && number > 0
        {
            // (`FFmpeg` reads its motions as those of the interlaced picture before it.)
            is_done = false;
            parts = self::parts(film, chance);
            continue;
        }
        if made.is_ok_and(|own| own.is_some_and(|own| own.complete)) {
            if is_done {
                return true;
            }
            is_done = true;
            for (own, end) in parts.iter_mut().zip(trace.ends) {
                // (One that is only as the last was: some of it is its head.)
                own.bits.0.truncate(if trace.parts == 0 { 64 } else { end.max(1) });
                if !film.is_short() {
                    own.bits.put(1, 1);
                } // (`FFmpeg` gives up a macroblock that ends where the data does.)
                own.bits.put(40, 0);
            }
            continue;
        }
        assert!(!is_done, "it needs what comes after it");
        if !is_sound || trace.parts == 0 {
            parts = self::parts(film, chance);
        } else if trace.is_broken {
            parts[trace.parts - 1].bits.draw(chance, trace.at);
        } else {
            // The head of the next was not to be read.
            let next = trace.parts.min(parts.len() - 1);
            let fixed = parts[next].fixed;
            parts[next].bits.draw(chance, fixed);
        }
    }
    film.samples.truncate(number);
    false
}

/// The pictures of a film as `FFmpeg` reads them, one after the other: without the machine's special instructions, with which some differ.
fn theirs(film: &Film) -> Vec<u8> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = if film.is_short() { "vc1test" } else { "vc1" };
    let at = format!("{}/vc1-{}-{own}", std::env::temp_dir().display(), std::process::id());
    std::fs::write(&at, film.file()).unwrap();
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-cpuflags", "0", "-threads", "1"])
        .args(["-f", name, "-i", &at, "-fps_mode", "passthrough", "-pix_fmt", "yuv420p"])
        .args(["-f", "rawvideo", "-"])
        .output()
        .unwrap();
    let _gone = std::fs::remove_file(&at);
    ended.stdout
}

/// Whether a film is as `FFmpeg` has it, or where the first difference is: picture, plane, column, row, and both samples.
fn difference(film: &Film) -> Option<String> {
    IS_STRICT.set(false);
    let own = film.pictures();
    let theirs = theirs(film);
    let mut rest = theirs.as_slice();
    for (picture, number) in own.iter().zip(0..) {
        for (layer, plane) in picture.planes.iter().zip(0..) {
            let Some((now, later)) = rest.split_at_checked(layer.samples.len()) else {
                return Some(format!("picture {number} is not there: {} bytes left", rest.len()));
            };
            if let Some(at) = now.iter().zip(&layer.samples).position(|(a, b)| a != b) {
                let (x, y) = (at % layer.width, at / layer.width);
                let (a, b) = (layer.samples[at], now[at]);
                return Some(format!("picture {number} plane {plane} at {x}, {y}: {a} for {b}"));
            }
            rest = later;
        }
    }
    (!rest.is_empty()).then(|| format!("{} bytes more", rest.len()))
}

/// Those of some films that differ from what `FFmpeg` makes of them.
fn differing(asked: Asked, seeds: std::ops::Range<u64>) -> Vec<String> {
    let mut all = Vec::new();
    for seed in seeds {
        IS_STRICT.set(false);
        let film = film(seed, asked, 6);
        if let Some(own) = difference(&film) {
            all.push(format!("{asked:?} {seed} {:?}: {own}", film.size));
        }
    }
    all
}

fn check(asked: Asked, seeds: std::ops::Range<u64>) {
    let all = differing(asked, seeds);
    assert!(all.is_empty(), "{} differ\n{}", all.len(), all.join("\n"));
}

#[test]
fn chance_of_the_simple_profile_is_as_ffmpeg_has_it() {
    check(Asked::Simple, 0..24);
}

#[test]
fn chance_of_the_main_profile_is_as_ffmpeg_has_it() {
    check(Asked::Main, 0..24);
}

#[test]
fn chance_of_old_films_is_as_ffmpeg_has_it() {
    check(Asked::Old, 0..24);
}

#[test]
fn chance_of_the_advanced_profile_is_as_ffmpeg_has_it() {
    check(Asked::Advanced, 0..12);
}

// (Some in parts: tests run side by side.)
#[test]
fn chance_of_the_advanced_profile_once_more() {
    check(Asked::Advanced, 12..24);
}

#[test]
fn chance_of_interlaced_films_is_as_ffmpeg_has_it() {
    check(Asked::Interlaced, 0..6);
}

#[test]
fn chance_of_interlaced_films_once_more() {
    check(Asked::Interlaced, 6..12);
}

#[test]
fn chance_of_interlaced_films_a_third_time() {
    check(Asked::Interlaced, 12..18);
}

#[test]
fn chance_of_interlaced_films_a_fourth_time() {
    check(Asked::Interlaced, 18..24);
}

/// Pictures of half the contrast among others. `FFmpeg` stores them as they are to be seen, so that what is too light or too dark for that
/// is lost to what is made of them: only films without such samples can be compared. And it forgets to make those whole that are
/// made of others: they are left as they are stored, even where nothing changes. (Some blocks are not even stored so: hence the few otherwise.)
#[test]
fn half_the_contrast_is_as_ffmpeg_has_it() {
    let (mut keys, mut made, mut others) = (0, 0, 0);
    for seed in 0..300 {
        IS_STRICT.set(false);
        let film = film(seed, Asked::Flat, 4);
        let pictures = film.pictures();
        let all = || pictures.iter().flat_map(|own| &own.planes).flat_map(|own| &own.samples);
        if all().any(|own| matches!(own, 0 | 255)) {
            continue;
        }
        let mut run = film.run();
        for own in &film.samples {
            run.push(own).unwrap();
        }
        let theirs = theirs(&film);
        let long = theirs.len() / pictures.len();
        let whole: Vec<u8> = all().copied().collect();
        let order = film.order();
        for number in 0..film.samples.len() {
            let at = order.iter().position(|own| *own == number).unwrap() * long;
            let (own, theirs) = (&whole[at..at + long], &theirs[at..at + long]);
            let (kind, is_flat) = run.contrast(number);
            if kind == Kind::Both {
                continue;
            }
            if kind == Kind::Past && is_flat {
                made += 1;
                let bright = usize::try_from(film.size.0 * film.size.1).unwrap();
                let theirs = theirs[..bright].iter().map(|own| crate::frame::full(*own));
                if !theirs.eq(own[..bright].iter().copied()) {
                    others += 1;
                }
                break;
            }
            keys += usize::from(is_flat);
            assert!(theirs == own, "{seed}: {number}");
        }
    }
    assert!(keys >= 20 && made >= 40 && others <= 2, "{keys}, {made}, and {others} otherwise");
}

/// What may stand between rows of macroblocks, for decoders that lost their way (§8.8): `FFmpeg` doesn't know of it.
#[test]
fn markers_between_rows_are_passed() {
    let mut count = 0;
    for seed in 0..12 {
        let mut film = film(seed, Asked::Simple, 4);
        let whole = film.pictures();
        let mut run = film.run();
        for own in &film.samples {
            run.push(own).unwrap();
        }
        let (across, down) = (film.size.0.div_ceil(16), film.size.1.div_ceil(16));
        let (across, down) = (usize::try_from(across).unwrap(), usize::try_from(down).unwrap());
        let mut samples = Vec::new();
        for (number, sample) in film.samples.iter().zip(0..).map(|(own, at)| (at, own)) {
            PLACES.take();
            run.picture(number, |own| &film.samples[own], &AtomicBool::new(false)).unwrap();
            let places = PLACES.take();
            let bits: Vec<bool> = sample
                .iter()
                .flat_map(|own| (0..8).rev().map(move |at| own >> at & 1 == 1))
                .collect();
            let (mut own, mut from) = (Bits::default(), 0);
            for (row, &to) in places.iter().step_by(across).zip(0..down).map(|(to, row)| (row, to))
            {
                if row == 0 {
                    continue;
                }
                own.0.extend(&bits[from..to]);
                from = to;
                match row % 3 {
                    0 => own.put(1, 1),
                    kind => {
                        own.put(1, 0);
                        own.0.resize(own.0.len().next_multiple_of(8), false);
                        own.put(24, if kind == 1 { 0xAA } else { 0xAB });
                        own.0.resize(own.0.len() + if kind == 1 { 40 } else { 88 }, true);
                        count += 1;
                    }
                }
            }
            own.0.extend(&bits[from..]);
            samples.push(if places.is_empty() { sample.clone() } else { own.bytes() });
        }
        film.samples = samples;
        film.head[2] |= 1;
        assert!(film.pictures() == whole, "{seed}");
    }
    assert!(count > 50, "{count} markers");
}

/// Pictures that are stored half as wide and high as the film is: `FFmpeg` doesn't know of it. They are as in a film of that size.
#[test]
fn small_pictures_are_as_in_a_small_film() {
    for seed in 0..12 {
        let mut film = film(seed, Asked::Simple, 4);
        // (Pictures say themselves, then, which way they are scaled.)
        let is_told = film.head[3] >> 2 & 3 == 1;
        // (Or whether more could be shown between two.)
        let more = usize::from(film.head[3] >> 1 & 1);
        let whole = film.pictures();
        let mut run = film.run();
        for (sample, number) in film.samples.iter_mut().zip(0..) {
            run.push(sample).unwrap();
            let Some((is_key, index)) = run.scale(number) else { continue };
            // (Its number and kind, how full a buffer is, its scale, whether that is one half more, and which way; then follows how
            // small it is.)
            let at = 3
                + more
                + if is_key { 7 } else { 0 }
                + 5
                + usize::from(index <= 8)
                + usize::from(is_told);
            let mut own = Bits::default();
            for byte in &*sample {
                own.put(8, (*byte).into());
            }
            own.0.splice(at..at, [true; 2]);
            *sample = own.bytes();
        }
        film.head[1] |= 2;
        film.size = (film.size.0 * 2, film.size.1 * 2);
        for (own, whole) in film.pictures().iter().zip(&whole) {
            assert!(own.complete && own.planes == whole.planes, "{seed}");
            assert_eq!((own.info.width, own.info.height), film.size);
        }
    }
}

/// A picture that says no more than that the last is shown again has the light that the second field of that gave the first (§10.7.1, the note):
/// `FFmpeg` shows it without. The fourth sample of this film is one, and the second what it shows.
#[test]
fn a_picture_shown_again_has_the_light_of_its_second_field() {
    IS_STRICT.set(false);
    let film = film(3100, Asked::Interlaced, 4);
    IS_STRICT.set(true);
    let mut run = film.run();
    for own in &film.samples {
        run.push(own).unwrap();
    }
    let mut get = |own: usize| {
        run.picture(own, |own| &film.samples[own], &AtomicBool::new(false)).unwrap().unwrap()
    };
    let (own, again) = (get(1), get(3));
    for (own, again) in own.planes.iter().zip(&again.planes) {
        let (mut light, mut changed) = ([None; 256], 0);
        let rows = own.samples.chunks(own.width).zip(again.samples.chunks(own.width));
        for ((own, again), y) in rows.zip(0..) {
            if y % 2 == 1 {
                assert_eq!(own, again, "{y}");
                continue;
            }
            for (own, again) in own.iter().zip(again) {
                // (What was as light is as light again.)
                assert_eq!(*light[usize::from(*own)].get_or_insert(*again), *again, "{y}");
                changed += usize::from(own != again);
            }
        }
        assert!(changed > 100, "{changed}");
    }
}

/// The films in `tests/films`, where other tests and the fuzzer have them from: which are drawn, and how many pictures of each.
const KEPT: [(&str, Asked, u64, usize); 9] = [
    ("simple", Asked::Simple, 1, 6),
    ("main", Asked::Main, 2, 12),
    ("old", Asked::Old, 3, 6),
    ("flat", Asked::Flat, 4, 6),
    ("advanced", Asked::Advanced, 5, 16),
    ("slices", Asked::Advanced, 6, 6),
    ("interlaced", Asked::Interlaced, 7, 16),
    ("fields", Asked::Interlaced, 8, 6),
    ("frames", Asked::Interlaced, 9, 6),
];

/// They are those that this file draws, valid by the standard and not by `FFmpeg`: with `VC1_FILMS` set they are written.
#[test]
fn kept_films_are_those_drawn_here() {
    for (name, asked, seed, count) in KEPT {
        let film = film(seed, asked, count).file();
        let kind = if asked.is_short() { "rcv" } else { "vc1" };
        let path = format!("{}/tests/films/{name}.{kind}.bin", env!("CARGO_MANIFEST_DIR"));
        if std::env::var_os("VC1_FILMS").is_some() {
            std::fs::write(&path, &film).unwrap();
        }
        assert!(std::fs::read(&path).unwrap() == film, "{name}");
    }
}

/// How many films of each kind a longer run looks at.
const MORE: u64 = 120;

#[test]
#[ignore = "for longer runs: CHANCE_FROM says which films, by thousands"]
fn chance_of_more_films() {
    let from = std::env::var("CHANCE_FROM").map_or(1, |own| own.parse().unwrap()) * 1000;
    let kinds = [Asked::Simple, Asked::Main, Asked::Old, Asked::Advanced, Asked::Interlaced];
    let all: Vec<_> = kinds.map(|asked| differing(asked, from..from + MORE)).concat();
    assert!(all.is_empty(), "{} differ\n{}", all.len(), all.join("\n"));
}
