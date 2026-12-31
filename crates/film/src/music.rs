//! Files of music that may have a tag at the end: `WavPack`, TTA, Monkey's Audio and Musepack; and Shorten.
//!
//! The first has blocks that say themselves which samples they have. All are gone through by their heads alone, each of which says where the next one
//! is; and to find a time, places are tried. The others have a table of how long each frame is, or where it begins.

use crate::ape::{self, Tag};
use crate::bare::PIECE;
use crate::entry::put;
use crate::id3;
use crate::line::{Line, One};
use crate::monkey::{self, End};
use crate::note::Notes;
use crate::pack::{self, Pack};
use crate::short;
use crate::{Container, Error, Kind, Sample, Shown, Sound, Track, wide};

/// How long a block's head is.
const HEAD: usize = 32;
/// The longest block that is one: its own program takes no longer one for that.
const LONGEST: u32 = 1 << 20;
/// The most samples in a block, as [paranoid-wavpack] has it.
const SAMPLES: u32 = 1 << 18;
/// A part of a file so small is not cut into smaller ones to find a place in it: some seconds.
const SMALL: u64 = 1 << 18;
/// So many places are guessed from how long the sound is; after them the middle is taken, which always ends.
const GUESSES: u32 = 4;
/// Samples a second, by the number that a head has for it.
const RATES: [u32; 15] = [
    6000, 8000, 9600, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 64000, 88200, 96000,
    192_000,
];

/// How long the head of a TTA is.
const TTA: usize = 22;

/// Whether a file begins so.
pub(crate) fn is_one(own: &[u8]) -> bool {
    Head::read(own).is_some()
        || own.starts_with(b"TTA1")
        || monkey::is_one(own)
        || pack::is_one(own)
        || short::is_one(own)
}

/// What a TTA says of its sound, and how many samples each channel has.
fn tta(own: &[u8]) -> Option<(Sound, i64)> {
    // (The first number says that it is not secret.)
    let [b'T', b'T', b'A', b'1', 1, 0, c0, c1, b0, b1, rest @ ..] = *own.first_chunk::<TTA>()?
    else {
        return None;
    };
    let [r0, r1, r2, r3, a0, a1, a2, a3, ..] = rest;
    let sound = Sound {
        channels: u16::from_le_bytes([c0, c1]).into(),
        rate: u32::from_le_bytes([r0, r1, r2, r3]),
        bits: u16::from_le_bytes([b0, b1]).into(),
    };
    Some((sound, u32::from_le_bytes([a0, a1, a2, a3]).into()))
}

/// How many samples each channel has in a frame of a TTA, but for the last: those of 256 parts of 245 of a second.
fn long(rate: u32) -> u32 {
    let all = u64::from(rate).saturating_mul(256).checked_div(245);
    all.and_then(|own| u32::try_from(own).ok()).unwrap_or(0)
}

/// What a block says before its sound.
#[derive(Debug, Clone, Copy)]
struct Head {
    /// With all that it has.
    size: u32,
    flags: u32,
    first: i64,
    count: u32,
    /// How many samples there are altogether: 0 if that is not known.
    all: i64,
}

impl Head {
    fn read(own: &[u8]) -> Option<Self> {
        let [b'w', b'v', b'p', b'k', own @ ..] = *own.first_chunk::<HEAD>()? else { return None };
        let [s0, s1, s2, s3, v0, v1, high, high_all, a0, a1, a2, a3, own @ ..] = own;
        let [i0, i1, i2, i3, c0, c1, c2, c3, f0, f1, f2, f3, _, _, _, _] = own;
        let size = u32::from_le_bytes([s0, s1, s2, s3]).checked_add(8)?;
        let up = |high: u8| i64::from(high).wrapping_shl(32);
        let all = u32::from_le_bytes([a0, a1, a2, a3]);
        // (The highest number says that it is not known, and so each 2^32 more are one less.)
        let sure = i64::from(all).saturating_add(up(high_all)).saturating_sub(high_all.into());
        let own = Self {
            size,
            flags: u32::from_le_bytes([f0, f1, f2, f3]),
            first: i64::from(u32::from_le_bytes([i0, i1, i2, i3])).saturating_add(up(high)),
            count: u32::from_le_bytes([c0, c1, c2, c3]),
            all: if all == u32::MAX { 0 } else { sure },
        };
        let is_known = (0x402..=0x410).contains(&u16::from_le_bytes([v0, v1]))
            && (wide(HEAD)..=u64::from(LONGEST)).contains(&size.into())
            && size & 1 == 0
            && own.count <= SAMPLES;
        is_known.then_some(own)
    }

