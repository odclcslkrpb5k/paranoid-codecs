//! Subtitles that are pictures: those of discs of high definition (PGS), of DVDs (`VobSub`), and of broadcasts (DVB).
//!
//! What comes out are pixels that are numbers, and what colour each number is. They are shown over a film's picture, which places are counted in.

mod dvb;
mod dvd;
mod sets;

use std::fmt;
use std::time::Duration;

use crate::Error;

/// So many are shown at once at the most. Discs of high definition have two; a broadcast has one for each line of text, or for each speaker.
const MOST: usize = 16;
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
    /// The colours of its pixels, by their numbers.
    pub palette: &'a Colours,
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
    /// What is shown, none of it over another in a broadcast; nothing if all goes away.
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
    fn of<'a>(
        self,
        pixels: &'a [u8],
        width: u32,
        palette: &'a Colours,
        is_forced: bool,
    ) -> Option<Object<'a>> {
        let stride = usize::try_from(width).ok()?;
        let from = usize::try_from(self.above).ok()?.checked_mul(stride)?;
        let from = from.checked_add(usize::try_from(self.left).ok()?)?;
        let Self { x, y, width, height, .. } = self;
        let pixels = pixels.get(from..)?;
        Some(Object { x, y, width, height, is_forced, palette, pixels, stride })
    }
}

/// Which kind it is.
#[derive(Debug)]
enum Way {
    Sets(sets::Sets),
    Dvd(dvd::Dvd),
    Dvb(dvb::Dvb),
}

/// Reads the packets of a track, one after the other.
#[derive(Debug)]
pub struct Decoder(Way);

impl Decoder {
    /// By the codec's name as `paranoid-film` has it: `pgs ` for discs of high definition, which need no setup, `mp4s` for DVDs, and `dvbs` for broadcasts. The setup of a DVD's is
    /// the text of an `.idx` file, all of it or only its head, which Matroska has as `priv`. Without one, colours are guessed. That of a
    /// broadcast's is `priv` too, the numbers of two pages; without it all pages are taken for one.
    ///
    /// # Errors
    ///
    /// If the codec is not known, the setup too large, or if there is no memory.
    pub fn new(codec: [u8; 4], setup: &[u8], limits: Limits) -> Result<Self, Error> {
        Ok(Self(match &codec {
            b"pgs " => Way::Sets(sets::Sets::new(limits)),
            b"mp4s" => Way::Dvd(dvd::Dvd::new(setup, limits)?),
            b"dvbs" => Way::Dvb(dvb::Dvb::new(setup, limits)),
            _ => return Err(Error::Unknown),
        }))
    }

    /// Whether a packet can be read without those before it. To show what is to be seen at some time, go back from the last packet until then
    /// to one of these, and read on from there: what the last one says is right.
    #[must_use]
    pub fn begins(&self, packet: &[u8]) -> bool {
        match &self.0 {
            Way::Dvb(own) => own.begins(packet),
            Way::Sets(_) => sets::begins(packet),
            Way::Dvd(_) => true,
        }
    }

    /// Forgets all packets: for one that does not come after the last.
    pub fn reset(&mut self) {
        match &mut self.0 {
            Way::Sets(own) => own.reset(),
            Way::Dvd(own) => own.reset(),
            Way::Dvb(own) => own.reset(),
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
            Way::Dvb(dvb) => dvb.packet(own),
        }
    }
}

/// Red, green and blue of brightness and two differences, as they are for picture tubes: with 16 to 235 for black to white.
fn colour([y, red, blue, alpha]: [u8; 4], matrix: Matrix) -> [u8; 4] {
    /// 1 in the numbers below.
    const ONE: i32 = 1 << 16;
    /// 255 / 219, for brightness.
    const Y: i32 = 76_309;
    /// How much of the difference to red there is in red and in green, and of that to blue in green and in blue (BT.601-7 and BT.709-6, 3.3: from the
    /// parts that red and blue have in brightness), each times 255 / 224.
    const BT601: [i32; 4] = [104_597, 53_279, 25_675, 132_201];
    /// The same of BT.709.
    const BT709: [i32; 4] = [117_489, 34_925, 13_975, 138_438];
    let by = if matrix == Matrix::Bt601 { BT601 } else { BT709 };
    let light = i32::from(y).wrapping_sub(16).wrapping_mul(Y).wrapping_add(ONE.wrapping_div(2));
    let part = |own: u8, by: i32| i32::from(own).wrapping_sub(128).wrapping_mul(by);
    let of = |own: i32| {
        let own = light.wrapping_add(own).wrapping_shr(16).clamp(0, 255);
        u8::try_from(own).unwrap_or(0)
    };
    let green = part(red, by[1]).wrapping_add(part(blue, by[2])).wrapping_neg();
    [of(part(red, by[0])), of(green), of(part(blue, by[3])), alpha]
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
