//! Subtitles that are pictures, as discs have them: those of high definition (PGS) and DVDs (`VobSub`).
//!
//! What comes out are pixels that are numbers, and what colour each number is. They are shown over a film's picture, which places are counted in.

mod dvd;
mod sets;

use std::fmt;
use std::time::Duration;

use crate::Error;

/// So many are shown at once at the most, which only discs of high definition have: two.
const MOST: usize = 2;
/// Colours of a pixel: red, green, blue, and how much of what is below it hides, from 0 to 255. The colours are not multiplied by that.
pub type Colours = [[u8; 4]; 256];

/// What subtitles may have at the most. More than that is refused before there is memory for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "made by whoever reads them")]
pub struct Limits {
    /// Pixels of a side, of the whole picture and of what is shown in it.
    pub side: u32,
    /// Pixels of each that is shown. No packet makes more than twice as many.
    pub pixels: usize,
    /// Bytes that are kept of what was not shown yet, and pixels of what was.
    pub memory: usize,
}

impl Default for Limits {
    /// 4096 to a side and as many pixels as a picture of 4K has, which is four times what discs allow; and 32 MiB.
    fn default() -> Self {
        Self { side: 4096, pixels: 1 << 23, memory: 1 << 25 }
    }
}

/// How colours were made out of brightness and two differences of colour. Discs of high definition do not say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Matrix {
    /// BT.601: taken for pictures of up to 576 lines.
    Bt601,
    /// BT.709: for larger ones.
    Bt709,
    /// None was needed: they were red, green and blue.
    None,
}

/// One of the things that are shown.
#[derive(Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Object<'a> {
    /// Where it is in the whole picture, which it lies in with all it has.
    pub x: u32,
    pub y: u32,
    /// Neither is 0.
    pub width: u32,
    pub height: u32,
    /// It is to be shown also if nobody wants subtitles: signs, or what is said in another language.
    pub is_forced: bool,
    /// Its first line begins with these; the next ones each `stride` pixels later.
    pub pixels: &'a [u8],
    pub stride: usize,
}

impl<'a> Object<'a> {
    /// A line of it, `width` pixels long; empty below the last.
    #[must_use]
    pub fn row(&self, y: u32) -> &'a [u8] {
        let place = |own: u32| usize::try_from(own).unwrap_or(usize::MAX);
        let from = self.stride.saturating_mul(place(y));
        let own = self.pixels.get(from..).filter(|_| y < self.height).unwrap_or_default();
        own.get(..place(self.width)).unwrap_or_default()
    }
}

impl fmt::Debug for Object<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { x, y, width, height, is_forced, .. } = self;
        write!(f, "{width}x{height} at {x},{y}, forced: {is_forced}")
    }
}

/// What a packet says is to be shown, instead of all that was shown before.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Event<'a> {
    /// Width and height of the picture that places are counted in, which need not be the film's: it may be cut or made smaller.
    pub canvas: (u32, u32),
    pub palette: &'a Colours,
    pub matrix: Matrix,
    objects: [Option<Object<'a>>; MOST],
    /// So long after the packet's own time it is shown.
    pub from: Duration,
    /// So long after the packet's own time it goes away; `None` if it stays until the next one comes.
    pub until: Option<Duration>,
    /// The pixels and their places are those of the event before; only colours may be others.
    pub is_same: bool,
    /// Something is missing, or makes no sense, and is left out.
    pub is_damaged: bool,
}

impl<'a> Event<'a> {
    /// What is shown, one or two; none if all goes away.
    pub fn objects(&self) -> impl Iterator<Item = Object<'a>> + use<'a> {
        self.objects.into_iter().flatten()
    }
}

/// Where something is to be shown, and which part of its pixels: always within them, and within the whole picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Area {
    x: u32,
    y: u32,
    /// What is left out of its pixels before those that are shown.
    left: u32,
    above: u32,
    width: u32,
    height: u32,
}