    fn has(&self, flag: u32) -> bool {
        self.flags & flag > 0
    }

    /// It is the first for its time, that has the first two channels; and the last.
    fn is_begin(&self) -> bool {
        self.has(0x800)
    }

    fn is_end(&self) -> bool {
        self.has(0x1000)
    }

    /// What its sound is like. `own` is what comes after its head, as far as it is there.
    fn sound(&self, own: &[u8]) -> Sound {
        let is_dsd = self.has(1 << 31);
        let number = usize::try_from(self.flags.wrapping_shr(23) & 15).unwrap_or(0);
        let mut sound = Sound {
            channels: if self.has(4) { 1 } else { 2 },
            rate: RATES.get(number).copied().unwrap_or(44_100),
            bits: if is_dsd {
                1
            } else {
                // (Of 12 bits it has 16, moved up by 4.)
                let bits = (self.flags & 3).saturating_add(1).saturating_mul(8);
                bits.saturating_sub(self.flags.wrapping_shr(13) & 31)
            },
        };
        let most = usize::try_from(self.size).unwrap_or(usize::MAX).saturating_sub(HEAD);
        let mut rest = own.get(..most).unwrap_or(own);
        let mut up = 0;
        // Its parts: what each is, and how many pairs of bytes it has.
        while let Some(([kind, low], after)) = rest.split_first_chunk::<2>() {
            let (pairs, after) = if kind & 0x80 == 0 {
                (u32::from(*low), after)
            } else if let Some(([middle, high], after)) = after.split_first_chunk::<2>() {
                (u32::from_le_bytes([*low, *middle, *high, 0]), after)
            } else {
                break;
            };
            let long = usize::try_from(pairs).unwrap_or(usize::MAX).saturating_mul(2);
            let odd = usize::from(kind & 0x40 > 0);
            let own = after.get(..long.saturating_sub(odd));
            match (kind & 0x3F, own) {
                (0x27, Some([a, b, c])) if number == 15 => {
                    sound.rate = u32::from_le_bytes([*a, *b, *c, 0]);
                }
                (0x27, Some([a, b, c, d])) if number == 15 => {
                    sound.rate = u32::from_le_bytes([*a, *b, *c, d & 0x7F]);
                }
                (13, Some([low, _, high, _, _, _] | [low, _, high, _, _, _, _])) => {
                    let all = u32::from_le_bytes([*low, high & 15, 0, 0]);
                    sound.channels = all.saturating_add(1);
                }
                (13, Some([all, _, ..] | [all])) => sound.channels = (*all).into(),
                // (Eight of its bits count as one sample, so many times faster.)
                (14, _) if is_dsd => up = after.first().copied().unwrap_or(0),
                _ => {}
            }
            rest = after.get(long..).unwrap_or_default();
        }
        sound.rate = 1u32
            .checked_shl(up.into())
            .and_then(|up| sound.rate.checked_mul(up))
            .unwrap_or(sound.rate);
        sound
    }
}

/// The way to a time: when it is; up to where it is early enough, and what time it is there; and from where on it is too late, and that.
#[derive(Debug, Clone, Copy)]
struct Way {
    goal: i64,
    low: (u64, i64),
    high: (u64, i64),
    tries: u32,
    /// The place that is tried.
    from: u64,
}

/// What is read next.
#[derive(Debug, Clone, Copy)]
enum Stage {
    /// The first block that has sound, which tells what kind it is.
    Begin,
    /// The end of the file, for a tag.
    Tail,
    Tag(Tag),
    Blocks,
    /// The table of a TTA; and where the next frame is.
    Table(u64),
    /// That of Monkey's Audio.
    Places,
    /// Blocks of Musepack.
    Packs,
    /// Its frames: from which bit on.
    Bits(u64),
    /// Something else, or what is damaged: up to where a block is.
    Lost,
    Look(Way),
}

/// Where the frames of Monkey's Audio are.
#[derive(Debug, Clone, Copy)]
struct Monkey {
    /// Where the file's head is, from which on places are counted; and its table.
    head: u64,
    table: u64,
    end: End,
    /// Where the first frame begins, once that was read; and where the last one ends.
    first: Option<u64>,
    close: u64,
    /// The last place that was read: that of a frame whose end is not known yet. (A place has its lower 32 bits only, and grows.)
    last: u64,
}

