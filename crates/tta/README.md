# paranoid-tta

TTA sound (True Audio), as of music files (`.tta`) and films, for bytes that nobody vouches for, held to the Paranoid standard: no dependencies, no `unsafe`
code, no panics, and every sample as it was.

```rust
let mut decoder = Decoder::new(head)?;         // a file's first 22 bytes; or Decoder::of(info), of what a Matroska's track says
let frame = decoder.frame(bytes, Some(long))?; // how many samples it has: a file tells that of the last
play(frame.places, decoder.info().rate, frame.samples);
```

It has 8 to 24 bits a sample, 1 to 8 channels, and up to 768,000 samples a second.

## Decisions

- **Samples are whole numbers, of as many bits as the file says.** *Why:* what was stored without loss is handed on without any.
- **A frame needs no other.** Each has a bit more than a second of sound. There is no `reset`.
- **What is damaged is silent, and as long as it should be.** *Why:* every frame has a sum, so that a wrong sample is always known, and it can be as loud as
  there is.
- **How long the last frame is has to be told,** or it ends with its bits: that is right but where it ends in silence, of which there may then be up to
  seven samples too many. *Why:* the frame itself does not say it.
- **A file with a password is refused** (`Error::Secret`). *Why:* hardly any were ever made, and none was asked for.
- **There is no meter.** A frame has less than a million samples of 8 channels, and each takes the same few steps.

## How it was tested

- **On what `FFmpeg` writes,** as the tests run, out of files and of Matroska: each depth and number of channels, waves, noise as loud as there can be,
  next to nothing, and nothing: what comes out is what went in.
- **With every bit of a frame and of a file's head changed,** and cut off anywhere: always told.
