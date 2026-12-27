# paranoid-mpa

MPEG sound of layers I and II (MP2), as of broadcasts, DVDs and video CDs, for streams that nobody vouches for, held to the Paranoid
standard: no dependencies, no `unsafe` code, no panics.

```rust
let mut decoder = Decoder::new();
decoder.push(bytes)?;                          // cut anywhere
while let Some(frame) = decoder.frame() {      // its samples, rate, channels, and where in the bytes it began
    play(frame.samples);
}
```

## Decisions

- **Bytes may be cut anywhere.** *Why:* the pieces that films in packets are made of do not end where frames of sound do. `Frame::at`
  says in which piece a frame began, whose time is that of the first such frame.
- **Samples are 32-bit floating point, and not cut off at 1.** *Why:* players mix and turn down sound in such numbers, and loud
  sound that is made softer first need not be cut off.
- **The filter is what the standard's figure shows,** with a matrix of 32 by 16 and no fast transform. *Why:* it takes a few thousandths of
  a processor's time for a stream; there is nothing to win.
- **A frame counts as one if another of its kind follows it,** or if it follows one. *Why:* sound can look like a header, and noise
  is loud. After bytes are lost that costs a frame at the most; at the end of a stream `Decoder::finish` says that none follows.
- **A frame whose sum is wrong is silent, and says so,** once a sum was right. *Why:* what is damaged is as loud as can be. But a
  stream whose sums are all wrong was made by a program that got them wrong, and is heard.
- **There is no meter and there are no limits.** Reading is linear in the bytes: a frame has 32 bytes or more and gives no more than
  1,152 samples a channel, and no more is kept than was pushed.
- **MPEG-2's channels beyond two are not read.** The two that all frames have are made for those who have two speakers.
- **Not in it:** layer III (MP3), whose frames are counted by `Decoder::skipped`, and frames that do not say how long they are ("free
  format"), which hardly anyone made.

## How it was tested

- **Against `FFmpeg` 8.0.1** (in the image), on streams that the tests make by lot: every table of layers I and II, every rate and kind of
  channels. No sample is further off than half a step of 16 bits.
- **Against the ISO's test streams** (ISO/IEC 11172-4 and 13818-4; 2026-12-26; not part of the tests, as they come without a licence to pass
  them on): 16 streams of layers I and II, none of whose samples is further from the reference than by its rounding to 16 bits.