/// Such a file, as far as it is known.
#[derive(Debug)]
pub(crate) struct Music {
    at: u64,
    stage: Stage,
    /// Of files with a table, how many samples a frame has; else 0.
    long: u32,
    monkey: Option<Monkey>,
    pack: Option<Pack>,
    /// It is a Shorten, which is one sample.
    is_short: bool,
    /// Where the first block is, or the table; and where the sound ends.
    first: u64,
    end: Option<u64>,
    /// How many samples there are, or 0.
    all: i64,
    /// Up to when it was read.
    known: i64,
    /// Blocks that go with others that come after them.
    open: Option<One>,
    line: Line,
    room: usize,
    /// The room it had at first.
    whole: usize,
    pub(crate) notes: Notes,
}

impl Music {
    /// From here on, with what was told before it.
    pub(crate) fn new(at: u64, notes: Notes, room: usize) -> Self {
        Self {
            at,
            stage: Stage::Begin,
            long: 0,
            monkey: None,
            pack: None,
            is_short: false,
            first: 0,
            end: None,
            all: 0,
            known: 0,
            open: None,
            line: Line::new(0),
            room,
            whole: room,
            notes,
        }
    }

    pub(crate) fn container(&self) -> Container {
        match (self.monkey, self.pack) {
            (Some(_), _) => Container::Ape,
            (_, Some(_)) => Container::Musepack,
            _ if self.is_short => Container::Shorten,
            _ if self.long > 0 => Container::Tta,
            _ => Container::WavPack,
        }
    }

    /// Reads what is in these bytes, which are those from `from` on. Returns which are wanted next, or `None` if there are no more.
    pub(crate) fn read(
        &mut self,
        (from, bytes): (u64, &[u8]),
        length: u64,
        tracks: &mut Vec<Track>,
    ) -> Result<Option<(u64, usize)>, Error> {
        loop {
            let end = match self.stage {
                Stage::Begin | Stage::Tail => length,
                Stage::Tag(tag) => tag.end,
                Stage::Blocks
                | Stage::Table(_)
                | Stage::Places
                | Stage::Packs
                | Stage::Bits(_)
                | Stage::Lost
                | Stage::Look(_) => self.end.unwrap_or(length),
            };
            let left = end.saturating_sub(self.at);
            let wants = match self.stage {
                Stage::Begin
                | Stage::Table(_)
                | Stage::Places
                | Stage::Bits(_)
                | Stage::Lost
                | Stage::Look(_) => PIECE,
                Stage::Packs => pack::NAME,
                Stage::Tail => ape::TAIL,
                Stage::Tag(_) => ape::WANTS,
                Stage::Blocks => HEAD,
            };
            // (Never more than that, whatever was given: or what is found would depend on it.)
            let wants = usize::try_from(left).unwrap_or(usize::MAX).min(wants);
            let skip = self.at.checked_sub(from).and_then(|own| usize::try_from(own).ok());
            let own = skip.and_then(|own| bytes.get(own..)).and_then(|own| own.get(..wants));
            // (What a file says of itself can lie past its end: there is nothing there.)
            let own = own.or((wants == 0).then_some(&[]));
            let Some(own) = own else { return Ok(Some((self.at, wants))) };
            let is_last = wide(wants) == left;
            match self.stage {
                Stage::Begin => self.start(own, length, tracks)?,
                Stage::Tail => self.tail(own, length)?,
                Stage::Tag(mut tag) => {
                    if let Some(next) = tag.read(self.at, own, &mut self.notes)? {
                        (self.stage, self.at) = (Stage::Tag(tag), next);
                    } else {
                        self.sound();
                    }
                }
                Stage::Blocks if left == 0 => return self.finish(),
                Stage::Table(next) => {
                    if self.table(own, next, end)? {
                        return Ok(None);
                    }
                }
                Stage::Places => {
                    if self.places(own, end)? {
                        return Ok(None);
                    }
                }
                Stage::Packs => {
                    if self.pack(own, left)? {
                        return Ok(None);
                    }
                }
                Stage::Bits(bit) => {
                    if self.bits(own, bit, end)? {
                        return Ok(None);
                    }
                }
                Stage::Blocks => self.block(own, left)?,
                Stage::Lost => {
                    let found = Self::find(own, false);
                    if found.is_none() && is_last {
                        return self.finish();
                    }
                    if found.is_some() {
                        self.stage = Stage::Blocks;
                    }
                    self.go(found, own.len());
                }
                Stage::Look(way) => self.look(way, own, is_last),
            }
        }
    }

