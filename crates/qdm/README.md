# paranoid-qdm

`QDesign` Music, the sound of many `QuickTime` films around the year 2000, for files that nobody vouches for. Held to the Paranoid standard: no `unsafe` code, no panics,
and no dependencies outside this family. It decodes the second format, `QDM2`, of one channel or two.

```rust
let mut decoder = Decoder::new(track.codec, track.setup(*b"QDCA")?)?;   // what a film says of its sound
let frame = decoder.frame(sample)?;                                     // samples of all channels in turn
```

## Decisions

- **Its numbers were measured,** as nobody describes the format, and no decoder has a licence that we could take them under. How a packet goes was read in `FFmpeg`; its tables were not. `FFmpeg` was
  given packets made to ask one thing each, and the sound that came out was compared with waves and noise that we made ourselves.
- **What is a formula is one here:** levels double at every other number, tones swell as a sine squared, far places are a power of two and some bits, and the shares of levels go in straight lines between a
  few bands. The noise is the `rand` of an old compiler of C, from its first number on. Only codes, the shapes of tones and a few steps are tables.
- **A code is whole or the crate does not compile.** Every code has to use up all rows of bits, and has to have one number that says that another way follows. *Why:* two of the longest codes were two
  codes each, which is heard once in some ten thousand numbers (Engineer: `is_whole` in `src/tables.rs`).
- **All packets of a film's sample are taken at once,** as `QuickTime` has several in each.
- **A packet that makes no sense is silent,** and the next begins with nothing before it. A part of one that ends too early, or has numbers that mean nothing, is told as damage; the rest is heard.
  *Why:* a guess hides the damage from whoever asks. Real films do leave the last code of a part of tones cut off, where it only says that no more follow: that is no damage.
- **After a jump, two packets have to be decoded first:** `Decoder::LEAD`. So long the longest tones go on. The noise does not come back to the same place after a jump, which nobody can hear.
- **Samples that are nearly as loud as can be are made a little less loud,** as in `QuickTime` and `FFmpeg`: the format goes beyond what 16 bits can hold.
- **Packets of other kinds are refused,** as neither we nor `FFmpeg` know them, and no file at hand has any: only the kinds 2 and 3 are known.
- **The shortest tones, of one step, are passed over,** as `FFmpeg` does. Films at 22,050 samples a second have parts for them, and it is not known how to read those.

## How it is tested

Against `FFmpeg` 8.0.1, on packets by lot that use all there is: tones of every length, levels told in every way, all kinds of lines, one channel and two, all sizes, and bits a second on both sides of where
they choose other tables. Ours are the same but for what `FFmpeg` cuts off to have 16 bits. So are 17 real films, which are not here, as their licence is not known: 72 to 95 dB, and never more than 3 steps of 16 bits
apart.

## Not there

The first format, `QDMC`.
