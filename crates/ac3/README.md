# paranoid-ac3

Dolby Digital sound, AC-3 and Enhanced AC-3 (ETSI TS 102 366), as of DVDs, broadcasts and films from the net, for streams that nobody
vouches for, held to the Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
let mut decoder = Decoder::new();
decoder.push(bytes)?;                          // cut anywhere
while let Some(frame) = decoder.frame() {      // its samples, rate, speakers' places, and where in the bytes it began
    play(frame.places, frame.samples);
}
```

It has all channels up to 7.1 and beyond (frames that bring more channels for the one before them), and all ways in which waves are
stored: coupling, enhanced coupling, spectral extension, and six blocks' numbers at once. Two formats, one crate: what is stored
differs, what is done with it does not.

## Decisions

- **Bytes may be cut anywhere.** *Why:* the pieces that films in packets are made of do not end where frames of sound do. `Frame::at`
  says in which piece a frame began, whose time is that of the first such frame.
- **A frame waits for the next header,** or for `Decoder::finish`. *Why:* whether more channels come with it is told by what follows.
- **Channels are not mixed.** `Frame::places` says where each is, and `center` and `surround` how the maker wants them in two. *Why:* only
  the player knows its speakers.
- **Loudness follows the stream, block by block,** unless `Decoder::set_full_range` says otherwise. *Why:* that is how it is meant to be heard at
  home. How loud speech is (`Frame::speech`) is left to the player, which has other sound too.
- **Noise is the same wherever decoding began.** Numbers that are not stored are noise, by the standard. It is by lot, but each frame's
  lot comes from its own last bytes. *Why:* after a seek a player's sound is that of the film played through; and tests can compare.
- **A frame whose sum is wrong is silent, and says so,** once a sum was right. *Why:* what is damaged is as loud as can be. But a
  stream whose sums are all wrong was made by a program that got them wrong, and is heard.
- **There is no meter and there are no limits.** A frame has no more than 4,096 bytes and 1,536 samples a channel, however it is made,
  and no more is kept than was pushed. Small frames cost more for each byte, but no more than sound of that length takes.
- **Six blocks' numbers at once are made with the root of 2, where the standard prints 2** (E.2.4.5). *Why:* by what is printed, real streams
  get louder by 3 dB in each frame that is stored this way, and softer again after it (measured on two, 2026-12-26). `FFmpeg` has the root as well.
- **Where `FFmpeg` and the standard differ, the standard is followed,** as none of ten real streams has any of it: offsets
  that are told for each block (which `FFmpeg` reads in the first only); fast gains that are told in some blocks of a frame; bit allocation's
  changes for the channel that others share, whose bands count from the first of all; "as before" after none.
- **Not in it:** what hides echoes before sudden sounds (E.2.7; `FFmpeg` reads past it as well), versions 9 and 10 of AC-3 at half and a
  quarter of the rate, streams whose bytes are swapped in pairs, and programmes other than the first.

## How it was tested

- **Against `FFmpeg` 8.0.1** (in the image), on streams that the tests make by lot, with every way of storing waves that it knows. No sample
  is further off than 1 of 50,000 of the loudest. Noise is compared by how loud it is. 1,000 more streams were compared by hand.
- **Against itself,** for what `FFmpeg` does not read: enhanced coupling with plain coupling of the same levels, and offsets told in three ways.
  Of enhanced coupling only the levels are checked that way, and of half rates only that they are read to the end.
- **On ten real streams** (from `FFmpeg`'s own tests; 2026-12-26; not part of the tests, as they come without a licence to pass them on): what is
  left of the difference is two kinds of noise, and falls by the 3 dB of one of them if ours is left out.
