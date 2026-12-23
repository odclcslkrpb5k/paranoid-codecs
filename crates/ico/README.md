# paranoid-ico

Windows' icons and cursors (`.ico`, `.cur`) for untrusted files, held to the Paranoid standard. The crate has no `unsafe`
code and no panic sites. It charges every unit of work before doing it. Its only dependencies are `paranoid-bmp`,
`paranoid-png` and `paranoid-pixels` from this workspace.

```rust
use paranoid_ico::{Limits, decode, probe};

let info = probe(&bytes, Limits::default())?;                    // every picture: size, bits, where a cursor points
let image = decode(&bytes, Some((32, 32)), Limits::default())?;  // the one for this size, RGBA; image.complete
```

## Decisions

- **The picture for a size is the smallest that covers it both ways,** or the largest; of two alike the one of more bits.
  `decode_entry` gives any.
- **A picture's size is its own,** not what the list says: a list may say anything.
- **One that cannot be shown leaves the others:** the next best is taken, up to eight. *Why:* an icon is one thing
  in many sizes, and a slightly wrong size is better than nothing.
- **icoutils' pictures** (`tests/conformance.rs`), of every depth, as bitmaps and as PNGs.
- **A picture cut short is shown as far as it goes,** and `Image::complete` is false. One of which not a pixel
  is there is no picture, and the next best is taken.
