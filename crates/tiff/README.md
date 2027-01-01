# paranoid-tiff

TIFF decoding for untrusted files, held to the Paranoid standard: classic TIFF and BigTIFF, either byte
order, strips and tiles. No `unsafe`; every limit is enforced and all work is metered. Its only
dependencies are this workspace's own decoders.

```rust
use paranoid_tiff::{Limits, decode, probe};

let info = probe(&bytes, Limits::default())?; // size, orientation, ICC, XMP
let image = decode(&bytes, Limits::default())?;
// image.raster: 8-bit samples; image.colour: Grey, Rgb or Cmyk; image.complete
```

## What it reads

| | |
|---|---|
| Compression | none, PackBits, LZW (the old kind too), deflate, CCITT (modified Huffman, Group 3, Group 4), JPEG |
| Pixels | grey and palette of 1, 2, 4, 8 and 16 bits; RGB, CMYK of 8 and 16; YCbCr of 8, subsampled or not |
| Alpha | associated or not; given back not multiplied in |
| Layout | samples together or in planes; differencing of 8 and 16 bits; either `FillOrder` |

Refused by name: old-style JPEG (compression 6), CIE Lab, signed and floating-point samples, samples of
other or different depths, inks other than CMYK.

## Decisions

- **`Info::resolution` is what the page states,** as fractions in its unit, and whether it states a unit. *Why:* readers differ in what no unit means, so the caller decides.
- **The first page that is not a reduced copy.** `NewSubfileType` bit 0 marks thumbnails, which some
  writers put first. *Why:* Cartouche shows one page; more can be offered when something needs them.
- **Plain samples, 8 bits each.** Grey counts black as 0 whatever the file does, palettes and YCbCr
  become RGB, associated alpha is divided out. CMYK stays CMYK. *Why:* the first are how the file is
  encoded; turning ink into light is colour management, which is the caller's.
- **The alpha of CMYK is beside the raster** (`Image::alpha`), not in it. *Why:* a raster has four samples a pixel at the most, and who shows CMYK without alpha need
  not change anything. Only a page that says so has it: a fifth sample of which nothing is said is more often a spot colour.
- **16 bits are rounded to 8**, not cut. *Why:* it is nearer, it is what Cartouche had, and what libtiff
  does for colour (for grey it cuts: one step apart at most).
- **16 bits by a function of its own**, `decode_deep`: samples as they are stored, white made 65535, multiplied alpha divided out; pages of
  other depths, and palettes, are made 16 bits from 8. *Why:* paranoid-utils turns one file into another and loses nothing so.
- **Exif is given as a small TIFF file** (`exif`), made here: a TIFF's own directories say where things are in the whole file, so they
  are no use without it, while in JPEG and PNG Exif is such a small file. It has what the page says of maker, time and which way up, its
  directories of Exif, GPS and other files, and nothing of how pixels are stored. A maker's note is copied as it is.
- **libtiff's pixels.** `tests/conformance.rs` has libtiff 4.7.0 (`tools/reference/tiff.c`) write pages
  in 25 kinds of pixel, every compression, byte order, cut and option, and decodes them to the samples it
  was given; where libtiff can show the page, both show the same. JPEG pages are equal exactly. Two
  mistakes of libtiff's own are named there and in `tests/decode.rs`, and left out.
- **Rows are copied, not samples placed,** where the samples lie as the image's do, which is nearly
  always; uncompressed ones straight from the file. *Why:* placing them one at a time made an
  uncompressed page take 4 times the instructions (docs/speed.txt).
- **A sample said to be something else is not alpha.** `ExtraSamples` 0 is a mask or a spot colour, and is
  left out; without the tag, a fourth sample beside RGB is taken for alpha. *Why:* a mask read as alpha
  hides the picture.
- **Damage costs a strip or tile, not the image.** Each is coded alone: a damaged one keeps the rows
  before the damage, and `complete` is false. A page of which none gives anything is an error. *Why:* the
  owner's rule (2026-12-21): parsing an image isn't all-or-nothing.
- **Deflate's checksum is verified**, unlike PNG's. *Why:* PNG has a checksum of its own for each chunk;
  in TIFF this is the only sign that data still making sense is damaged.
- **Bytes are charged every time they are read.** *Why:* a million strips may all name the same bytes.
  Counts and offsets are bounded by the file's length before they are used, a chain of pages ends after
  4096, and a tile is held to the image's limits: it may be far larger than the page.
