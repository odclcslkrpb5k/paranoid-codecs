# paranoid-dds

DirectDraw surfaces (.dds: pictures for games), for untrusted files, held to the Paranoid standard. The crate has no `unsafe`
code and no panic sites of its own. It charges all work before doing it. Its only dependency is `paranoid-pixels` from this
workspace.

```rust
use paranoid_dds::{Limits, Look, decode, decode_light, decode_metered, probe};

let info = probe(&bytes, Limits::default())?;               // size, how many sizes, alpha, whether it is light
let image = decode(&bytes, Limits::default())?;             // the largest: image.raster (RGB or RGBA), image.complete
let image = decode_metered(&bytes, 2, Look::default(), Limits::default(), &mut work)?;   // a quarter as wide and high
let (light, complete) = decode_light(&bytes, 0, Limits::default())?;                     // as floats: 1 is white
```

It reads BC1 to BC7 (DXT1 to DXT5, ATI1, ATI2), colours by any masks, grey, palettes, and what Direct3D 10 and later has names
for that is a picture: whole numbers of 8 and 16 bits with a sign and without, halves, floats, and the small ones.

## Decisions

- **The first picture,** of six sides of a cube, of many, of a volume; and any of its sizes, for one that is shown small. Limits are
  for the size that is asked for.
- **Light** (halves, floats, BC6H) is made a picture to show as in paranoid-hdr; all else is taken as it is stored, whether a
  file says sRGB or not, as others do.
- **One number a pixel is grey, two are red and green.** Those with a sign have none in the middle of what is shown.
- **Alpha that is mixed with colours is taken out again:** in DXT2 and DXT4, and where a file says so. A palette's fourth bytes are
  alpha when they are not all the same.
- **BC1's colours are the nearest of 255,** as graphics cards have them, and BC3's and BC4's levels.
- **A file cut short is shown as far as it goes.**
- **Not read:** YUV, pictures of whole numbers that are no colours, depth with a stencil, ASTC.
- **Checked against** bcdec, on squares without order in every way each packing has (`tests/conformance.rs`); and on 2026-12-24
  KDE's 69 example files.
