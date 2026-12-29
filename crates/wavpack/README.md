# paranoid-wavpack

WavPack sound, as of music files (`.wv`) and films, for bytes that nobody vouches for, held to the Paranoid standard: nothing to depend on but `paranoid-dsd`, no `unsafe` code,
no panics, and every sample as it was.

```rust
let mut decoder = Decoder::new();              // or Decoder::matroska(), that leaves out most of each head
let frame = decoder.frame(bytes)?;             // may have more after it: frame.bytes is where the next one begins
play(frame.places, frame.rate, frame.samples); // whole numbers, or numbers with a point
```

It has all that the format's own program writes since version 4 (2004): 8 to 32 bits, whole or with a point; one channel to 32; files with losses; and sound of
one bit a sample (DSD), stored in each of its three ways.

## Decisions

- **Samples are whole numbers of `depth` bits, or numbers with a point, as they were stored.** *Why:* what was stored without loss is handed on without
  any. Sound of 12 bits is moved up to 16, as its file had it.
- **A frame is all blocks of the same time:** each has one channel or two, and the first and the last say that they are.
- **A frame needs no other.** Nothing has to be decoded before one that is to be heard, and there is no `reset`.
- **What is damaged is silent, and as long as it says; or as the one before, if it is not even known where it begins.** `Frame::is_damaged` says so. *Why:*
  the samples have a sum, so that a wrong one is always known, and it can be as loud as there is. Newer files have another for each block, which finds what is
  wrong in what the samples do not hang on.
- **DSD is made into samples of 24 bits, eight times as slow:** 352,800 a second for that of SACDs. *Why:* a player needs that anyway, and the file's
  own rate is counted so. The filter is that of `paranoid-dsd`, and ours, as nobody says what it has to be: 0.1 dB is lost at 20 kHz, and what would be heard by mistake is less by 104 dB.
  Its first seven samples are made with what was before, if the frame before was read; else there was silence.
- **Files beside it (`.wvc`), with what a file with losses lost, are not read.** `Frame::has_losses` says that there is less than there was. *Why:* a player
  opens one file. The blocks of both would have to be handed in together.
- **Files from before version 4 are not read.** *Why:* they are another format, of which hardly any are left; `FFmpeg` has never read them either.
- **32 channels at the most.** *Why:* the format has room for 4,096, and few bytes can ask for silence in all of them.
- **There is no meter.** A frame has 2^18 samples of 32 channels at the most, 32 megabytes, and 16 passes over them: a tenth of a second or so. Real ones
  have half a second of sound.

## How it was tested

- **On 26 sample files** of `FFmpeg`'s collection (by hand, 2026-12-29; not part of the tests, as nobody says that they may be passed on): every sample as
  `FFmpeg` 8.0.1 has it.
- **On 918 files that the format's own program (5.9.0) wrote** of 60 sounds in up to 16 ways (by hand, the same day): waves, noise, nearly nothing, bits that
  are always the same, numbers that are none; every speed, extra passes, losses, blocks of other lengths. Every sample is as that program reads them.
- **On 24 short ones of these,** as the tests run: compared with `FFmpeg`, whole and as Matroska has them; every bit of six of them changed, and cut off
  anywhere: always told.
- **On what `FFmpeg` writes,** alone and out of files (`tests/files.rs`).
