# paranoid-png

PNG and APNG decoding for untrusted files, held to the Paranoid standard. The crate has no
`unsafe` code and no panic sites (docs/panic-sites.txt lists only std's growth code, never reached). It charges every unit of
work before doing it. Its only dependencies are `paranoid-inflate` and `paranoid-pixels` from
this workspace.

```rust
use paranoid_png::{Frames, Limits, decode, probe};

let info = probe(&bytes, Limits::default())?;      // size, colour type, ICC, EXIF, XMP, acTL...
let image = decode(&bytes, Limits::default())?;    // image.raster, image.complete
if info.animation.is_some() {
    let mut frames = Frames::new(&bytes, Limits::default())?;
    while let Some(frame) = frames.next_frame()? { /* frame.x, frame.y, dispose, blend */ }
}
```

## What it gives

- **`probe`.** It walks every chunk and checks every CRC. It returns:
  - the header, checked against the specification and the caller's limits;
  - transparency;
  - ICC (`iCCP`, inflated);
  - EXIF (`eXIf`);
  - XMP (`iTXt` with the keyword `XML:com.adobe.xmp`);
  - `gAMA`, `sRGB`, `cHRM`, `cICP`;
  - APNG's animation control.
- **`decode`.** It returns the image as libpng gives it with `png_set_expand` and
  `png_set_strip_16`:
  - palettes become RGB or RGBA;
  - grey below 8 bits is scaled to 8;
  - `tRNS` becomes an alpha channel;
  - 16-bit samples keep their high byte.

  For an APNG, it returns the default image.
- **`Frames`.** It gives an APNG's frames, each decoded the same way, with offset, delay, dispose
  and blend.

## Decisions

- **`Info::density` is `pHYs` as stated,** not dots an inch. *Why:* what follows from it, above all when no unit is stated, is for the format that places the picture.
- **libpng's output, sample for sample.** A conformance test holds this:
  - all 162 valid PngSuite images, which are committed and free for any use;
  - 1470 PNGs that the test writes, covering every colour type, depth, filter, interlace,
    transparency and chunk split.

  The reference is libpng 1.6.57 through `tools/reference/png-decode.c`, compiled by the test in
  the build image. *Why:* "correct" then means "what the reference decoder gives", checked on
  every gate run, and not merely what our own reading of the specification gives.
- **The expansion Cartouche asked for, and no options.** The output layout is the one Cartouche's
  wrapper requests today (`EXPAND | STRIP_16`). *Why:* that is the one consumer. Each
  option would be another path to test against libpng.
- **16 bits by a function of its own**, `decode_deep`: samples as they are stored, and those of other pictures made 16 bits.
  *Why:* paranoid-utils turns one file into another and loses nothing so; who shows pictures keeps one path, half as large in
  memory. Its test needs no libpng: what comes out is what was put in. An animation's frames have 8 bits.
- **APNG frames, not composition.** The crate gives each frame with its placement. Disposal and
  blending onto a canvas stay with the caller. *Why:* Cartouche already composes frames, and the
  policies differ between viewers (canvas growth, clamped delays). The `Dispose` field reports
  what the file says: "previous" on the first frame is left for the caller to read as
  "background".
- **`Frames` owns its data or borrows it (`Frames<D: AsRef<[u8]>>`).** What the walk found is
  kept as byte ranges into the data, not slices of it. *Why:* as for paranoid-gif. A viewer keeps
  an animation's frames in a `'static` box beside an `Arc<[u8]>` of the file. Borrowing from
  that would take self-referential `unsafe` code, and re-walking for each frame would be
  quadratic.
- **An invalid animation is no animation.** Bad sequence numbers, a frame outside the canvas, an
  unknown dispose or blend op, or a first frame that is not the canvas all mean
  `Info::animation` is `None` and `Frames::new` returns `Corrupt`. *Why:* browsers show the
  default image in that case, and the default image always decodes.
- **Damage is not all-or-nothing.** Data that ends early or holds a bad filter type decodes up to
  the break, and the rest is zero. Data that fails its CRC is decoded all the same: rows before
  the damage are right, rows after it may not be. Either way `Image::complete` is false. A wrong
  zlib checksum on whole data is not damage. An image of which no row decodes is an error.
  *Why:* the owner's rule (2026-12-21): parsing an image isn't all-or-nothing. Many PNGs hold all
  their data in one chunk, and dropping it for one bad byte lost the whole image. An error where
  nothing decodes lets a viewer say so, where a black picture would not.
- **libpng's chunk policies.**
  - A header, palette or image-data chunk failing its CRC is used as it stands, and the image is
    not complete. (libpng gives up, unless told otherwise, as browsers tell it.)
  - An ancillary chunk failing its CRC is passed over.
  - An unknown critical chunk is refused by name, and so is Apple's `CgBI`.
  - Chunks out of place or repeated are passed over, and the first one counts.

  *Why:* to agree with libpng where it has a policy. Tests in `tests/decode.rs` pin each case.
- **libpng's reading of what is out of range.**
  - The bits of a `tRNS` key above the image's depth are passed over.
  - Image data with no zlib header is an error, not raw deflate. (PDF readers
    accept raw deflate; paranoid-inflate leaves that to its caller.)
  - A `gAMA` or `sRGB` chunk of the wrong length, or an intent past 3, is passed over.

  *Why:* all three differed from libpng until 2026-12-21, and the first silently lost an image's
  transparency.
- **Work is charged before it is done.** A PNG's cost is known from its header and chunk lengths.
  So `decode` charges, before decoding anything:
  - the chunks walked;
  - the compressed bytes;
  - the bytes inflated and unfiltered;
  - the samples and pixels written;
  - a fixed cost per image or frame.

  It fails at once with `WorkLimit` if the allowance cannot pay. Deflate blocks are charged as
  they are read, by paranoid-inflate. An ancillary chunk is charged for the most it could inflate
  to (1032 times its size, capped at 16 MiB) before it is inflated. *Why:* a work allowance only
  bounds time if no input can buy work the meter does not count.
  - `tests/meter.rs` times every class of input in a release build: ordinary images, one-byte
    chunks, floods of empty deflate blocks and of ancillary chunks, metadata bombs, and 20 000
    one-pixel frames.
  - It requires all of them to cost about the same time per unit: within 16 times the cheapest,
    and none above 4 ns. The gate's "work meters" step runs it.
- **Memory is bounded by the limits.** Width, height and pixel count are checked before anything
  is allocated. Allocation is fallible (`try_reserve`). *Why:* the limits checked first are the
  bound. `try_reserve` only turns an impossible size into an error instead of an abort; under
  overcommit it is not a bound itself.
- **Image data's zlib checksum is not computed.** A wrong checksum on whole data is no damage
  here, so computing it buys nothing. The png crate skips it by default too. Metadata (ICC, XMP)
  is still verified: a profile that fails its checksum is left out. *Why:* the checksum pass was
  18% of a zlib-written screenshot's decode. A test pins each half of the policy.
- **Speed in safe Rust.** These choices are measured against the png crate on `tools/speed`
  fixtures (docs/plan.md §7a):
  - unfiltering is specialised on the pixel's size by a const generic, so the left and corner
    pixels stay in registers;
  - the Paeth predictor is `stb_image`'s form (the png crate's too): a threshold, a minimum and
    maximum, two comparisons and two conditional moves. Each byte's prediction waits on the one
    to its left, so the chain's length is a Paeth row's speed. No branches, because a photo's
    choices are unpredictable. A test checks all 2^24 inputs against the specification's form;
  - Paeth's left and corner pixels are kept as `[i16; B]` from pixel to pixel, as the png crate
    keeps them: no widening on the chain, and a pixel's lanes in step. On the bacon photo's
    unfiltering (all Paeth rows):

    | Pixel | Masks (before) | `stb_image`, `u8` state | `stb_image`, `i16` state (kept) |
    |---|---|---|---|
    | 1 byte | ~30 ms | ~16 | ~16 |
    | 2 bytes (16-bit grey) | ~55 | ~60 | ~7 |
    | 3 bytes | ~42 | ~14 | ~14 |
    | 4 bytes | ~14 | ~33 | ~12 |

  - the inflated data is reserved at its exact size;
  - samples whose output is a plain copy (8 bits) or a high byte (16 bits, no transparency key)
    skip the per-pixel path;
  - palette indices are looked up in a fixed 256-entry table, so a byte's index needs no bounds
    check, and rows that are not interlaced are written as whole fixed-size pixels;
  - pixels of 1, 2 or 4 bits (palettes, or grey with no key) expand through a table of each
    stored byte's 2, 4 or 8 output pixels, built once per image: one fixed-size copy per byte.
    Pillow writes screenshots of few colours this way, and a 4-bit one took 2.5 times the png
    crate's instructions before;
  - a non-interlaced image's output grows a row at a time, not zeroed in a pass of its own;
  - when the stored pixels are the output (8 bits, no palette, no transparency key, not
    interlaced: most photographs and screenshots), each row is unfiltered where it was inflated
    and moved down over the filter bytes, so the inflated data becomes the image. There is no
    second image-sized buffer to allocate, zero and fault in: that was about 19 ms of a 12 MP
    photograph on a Xeon, and more on Cartouche's laptop, where first touches cost more. The
    move is in pieces as long as the gap between source and destination, so no piece
    overwrites bytes not yet moved and no step can panic. 16-bit samples without a key are cut
    to their high byte the same way (2026-12-21): a 16-bit grey photo had twice the png crate's
    page faults. There the row above is read where it was inflated, which no output row reaches
    but the first, so the first row is unfiltered from a copy;
  - Sub and Average work out each pixel whole into an array and store it at once, as the png
    crate writes them. At 2-byte pixels, Average written byte by byte through iterators took
    about four times as long (a synthetic 16-bit grey, every row Average: 165 → 134 ms);
  - CRC-32 is sliced by 8;
  - pixels of a size fixed at compile time are unpacked with `as_chunks::<N>`, so no chunking
    can be asked for zero, and that path has no panic site.

  *Why:* `unsafe` SIMD is ruled out by the owner (docs/plan.md §7). Every gain has to come from
  code the compiler can check.
