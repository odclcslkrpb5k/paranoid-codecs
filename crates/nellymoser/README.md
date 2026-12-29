# paranoid-nellymoser

Nellymoser Asao, the sound that Flash recorded from microphones, and that many of its early films have, for files that nobody vouches for. Held to the
Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
let mut decoder = Decoder::new()?;               // for a track that `paranoid-film` calls `NELL`
let frame = decoder.frame(packet)?;              // one channel, numbers with a point; how many a second the film says
```

## Decisions

- **How bits are given out is taken over step by step** from the program that first took the format apart, under its licence (MIT). *Why:* nothing about it is
  published, no block says it, and it rounds at several places: a line that gets a bit more or less there makes all after it nonsense.
- **Lines without a bit are noise,** of the loudness of their band, as there. The noise is ours, so no two decoders give the same samples.
- **The spectrum is added up line by line.** *Why:* it has 128 lines only, and a machine adds many samples at once. No faster transform is worth its code here.
- **Who goes to a place begins a block earlier,** as each half of a block lies over the next.
- **There is no meter and there are no limits.** *Why:* the work and the memory are 256 samples to 64 bytes that are given.

## How it was tested

Against `FFmpeg` 8.0.1 (in the image): blocks without noise are the same to more than 110 dB, and what its encoder makes to more than 20 dB, which the noise
leaves. The bits of 20,000 heads drawn by lot are given out as the original does it. A fuzz target reads any bytes.
