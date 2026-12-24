# paranoid-raw

The pictures in camera raw files, for untrusted files, held to the Paranoid standard. The crate has no `unsafe` code and
no panic sites of its own. It charges every unit of work before doing it. Its only dependencies are `paranoid-jpeg` and
`paranoid-pixels` from this workspace.

```rust
use paranoid_raw::{Limits, decode, probe};

let info = probe(&bytes, Limits::default())?;          // every preview, the largest first; how it is to be turned
let jpeg = info.previews[0].jpeg(&bytes);              // one as it is, for a JPEG decoder of your own
let image = decode(&bytes, None, Limits::default())?;  // or decoded: image.raster, image.complete, image.orientation
```

A raw file holds what the sensor saw. Turning that into a picture is a developer's work, and is **not done here**: what is
shown is the JPEG the camera put in beside it, which most cameras since 2008 or so make as large as the photograph.

## What it reads

Canon CR2, CR3 and CRW, Nikon NEF and NRW, Sony ARW and SR2, Olympus ORF, Panasonic RW2 (and Leica's RWL), Pentax PEF,
Samsung SRW, Fujifilm RAF, and DNG.

## Decisions

- **A TIFF is raw when it says so:** by a sensor's colours, a maker's way of packing them, a DNG's version. *Why:* `NotRaw`
  then leaves all others to a TIFF decoder.
- **By structure first, then by a search.** Where the structure gives nothing 1000 pixels long the whole file is searched for
  JPEGs. *Why:* Olympus and others keep the large one in places of their own that no document names; and a file whose
  structure is damaged still has its picture.
- **What sensors saw is not taken for a picture,** though it may be a JPEG too: a lossless one, which is passed over.
- **Previews that are not JPEG are left:** `NoPreview`. Some older DNG files have a small one as a plain TIFF picture, which
  a TIFF decoder shows.
- **The picture is given as it is stored,** with `orientation` for the caller to turn it by: what the file says, or
  else what the preview's EXIF says.
- **Checked against** seven cameras' files (public domain, raw.pixls.us) for where their previews are and `djpeg`'s pixels
  of them. Of 32 looked at on 2026-12-24, 25 have a preview, and the one given is the largest JPEG there is in each.
