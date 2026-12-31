//! Subtitles of DVDs: pixels of four kinds, and a list of what is done with them when. (The format is told by those who found it out, as at
//! dvd.sourceforge.net/dvdinfo/spu.html; that of `.idx` files is what `VobSub` wrote.)

use std::time::Duration;

use super::{Area, Colours, Event, Limits, MOST, Matrix, clear, count};
use crate::{Error, cut, letters};

/// The size of the picture if nothing tells: that of most DVDs outside of America and Japan, as programs take it.
const CANVAS: (u32, u32) = (720, 576);
/// How bright pixels are if no colours are told, by how many kinds of them can be seen: the first of them black, as letters have borders, and the
/// last white.
const GUESSED: [[u8; 4]; 4] = [[255, 0, 0, 0], [0, 255, 0, 0], [0, 128, 255, 0], [0, 85, 170, 255]];

/// What is shown at some moment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct State {
    /// Which of 16 colours each kind of pixel has, and how much it hides, up to 15.
    colours: [u8; 4],
    alphas: [u8; 4],
    /// First and last pixel to the side, first and last line.
    area: Option<[u16; 4]>,
    /// Where the pixels of the first line begin, and of the second.
    lines: Option<[u16; 2]>,
}

impl State {
    fn seen(&self) -> u32 {
        self.alphas.iter().fold(0, |all, own| u32::from(*own).saturating_add(all))
    }
}

/// All that is done with a subtitle.
#[derive(Debug, Default)]
struct Told {
    /// What it is when it can be seen best.
    best: State,
    from: Option<u16>,
    until: Option<u16>,
    is_forced: bool,
    is_damaged: bool,
}

/// Where pixels are shown, and how many a line of them has.
type Place = (Area, u32);

#[derive(Debug)]
pub(super) struct Dvd {
    limits: Limits,
    canvas: (u32, u32),
    /// The 16 colours, if they are told.
    colours: Option<[[u8; 3]; 16]>,
    /// The colours of the four kinds of pixels, if someone chose them instead of what each subtitle says; and how much they hide.
    chosen: Option<[[u8; 4]; 4]>,
    palette: Colours,
    pixels: Vec<u8>,
    /// The beginning of one that was not whole: some programs put the pieces that a DVD has it in each into a packet.
    held: Vec<u8>,
}

/// So many units of 1024 / 90,000 of a second.
fn time(own: u16) -> Duration {
    Duration::from_micros(u64::from(own).saturating_mul(102_400).wrapping_div(9))
}

/// Four numbers of four bits, which are those of the pixels from the last kind to the first.
fn four([high, low]: [u8; 2]) -> [u8; 4] {
    [low & 15, low.wrapping_shr(4), high & 15, high.wrapping_shr(4)]
}

fn at(own: &[u8], from: usize) -> Option<u16> {
    own.get(from..)?.first_chunk().map(|own| u16::from_be_bytes(*own))
}

/// Reads what is to be done, step by step.
fn told(own: &[u8], from: usize) -> Told {
    let mut all = Told::default();
    let mut state = State::default();
    let mut place = from;
    loop {
        let (Some(when), Some(next)) = (at(own, place), at(own, place.saturating_add(2))) else {
            all.is_damaged = true;
            break;
        };
        let steps = own.get(place.saturating_add(4)..).unwrap_or_default();
        if step(steps, when, &mut state, &mut all).is_none() {
            all.is_damaged = true;
        }
        // (Some become visible little by little, or go so: what counts is when all can be seen.)
        if state.seen() > all.best.seen() {
            all.best = state;
        }
        // The last one says that it is the next itself.
        let next = usize::from(next);
        if next <= place {
            break;
        }
        place = next;
    }
    all
}

/// One of them. `None` if it is cut off, or has what nobody knows.
fn step(steps: &[u8], when: u16, state: &mut State, all: &mut Told) -> Option<()> {
    let mut rest = steps;
    loop {
        let (kind, after) = rest.split_first()?;
        rest = after;
        match kind {
            0 | 1 => {
                all.is_forced |= *kind == 0;
                all.from = all.from.or(Some(when));
            }
            2 => all.until = Some(when),
            3 | 4 => {
                let (own, after) = rest.split_first_chunk()?;
                rest = after;
                *if *kind == 3 { &mut state.colours } else { &mut state.alphas } = four(*own);
            }
            5 => {
                let (side, after) = rest.split_first_chunk()?;
                let (lines, after) = after.split_first_chunk()?;
                rest = after;
                let two = |&[high, both, low]: &[u8; 3]| {
                    let first = u16::from_be_bytes([high, both]).wrapping_shr(4);
                    [first, u16::from_be_bytes([both & 15, low])]
                };
                let ([left, right], [top, bottom]) = (two(side), two(lines));
                state.area = Some([left, right, top, bottom]);
            }
            6 => {
                let (&[a, b, c, d], after) = rest.split_first_chunk()?;
                rest = after;
                state.lines = Some([u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d])]);
            }
            // (Other colours for some lines: only menus have that. It says how long it is.)
            7 => rest = rest.get(usize::from(at(rest, 0)?).max(2)..)?,
            0xFF => return Some(()),
            _ => return None,
        }
    }
}

