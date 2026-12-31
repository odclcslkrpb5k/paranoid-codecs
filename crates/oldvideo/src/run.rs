//! Pictures of a film in any order.

use crate::cinepak::{self, Books};
use crate::paper::{Count, Paper, SIDE, Sheet, whole};
use crate::screen::{self, Look};
use crate::setup::{Codec, Palette, Setup, packed};
use crate::{
    Error, Limits, OPAQUE, PICTURE_WORK, PIXEL_WORK, Picture, animation, apple, bytes, size, spend,
    windows,
};
use paranoid_reel::{Film, Plan, Reel, Worth};
use std::sync::atomic::{AtomicBool, Ordering};

/// The most pictures of a film: 9 hours at 30 a second.
const PICTURES: usize = 1 << 20;

/// What is said of a sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// It shows a picture.
    pub shows: bool,
    /// All that it is made of is there, and could be read.
    pub sound: bool,
    /// Its picture needs nothing before it, nor does any after it: a [`Run`] can begin here. That is found out by reading all of the sample, and not taken from
    /// the film.
    pub begins: bool,
}

/// A picture as it is made.
#[derive(Debug, Default)]
struct Frame {
    sheet: Sheet,
    books: Books,
    is_whole: bool,
}

/// All samples, each of which is a picture.
struct Known {
    all: Vec<Entry>,
    pixels: u64,
}

struct Entry {
    said: Said,
    /// Which palette it has.
    palette: usize,
    /// The last key picture, if it needs that besides the one before.
    key: Option<usize>,
}

impl Film for Known {
    fn uses(&self, number: usize) -> impl Iterator<Item = Option<usize>> {
        let is_alone = self.all.get(number).is_none_or(|own| own.said.begins);
        let before = number.checked_sub(1).filter(|_| !is_alone);
        let key = self.all.get(number).and_then(|own| own.key).filter(|own| Some(*own) != before);
        before.into_iter().chain(key).map(Some)
    }

    fn pixels(&self, number: usize) -> Option<u64> {
        self.all.get(number).map(|_| self.pixels)
    }
}

/// A film, or a part of one, whose pictures can be had in any order.
pub struct Run {
    limits: Limits,
    setup: Setup,
    work: u64,
    palettes: Vec<[u32; 256]>,
    /// The last key picture of all that were given.
    key: Option<usize>,
    known: Known,
    reel: Reel<Frame>,
}

impl std::fmt::Debug for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Run").field("samples", &self.known.all.len()).finish_non_exhaustive()
    }
}

/// What is still to be decoded for a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needs {
    /// Frames whose samples are to be made, the picture's own among them.
    pub frames: usize,
    /// The pixels that they have together.
    pub pixels: u64,
}

/// A frame that was planned for is not there: of no film that is read as it should be.
const MISSING: Error = Error::Corrupt("a frame that is not there");

/// (Not by `From`: with a second kind of error that may become this one, each `?` in a closure would have to say which it means.)
fn of_reel(own: paranoid_reel::Error) -> Error {
    match own {
        paranoid_reel::Error::WorkLimit => Error::WorkLimit,
        paranoid_reel::Error::OutOfMemory => Error::OutOfMemory,
        paranoid_reel::Error::Missing => MISSING,
        paranoid_reel::Error::Full => Error::TooLarge { width: 0, height: 0 },
    }
}

impl Run {
    /// # Errors
    /// [`Error::Unsupported`] and [`Error::TooLarge`], for what the film says of all its pictures; and [`Error::OutOfMemory`].
    pub fn new(limits: Limits, setup: &Setup) -> Result<Self, Error> {
        setup.check()?;
        let Setup { width, height, .. } = *setup;
        let side = |own: u32| u64::from(own).div_ceil(4).saturating_mul(4);
        let pixels = side(width).saturating_mul(side(height));
        if width == 0 || height == 0 {
            return Err(Error::Corrupt("pictures without pixels"));
        }
        if width.max(height) > limits.max_side || pixels > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        let mut palettes = Vec::new();
        palettes.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        palettes.push(packed(&setup.palette.unwrap_or([[0; 3]; 256])));
        Ok(Self {
            limits,
            setup: *setup,
            work: 0,
            palettes,
            key: None,
            known: Known { all: Vec::new(), pixels },
            reel: Reel::default(),
        })
    }

