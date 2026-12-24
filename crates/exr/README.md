# paranoid-exr

OpenEXR pictures, for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and no panic sites of its
own. It charges every unit of work before doing it. Its only dependencies are `paranoid-inflate` and `paranoid-pixels` from
this workspace.

```rust
use paranoid_exr::{Limits, Look, decode, decode_light, decode_metered, probe};

let info = probe(&bytes, Limits::default())?;               // size, alpha, how many parts, from the header alone
let image = decode(&bytes, Limits::default())?;             // image.raster (RGB or RGBA, 8 bits), image.complete
let look = Look { exposure: 1.0, soft: true };              // twice as bright, with something to be seen in bright places
let image = decode_metered(&bytes, look, Limits::default(), &mut work)?;
let (light, complete) = decode_light(&bytes, Limits::default())?;   // the light itself, as floats: 1 is white
```

It reads rows and tiles, one part or many, halves, floats and whole numbers, colours at fewer places than how light they are,
and all packings but JPEG 2000 (new in OpenEXR 3.4): runs, zip, PIZ, PXR24, B44, B44A, DWAA, DWAB.

## Decisions

- **Which picture:** the first part that has R, G, B or Y with no layer's name before them; else the first part with a layer
  that has them, and its first such layer; else the first channel there is, as grey (depth, a mask). Of pictures in several
  sizes the largest is shown.
- **Alpha is straight.** Files have colours as much as is seen of them, and that is taken out again. A colour where alpha is 0
  stays as it is.
- **What is to be seen (`displayWindow`) is what is shown,** with nothing where the file has no pixels. If that window has none of
  its pixels, or is larger than the limits, all there are are shown.
- **Colours of other primaries are brought to sRGB's,** and grey stays grey. Where a file's colours are X, Y and Z, white is what
  it says. *Why:* OpenEXR's own four test files of this are then the same picture.
- **Light brighter than white is white, unless asked otherwise** (`Look`, in paranoid-pixels). What is no number is nothing.
- **Colours stored at fewer places are spread evenly between them;** OpenEXR has a longer wave for it, with about 1 in 100
  between the two.
- **A list of places that is lost is made again** by going from piece to piece, so a file whose writer never finished is shown.
- **Pixels of many depths ("deep") are not read:** they are for putting films together.
- **Checked against** OpenEXR 3.1 itself, all packings to the last bit but DWA, whose last bits differ from one computer to the
  next there too (`tests/conformance.rs`); and on 2026-12-24 its 97 example files, and 42 others.