/// Puts out one line of pixels, and goes on to where the next begins. Returns whether it is all there.
fn line(own: &[u8], place: &mut usize, mut to: &mut [u8]) -> bool {
    let mut half = place.saturating_mul(2);
    let mut next = || {
        let byte = own.get(half.wrapping_div(2)).copied()?;
        let is_high = half.is_multiple_of(2);
        half = half.saturating_add(1);
        Some(u16::from(if is_high { byte.wrapping_shr(4) } else { byte & 15 }))
    };
    while !to.is_empty() {
        // The more pixels, the more zeros come first: 1, 2, 3 or 4 times four bits, of which the last two are the pixels' kind.
        let mut code = 0u16;
        for least in [4, 16, 64, 0] {
            let Some(own) = next() else { return false };
            code = code.wrapping_shl(4) | own;
            if code >= least {
                break;
            }
        }
        let long = match usize::from(code.wrapping_shr(2)) {
            0 => to.len(),
            own => own,
        };
        let kind = u8::try_from(code & 3).unwrap_or(0);
        let Some((run, after)) = std::mem::take(&mut to).split_at_mut_checked(long) else {
            return false;
        };
        run.fill(kind);
        to = after;
    }
    *place = half.div_ceil(2);
    true
}

impl Dvd {
    pub(super) fn new(setup: &[u8], limits: Limits) -> Result<Self, Error> {
        /// Bytes of a setup at the most: an `.idx` file has one line for each subtitle, in up to 32 languages.
        const MOST: usize = 1 << 23;
        if setup.len() > MOST {
            return Err(Error::TooLarge);
        }
        let (mut canvas, mut colours, mut own_colours) = (CANVAS, None, None);
        for line in cut::lines(&letters::read(setup, None)?.0) {
            let (name, Some(own)) = cut::cut(line, b':') else { continue };
            match name.trim() {
                "size" => {
                    let (width, height) = cut::cut(own.trim(), b'x');
                    let side = |own: &str| own.trim().parse::<u32>().ok().filter(|own| *own > 0);
                    canvas = side(width).zip(height.and_then(side)).unwrap_or(canvas);
                }
                "palette" => colours = palette(own),
                "custom colors" => own_colours = chosen(own),
                _ => {}
            }
        }
        if canvas.0.max(canvas.1) > limits.side {
            return Err(Error::TooLarge);
        }
        Ok(Self {
            limits,
            canvas,
            colours,
            chosen: own_colours,
            palette: [[0; 4]; 256],
            pixels: Vec::new(),
            held: Vec::new(),
        })
    }

    pub(super) fn reset(&mut self) {
        self.pixels.clear();
        self.held.clear();
    }