impl Area {
    /// All that is shown of so many pixels; `None` if that is nothing.
    fn within(self, size: (u32, u32), canvas: (u32, u32)) -> Option<Self> {
        let few = |own: u32, skip: u32, size: u32, at: u32, canvas: u32| {
            own.min(size.saturating_sub(skip)).min(canvas.saturating_sub(at))
        };
        let width = few(self.width, self.left, size.0, self.x, canvas.0);
        let height = few(self.height, self.above, size.1, self.y, canvas.1);
        (width > 0 && height > 0).then_some(Self { width, height, ..self })
    }

    /// These of all pixels.
    fn of(self, pixels: &[u8], width: u32, is_forced: bool) -> Option<Object<'_>> {
        let stride = usize::try_from(width).ok()?;
        let from = usize::try_from(self.above).ok()?.checked_mul(stride)?;
        let from = from.checked_add(usize::try_from(self.left).ok()?)?;
        let Self { x, y, width, height, .. } = self;
        let pixels = pixels.get(from..)?;
        Some(Object { x, y, width, height, is_forced, pixels, stride })
    }
}

/// Which kind it is.
#[derive(Debug)]
enum Way {
    Sets(sets::Sets),
    Dvd(dvd::Dvd),
}

/// Reads the packets of a track, one after the other.
#[derive(Debug)]
pub struct Decoder(Way);

impl Decoder {
    /// By the codec's name as `paranoid-film` has it: `pgs ` for discs of high definition, which need no setup, and `mp4s` for DVDs. Their setup is
    /// the text of an `.idx` file, all of it or only its head, which Matroska has as `priv`. Without one, colours are guessed.
    ///
    /// # Errors
    ///
    /// If the codec is not known, the setup too large, or if there is no memory.
    pub fn new(codec: [u8; 4], setup: &[u8], limits: Limits) -> Result<Self, Error> {
        Ok(Self(match &codec {
            b"pgs " => Way::Sets(sets::Sets::new(limits)),
            b"mp4s" => Way::Dvd(dvd::Dvd::new(setup, limits)?),
            _ => return Err(Error::Unknown),
        }))
    }

    /// Whether a packet can be read without those before it. To show what is to be seen at some time, go back from the last packet until then
    /// to one of these, and read on from there: what the last one says is right.
    #[must_use]
    pub fn begins(&self, packet: &[u8]) -> bool {
        match self.0 {
            Way::Sets(_) => sets::begins(packet),
            Way::Dvd(_) => true,
        }
    }

    /// Forgets all packets: for one that does not come after the last.
    pub fn reset(&mut self) {
        match &mut self.0 {
            Way::Sets(own) => own.reset(),
            Way::Dvd(own) => own.reset(),
        }
    }

    /// Reads a packet: all that is said at one time. What makes no sense is left out, and told of.
    ///
    /// # Errors
    ///
    /// If something is larger than allowed, or if there is no memory. The next packet can be read all the same.
    pub fn packet(&mut self, own: &[u8]) -> Result<Event<'_>, Error> {
        match &mut self.0 {
            Way::Sets(sets) => sets.packet(own),
            Way::Dvd(dvd) => dvd.packet(own),
        }
    }
}

/// Room for so many pixels, all of number 0.
fn clear(to: &mut Vec<u8>, count: usize) -> Result<(), Error> {
    to.clear();
    to.try_reserve_exact(count).map_err(|_unavailable| Error::OutOfMemory)?;
    to.resize(count, 0);
    Ok(())
}

/// How many pixels these sides make.
fn count((width, height): (u32, u32), limits: Limits) -> Result<usize, Error> {
    let all = u64::from(width).saturating_mul(height.into());
    let all = usize::try_from(all).ok().filter(|own| *own <= limits.pixels);
    all.filter(|_| width.max(height) <= limits.side).ok_or(Error::TooLarge)
}
