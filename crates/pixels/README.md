# paranoid-pixels

The raster type the codecs return, and the 2×2 halving and mip pyramid that viewers shrink
rasters with. It has no dependencies and no `unsafe` code.

```rust
use paranoid_pixels::{Channels, Pyramid, Raster, Size};

let raster = Raster::new(size, Channels::RGB, samples)?;   // refuses a wrong length
let pyramid = Pyramid::new(raster);                        // halvings built when first asked for
```

Pictures of light (HDR, EXR) are a `Light`: floats, where 1 is white and there may be more. `Light::raster` makes a picture to
show, brighter or darker (`Look::exposure`), and with something to be seen in bright places if wanted (`Look::soft`).

## Decisions

- **Light brighter than white is white, unless the caller asks otherwise.** *Why:* that is what others show, and what a file's
  maker sees. `Look::soft` leaves all up to half of white as it is and never gets to white, by one number for all three
  colours, so that a flame stays orange.
- **Colours of other primaries are brought to sRGB's with white staying white** (Bradford). Numbers that are no colours
  change nothing.

- **A `Raster` always holds exactly `width × height × components` bytes.** `Raster::new` refuses
  anything else (`Error::WrongLength`, `Error::TooLarge`). *Why:* every reader of a raster can
  then index rows and pixels without meeting a short buffer. The check happens once, where the
  raster is made, not in every consumer.
- **One to four 8-bit components, the last optionally alpha (`Channels`).** What the components
  mean (grey, RGB, CMYK, YCbCr) is the producing codec's to say. *Why:* the layout is shared, but
  colour meaning differs by codec. A JPEG may be YCbCr or CMYK; PDF needs raw components. A
  colour-space enum here would be wrong for someone.
- **`Debug` summarises the samples.** It prints the byte count, not the bytes. *Why:* a raster
  can be hundreds of megabytes, and a debug print must not be.
- **The pyramid is copied from Cartouche and generalised.** It was copied at 7f3fd79
  (docs/provenance.md). It now handles 1 to 4 components with optional alpha, not RGB and RGBA
  only, and `halve` is public. *Why:* Cartouche measured it (a 35% view of a 24 MP image
  resamples about 6 MP, not 24), and sharing it here means one tested copy.
- **Halving averages with rounding, and weights colour by alpha.** Odd edges are averaged with
  themselves. *Why:* without alpha weighting, the colour of transparent pixels bleeds into their
  neighbours when shrunk. The test `a_transparent_pixels_colour_never_bleeds`, and its plant,
  hold it.
- **Levels are made when first asked for, and always cover the base.** Halving rounds up. *Why:*
  a viewer asks only for the level its zoom needs. A level smaller than the base would lose its
  last row or column.
