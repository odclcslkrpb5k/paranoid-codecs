# paranoid-aac

AAC sound (ISO/IEC 14496-3), as of nearly every film in MP4, of broadcasts and of music files, for streams that nobody vouches for, held to
the Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
let mut stream = Stream::new();                // frames with heads of their own: `.aac` files and broadcasts
stream.push(bytes)?;                           // cut anywhere
while let Some(frame) = stream.frame()? {      // its samples, rate, speakers' places, and where in the bytes it began
    play(frame.places, frame.samples);
}

let mut decoder = Decoder::new(esds)?;         // frames that a film's file has cut
let frame = decoder.frame(bytes);
```

It has LC, Main and LTP, with high sounds made from low ones (HE-AAC, "SBR") and two sides made from one (HE-AAC v2, "PS"); frames of 1,024
and of 960 samples; up to 7.1 channels and any that a stream lays out itself, with channels that are added to others; ADTS, and LOAS (LATM).

## Decisions

- **A film's frames and a stream's have an entry each,** `Decoder` and `Stream`. *Why:* a film's file says once what the sound is and where
  each frame lies, and then nothing has to be searched for or kept.
- **A frame always gives its sound.** What is damaged is silent, or lacks its high sounds if only those are, and `Frame::is_damaged` says so.
  *Why:* the sound after it stays in its place, and so does the picture beside it.
- **The rate and the places come with each frame** and can change from one to the next. *Why:* that there are high sounds is often
  told only by the first frame that has them, and broadcasts change from two channels to six and back.
- **After `reset`, or a beginning in the midst, give one frame more than is wanted (`Decoder::LEAD`) and leave its sound out.** Each frame's sound is half made of the one
  before. High sounds come back with the first frame that tells of them anew, which encoders see to about twice a second.
- **Noise is the same wherever decoding began.** Numbers that are not stored are noise, by the standard. It is by lot, but each frame's
  lot comes from its own first bytes. *Why:* after a seek a player's sound is that of the film played through; and tests can compare.
- **The first two frames that look like it make a stream,** and after a loss it is searched for again. *Why:* sound can look like a head.
- **Two sides are made as simple decoders make them:** 20 parts, and no phases. The standard allows it, and its reference for phones does it.
  *Why:* encoders hardly use more, and the difference is hard to hear.
- **Channels are not mixed.** `Frame::places` says where each is. *Why:* only the player knows its speakers.
- **There is no meter and there are no limits.** A frame has no more than 8 KB in a stream and 48 channels, however it is made, and what is
  not stored costs nothing to read. A frame of nothing costs as much as one of sound, and no more than sound of that length takes.
- **Echoes end where the high sounds do,** as soon as a frame has fewer of them. *Why:* `FFmpeg` and the 3GPP's own decoder (TS 26.410) both do it.
- **Not in it:** SSR, scalable and error-resilient sound, low-delay AAC, and USAC (xHE-AAC). `Decoder::new` says `Unknown` for them.

## How it was tested

- **Against `FFmpeg` 8.0.1** (in the image), on streams that the tests make by lot with every tool: 20 of each of ten forms. Without high
  sounds no sample is further off than 1 of 50,000 of the frame's loudest, with them 1 of 1,000 (they make last digits louder).
  Noise is compared by how loud it is: the same to 0.2 dB. Where `FFmpeg` goes wrong the streams avoid it: `src/made.rs` says where.
- **On the ISO's own streams** (ISO/IEC 14496-26; by hand, 2026-12-27; not part of the tests, as they come without a licence to pass them on):
  of 374 sounds with a reference that can be compared, 367 are the same but for the rounding to 16 bits: 0.3 of a step on average (as the root of
  squares) and 1 at the most. The other 7 are of Main, whose predictions depend on how each step is rounded: `FFmpeg` is as far off there. Streams of nothing but noise
  (48) cannot be compared.
- **High sounds with frames of 960 samples** (DAB+) are only read by its own rules: `FFmpeg` leaves them out, and there is no other judge here.
