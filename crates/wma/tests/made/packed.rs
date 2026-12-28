//! Bits that a test writes, and how frames of Professional and Lossless are packed.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made sound, where a failure is a test failure"
)]

use crate::made::Stream;

/// What a stream is to be.
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub(crate) channels: usize,
    pub(crate) speakers: u32,
    pub(crate) rate: u32,
    pub(crate) deep: u16,
    pub(crate) flags: u16,
    /// Lines of a frame: what follows from the rate and the flags.
    pub(crate) long: usize,
    pub(crate) align: usize,
    pub(crate) frames: usize,
    /// Frames in the middle can say that some of their sound is not to be heard.
    pub(crate) has_cuts: bool,
}

#[derive(Default)]
pub(crate) struct Bits(pub(crate) Vec<bool>);

impl Bits {
    pub(crate) fn put(&mut self, own: usize, count: usize) {
        self.0.extend((0..count).rev().map(|at| own >> at & 1 == 1));
    }
}

/// Packets of frames, each with whether decoding can begin with it. They have all but the bit that says whether another begins in the packet.
pub(crate) fn packed(tag: u16, plan: &Plan, frames: Vec<(bool, Bits)>) -> Stream {
    let (is_told, align) = (plan.flags & 0x40 != 0, plan.align);
    let width = usize::try_from(align.ilog2()).unwrap() + 4;
    let head = 6 + width;
    let room = align * 8 - head;
    let mut packets: Vec<Vec<bool>> = vec![Vec::new()];
    // What each packet has of a frame that began before; and whether decoding can begin in it.
    let (mut before, mut begins) = (vec![0], vec![None]);
    let last = frames.len() - 1;
    for (number, (is_anew, mut own)) in frames.into_iter().enumerate() {
        let count = own.0.len() + 1 + if is_told { width } else { 0 };
        assert!(count < room && count < 1 << width, "{count} bits in {room}");
        let left = room - packets.last().unwrap().len();
        // Another one begins in this packet.
        own.put(usize::from(count < left && number < last), 1);
        begins.last_mut().unwrap().get_or_insert(is_anew);
        let mut all = Bits::default();
        if is_told {
            all.put(count, width);
        }
        all.0.extend(own.0);
        let (now, later) = all.0.split_at(left.min(count));
        packets.last_mut().unwrap().extend(now);
        if count >= left {
            before.push(later.len());
            begins.push(None);
            packets.push(later.to_vec());
        }
    }
    // (Where nothing begins in the last one, all of it belongs to the frame before.)
    if !is_told && begins.last() == Some(&None) {
        *before.last_mut().unwrap() = align * 8;
    }
    let mut data = Vec::new();
    for (number, ((own, before), begins)) in packets.iter().zip(before).zip(begins).enumerate() {
        let mut bits = Bits::default();
        bits.put(number % 16, 4);
        bits.put(usize::from(begins == Some(true)), 1);
        bits.put(0, 1);
        bits.put(before, width);
        bits.0.extend(own);
        bits.0.resize(align * 8, false);
        data.extend(
            bits.0
                .as_chunks::<8>()
                .0
                .iter()
                .map(|own| own.iter().fold(0u8, |all, own| all << 1 | u8::from(*own))),
        );
    }
    let mut extra = vec![0; 18];
    extra[..2].copy_from_slice(&plan.deep.to_le_bytes());
    extra[2..6].copy_from_slice(&plan.speakers.to_le_bytes());
    extra[14..16].copy_from_slice(&plan.flags.to_le_bytes());
    Stream { tag, channels: plan.channels, rate: plan.rate, bytes: 24_000, align, extra, data }
}
