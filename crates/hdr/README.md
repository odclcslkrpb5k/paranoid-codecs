# paranoid-hdr

Radiance's pictures (.hdr, .pic, RGBE and XYZE), for untrusted files, held to the Paranoid standard. The crate has no `unsafe`
code and no panic sites of its own. It charges every unit of work before doing it. Its only dependency is `paranoid-pixels`
from this workspace.

```rust
use paranoid_hdr::{Limits, Look, decode, decode_light, decode_metered, probe};

let info = probe(&bytes, Limits::default())?;               // size, from what comes before the pixels alone
let image = decode(&bytes, Limits::default())?;             // image.raster (RGB, 8 bits), image.complete
let look = Look { exposure: 1.0, soft: true };              // twice as bright, with something to be seen in bright places
let image = decode_metered(&bytes, look, Limits::default(), &mut work)?;
let (light, complete) = decode_light(&bytes, Limits::default())?;   // the light itself, as floats: 1 is white
```

## Decisions

- **What is brighter than white is white, unless asked otherwise** (`Look`, in paranoid-pixels). `decode` makes 8 bits as it
  goes, and never has the whole picture as floats.
- **A stored colour is half a step more than its number,** as Radiance itself has it, and `stb_image`: what makes such files cuts
  off what is less than a step. Others leave the half out; it is a difference of at most 1 in 256 of the brightest colour.
- **All eight ways round** (`-Y +X` and so on) end upright, with y counted from below as Radiance says. (KDE has the four that
  go by columns the other way up.)
- **Colours:** those a file names (`PRIMARIES=`) are brought to sRGB's; XYZ is too. A file that names none is taken for sRGB's.
- **`EXPOSURE=` changes nothing.** *Why:* it says what the pixels were multiplied by already, so that they look right.
- **A file cut short is shown as far as it goes;** the rest is black, and `complete` is false.
