# paranoid-pnm

PBM, PGM, PPM and PAM decoding for untrusted files, held to the Paranoid standard: written out and binary, P1 to P7,
of any depth up to 65,535 levels. The crate has no `unsafe` code and no panic sites. It charges every unit of work before
doing it. Its only dependency is `paranoid-pixels` from this workspace.

```rust
use paranoid_pnm::{Limits, decode, probe};

let info = probe(&bytes, Limits::default())?;    // size, channels, levels
let image = decode(&bytes, Limits::default())?;  // image.raster, eight bits a sample; image.complete
```

## Decisions

- **Netpbm's samples,** brought to eight bits as its `pamdepth 255` brings them, to the nearest
  (`tests/conformance.rs`).
- **Channels as the file has them:** grey, grey with alpha, colours, colours with alpha. A PAM's are known by how many
  there are, whatever its `TUPLTYPE` says.
- **A file cut short, or with something else among its numbers, is shown as far as it goes.** What is missing is 0, and
  `Image::complete` is false. A sample of more than the file's most is the most. *Why:* Netpbm refuses both.
- **Of several pictures in one file the first.**
