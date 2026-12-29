# paranoid-dts

DTS sound (ETSI TS 102 114), as of DVDs, Blu-rays and films made of them, for streams that nobody vouches for, held to the Paranoid
standard: no dependencies, no `unsafe` code, no panics.

```rust
let mut decoder = Decoder::new()?;
decoder.push(bytes)?;                           // cut anywhere
while let Some(frame) = decoder.frame()? {      // its samples, rate, speakers' places, and where in the bytes it began
    play(frame.places, frame.samples);
}
```

It has the core and everything that later forms add to it: one or two more channels (DTS-ES, XXCH), more bits (XBR, "High Resolution"),
twice as many samples a second (DTS 96/24), and sound without loss (DTS-HD Master Audio) of up to 192,000 samples a second, with or without a
core. And it has DTS Express, sound of few bytes, as of a disc's comments and menus: another codec altogether, but for its name.
The four forms in which the core is stored, of 16 and of 14 bits and with bytes in either order, are told apart by themselves.

## Decisions

- **Whole numbers only.** *Why:* sound without loss is what a core lacks. If the core is not the same to the last bit, neither is the sum. So
  the core is the same on every machine, and is what `FFmpeg` makes of it with `-flags +bitexact`.
- **Bytes may be cut anywhere, and a frame waits for the next one,** or for `Decoder::finish`. *Why:* whether a core has more after it is told by
  what follows.
- **`Frame::is_lossless` is said of each frame.** *Why:* the first frame after a jump is that of the core if the core before it is not known, and
  some streams have parts for which the core is enough. A player can show it, and loses nothing by it.
- **Four tables are not in any edition of the specification,** and are the ones that decoders use: what numbers are foretold with (D.10.1),
  the vectors of high bands (D.10.2; both "not included" for their size), the window of the low channel that belongs to sound without loss, and how
  the halves of the pitches are joined. **They were measured, not copied:** the tests make streams that have nothing but one of these numbers at a
  time, `FFmpeg` plays them, and the number is read out of the sound. `numbers_that_no_one_printed_are_those_that_are_played` does that again each
  time for the first three. The halves are the root of two and eight angles, which were fitted to the sound of streams by lot, from a start by
  lot, until no sample was wrong; one more or less of any makes some wrong.
- **What comes after a core and is not what it was is left out,** and the core is heard. *Why:* that is what the core is for.
- **There is no meter and there are no limits.** *Why:* sizes are in the head, and a frame has no more than 16 KB of core and 1 MB after it.
- **Channels are not mixed.** `Frame::places` says where each is. *Why:* only the player knows its speakers.
- **DTS Express is read as `FFmpeg` reads it where the text cannot be right.** The text (clause 9) has a wrong number in the list that tells how far
  tones are apart (4 where streams have 3) and wrong ones at the head of a book of codes, steps in an order that no stream has, and nothing on: how loud
  noise is, the filter of low sound, how much later than the bands tones are heard, that a packed number which is too large stands for nothing, and that
  the first low sample is a sign and a size. All of these were taken from its decoder (LGPL) as facts, and tried on a real stream; none of its code is here.
- **The window is that of the text,** not `FFmpeg`'s, which is another curve: it and its mirror image are one together to seven places, where
  `FFmpeg`'s are off by up to a fiftieth. So the sound differs from `FFmpeg`'s by about 0.5 %. The filter of low sound is reckoned in 64 bits, as with
  32 it is off by a hundredth.
- **Of DTS Express with a mix for two speakers in front, the mix is played,** as by `FFmpeg`. *Why:* the text says that the other channels lack what the mix has,
  but not which has what from where, and there is no decoder to compare with. Such a stream of 5.1 channels is heard in stereo.
- **A frame of DTS Express that cannot be read to its end is silent.** *Why:* it has a sum. `FFmpeg` goes on with what it has, and plays tones of
  earlier frames once more.
- **Not in it:** a core that is within the part after the core, more than one
  programme, and heights of DTS:X, whose format is not published: the 7.1 channels that they are laid over are heard, as in `FFmpeg`.

## How it was tested

- **Against `FFmpeg` 8.0.1** (in the image), to the last bit, on streams that the tests make by lot: cores with every way of storing waves,
  what can come after them, alone and together, and sound without loss with and without a core.
- **On 23 real streams** of every form above (from `FFmpeg`'s own tests; 2026-12-27; not part of the tests, as they come without a licence to pass
  them on): all are the same to the last bit.
- **DTS Express** on packets that the tests make by lot, of twelve kinds (one to five channels and a low one, 12,000 to 48,000 samples a second, half and
  quarter bands, mixes): with `FFmpeg`'s window, which the tests measure in its sound, all is the same to 4 of 2^23 and a 200,000th of how
  loud it is. (The packets have nothing on which `FFmpeg` 8.0.1 goes its own way: where a list ends before it is whole it reads on in the next chunk; it
  forgets how loud tones are, told by themselves, where all tones are in one chunk; and predictions that hardly fade make its rounding heard.) The same was seen on one real
  stream of 19 seconds, and on 30 more made of its parts with other heads (2026-12-29). Few real streams were at hand: only that one.
- A low channel of half as many samples (`LFF` 1), which `FFmpeg` makes only in numbers with a point, is no further off than 3 of 2^23.
- **Not against another decoder:** streams that are damaged. They are silent and as long as they were, and the fuzz target reads them.