    pub(super) fn packet(&mut self, own: &[u8]) -> Result<Event<'_>, Error> {
        let mut all = std::mem::take(&mut self.held);
        let size = |own: &[u8]| at(own, 0).map_or(0, usize::from);
        if size(own) == own.len() {
            all.clear();
        }
        // (No more than the longest has, whatever comes.)
        let few = own.get(..usize::from(u16::MAX).saturating_sub(all.len())).unwrap_or(own);
        all.try_reserve(few.len()).map_err(|_unavailable| Error::OutOfMemory)?;
        all.extend_from_slice(few);
        let is_joined = all.len() > few.len();
        let (mut told, mut area, mut is_damaged) = self.read(&all)?;
        if is_joined && is_damaged {
            // (What was held may be of another.)
            (told, area, is_damaged) = self.read(own)?;
            if size(&all) <= all.len() {
                all.clear();
                all.try_reserve(few.len()).map_err(|_unavailable| Error::OutOfMemory)?;
                all.extend_from_slice(few);
            }
        }
        if is_damaged && size(&all) > all.len() {
            self.held = all;
        }
        let object = area.and_then(|(area, width)| area.of(&self.pixels, width, told.is_forced));
        let mut objects = [None; MOST];
        objects[0] = object;
        let from = told.from.unwrap_or(0);
        Ok(Event {
            canvas: self.canvas,
            palette: &self.palette,
            matrix: Matrix::None,
            objects,
            from: time(from),
            until: told.until.filter(|own| *own > from).map(time),
            is_same: false,
            is_damaged,
        })
    }

    /// Reads one, or as much as there is of it: what is told, where its pixels are shown and how many a line has, and whether something is wrong.
    fn read(&mut self, own: &[u8]) -> Result<(Told, Option<Place>, bool), Error> {
        self.pixels.clear();
        let size = at(own, 0).map_or(0, usize::from);
        // (A size of 0 is of a kind for discs that nobody has any more. What is after its end is filling.)
        let is_whole = size > 4 && size <= own.len();
        let own = own.get(..size).unwrap_or(own);
        let told = told(own, at(own, 2).map_or(usize::MAX, usize::from));
        let mut is_damaged = !is_whole || told.is_damaged;
        self.colour(&told.best);
        let mut area = None;
        // (What nobody can see is nothing.)
        if told.best.seen() > 0 {
            area = self.draw(own, &told.best)?;
            is_damaged |= area.is_none();
        }
        Ok((told, area, is_damaged))
    }

    /// Finds the colours of the four kinds of pixels.
    fn colour(&mut self, own: &State) {
        if let Some(chosen) = self.chosen {
            for (to, own) in self.palette.iter_mut().zip(chosen) {
                *to = own;
            }
            return;
        }
        let seen = own.alphas.map(|own| own > 0);
        let kinds = seen.iter().fold(0usize, |all, own| all.wrapping_add(usize::from(*own)));
        let mut guessed =
            GUESSED.get(kinds.wrapping_sub(1)).copied().unwrap_or_default().into_iter();
        for ((to, which), alpha) in self.palette.iter_mut().zip(own.colours).zip(own.alphas) {
            let [red, green, blue] = match &self.colours {
                Some(own) => own.get(usize::from(which)).copied().unwrap_or_default(),
                None if alpha > 0 => [guessed.next().unwrap_or(0); 3],
                None => [0; 3],
            };
            *to = [red, green, blue, alpha.wrapping_mul(17)];
        }
    }

    /// Makes the pixels. Returns where they are shown, and how many a line has; `None` if they are not there.
    fn draw(&mut self, own: &[u8], state: &State) -> Result<Option<Place>, Error> {
        let (Some([left, right, top, bottom]), Some(lines)) = (state.area, state.lines) else {
            return Ok(None);
        };
        let long =
            |from: u16, to: u16| to.checked_sub(from).map(|own| u32::from(own).saturating_add(1));
        let Some(size) = long(left, right).zip(long(top, bottom)) else { return Ok(None) };
        let count = count(size, self.limits)?;
        // (No line has less than a byte.)
        if usize::try_from(size.1).unwrap_or(usize::MAX) > own.len().saturating_mul(2) {
            return Ok(None);
        }
        clear(&mut self.pixels, count)?;
        let width = usize::try_from(size.0).unwrap_or(1).max(1);
        // Every other line lies with the others of its kind, as picture tubes show them.
        let mut places = lines.map(usize::from);
        for to in self.pixels.chunks_mut(width) {
            if !line(own, &mut places[0], to) {
                return Ok(None);
            }
            places.swap(0, 1);
        }
        let area = Area {
            x: left.into(),
            y: top.into(),
            left: 0,
            above: 0,
            width: size.0,
            height: size.1,
        };
        Ok(area.within(size, self.canvas).map(|area| (area, size.0)))
    }
}

/// What someone chose in `VobSub`: `ON, tridx: 1000, colors: 000000, 444444, 888888, cccccc`. A 1 is for a kind of pixels that is not to be seen, of which
/// the first is what lies behind the letters. `None` if it is `OFF`.
fn chosen(own: &str) -> Option<[[u8; 4]; 4]> {
    let (is_on, rest) = cut::cut(own, b',');
    let rest = cut::after(rest?.trim(), "tridx:").filter(|_| is_on.trim() == "ON")?;
    let (clear, rest) = cut::cut(rest, b',');
    let colours = palette::<4>(cut::after(rest?.trim(), "colors:")?)?;
    let mut clear = clear.trim().bytes();
    Some(colours.map(|[red, green, blue]| {
        [red, green, blue, if clear.next() == Some(b'1') { 0 } else { 255 }]
    }))
}

/// So many colours in numbers of base 16. Fewer are as good as none.
fn palette<const COUNT: usize>(own: &str) -> Option<[[u8; 3]; COUNT]> {
    let mut all = [[0; 3]; COUNT];
    let mut rest = Some(own);
    for to in &mut all {
        let (first, after) = cut::cut(rest?, b',');
        let own = u32::from_str_radix(first.trim(), 16).ok()?;
        let [_, red, green, blue] = own.to_be_bytes();
        (*to, rest) = ([red, green, blue], after);
    }
    Some(all)
}
