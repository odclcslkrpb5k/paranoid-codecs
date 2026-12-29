//! The sound of a frame (SMPTE 314M, §4.6), whose samples are strewn over its blocks. That has only 48 kHz and 16 bits; the other rates and numbers of 12
//! bits, for four channels on tapes of two, are of IEC 61834.

use crate::packs::{SEQUENCE, SOUND_CONTROL, SOUND_SOURCE, is_of_home, of_sound};
use crate::segment::BLOCK;
use crate::{Error, Info, many};

/// Blocks with sound in a sequence, each before so many with video.
const BLOCKS: usize = 9;
const APART: usize = 16;
const FIRST: usize = 6;
/// Where its samples begin in such a block, and bytes of them.
const HEAD: usize = 8;
const BYTES: usize = BLOCK - HEAD;
/// "This sample could not be read", of 16 and of 12 bits.
const NONE: i16 = i16::MIN;
const NONE_OF_12: u16 = 0x800;

/// Sound of one frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sound {
    /// Samples a second of each channel.
    pub rate: u32,
    pub channels: usize,
    /// One for each channel, and then the next: not in all frames as many.
    pub samples: Vec<i16>,
    /// It was recorded with its high tones louder (50/15 µs), which has to be undone.
    pub is_emphasized: bool,
    /// No sample is marked as damaged; those are silence.
    pub complete: bool,
}

/// A number of 12 bits that stands for one of 16: the larger it is, the coarser.
fn wide(own: u16) -> i16 {
    // Of those below nothing the next above has the same bits, turned.
    let is_negative = own & NONE_OF_12 != 0;
    let size = if is_negative { !own & 0x7FF } else { own };
    // From 512 on each 256 have twice the step of the 256 before.
    let part = u32::from(size.wrapping_shr(8)).saturating_sub(1);
    let first = i32::from(size).wrapping_sub(i32::try_from(part.wrapping_mul(256)).unwrap_or(0));
    let size = first.wrapping_shl(part);
    i16::try_from(if is_negative { !size } else { size }).unwrap_or(0)
}

/// How the sound of one half of the sequences is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Form {
    rate: u32,
    /// Samples of each channel in this frame.
    count: usize,
    /// Two channels of 12 bits, and not one of 16.
    is_double: bool,
    is_emphasized: bool,
}

impl Form {
    /// Of the packs in some sequences; none if there is no sound.
    fn read(data: &[u8], is_50: bool, is_home: bool) -> Result<Option<Self>, Error> {
        /// Samples of a frame if the pack says "none more", for 30 pictures and for 25, of 48, 44.1 and 32 kHz.
        const LEAST: [[usize; 3]; 2] = [[1580, 1452, 1053], [1896, 1742, 1264]];
        let mut sequences = data.chunks(SEQUENCE * BLOCK);
        let Some([_, size, mode, _, kind]) = sequences.find_map(|own| of_sound(own, SOUND_SOURCE))
        else {
            return Ok(None);
        };
        // ("Not valid", or nothing recorded.)
        if mode & 15 == 15 {
            return Ok(None);
        }
        let [least, least_of_50] = LEAST;
        let which = usize::from(kind.wrapping_shr(3) & 7);
        let of_rate = |own: [usize; 3]| own.get(which).copied();
        let least = of_rate(if is_50 { least_of_50 } else { least });
        let rate = [48000, 44100, 32000].get(which).copied();
        let (Some(rate), Some(least)) = (rate, least) else {
            return Err(Error::Unsupported("sound of an unknown rate"));
        };
        let is_double = match kind & 7 {
            0 => false,
            1 => true,
            _ => return Err(Error::Unsupported("sound of an unknown kind of samples")),
        };
        // Tapes for the home say it in this pack: a bit that is not set for "on", and then one for 50/15 µs. With them the two bits where SMPTE 314M has it say
        // whether the source was scrambled.
        let is_emphasized = if is_home {
            kind.wrapping_shr(6) == 1
        } else {
            let mut sequences = data.chunks(SEQUENCE * BLOCK);
            let control = sequences.find_map(|own| of_sound(own, SOUND_CONTROL));
            control.is_some_and(|own| own[1] & 3 == 1)
        };
        Ok(Some(Self {
            rate,
            count: least.saturating_add(usize::from(size & 63)),
            is_double,
            is_emphasized,
        }))
    }
}