    /// How much work the last sample or picture was.
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.work
    }

    /// How many samples there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.known.all.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.known.all.is_empty()
    }

    /// Whether pixels are numbers of a palette's colours.
    #[must_use]
    pub fn has_palette(&self) -> bool {
        self.setup.has_palette()
    }

    /// The colours of all samples that come from now on, for films whose palette changes. Those before keep theirs.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn set_palette(&mut self, palette: &Palette) -> Result<(), Error> {
        let own = packed(palette);
        if self.palettes.last() != Some(&own) {
            self.palettes.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            self.palettes.push(own);
        }
        Ok(())
    }

    /// Reads the next sample, and says what it is. An empty one is the same picture as the one before: AVI files have such ones.
    ///
    /// # Errors
    /// [`Error::WorkLimit`], [`Error::OutOfMemory`], and [`Error::Unsupported`] for too many: [`Run::len`] says whether the sample counts all the same. What
    /// is damaged is no error: it is drawn as far as it goes, and [`Said::sound`] is false.
    pub fn push(&mut self, data: &[u8]) -> Result<Said, Error> {
        self.push_told(data, None)
    }

    /// The same, told whether the film says that this is a key picture. Flash Screen Video's second version goes by that: pictures are made of the last one that was
    /// said to be. (If it is not said, a sample is one that has all in it.)
    ///
    /// # Errors
    /// As [`Self::push`].
    pub fn push_told(&mut self, data: &[u8], is_key: Option<bool>) -> Result<Said, Error> {
        self.work = 0;
        if self.known.all.len() >= PICTURES {
            return Err(Error::Unsupported("films of so many pictures"));
        }
        self.known.all.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        let read = self.look(data);
        let palette = self.palettes.len().saturating_sub(1);
        let mut said = Said { shows: true, sound: false, begins: self.known.all.is_empty() };
        let mut key = None;
        if let Ok(Look { is_whole, is_alone, leans }) = read {
            let is_sound = self.known.all.last().is_none_or(|own| own.said.sound);
            key = self.key.filter(|_| leans);
            if is_key.unwrap_or(is_alone) {
                self.key = Some(self.known.all.len());
            }
            said.begins |= is_alone;
            said.sound = is_whole && (said.begins || is_sound) && key.is_some() == leans;
        }
        self.known.all.push(Entry { said, palette, key });
        read.map(|_| said)
    }

    /// Whether a sample can be read to its end, and whether it draws all of the picture.
    fn look(&mut self, data: &[u8]) -> Result<Look, Error> {
        spend(&mut self.work, self.limits, bytes(data).saturating_add(PICTURE_WORK))?;
        if let (Some(is_second), [_, ..]) = (self.setup.screen(), data) {
            return Ok(screen::look(data, &self.setup, is_second));
        }
        let (mut width, mut height) = self.sides();
        if self.setup.codec == Codec::Video1 {
            // (What is left over at its right edge and its lower one is never drawn.)
            (width, height) = (width & !(SIDE - 1), height & !(SIDE - 1));
        }
        let mut count = Count::new(width, height);
        let mut is_alone = true;
        let is_whole = self.draw(data, &mut Books::default(), (&mut count, &mut is_alone))?;
        let is_alone = is_whole && is_alone && count.is_all();
        Ok(Look { is_whole, is_alone, leans: false })
    }

    fn sides(&self) -> (usize, usize) {
        (size(self.setup.width), size(self.setup.height))
    }

    /// Draws what a sample says. False, if something was wrong or missing. `is_alone` becomes false if it is made of more than itself in a way that does not
    /// show on the paper.
    fn draw(
        &self,
        data: &[u8],
        books: &mut Books,
        (paper, is_alone): (&mut impl Paper, &mut bool),
    ) -> Result<bool, Error> {
        if data.is_empty() {
            *is_alone = false;
            return Ok(true);
        }
        let sides = self.sides();
        let has_palette = self.has_palette();
        let drawn = match self.setup.codec {
            Codec::Cinepak => {
                let sides = (whole(sides.0), whole(sides.1));
                return cinepak::draw(data, sides, has_palette, books, (paper, is_alone));
            }
            Codec::Video1 => windows::video(data, sides, has_palette, paper),
            Codec::Rle => windows::rle(data, sides, self.setup.bits == 4, paper),
            Codec::Animation => {
                let mut is_back = false;
                let drawn = animation::draw(data, sides.1, self.setup.bits, (paper, &mut is_back));
                *is_alone &= !is_back;
                drawn
            }
            Codec::Video => apple::video(data, sides, paper),
            Codec::Graphics => apple::graphics(data, sides, paper),
            // (These have a drawing of their own: they need more than the paper.)
            Codec::Screen | Codec::Screen2 => None,
        };
        Ok(drawn.is_some())
    }

    /// What was said of a sample.
    #[must_use]
    pub fn said(&self, sample: usize) -> Said {
        self.known.all.get(sample).map_or(Said::default(), |own| own.said)
    }

    /// The size of the picture of a sample, if it shows any.
    #[must_use]
    pub fn size(&self, sample: usize) -> Option<(u32, u32)> {
        self.known.all.get(sample).map(|_| (self.setup.width, self.setup.height))
    }

    /// The picture of a sample, if it shows any. `data` gives a sample, as it was given to [`Self::push`].
    ///
    /// # Errors
    /// As [`Error`] says; [`Error::Stopped`] soon after `stop` is set, by any thread. What was decoded until then stays, so that
    /// asking again goes on from there.
    pub fn picture<'d>(
        &mut self,
        sample: usize,
        data: impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
    ) -> Result<Option<Picture>, Error> {
        self.show(sample, &data, stop, None::<fn(usize) -> u64>, &|_| {})
    }

    /// [`Self::picture`], where the caller knows better what to keep. `worth` is asked for the number of each sample there is: of frames
    /// that this picture does not need, those go first that are worth least, and of these those that were of no use for longest. A
    /// frame that is held counts as much as the most that is worth of its own sample and of those that would have to be decoded
    /// from it: so a player says how near a sample is to what comes next, and need not know what it is made of.
    /// It is asked for the number after the last sample too: what the next may be made of, which is not known yet, counts as much as that.
    ///
    /// # Errors
    /// As [`Self::picture`].
    pub fn picture_by<'d>(
        &mut self,
        sample: usize,
        data: impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
        worth: impl Fn(usize) -> u64,
    ) -> Result<Option<Picture>, Error> {
        self.show(sample, &data, stop, Some(worth), &|_| {})
    }

    /// [`Self::picture_by`], which tells of each frame just before its samples are made: how many there are still to make for the picture,
    /// itself among them. So a player can show how far it is, or set `stop` after some of them: that one is not made then, and those before
    /// it stay. (When and how often `data` is asked for a sample says nothing of that. If a frame turns out to need more than was
    /// said, or there is no room but without all that is held, it begins again with another number.)
    ///
    /// # Errors
    /// As [`Self::picture`].
    pub fn picture_told<'d>(
        &mut self,
        sample: usize,
        data: impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
        worth: impl Fn(usize) -> u64,
        each: impl Fn(usize),
    ) -> Result<Option<Picture>, Error> {
        self.show(sample, &data, stop, Some(worth), &each)
    }

    fn show<'d>(
        &mut self,
        sample: usize,
        data: &impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
        worth: Option<impl Fn(usize) -> u64>,
        each: &impl Fn(usize),
    ) -> Result<Option<Picture>, Error> {
        self.work = 0;
        let Some(palette) = self.known.all.get(sample).map(|own| own.palette) else {
            return Ok(None);
        };
        let mut ranks = Worth::default();
        if let Some(worth) = worth {
            let paid = (&mut self.work, self.limits.max_work);
            let count = self.known.all.len();
            let next = (worth(count), count.checked_sub(1));
            ranks = self.reel.worth(&self.known, (count, worth), next, paid).map_err(of_reel)?;
        }
        self.decode(sample, data, stop, (&ranks, each))?;
        let Some(own) = self.reel.get(sample) else { return Err(MISSING) };
        let palette = self.palettes.get(palette).filter(|_| self.setup.has_palette());
        let mut own = shown(own, &self.setup, palette)?;
        own.complete &= self.said(sample).sound;
        Ok(Some(own))
    }

    /// What is still to be decoded for the picture of a sample, if it shows any, as long as nothing that is held is let go of.
    /// Nothing is decoded, and no data is asked for: so a player can look for a picture that is quickly there.
    ///
    /// # Errors
    /// [`Error::WorkLimit`] and [`Error::OutOfMemory`]: it takes a little work for each frame before it, a few bytes too.
    pub fn needs(&self, sample: usize) -> Result<Option<Needs>, Error> {
        let Some(wanted) = self.known.all.get(sample).map(|_| sample) else { return Ok(None) };
        let paid = (&mut 0, self.limits.max_work);
        let plan = self.reel.plan(&self.known, wanted, paid).map_err(of_reel)?;
        Ok(Some(Needs { frames: plan.todo.len(), pixels: plan.pixels(&self.known) }))
    }

    /// How many pixels the frames have together that are held.
    #[must_use]
    pub fn held(&self) -> u64 {
        self.reel.pixels()
    }

    /// Lets go of what was of no use for longest, until no more than so many pixels are held: for one who has several runs, and
    /// room for all of them together. What is let go of is decoded again when it is needed.
    pub fn let_go(&mut self, pixels: u64) {
        self.reel.let_go(pixels, &Worth::default());
    }

    /// The same, but what is worth least goes first, as [`Self::picture_by`] has it.
    pub fn let_go_by(&mut self, pixels: u64, worth: impl Fn(usize) -> u64) {
        let paid = (&mut 0, self.limits.max_work);
        let count = self.known.all.len();
        let next = (worth(count), count.checked_sub(1));
        // (Without memory for that, by their last use.)
        let ranks = self.reel.worth(&self.known, (count, worth), next, paid);
        self.reel.let_go(pixels, &ranks.unwrap_or_default());
    }

    /// How much work each call may take from now on ([`Limits::max_work`]).
    pub fn set_max_work(&mut self, work: u64) {
        self.limits.max_work = work;
    }

    /// Changes [`Limits::max_pixels`] for all that comes. Nothing is let go of until a picture is made: see [`Self::let_go`].
    pub fn set_max_pixels(&mut self, pixels: u64) {
        self.limits.max_pixels = pixels;
    }

    /// Decodes a picture, and before it all that is needed for it and is not held.
    fn decode<'d>(
        &mut self,
        wanted: usize,
        data: &impl Fn(usize) -> &'d [u8],
        stop: &AtomicBool,
        (worth, each): (&Worth, &impl Fn(usize)),
    ) -> Result<(), Error> {
        let paid = (&mut self.work, self.limits.max_work);
        let plan = self.reel.plan(&self.known, wanted, paid).map_err(of_reel)?;
        self.reel.begin(&plan);
        let mut spare = None;
        let mut left = plan.todo.len();
        for &number in &plan.todo {
            each(left);
            left = left.saturating_sub(1);
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            let own = data(number);
            let cost = self.known.pixels.saturating_mul(PIXEL_WORK).saturating_add(bytes(own));
            spend(&mut self.work, self.limits, cost.saturating_add(PICTURE_WORK))?;
            let before = self.known.uses(number).flatten().next();
            let mut frame = self.start(before, spare.take())?;
            let is_whole = if let (Some(is_second), [_, ..]) = (self.setup.screen(), own) {
                let key = self.known.all.get(number).and_then(|own| own.key);
                let picture = key.and_then(|key| Some((key, self.reel.get(key)?)));
                frame.is_whole &= picture.is_none_or(|own| own.1.is_whole);
                let key = picture.map(|(key, own)| (&own.sheet, data(key)));
                let paid = (&mut self.work, self.limits.max_work);
                screen::draw(own, (&self.setup, is_second), (&mut frame.sheet, key), paid)?
            } else {
                let mut books = std::mem::take(&mut frame.books);
                let is_whole = self.draw(own, &mut books, (&mut frame.sheet, &mut true))?;
                frame.books = books;
                is_whole
            };
            frame.is_whole &= is_whole;
            spare = self.room(number, &plan, worth)?;
            self.reel.put(&self.known, number, frame);
        }
        Ok(())
    }

    /// What a picture is drawn on: the one before, or nothing.
    fn start(&self, before: Option<usize>, spare: Option<Frame>) -> Result<Frame, Error> {
        let (width, height) = self.sides();
        let mut own = match spare {
            Some(own) => own,
            None => Frame { sheet: Sheet::new(width, height, 0)?, ..Frame::default() },
        };
        if let Some(before) = before {
            let from = self.reel.get(before).ok_or(MISSING)?;
            for (to, from) in own.sheet.pixels.iter_mut().zip(&from.sheet.pixels) {
                *to = *from;
            }
            own.books = from.books.copy()?;
            own.is_whole = from.is_whole;
        } else {
            let black = if self.has_palette() { 0 } else { u32::from(OPAQUE) };
            own.sheet.pixels.fill(black);
            own.books = Books::default();
            own.is_whole = true;
        }
        Ok(own)
    }

    /// Makes room for a picture: memory that is there for another, if any is.
    fn room(&mut self, number: usize, plan: &Plan, worth: &Worth) -> Result<Option<Frame>, Error> {
        let most = self.limits.max_pixels;
        match self.reel.make_room(&self.known, (number, plan), most, worth) {
            Err(paranoid_reel::Error::Full) => {
                let Setup { width, height, .. } = self.setup;
                Err(Error::TooLarge { width, height })
            }
            own => own.map_err(of_reel),
        }
    }
}

