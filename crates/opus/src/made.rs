//! Streams for the tests: packets of any bytes in every form, those of a real encoder, and what others make of them.

use std::process::Command;

/// Numbers by lot, always the same.
pub(crate) struct Lot(pub(crate) u64);

impl Lot {
    pub(crate) fn below(&mut self, count: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 20).unwrap().checked_rem(count).unwrap()
    }

    pub(crate) fn bytes(&mut self, count: usize) -> Vec<u8> {
        (0..count).map(|_| u8::try_from(self.below(256)).unwrap()).collect()
    }
}

/// How long a frame is, as a packet has it.
fn size(own: usize) -> Vec<u8> {
    let byte = |own: usize| u8::try_from(own).unwrap();
    if own < 252 {
        return vec![byte(own)];
    }
    let first = 0xFC | (own & 3);
    vec![byte(first), byte(own.wrapping_sub(first) >> 2)]
}

/// A packet of these frames, in one of the four ways, filled up by so many bytes.
pub(crate) fn packet(
    kind: u8,
    frames: &[Vec<u8>],
    fill: Option<usize>,
    says_length: bool,
) -> Vec<u8> {
    let sizes: Vec<usize> = frames.iter().map(Vec::len).collect();
    let last = *sizes.last().unwrap();
    let are_alike = sizes.iter().all(|own| *own == last);
    let count = u8::try_from(frames.len()).unwrap();
    let way = match (count, are_alike, fill) {
        (1, _, None) => 0,
        (2, true, None) => 1,
        (2, false, None) => 2,
        _ => 3u8,
    };
    let mut own = vec![kind | way];
    if way == 3 {
        let more = fill.map_or(0, |_| 64);
        own.push(count | more | if are_alike { 0 } else { 128 });
        if let Some(fill) = fill {
            own.extend(vec![255; fill.checked_div(254).unwrap()]);
            own.push(u8::try_from(fill.checked_rem(254).unwrap()).unwrap());
        }
    }
    if !are_alike {
        own.extend(sizes.iter().take(frames.len().wrapping_sub(1)).flat_map(|own| size(*own)));
    }
    if says_length {
        own.extend(size(last));
    }
    own.extend(frames.concat());
    own.extend(vec![0; fill.unwrap_or(0)]);
    own
}

/// What a file says of its stream, for so many channels and their places among the streams' own.
pub(crate) fn head(
    channels: u8,
    loud: i16,
    family: u8,
    streams: [u8; 2],
    places: &[u8],
) -> Vec<u8> {
    let mut own = b"OpusHead\x01".to_vec();
    own.extend([channels, 0, 0, 0x80, 0xBB, 0, 0]);
    own.extend(loud.to_le_bytes());
    own.push(family);
    if family > 0 {
        own.extend(streams);
        own.extend(places);
    }
    own
}

fn page(kind: u8, samples: u64, number: u32, packet: &[u8]) -> Vec<u8> {
    let mut own = [b"OggS\0", &[kind][..], &samples.to_le_bytes(), b"lot1"].concat();
    own.extend(number.to_le_bytes());
    own.extend([0; 4]);
    let whole = packet.len().checked_div(255).unwrap();
    own.push(u8::try_from(whole.wrapping_add(1)).unwrap());
    own.extend(vec![255; whole]);
    own.push(u8::try_from(packet.len().checked_rem(255).unwrap()).unwrap());
    own.extend(packet);
    let sum = own.iter().fold(0u32, |sum, byte| {
        (0..8).fold(sum ^ (u32::from(*byte) << 24), |sum, _| {
            (sum << 1) ^ if sum >> 31 == 1 { 0x04C1_1DB7 } else { 0 }
        })
    });
    own.splice(22..26, sum.to_le_bytes());
    own
}

/// An Ogg file of packets, each with how many samples it has.
pub(crate) fn ogg(head: &[u8], packets: &[(Vec<u8>, usize)]) -> Vec<u8> {
    let tags = b"OpusTags\x03\0\0\0lot\0\0\0\0";
    let mut own = [page(2, 0, 0, head), page(0, 0, 1, tags)].concat();
    let mut all = 0u64;
    for (number, (packet, samples)) in (2..).zip(packets) {
        all = all.wrapping_add(u64::try_from(*samples).unwrap());
        own.extend(page(0, all, number, packet));
    }
    own
}

/// The packets of an Ogg file, the first of which is its head.
pub(crate) fn packets(ogg: &[u8]) -> Vec<Vec<u8>> {
    let mut rest = ogg;
    let mut all = Vec::new();
    let mut now = Vec::new();
    while let Some((head, more)) = rest.split_first_chunk::<27>() {
        assert_eq!(&head[..4], b"OggS");
        let (sizes, mut body) = more.split_at(usize::from(head[26]));
        for size in sizes {
            let (own, more) = body.split_at(usize::from(*size));
            now.extend(own);
            body = more;
            if *size < 255 {
                all.push(std::mem::take(&mut now));
            }
        }
        rest = body;
    }
    all.remove(1);
    all
}

fn ffmpeg(args: &[&str]) -> Vec<u8> {
    let own = Command::new("ffmpeg").args(["-v", "error"]).args(args).output().unwrap();
    let said = String::from_utf8_lossy(&own.stderr);
    assert!(own.status.success() && said.is_empty(), "{args:?}: {said}");
    own.stdout
}

/// What libopus makes of an Ogg file, by way of `FFmpeg`.
pub(crate) fn theirs(name: &str, ogg: &[u8]) -> Vec<f32> {
    let path = std::env::temp_dir().join(format!("opus-{}-{name}", std::process::id()));
    std::fs::write(&path, ogg).unwrap();
    let file = path.to_str().unwrap();
    // (Where one channel is heard its side is never upside down. `FFmpeg` says to libopus that it can be, unless it is told.)
    let turned = if ogg[37] == 1 { "0" } else { "1" };
    let from =
        ["-flags2", "+skip_manual", "-request_sample_fmt", "flt", "-apply_phase_inv", turned];
    let from = [&from[..], &["-c:a", "libopus", "-f", "ogg", "-i", file]].concat();
    let own = ffmpeg(&[&from[..], &["-f", "f32le", "-"]].concat());
    std::fs::remove_file(&path).unwrap();
    own.as_chunks::<4>().0.iter().map(|own| f32::from_le_bytes(*own)).collect()
}

/// Some seconds of a tone that rises, with pauses, and noise, by an encoder with these settings.
pub(crate) fn encoded(channels: usize, settings: &str) -> Vec<Vec<u8>> {
    let one =
        "(0.3*sin(180*t*(1+t))+0.1*sin(4000*t*t)+0.06*(random(0)-0.5))*gt(mod(t+CHANNEL/7,1),0.3)";
    let all: Vec<String> =
        (0..channels).map(|own| one.replace("CHANNEL", &own.to_string())).collect();
    let layout = ["mono", "stereo", "3.0", "quad", "5.0", "5.1", "6.1", "7.1"];
    let layout = layout.get(channels.wrapping_sub(1)).unwrap();
    let source = format!("aevalsrc=exprs='{}':c={layout}:s=48000:d=3", all.join("|"));
    let mut args = vec!["-f", "lavfi", "-i", &source, "-c:a", "libopus"];
    args.extend(settings.split(' '));
    args.extend(["-f", "ogg", "-"]);
    packets(&ffmpeg(&args))
}
