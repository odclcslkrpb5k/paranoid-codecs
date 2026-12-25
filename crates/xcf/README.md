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

With the `threads` feature, `decode_metered_threads` is `decode_metered` on as many threads as are asked for.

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
- **The profile given is that of the picture given.** A file may store light, and then GIMP uses only the colours of its
  profile and not the curve; the picture here has sRGB's curve, and so has the profile `probe` gives (`src/profile.rs`). One
  that has tables for all colours at once in place of curves is given as it is.
- **What need not go through light does not:** a layer that is all there is in 64 rows is copied, 8 bits or more. Others go on
  the picture tile by tile. sRGB's curve is looked up in tables, with a straight line between two of their numbers, off by three
  parts in a million at most (`src/curve.rs`).
- **Threads only when the caller asks,** as in `paranoid-jpeg`: each takes the next 64 rows that nobody has begun. The picture,
  what is missing and the work are those of one thread (`tests/threads.rs`): rows made early count only if there is work left for
  them in their turn. There are fewer threads where groups in groups need much room, so that all together have no more to work in
  than one may (256 MB).

Measured on 2026-12-25 with 9 megapixels packed in runs, in milliseconds:

| | before | 1 thread | 2 | 4 |
|---|---|---|---|---|
| one opaque layer | 168 | 40 | 31 | 27 |
| the same with 16 bits | 432 | 107 | 66 | 45 |
| one opaque layer, one with alpha, a small one | 320 | 168 | 93 | 56 |
| two layers, multiply | 331 | 234 | 139 | 88 |
| two layers, screen | 1146 | 526 | 280 | 151 |

- **Channels, paths, guides and text as text are not read.** Text is shown, as a layer has its pixels.