/// What a picture shows.
fn shown(own: &Frame, setup: &Setup, palette: Option<&[u32; 256]>) -> Result<Picture, Error> {
    let (width, height) = (size(setup.width), size(setup.height));
    let mut pixels = Vec::new();
    let long = width.saturating_mul(height).saturating_mul(4);
    pixels.try_reserve_exact(long).map_err(|_e| Error::OutOfMemory)?;
    for y in 0..height {
        for own in own.sheet.line(y).iter().take(width) {
            let colour = match palette {
                Some(palette) => palette.get(size(*own)).copied().unwrap_or(u32::from(OPAQUE)),
                None => *own,
            };
            pixels.extend_from_slice(&colour.to_be_bytes());
        }
    }
    Ok(Picture { width: setup.width, height: setup.height, pixels, complete: own.is_whole })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sample that draws all of a picture of 8 by 8, or nearly.
    fn samples() -> Vec<(Codec, u8, Vec<u8>)> {
        let head = [0, 0, 0, 0];
        let lines = [
            &[0, 0, 0, 0, 0, 8, 0, 0, 0, 0, 0, 8, 0, 0][..],
            &[1, 2, 1, 2, 3, 4, 5, 6, 7, 8, 255].repeat(8),
        ];
        let strip = |more: &[u8]| {
            let own = [&[0x10, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 8][..], more].concat();
            [&[0, 0, 0, 0, 0, 0, 0, 0, 0, 1][..], &own].concat()
        };
        let books =
            [&[0x24, 0, 0, 12][..], &[1, 2, 3, 4, 5, 6, 7, 8], &[0x26, 0, 0, 8, 9, 9, 9, 9]]
                .concat();
        let squares = [0x30, 0, 0, 18, 0x40, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0];
        let mut film = strip(&[&books[..], &squares].concat());
        film[13] = u8::try_from(film.len().saturating_sub(10)).unwrap();
        vec![
            (Codec::Cinepak, 8, film),
            (Codec::Video1, 8, [9, 0x80, 1, 0, 5, 6].repeat(2)),
            (Codec::Rle, 8, [8, 3, 0, 0, 0, 8, 1, 2, 3, 4, 5, 6, 7, 8, 0, 0].repeat(4)),
            (Codec::Rle, 4, [8, 0x35, 0, 0].repeat(8)),
            (Codec::Animation, 8, lines.concat()),
            (Codec::Animation, 1, [lines[0], &[0x80, 1, 0xF0, 0xF0].repeat(8), &[0, 0]].concat()),
            (
                Codec::Video,
                16,
                [&head[..], &[0xA1, 1, 2, 0xC1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 9, 9, 9]].concat(),
            ),
            (Codec::Graphics, 8, [&head[..], &[0x60, 5, 0x20, 0x80, 1, 2, 3, 4, 0x20]].concat()),
        ]
    }

    #[test]
    fn what_begins_shows_nothing_of_what_was_before() {
        // (Numbers by lot, always the same: Lehmer's.)
        let mut lot = 1u64;
        let mut draw = |most: usize| {
            lot = lot * 48_271 % 0x7FFF_FFFF;
            usize::try_from(lot).unwrap() % most
        };
        for (codec, bits, whole) in samples() {
            let palette = Some([[0; 3]; 256]);
            let form = Setup { codec, width: 8, height: 8, bits, palette };
            let mut run = Run::new(Limits::default(), &form).unwrap();
            let mut begun = 0;
            for time in 0..3000 {
                let mut own = whole.clone();
                // (The first is as it should be.)
                for _ in 0..time.min(2) {
                    let at = draw(own.len());
                    own[at] = u8::try_from([draw(256), draw(4)][draw(2)]).unwrap();
                }
                let Look { is_whole, is_alone, .. } = run.look(&own).unwrap();
                assert!(is_whole && is_alone || time > 0, "{codec:?} {bits}");
                if !is_alone {
                    continue;
                }
                begun += 1;
                let shown = [7, 9].map(|before| {
                    let mut sheet = Sheet::new(8, 8, before).unwrap();
                    let books = &mut Books::default();
                    assert!(run.draw(&own, books, (&mut sheet, &mut true)).unwrap());
                    sheet
                });
                assert!(shown[0] == shown[1], "{codec:?} {bits}: {own:?}");
            }
            assert!(begun > 100, "{codec:?} {bits}: {begun}");
        }
    }
}