pub(crate) fn make(info: Info, data: &[u8]) -> Result<Option<Sound>, Error> {
    let is_50 = info.height == 576;
    let is_home = data.get(4).is_some_and(|own| is_of_home(*own));
    // The sound of one channel is in half the sequences.
    let sequences = if is_50 { 6usize } else { 5 };
    let part = sequences.wrapping_mul(SEQUENCE).wrapping_mul(BLOCK);
    let mut form: Option<Form> = None;
    let mut parts = 0usize;
    // (As many as have sound like the first: what comes after one without is not looked for.)
    for own in data.chunks_exact(part.max(1)) {
        let Some(own) = Form::read(own, is_50, is_home)? else { break };
        if form.is_some_and(|first| (first.rate, first.is_double) != (own.rate, own.is_double)) {
            break;
        }
        // (The first says how many samples there are: with others they would not go together.)
        form = form.or(Some(own));
        parts = parts.saturating_add(1);
    }
    let Some(form) = form else { return Ok(None) };
    let width = if form.is_double { 2 } else { 1 };
    let channels = parts.saturating_mul(width);
    // Samples are three rows of blocks apart, and then the next in all of them.
    let spread = sequences.wrapping_mul(BLOCKS);
    let bytes = if form.is_double { 3usize } else { 2 };
    if form.count > spread.saturating_mul(BYTES).checked_div(bytes).unwrap_or(0) {
        return Err(Error::Corrupt("more samples than there is room for"));
    }
    let mut samples = many(channels.saturating_mul(form.count), 0i16)?;
    let mut complete = true;
    let is_whole = &mut complete;
    for (own, channel) in data.chunks_exact(part.max(1)).zip(0..parts) {
        let blocks = own.as_chunks::<BLOCK>().0;
        for (to, n) in samples.chunks_exact_mut(channels.max(1)).zip(0..form.count) {
            let third = n.wrapping_rem(3);
            let sequence = n
                .wrapping_div(3)
                .wrapping_add(third.wrapping_mul(2))
                .checked_rem(sequences)
                .unwrap_or(0);
            let Some((round, own)) = n.checked_div(spread).zip(n.checked_rem(spread)) else {
                continue;
            };
            let row = own.checked_div(sequences.wrapping_mul(3)).unwrap_or(0);
            let block =
                third.wrapping_mul(3).wrapping_add(row).wrapping_mul(APART).wrapping_add(FIRST);
            let block = blocks.get(sequence.wrapping_mul(SEQUENCE).wrapping_add(block));
            let at = round.wrapping_mul(bytes).wrapping_add(HEAD);
            let own = block.and_then(|own| own.get(at..));
            let to = to.get_mut(channel.wrapping_mul(width)..).unwrap_or_default();
            if form.is_double {
                let Some(&[a, b, both, ..]) = own else { continue };
                let two = [(a, both.wrapping_shr(4)), (b, both & 15)];
                for (to, (high, low)) in to.iter_mut().zip(two) {
                    let own = u16::from(high).wrapping_shl(4) | u16::from(low);
                    if own == NONE_OF_12 {
                        *is_whole = false;
                    } else {
                        *to = wide(own);
                    }
                }
            } else if let (Some(own), [to, ..]) = (own.and_then(|own| own.first_chunk()), to) {
                let own = i16::from_be_bytes(*own);
                if own == NONE {
                    *is_whole = false;
                } else {
                    *to = own;
                }
            }
        }
    }
    Ok(Some(Sound {
        rate: form.rate,
        channels,
        samples,
        is_emphasized: form.is_emphasized,
        complete,
    }))
}
