# paranoid-adpcm

Sound of which only differences are stored, mostly four bits each (ADPCM), as WAV, AVI, QuickTime and Flash files have it, for files that nobody vouches
for.
Held to the Paranoid standard: no dependencies, no `unsafe` code, no panics.

```rust
let mut decoder = Decoder::new(track.codec, channels, setup)?;   // as `paranoid-film` names them
let frame = decoder.frame(packet)?;                              // whole blocks; samples of 16 bits
```

It has Microsoft's (`ms` 0x0002), the IMA's as WAV has it (`ms` 0x0011, also called DVI) and as QuickTime has it (`ima4`), and Flash's
(`SWFA`), with 2 to 5 bits.

## Decisions

- **Four kinds in one crate.** *Why:* they are the ones that ordinary files have, and all four are a table and a page of code. Those of games have
  their own by the dozen, and come if somebody has such a film.
- **A packet has any number of blocks.** *Why:* films cut sound as they like, but not within a block. What is left over is `is_damaged`.
- **Each block begins anew**, but QuickTime's, whose blocks tell where they begin with 9 bits only: there the last sample is kept if it is that one more
  exactly. `Decoder::reset` is for after a jump.
- **The seven pairs that every file of Microsoft's has are known here too.** *Why:* some files leave them out, and they are always the same.
- **There is no meter and there are no limits.** *Why:* the work and the memory are two samples to a byte that is given.
- **Flash's packets are each one block,** so `Decoder::block` is 0. How many bits a difference has is said in each.
- **Four bits only,** but for Flash's. The IMA's with 2, 3 or 5 bits is refused by name (`Error::Unknown`): hardly any program ever wrote it.

## How it was tested

Against `FFmpeg` 8.0.1 (in the image): what its encoders make sounds the same here to the last bit, of one and of more channels, and Flash's also of bytes
drawn by lot, with every number of bits. A fuzz target reads
any bytes.
