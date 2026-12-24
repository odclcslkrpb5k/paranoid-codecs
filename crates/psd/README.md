# paranoid-psd

Photoshop's files (PSD, and PSB for large ones), for untrusted files, held to the Paranoid standard. The crate has no `unsafe`
code and no panic sites of its own. It charges every unit of work before doing it. Its only dependency is
`paranoid-pixels` from this workspace.

```rust
use paranoid_psd::{Limits, decode, probe, thumbnail};

let info = probe(&bytes, Limits::default())?;    // size, colour mode, depth, alpha, colour profile
let image = decode(&bytes, Limits::default())?;  // image.raster (grey or RGB, with alpha or not), image.complete
let small = thumbnail(&bytes);                   // a JPEG, if there is one
```

Photoshop puts the picture of all layers together at the end of a file, for others to show, and that is what this gives.
**The layers are not read.**

It reads black and white, grey, duotone, palettes, RGB, CMYK, Lab and inks of other kinds; 1, 8, 16 and 32 bits; packed or not.

## Decisions

- **A file saved without that picture says so:** `Error::NoPicture`. (Photoshop asks whether to "maximize compatibility"; what
  it leaves in its place otherwise is blank.) `thumbnail` may have a small one.
- **A channel after the colours is alpha only when the file says it is,** by a number of layers less than nothing. *Why:* others
  are selections someone kept, which hide nothing.
- **The white that Photoshop mixes with colours that may be seen through is taken out again.**
- **Colours without a profile:** inks as browsers have them, each by black; 32 bits are light, and what is brighter than white is
  white; Lab goes to sRGB. A profile is given with `probe`, for the caller to use.
- **A file cut short is shown as far as it goes.** Channels come one after the other, so where greens and blues are not there
  they are as the reds: grey, and not in the wrong colours.
- **Checked against** `stb_image` where it reads the same (`tests/conformance.rs`); all 679 files of psd-tools' tests were gone
  through by hand on 2026-12-24.
