# paranoid-gsm

Sound of the first digital telephones (GSM full rate, 06.10), as WAV, AVI and QuickTime files of the nineties have it, for files that nobody
vouches for. Held to the Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
let mut decoder = Decoder::new(track.codec)?;    // `agsm`, or Microsoft's packing (`ms` 0x0031)
let frame = decoder.frame(packet)?;              // one channel, 16 bits, mostly 8000 a second
```

## Decisions

- **As the standard says, step by step, on numbers of 16 bits.** *Why:* it says of each when it is cut off and when rounded, so that there is one
  right result, and a test can ask for it.
- **Judged by libgsm, not by `FFmpeg`'s own.** *Why:* that one adds up some numbers without cutting them off, and differs on frames of random bits. libgsm is
  what most programs have used since 1992, and does what the standard says.
- **A frame that does not begin as it should is left out**, and `is_damaged` says so. *Why:* its bits are of something else.
- **There is no meter and there are no limits.** *Why:* the work and the memory are 160 samples to 33 bytes that are given.

## How it was tested

Against libgsm (in the image, through `FFmpeg`): sound that it encodes, and frames of random bits, are the same to the last bit in both packings. A
fuzz target reads any bytes.
