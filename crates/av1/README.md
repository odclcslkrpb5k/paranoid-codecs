# paranoid-av1

AV1 frames that need no other: the pictures of AVIF, for untrusted files, held to the Paranoid standard. The crate has no
`unsafe` code and no panic sites of its own. It charges all work before doing it. Its only dependency is `paranoid-pixels` from
this workspace.

```rust
use paranoid_av1::{Limits, decode, decode_metered, probe};

let info = probe(&units, Limits::default())?;          // size, depth, how colours are laid out and what they mean
let picture = decode(&units, Limits::default())?;      // picture.planes: light, and two colours; picture.complete
let picture = decode_metered(&units, Limits::default(), &mut work)?;
```

It takes the units of a frame ("OBUs"), as they are in AVIF and in `.obu` files. It has all that AV1 has for frames that need no
other: 8, 10 and 12 bits; colours at all places, half of them or a quarter, or none; frames without loss; palettes, copied blocks,
light that colours follow; all filters, frames that are stretched, and grain. Planes are given as they are stored: what colours
they are is for who reads the container.

## Decisions

- **The first picture.** Those after it are not looked at.
- **A tile that is damaged is shown as far as it goes,** and so are all others: each is read by itself. What is not there is
  grey, and `complete` is false. A tile that does not end as it has to is damaged somewhere, though nothing else tells.
- **Not read yet:** frames that need others, which are films, and the sharper pictures of a layered one: of that the
  first, and `more` says why the next was not read.
- **Checked against** dav1d 1.5.3 to the last bit: on frames of `aomenc` and `avifenc` with each tool they have
  (`tests/conformance.rs`); and on 2026-12-24 on 392 sample files of libavif, Netflix, Microsoft and others, 414 made ones, with
  the filters and without. One differs, which has a tile missing on purpose.
