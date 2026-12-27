# paranoid-alac

Apple Lossless sound (ALAC), as of music in MP4 files and of films, for bytes that nobody vouches for, held to the Paranoid standard: no
dependencies, no `unsafe` code, no panics, and every sample as it was.

```rust
let mut decoder = Decoder::new(head)?;         // what is in the `alac` box of an MP4, or Matroska's setup
let frame = decoder.frame(packet);
play(frame.places, decoder.info().depth, frame.samples);
```

It has 16, 20, 24 and 32 bits, 1 to 8 channels, and all that Apple's own program reads.

## Decisions

- **Samples are whole numbers, of as many bits as the file says.** *Why:* what was stored without loss is handed on without any.
- **The channels come in the order of players** (left, right, middle, low, …), not in the file's, and `places` says which is which.
- **A frame needs no other.** Nothing has to be decoded before one that is to be heard, and there is no `reset`.
- **What is damaged is silent, and as long as a whole frame.** `Frame::is_damaged` says so. *Why:* what is after it stays in its place. (The format has
  no checksum: a changed bit is noticed only where it says what cannot be.)
- **Where `FFmpeg` and Apple's program differ, it is as Apple's.** *Why:* nothing else says what the format is. They differ where the mean of the
  last numbers is exactly 0, which no writer known makes.
- **There is no meter.** The file says once how long all frames are, 65,536 samples at the most, and memory for one is all there is.

## How it was tested

- **On what `FFmpeg` writes,** as the tests run: 16 and 24 bits, 1 to 8 channels, notes, noise and silence: what comes out is what went in.
- **On frames by lot,** that say anything a frame can, of 16, 24 and 32 bits and 1 to 8 channels, against `FFmpeg`'s decoder: the same samples.
