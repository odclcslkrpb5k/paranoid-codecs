# paranoid-pcm

Sound that is stored as plain numbers (PCM), of every kind that films, WAV files and discs have, held to the Paranoid standard: no
dependencies, no `unsafe` code, no panics, and every sample as it was.

```rust
let kind = Kind::of(track.codec, bits, setup).ok_or(…)?;       // by what paranoid-film says; or a Kind of one's own
let mut decoder = Decoder::new(kind, channels)?;
let frame = decoder.frame(packet)?;
```

It has whole numbers of 1 to 4 bytes with either byte first, those of one byte without a sign, numbers with a point of 32 and 64 bits, A-law and
µ-law, and the two ways of discs: DVD and Blu-ray.

## Decisions

- **Samples come as they were stored** (`Samples::Whole` with their depth, or `Samples::Real`). *Why:* 32 bits do not fit into numbers with a point of
  32; only the player knows what its device takes.
- **What is no number or has no end is silent,** and 64 bits are rounded to 32. *Why:* no device plays more, and one that is no number can
  make a whole mix silent.
- **Discs say with each packet what it is:** how many channels, how deep, how fast. `Frame` hands it on, and what is said at the start does not
  matter.
- **What a DVD's packet leaves of a block goes on in the next,** unless `reset` says that it does not follow.
- **Channels are where WAV files have them,** as nothing else is said here. A file's own list of them (`chan`, or a WAV's mask) is not read yet.
- **There is no meter and there are no limits.** Every sample was paid for by its bytes.

## How it was tested

- **Against `FFmpeg`,** as the tests run: any bytes, read by all ten kinds of whole numbers; and DVD and Blu-ray sound as it writes them, with 16 bits and
  all orders of channels, and 24 bits of DVDs.
- **DVD blocks cut anywhere,** of 1 to 8 channels and 16, 20 and 24 bits, which `FFmpeg` writes only in part.
- **There is no free description of what discs have.** It is as `FFmpeg` reads it; Blu-ray sound of 20 bits, which that refuses, is taken to be as
  that of 24, and is not tested on a real one.