    /// Goes on to where the sound is told of.
    fn sound(&mut self) {
        self.at = self.first;
        self.stage = Stage::Blocks;
        if let Some(own) = self.monkey {
            (self.stage, self.at) = (Stage::Places, own.table);
        } else if let Some(own) = self.pack {
            self.stage = Stage::Packs;
            if let Pack::Frames { base, .. } = own {
                (self.stage, self.at) = (Stage::Bits(self.first), base);
            }
        } else if self.long > 0 {
            // (Four bytes for each frame, and for the sum of them.)
            let count = self.frames().saturating_add(1);
            self.stage = Stage::Table(self.first.saturating_add(count.saturating_mul(4)));
        }
    }

    /// How many frames there are, by how long the sound is.
    fn frames(&self) -> u64 {
        let all = u64::try_from(self.all).unwrap_or(0);
        all.div_ceil(u64::from(self.long).max(1))
    }

    /// Reads the table, whose next entry is of a frame that begins at `next`: whether that was the last.
    fn table(&mut self, own: &[u8], next: u64, end: u64) -> Result<bool, Error> {
        let mut next = next;
        for own in own.as_chunks::<4>().0 {
            if self.known >= self.all {
                return Ok(true);
            }
            let size = u32::from_le_bytes(*own);
            let left = self.all.saturating_sub(self.known);
            let long = u32::try_from(left).unwrap_or(u32::MAX).min(self.long);
            if next.saturating_add(size.into()) > end {
                return Err(Error::Truncated);
            }
            let one = One { at: next, size, shown: self.known, long, begins: true };
            self.line.push(one, &mut self.room)?;
            self.known = self.known.saturating_add(long.into());
            next = next.saturating_add(size.into());
            self.at = self.at.saturating_add(4);
        }
        self.stage = Stage::Table(next);
        // (There is less of it than an entry.)
        if own.len() < 4 { Err(Error::Truncated) } else { Ok(false) }
    }

