//! Frames one after the other: what there is to see each time.

use crate::bits::Bits;
use crate::draw::{self, Layers};
use crate::frame::{self, Kept};
use crate::header::{Frame, Image as Header, Kind, Sections};
use crate::missing::Missing;
use crate::num::{long, size};
use crate::show::Out;
use crate::{Error, Limits, Work};

/// Work for a frame, whatever it holds.
const FRAME_WORK: u64 = 4000;
/// How many samples there may be for each pixel the limits allow: red, green, blue, alpha, and one more.
const CHANNELS: u64 = 5;

/// What is said of a picture that was shown, or as much of it as there is.
#[derive(Debug)]
pub(crate) struct Shown {
    pub(crate) missing: Missing,
    /// For how long, in ticks.
    pub(crate) duration: u32,
}

/// Where in the data the reading is, and what was left by frames before. It has none of the data itself.
#[derive(Debug)]
pub(crate) struct Film {
    pub(crate) image: Header,
    /// Bytes read.
    at: usize,
    kept: Kept,
    /// The next frame is not of the image.
    preview: bool,
    /// There is nothing after what was read.
    pub(crate) ended: bool,
}

/// What a frame says before its samples.
struct Head<'d> {
    frame: Frame,
    sections: Sections,
    data: &'d [u8],
}

impl Film {
    pub(crate) fn new(data: &[u8], limits: Limits, work: &mut Work) -> Result<Self, Error> {
        let mut bits = Bits::new(data, *work);
        let image = Header::read(&mut bits);
        *work = bits.work;
        let image = image?;
        allow(&image, (image.width, image.height), limits)?;
        let at = data.len().saturating_sub(bits.rest().len());
        Ok(Self {
            preview: image.preview.is_some(),
            image,
            at,
            kept: Kept::default(),
            ended: false,
        })
    }

    /// How many pictures there are from here on, by what frames say before their samples. One that begins and has no end
    /// counts: there may be something to see of it.
    pub(crate) fn count(&mut self, data: &[u8], work: &mut Work) -> Result<u32, Error> {
        let (mut count, mut begun, mut why) = (0u32, false, Error::Truncated);
        while !self.ended {
            let preview = std::mem::take(&mut self.preview);
            match self.head(data, preview, work) {
                Ok(_) if preview => {}
                Ok(head) => {
                    begun = !head.frame.is_end();
                    count = count.saturating_add((!begun).into());
                }
                Err(own) if own.is_limit() => return Err(own),
                Err(own) => why = own,
            }
        }
        let all = count.saturating_add(begun.into());
        if all == 0 { Err(why) } else { Ok(all) }
    }

