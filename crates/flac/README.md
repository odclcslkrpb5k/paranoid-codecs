# paranoid-flac

FLAC sound (RFC 9639), as of music files and of films, for bytes that nobody vouches for, held to the Paranoid standard: no dependencies, no
`unsafe` code, no panics, and every sample as it was.

```rust
let mut decoder = Decoder::new(head)?;         // a file from its first byte on, Matroska's setup, or MP4's `dfLa`
let frame = decoder.frame(bytes)?;             // may have more after it: frame.bytes is where the next one begins
play(frame.places, frame.rate, frame.depth, frame.samples);
```

It has all of the RFC: 4 to 32 bits, 1 to 8 channels, every way to predict, and frames that say something else than those before them.

## Decisions

- **Samples are whole numbers, of as many bits as `depth` says.** *Why:* what was stored without loss is handed on without any.
- **A frame needs no other.** Nothing has to be decoded before one that is to be heard, and there is no `reset`.
- **What is damaged is silent, and as long as it says; or as the one before, if it is not even known where it begins.** `Frame::is_damaged` says so.
  *Why:* every frame has two checksums, so that a wrong sample is always known, and it can be as loud as there is.
- **A frame whose first checksum is right is believed,** even where the file says otherwise of all frames. *Why:* there are streams that change on the
  way, and they are allowed.
- **`first` is where a frame is in the stream,** if it can be told. *Why:* that is how one finds a place in a file: by trying, and then to the
  sample. Files from before 2007 have no flag that says how frames are counted; it is told by their sizes, as `libFLAC` does.
- **The checksum over all samples (MD5) is not looked at.** *Why:* it is only right for one who hears all, and says nothing of where.
- **There is no meter.** A frame has 65,536 samples of 8 channels at the most: two megabytes, some milliseconds. Some bytes can ask for that, if all
  is silent.

## How it was tested

- **On the 83 files of the IETF's test suite** (by hand, 2026-12-27; not part of the tests, as they are large): of the 77 that say what the checksum
  of all their samples is, all have it. The other six have none or no head; what they have is read without a damaged frame.
- **On what `FFmpeg` writes,** as the tests run: every depth it has, 1 to 8 channels, all ways to store two of them, all orders of
  prediction, sizes and parts, notes and noise: what comes out is what went in.
- **With every bit of a frame's first bytes changed,** and one of each later byte, and cut off anywhere: always told.