    /// Reads the table of Monkey's Audio: whether that was the last of it.
    fn places(&mut self, own: &[u8], end: u64) -> Result<bool, Error> {
        let Some(mut monkey) = self.monkey else { return Ok(true) };
        // (There is less of it than an entry.)
        if own.len() < 4 {
            return Err(Error::Truncated);
        }
        for own in own.as_chunks::<4>().0 {
            let mut place =
                u64::from(u32::from_le_bytes(*own)) | monkey.last & !u64::from(u32::MAX);
            if place < monkey.last {
                place = place.saturating_add(1 << 32);
            }
            let at = place.saturating_add(monkey.head);
            if monkey.first.is_none() {
                let close = match monkey.end {
                    End::After(own) => at.saturating_add(own),
                    End::Before(own) => end.saturating_sub(own.into()),
                };
                (monkey.first, monkey.close) = (Some(at), close.min(end));
            } else {
                self.frame(monkey.last.saturating_add(monkey.head), at)?;
            }
            if at > monkey.close {
                return Err(Error::Truncated);
            }
            monkey.last = place;
            self.monkey = Some(monkey);
            self.at = self.at.saturating_add(4);
            if self.all.saturating_sub(self.known) <= self.long.into() {
                self.frame(at, monkey.close)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Reads the head of a block of Musepack: whether there are no more.
    fn pack(&mut self, own: &[u8], left: u64) -> Result<bool, Error> {
        let Some((name, long, size)) = pack::block(own) else { return Err(Error::Truncated) };
        let at = self.at.saturating_add(wide(long));
        if size > left.saturating_sub(wide(long)) {
            return Err(Error::Truncated);
        }
        self.at = at.saturating_add(size);
        if name == *b"AP" {
            self.frame(at, self.at)?;
        }
        if name == *b"SE" || self.known >= self.all {
            return self.finish().map(|_| true);
        }
        Ok(false)
    }

    /// Reads how long frames of Musepack are, from this bit on: whether that was the last.
    fn bits(&mut self, own: &[u8], bit: u64, end: u64) -> Result<bool, Error> {
        let Some(Pack::Frames { base, last }) = self.pack else { return Ok(true) };
        let mut next = bit;
        loop {
            if self.known >= self.all {
                return Ok(true);
            }
            let from = self.at.saturating_sub(base).saturating_mul(8);
            let here = usize::try_from(next.saturating_sub(from)).unwrap_or(usize::MAX);
            let is_end = self.at.saturating_add(wide(own.len())) >= end;
            // (The number of the last bits here may go on in what comes after.)
            let is_here = is_end || here.saturating_add(32) <= own.len().saturating_mul(8);
            let Some(size) = pack::frame(own, here).filter(|_| is_here) else {
                let at = base.saturating_add(next.wrapping_shr(5).saturating_mul(4));
                if at >= end || at <= self.at {
                    return Err(Error::Truncated);
                }
                (self.at, self.stage) = (at, Stage::Bits(next));
                return Ok(false);
            };
            // (Groups that are cut off have nothing.)
            let (at, bytes) = pack::lies(base, next, size);
            if at.saturating_add(bytes.into()) > end {
                return Err(Error::Truncated);
            }
            self.add(next, size)?;
            next = next.saturating_add(size.into());
            if self.frames_known() == last.saturating_add(1) {
                // (Here is how many samples are of the last one, once more.)
                next = next.saturating_add(11);
            }
        }
    }

    fn frames_known(&self) -> i64 {
        i64::try_from(self.line.count()).unwrap_or(i64::MAX)
    }

    /// Adds a frame that lies there.
    fn frame(&mut self, from: u64, to: u64) -> Result<(), Error> {
        let size = u32::try_from(to.saturating_sub(from));
        self.add(from, size.map_err(|_beyond| Error::Invalid("a frame that is too long"))?)
    }

    /// Adds a frame that lies there, in whatever its places are counted.
    fn add(&mut self, from: u64, size: u32) -> Result<(), Error> {
        let left = self.all.saturating_sub(self.known);
        let long = u32::try_from(left).unwrap_or(u32::MAX).min(self.long);
        self.line
            .push(One { at: from, size, shown: self.known, long, begins: true }, &mut self.room)?;
        self.known = self.known.saturating_add(long.into());
        Ok(())
    }

    /// Goes on to where something was found, or to where no more is known.
    fn go(&mut self, found: Option<usize>, long: usize) {
        let by = found.unwrap_or(long.saturating_sub(HEAD.saturating_sub(1)).max(1));
        self.at = self.at.saturating_add(wide(by));
    }

    /// Where the first block is in these bytes, if there is one that sound can begin with, if that is asked for.
    fn find(own: &[u8], is_begin: bool) -> Option<usize> {
        let mut at = 0usize;
        loop {
            let rest = own.get(at..)?;
            at = at.saturating_add(rest.iter().position(|own| *own == b'w')?);
            let head = own.get(at..).and_then(Head::read);
            if head.is_some_and(|own| !is_begin || own.is_begin() && own.count > 0) {
                return Some(at);
            }
            at = at.saturating_add(1);
        }
    }

    fn start(&mut self, own: &[u8], length: u64, tracks: &mut Vec<Track>) -> Result<(), Error> {
        if short::is_one(own) {
            return self.short(own, length, tracks);
        }
        let (mut begin, mut setup) = (0, 0);
        let (sound, all) = if let Some((sound, all)) = tta(own) {
            setup = TTA;
            self.long = long(sound.rate);
            self.at = self.at.saturating_add(wide(TTA));
            (sound, all)
        } else if let Some(head) = monkey::Head::read(own) {
            self.long = head.long;
            self.monkey = Some(Monkey {
                head: self.at,
                table: self.at.saturating_add(head.table),
                end: head.end,
                first: None,
                close: 0,
                last: 0,
            });
            setup = head.size;
            (head.sound, head.all)
        } else if let Some(head) = pack::Head::read(own, self.at, &mut self.notes)? {
            self.long = head.long;
            self.pack = Some(head.pack);
            self.known = head.first;
            self.at = head.begin;
            begin = head.setup.0;
            setup = head.setup.1;
            (head.sound, head.ends)
        } else if let Some(head) = Head::read(own) {
            if head.count == 0 {
                self.at = self.at.saturating_add(head.size.into());
                return Ok(());
            }
            (head.sound(own.get(HEAD..).unwrap_or_default()), head.all)
        } else {
            return Err(Error::Invalid("music without any sound"));
        };
        if sound.rate == 0 || setup > 0 && self.long == 0 {
            return Err(Error::Invalid("time that does not pass"));
        }
        let codec = match (self.container(), self.pack) {
            (Container::Ape, _) => *b"MAC ",
            (_, Some(Pack::Frames { .. })) => *b"MPC7",
            (_, Some(Pack::Blocks)) => *b"MPC8",
            (Container::Tta, _) => *b"TTA1",
            _ => *b"wvpk",
        };
        let mut track = Track::new(Kind::Sound, codec, (0, 0), (sound.rate, 1));
        track.sound = Some(sound);
        track.ends = Some(all).filter(|own| *own > 0);
        track.long = track.ends;
        self.all = all;
        self.first = self.at;
        if setup > 0 {
            // (As its decoder wants it.)
            put(&mut track, *b"priv", own.get(begin..setup).unwrap_or_default())?;
        }
        tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
        tracks.push(track);
        (self.stage, self.at) = (Stage::Tail, length.saturating_sub(wide(ape::TAIL)));
        Ok(())
    }

    /// There is nothing in a Shorten that says where anything is: all of it is one sample, that its decoder reads in parts.
    fn short(&mut self, own: &[u8], length: u64, tracks: &mut Vec<Track>) -> Result<(), Error> {
        let Some((sound, all, notes)) = short::head(own, self.room) else {
            return Err(Error::Invalid("music without any sound"));
        };
        let Ok(size) = u32::try_from(length.saturating_sub(self.at)) else {
            return Err(Error::Invalid("sound without an end"));
        };
        let mut track = Track::new(Kind::Sound, *b"ajkg", (0, 0), (sound.rate, 1));
        track.sound = Some(sound);
        track.ends = Some(all).filter(|own| *own > 0);
        track.long = track.ends;
        tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
        tracks.push(track);
        let long = u32::try_from(all).unwrap_or(0);
        self.line.push(One { at: self.at, size, shown: 0, long, begins: true }, &mut self.room)?;
        if self.at == 0 {
            self.notes = notes;
        }
        (self.is_short, self.known, self.all) = (true, all, all);
        (self.stage, self.at) = (Stage::Blocks, length);
        Ok(())
    }

    fn tail(&mut self, own: &[u8], length: u64) -> Result<(), Error> {
        self.sound();
        if let Some((tag, from, begin)) = Tag::new(own, length).filter(|own| own.2 > self.first) {
            self.end = Some(begin);
            (self.stage, self.at) = (Stage::Tag(tag), from);
        } else {
            id3::old(own, &mut self.notes)?;
        }
        Ok(())
    }

    fn block(&mut self, own: &[u8], left: u64) -> Result<(), Error> {
        let Some(head) = Head::read(own) else {
            self.stage = Stage::Lost;
            return Ok(());
        };
        if u64::from(head.size) > left {
            return Err(Error::Truncated);
        }
        let at = self.at;
        self.at = at.saturating_add(head.size.into());
        if head.is_begin() {
            let (size, shown) = (head.size, head.first);
            self.open = Some(One { at, size, shown, long: head.count, begins: true });
        } else if let Some(open) = &mut self.open {
            // (Only what comes right after it, and is of the same time.)
            let is_next = open.at.saturating_add(open.size.into()) == at;
            if is_next && (open.shown, open.long) == (head.first, head.count) {
                open.size = open.size.saturating_add(head.size);
            } else {
                self.open = None;
            }
        }
        if let Some(own) = self.open.take_if(|_| head.is_end()).filter(|own| own.long > 0) {
            self.known = own.shown.saturating_add(own.long.into());
            self.line.push(own, &mut self.room)?;
        }
        Ok(())
    }

    fn finish(&self) -> Result<Option<(u64, usize)>, Error> {
        if self.known < self.all { Err(Error::Truncated) } else { Ok(None) }
    }

    /// Tries a place: whether what comes next there is early enough.
    fn look(&mut self, way: Way, own: &[u8], is_last: bool) {
        let mut way = way;
        let found = Self::find(own, true);
        let head = found.and_then(|at| own.get(at..)).and_then(Head::read);
        let at = self.at.saturating_add(wide(found.unwrap_or(0)));
        match head {
            Some(head) if at < way.high.0 && head.first <= way.goal => {
                way.low = (at, head.first);
                if way.goal < head.first.saturating_add(head.count.into()) {
                    (self.stage, self.at) = (Stage::Blocks, at);
                    return;
                }
            }
            // (It is what lies before this that is early enough.)
            Some(head) if at < way.high.0 => way.high = (way.from, head.first),
            None if !is_last && self.at.saturating_add(wide(own.len())) < way.high.0 => {
                self.go(None, own.len());
                return;
            }
            _ => way.high.0 = way.from,
        }
        self.aim(way);
    }

    /// Where to look next: where the time should be, or in the middle; or where all is to be read from.
    fn aim(&mut self, way: Way) {
        let mut way = way;
        let span = way.high.0.saturating_sub(way.low.0);
        if span <= SMALL {
            (self.stage, self.at) = (Stage::Blocks, way.low.0);
            return;
        }
        let time = |own: i64| u128::try_from(own.saturating_sub(way.low.1)).unwrap_or(0);
        let guess = u128::from(span).saturating_mul(time(way.goal)).checked_div(time(way.high.1));
        let guess = guess.and_then(|own| u64::try_from(own).ok()).filter(|_| way.tries < GUESSES);
        // (A bit before it, as what is found is the next block; and never so near to either end that nothing is gained.)
        let least = SMALL.wrapping_shr(1);
        let by = guess.map_or(span.wrapping_shr(1), |own| own.saturating_sub(least));
        way.from = way.low.0.saturating_add(by.min(span.saturating_sub(least)).max(least));
        way.tries = way.tries.saturating_add(1);
        (self.stage, self.at) = (Stage::Look(way), way.from);
    }

    /// The same from another place on, to be found: that of a time.
    pub(crate) fn near(&self, time: i64, length: u64) -> Option<(Self, (u64, usize))> {
        // (A table is read soon.)
        if self.long > 0 || self.is_short || matches!(self.stage, Stage::Begin) {
            return None;
        }
        let mut own = Self::new(self.first, Notes::default(), self.whole);
        (own.first, own.end, own.all) = (self.first, self.end, self.all);
        let high = self.end.unwrap_or(length);
        own.aim(Way {
            goal: time,
            low: (self.first, 0),
            high: (high, self.all),
            tries: 0,
            from: 0,
        });
        let at = own.at;
        Some((own, (at, PIECE)))
    }

    pub(crate) fn count(&self) -> usize {
        self.line.count()
    }

    pub(crate) fn sample(&self, number: usize, is_whole: bool) -> Option<Sample> {
        let own = self.line.get(number)?;
        let until = self.line.until(own, is_whole);
        let (mut at, mut size, shown) = (own.at, own.size, own.shown);
        if let Some(Monkey { first: Some(first), close, .. }) = self.monkey {
            (at, size) = monkey::lies(at, size, first, close);
        }
        if let Some(Pack::Frames { base, .. }) = self.pack {
            (at, size) = pack::lies(base, at, size);
        }
        Some(Sample { at, size, form: 0, shown, until, begins: Some(true) })
    }

    /// Frames do not lie in the file as they are read.
    pub(crate) fn is_packed(&self) -> bool {
        self.monkey.is_some() || matches!(self.pack, Some(Pack::Frames { .. }))
    }

    /// Adds a frame's bytes, in the order in which they are read.
    pub(crate) fn unpack(
        &self,
        number: usize,
        bytes: &[u8],
        to: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let own = self.sample(number, true).ok_or(Error::Invalid("no such sample"))?;
        let frame = self.line.get(number).map_or(own.at, |own| own.at);
        let size = usize::try_from(own.size).unwrap_or(usize::MAX);
        let inside = bytes.get(..size).unwrap_or(bytes);
        if self.pack.is_some() {
            pack::unpack(inside, frame, to)?;
        } else {
            let skip = usize::try_from(frame.saturating_sub(own.at)).unwrap_or(0);
            monkey::unpack(inside, skip, to)?;
        }
        if bytes.len() < size { Err(Error::Truncated) } else { Ok(()) }
    }

    pub(crate) fn at(&self, time: i64, is_whole: bool) -> Shown {
        self.line.at(time, is_whole)
    }

    pub(crate) fn begin(&self, number: usize) -> Option<usize> {
        self.line.begin(number)
    }
}
