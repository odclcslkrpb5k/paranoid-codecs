# paranoid-avif

AVIF pictures, for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no panic sites of its own.
It charges all work before doing it. It depends on `paranoid-av1`, which reads the frames, and `paranoid-pixels`, both of this
workspace.

```rust
use paranoid_avif::{Limits, Look, Way, decode, decode_light, decode_metered, probe, profile};

let info = probe(&bytes, Limits::default())?;          // size as shown, depth, grey, alpha, colours, whether it is HDR
let image = decode(&bytes, Limits::default())?;        // image.raster: grey or RGB, straight alpha last; image.missing
let icc = profile(&bytes, Limits::default())?;         // if there is one, decode gives colours as they are stored
let image = decode_metered(&bytes, Way::Stored, Limits::default(), &mut work)?;   // never made sRGB
let (light, missing) =  decode_light(&bytes, Limits::default())?;                 // as floats: 1 is the white of a page
```

It reads frames and grids of them, with alpha for all or for each; 8, 10 and 12 bits; every layout of colours; data in one part
or many. It cuts, turns and mirrors a picture as the file says, so an Exif orientation is not to be applied again.

## Decisions

- **Colours are made sRGB** where the file says by numbers that they are others (Display P3, BT.2020...), unless it has an ICC
  profile: then they are as stored, for who reads the profile. Films' ways of storing light (BT.709's) are taken for sRGB's, as
  browsers do.
- **HDR (PQ and HLG):** the white of a page is 203 candelas a square metre (BT.2408), HLG is as on a screen of 1000. What is brighter
  is made darker by degrees; `Way::Shown` takes another look, `decode_light` gives all.
- **Colours stored for fewer places than pixels** are between the nearest, as in libavif's own way (its faster one is less exact).
- **What is damaged or missing is grey,** in a frame or a grid. Alpha that cannot be read is left out: all is seen.
- **A grid is no larger than its frames fill,** whatever it says; of a layered one the first layers may be smaller than the rest.
- **`missing` says why a picture is not whole:** `damaged`; `limited`, where a sharper picture is over the limits; or `left_out`, where
  the file may be sound but has something that is not known here, or is in layers of which only the first is shown (unless the
  file says that is the one that is meant).
- **A file with no picture named, or none that can be read,** shows the first item that is one.
- **Not read yet:** the sharper layers of a layered picture (the first is shown), and films, of which the picture with them is.
  Not used: gain maps, depth, thumbnails.
- **BT.2020's constant luminance** (one sample file) is taken for the usual kind.
- **Checked against** libavif 1.3.0 (`tests/conformance.rs`): within 1 of 255. On 2026-12-24 also on 392 sample files of libavif, Netflix,
  Microsoft and Link-U: all open, of those both read in full all are within 1, and 74 more open that libavif refuses.
