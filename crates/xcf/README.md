# paranoid-xcf

GIMP's own files (XCF), for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no panic sites
of its own. It charges every unit of work before doing it. Its only dependencies are `paranoid-inflate` and
`paranoid-pixels` from this workspace.

```rust
use paranoid_xcf::{Limits, decode, probe};

let info = probe(&bytes, Limits::default())?;    // size, how many layers, depth, colour profile
let image = decode(&bytes, Limits::default())?;  // image.raster (RGBA, 8 bits), image.missing
```

Such a file has no picture of all its layers together, so they are put together here as GIMP does it: groups, groups that let
through, masks, opacity, and all its modes, today's and those from before 2.10. It reads versions 0 to 23, colours, greys and
palettes, whole numbers and floats of 8 to 64 bits, tiles not packed, in runs and in zlib.

## Decisions

- **GIMP's own pictures are the measure:** every mode, depth and way of putting layers together is held to what GIMP 3.2.2
  made of the same file, to within 1 of 255 (`tests/conformance.rs`). Even dissolve, whose noise is not random.
- **The lowest layer of a picture or group is shown as it is,** whatever its mode, as GIMP does.
- **What is not done is said:** a layer with an effect on it (GIMP 3) is shown without it, and `missing.left_out` says so.
  A sound file is never called `damaged`.
- **Damage costs only what is damaged:** a tile that cannot be read is clear, a layer that cannot be is left out.
- **It works on 64 rows at a time,** so many large layers take little memory; and groups may be 64 deep, fewer in a very wide
  picture, so that a small file cannot ask for a lot.
- **sRGB's colours are taken for all files.** A profile is given with `probe`, for the caller to use.
- **Channels, paths, guides and text as text are not read.** Text is shown, as a layer has its pixels.