    /// Goes on to the next frame; if it cannot be told where one is, there are no more.
    fn head<'d>(
        &mut self,
        data: &'d [u8],
        preview: bool,
        work: &mut Work,
    ) -> Result<Head<'d>, Error> {
        let own = self.read_head(data, preview, work);
        // (What is cut short is the last, too: its own picture says so.)
        let cut = self.at > data.len();
        self.ended = cut || own.as_ref().map_or(true, |head| !preview && head.frame.last);
        own
    }

    fn read_head<'d>(
        &mut self,
        data: &'d [u8],
        preview: bool,
        work: &mut Work,
    ) -> Result<Head<'d>, Error> {
        work.spend(FRAME_WORK)?;
        let rest = data.get(self.at..).unwrap_or_default();
        let mut bits = Bits::new(rest, *work);
        let own = (|| {
            let frame = Frame::read(&mut bits, &self.image, preview)?;
            let sections = Sections::read(&mut bits, &frame)?;
            Ok((frame, sections))
        })();
        *work = bits.work;
        let (frame, sections) = own?;
        let own = bits.rest();
        let start = data.len().saturating_sub(own.len());
        self.at = start.saturating_add(sections.total);
        let data = own.get(..sections.total).unwrap_or(own);
        Ok(Head { frame, sections, data })
    }

    /// The next picture there is to see; an eighth of its size, if that is enough for `wanted` and can be had.
    pub(crate) fn next(
        &mut self,
        data: &[u8],
        wanted: Option<(u32, u32)>,
        limits: Limits,
        work: &mut Work,
        out: &mut dyn Out,
    ) -> Result<Shown, Error> {
        let mut missing = Missing::default();
        let mut seen = None;
        self.kept.fresh = None;
        let why = loop {
            let preview = std::mem::take(&mut self.preview);
            let head = match self.head(data, preview, work) {
                Ok(head) => head,
                Err(why) => break why,
            };
            let f = &head.frame;
            if preview {
                continue;
            }
            allow(&self.image, (f.width, f.height), limits)?;
            if let Some(by) = self.enough(f, wanted) {
                let own = frame::decode_plain(
                    (head.data, &head.sections),
                    f,
                    &self.image,
                    &mut self.kept,
                    work,
                    &mut missing,
                    (by, &mut *out),
                );
                match own {
                    Ok(()) => return Ok(Shown { missing, duration: f.duration }),
                    Err(why) => break why,
                }
            }
            match self.one(&head, work, &mut missing) {
                Ok(Some(layers)) => seen = Some(layers),
                Ok(None) => {}
                Err(why) if why.is_limit() => return Err(why),
                // The next one may well be sound.
                Err(why) if !f.is_end() => missing.unread(why),
                Err(why) => break why,
            }
            if f.is_end() {
                if let Some(layers) = seen {
                    self.show(layers, work, out)?;
                    return Ok(Shown { missing, duration: f.duration });
                }
                break Error::Corrupt("a frame of nothing");
            }
        };
        if why.is_limit() {
            return Err(why);
        }
        missing.unread(why);
        if seen.is_none() {
            seen = frame::from_lows(&mut self.kept, &self.image, work)?;
        }
        self.show(seen.ok_or(why)?, work, out)?;
        Ok(Shown { missing, duration: 0 })
    }

    /// Gives all of a picture at once, with inks of their own mixed in.
    fn show(&self, mut layers: Layers, work: &mut Work, out: &mut dyn Out) -> Result<(), Error> {
        if !layers.inked {
            draw::spots(&mut layers.colours, &layers.extras, &self.image, work)?;
        }
        out.begin(layers.size())?;
        out.put(0, &layers, work)
    }

    fn one(
        &mut self,
        head: &Head<'_>,
        work: &mut Work,
        missing: &mut Missing,
    ) -> Result<Option<Layers>, Error> {
        let Head { frame: f, sections, data } = head;
        let (image, kept) = (&self.image, &mut self.kept);
        let layers = frame::decode(data, sections, f, image, kept, work, missing)?;
        layers.map_or(Ok(None), |layers| frame::put(layers, f, image, kept, work))
    }

    /// If a frame is plainly all of the picture, and no other needs it: how many times smaller it may be made to be still as
    /// large as is wanted.
    fn enough(&self, f: &Frame, wanted: Option<(u32, u32)>) -> Option<usize> {
        let image = &self.image;
        let (wide, high) = wanted.unwrap_or((u32::MAX, u32::MAX));
        let (wide, high) = if image.orientation > 4 { (high, wide) } else { (wide, high) };
        let alone = f.kind == Kind::Picture
            && f.is_end()
            && !f.is_kept()
            && f.blends.iter().all(|b| b.mode == 0)
            && f.origin == (0, 0)
            && (f.width, f.height) == (image.width, image.height);
        let plain =
            !f.modular && !f.patches && !f.splines && f.upsampling == 1 && image.extras.is_empty();
        if !(alone && plain) {
            return None;
        }
        let by = [8u32, 4, 2]
            .into_iter()
            .find(|&by| image.width.div_ceil(by) >= wide && image.height.div_ceil(by) >= high);
        // (Noise is of single pixels, and too small to be seen in a smaller picture; a whole one with it is made at once.)
        by.map(size).or((!f.noise).then_some(1))
    }
}

/// Refuses what is larger than it may be.
fn allow(image: &Header, (width, height): (u32, u32), limits: Limits) -> Result<(), Error> {
    let pixels = u64::from(width).saturating_mul(height.into());
    let samples = pixels.saturating_mul(long(image.extras.len()).saturating_add(3));
    if width.max(height) > limits.max_side
        || pixels > limits.max_pixels
        || samples > limits.max_pixels.saturating_mul(CHANNELS)
        || size(width).checked_mul(size(height)).is_none()
    {
        return Err(Error::TooLarge { width, height });
    }
    Ok(())
}
