# paranoid-qoi

QOI ("Quite OK Image") decoding for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code
and no panic sites. It charges every unit of work before doing it. Its only dependency is `paranoid-pixels` from this
workspace.

```rust
use paranoid_qoi::{Limits, decode, probe};

let info = probe(&bytes, Limits::default())?;    // size, alpha, colour space
let image = decode(&bytes, Limits::default())?;  // image.raster (RGB or RGBA), image.complete
```

## Decisions

- **The reference decoder's pixels,** byte for byte (`tests/conformance.rs`): of pictures its encoder makes, and of
  bytes at random, which are pixels too.
- **A file cut short is shown as far as it goes.** What is missing is 0, and `Image::complete` is false. *Why:* the
  reference goes on with the last pixel and says nothing.
- **The eight bytes at a file's end may be missing** if all pixels are there.
