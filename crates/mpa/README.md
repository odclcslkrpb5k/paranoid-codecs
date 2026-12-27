# paranoid-mpa

MPEG sound of layers I, II (MP2) and III (MP3), as of music files, films, broadcasts and DVDs, for streams that nobody vouches for, held to
the Paranoid standard: no dependencies, no `unsafe` code, no panics.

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
- **There is no meter and there are no limits.** Reading is linear in the bytes: a frame has 24 bytes or more and gives no more than
  1,152 samples a channel, and no more is kept than was pushed.
- **MPEG-2's channels beyond two are not read.** The two that all frames have are made for those who have two speakers.
- **After a seek MP3 needs some frames before the one that is wanted:** `Decoder::LEAD_THREE` of them. *Why:* its frames keep some of their bytes in
  those before, up to 511. One that lacks its first bytes is silent and `is_damaged`; what sounds is never made of half of it.
- **Lines are made into samples by matrices,** as the standard writes them, with no fast transform. *Why:* it is short and exact, and a
  second of sound takes some 2 ms.
- **Every table is made with the decoder,** which so has some 100 KB. *Why:* nothing is shared or made at the first use, and no reading can be the slow one.
- **Where MP3 decoders differ, the standard body's model decoder (`dist10`) decides:** in blocks of both kinds each short window has its own
  border of what is stored once with a place; and with MPEG-2's lower rates such a channel has no louder high bands. The highest band's place, where the
  one below has none, is none; with the lower rates, for which the model decoder has no answer, it is the middle, as two test streams have it.
- **What a file has besides frames is not read:** titles (ID3) are skipped as bytes that are no frames, and a first frame that tells of the others ("Xing")
  sounds as what it is, silence. *Why:* cutting off the encoder's silence at both ends is for who knows the file.
- **Not in it:** frames that do not say how long they are ("free format"), which hardly anyone made.

## How it was tested

- **Against `FFmpeg` 8.0.1** (in the image), on streams that the tests make by lot: every table of layers I and II, every rate and kind of
  channels. No sample is further off than half a step of 16 bits.
- **MP3 against `FFmpeg`** on streams made by lot with every tool: six of 12 frames for every rate of MPEG-1, 2 and "2.5" with one channel, two, and two that
  are stored as one. No sample is further off than 1 of 100,000 of the loudest. The streams keep to what the standard allows, and off what `FFmpeg` reads
  differently: `src/made.rs` says where. Places beyond those that it knows were compared with `minimp3` by hand.
- **MP3 against the ISO's test streams** (as `minimp3` has them; 2026-12-27; by hand, as the others): all 17 that have a length are the
  reference's but for its rounding to 16 bits.
- **Against the ISO's test streams** (ISO/IEC 11172-4 and 13818-4; 2026-12-26; not part of the tests, as they come without a licence to pass
  them on): 16 streams of layers I and II, none of whose samples is further from the reference than by its rounding to 16 bits.
