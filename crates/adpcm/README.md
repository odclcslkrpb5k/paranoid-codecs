# paranoid-adpcm

Sound of which only differences are stored, four bits each (ADPCM), as WAV, AVI and QuickTime files have it, for files that nobody vouches for.
Held to the Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
let mut decoder = Decoder::new(track.codec, channels, setup)?;   // as `paranoid-film` names them
let frame = decoder.frame(packet)?;                              // whole blocks; samples of 16 bits
```

It has Microsoft's (`ms` 0x0002), the IMA's as WAV has it (`ms` 0x0011, also called DVI) and as QuickTime has it (`ima4`).

## Decisions

- **Three kinds in one crate.** *Why:* they are the ones that ordinary files have, and all three are a table and a page of code. Those of games have
  their own by the dozen, and come if somebody has such a film.
- **A packet has any number of blocks.** *Why:* films cut sound as they like, but not within a block. What is left over is `is_damaged`.
- **Each block begins anew**, but QuickTime's, whose blocks tell where they begin with 9 bits only: there the last sample is kept if it is that one more
  exactly. `Decoder::reset` is for after a jump.
- **The seven pairs that every file of Microsoft's has are known here too.** *Why:* some files leave them out, and they are always the same.
- **There is no meter and there are no limits.** *Why:* the work and the memory are two samples to a byte that is given.
- **Four bits only.** The IMA's with 2, 3 or 5 bits is refused by name (`Error::Unknown`): hardly any program ever wrote it.

## How it was tested

Against `FFmpeg` 8.0.1 (in the image): what its encoders make sounds the same here to the last bit, of one and of more channels. A fuzz target reads
any bytes.
