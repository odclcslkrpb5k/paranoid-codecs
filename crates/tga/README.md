# paranoid-tga

TGA (Truevision, 2.0) decoding for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no
panic sites. It charges every unit of work before doing it. Its only dependency is `paranoid-pixels` from this workspace.

```rust
use paranoid_tga::{Limits, decode, probe};

let info = probe(&bytes, Limits::default())?;    // size, channels
let image = decode(&bytes, Limits::default())?;  // image.raster, image.complete
```

It reads grey pictures, with alpha or not; colours in 15, 16, 24 and 32 bits; palettes of those; packed in runs or not;
from any corner.

## Decisions

- **Nothing marks a TGA as one.** `probe` takes only a header that is right in all it says, but files of other kinds may
  have such: ask it last, or by the file's name.
- **stb_image's pixels** where it reads the same (`tests/conformance.rs`); five bits are eight to the nearest.
- **Alpha is what the file says of it.** The end of a file of version 2.0 may say it is none, or that the colours are
  less by it already. Where nothing is said, a 32-bit picture all of which would be clear is opaque. *Why:* many
  programs leave those bytes 0.
- **A file cut short is shown as far as it goes,** and one with a number its palette does not have, but for that pixel.
  What is missing is 0, and `Image::complete` is false.
