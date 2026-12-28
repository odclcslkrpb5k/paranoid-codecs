# paranoid-jpeg

A JPEG decoder for untrusted files, held to the Paranoid standard. It has no `unsafe` code and no
panic sites. Every limit is enforced before allocating, and every unit of work is metered. Its
only dependency is `paranoid-pixels` from this workspace. Mainsheet uses it for `DCTDecode`, and
Cartouche has adopted it.

```rust
use paranoid_jpeg::{Limits, Scale, Transform, decode_metered, probe};

let info = probe(&bytes, Limits::default())?;          // size, components, EXIF, XMP, ICC
let scale = Scale::covering((info.width, info.height), 1916, 1008);
let mut work = 0;
let image = decode_metered(&bytes, scale, Transform::Auto, false, Limits::default(), &mut work)?;
```

## What it gives

- **`probe`.** It reads the markers up to the first scan:
  - size, components and sampling, and whether the image is progressive;
  - the Adobe transform flag and JFIF;
  - EXIF (TIFF data), XMP, and ICC (reassembled from its APP2 chunks).

  It refuses arithmetic coding, lossless and hierarchical JPEG, and 12-bit samples, each by name.
- **`decode` / `decode_metered`.** These decode sequential and progressive Huffman JPEG at an
  explicit `Scale`: 1/8, 1/4, 1/2 or 1/1. The output is `ceil(side × eighths / 8)` on each axis.
  `Transform` decides colour conversion:
  - none;
  - as the markers say;
  - forced, as PDF's `/ColorTransform 1` requires.

## Decisions

- **`Info::density` is what JFIF states,** in its unit, not dots an inch. *Why:* EXIF may state another, and which goes first is for the caller, as formats differ.
- **libjpeg-turbo's output, sample for sample.** The decoder reproduces its integer arithmetic:
  - its accurate integer IDCT at full scale, and its reduced IDCTs at 1/2, 1/4 and 1/8;
  - its choice of each component's IDCT size;
  - its fancy upsampling above 1/8 scale;
  - its YCbCr tables.

  The conformance test compares `djpeg` (libjpeg-turbo 2.1.5, the build image's) on every
  configuration that matters (19 configurations × 4 scales), and every sample must be equal.
  *Why:* both of Mainsheet's reference renderers decode with this libjpeg-turbo. Exactness turns
  "close enough" into a test that can fail. Cartouche's old decoder needed a tolerance of 4.
- **Scaled decoding in the DCT domain.** A smaller scale runs a smaller IDCT per block and never
  makes the full image. *Why:* viewers rarely show a photo at full size. Decoding at 1/2 or 1/4
  is where this decoder beats even the SIMD jpeg-decoder.
- **Damaged or truncated data is not an error, once a scan has begun.** The image comes back as far
  as it decodes, and `Image::complete` is false.
  - Inside a scan, damage is read as libjpeg reads it: a bad code is a zero, blocks past the data
    are mid-grey, and decoding takes hold again at the next restart marker, placed by its number.
  - A later segment that is damaged costs only itself. (libjpeg gives up there.)
  - A frame header, first scan header or table that cannot be used is still an error: there is
    nothing to show. So are the limits, the work allowance and memory, as always.
  - `complete` cannot promise to notice damage: changed bytes often still make codes.

  *Why:* the owner's rule (2026-12-21): parsing an image isn't all-or-nothing. Both consumers show
  what decoded and say it is damaged. libjpeg's own recovery is the one to follow because it can
  be tested: `tests/conformance.rs` corrupts 600 files, and every image djpeg gives for one is
  ours exactly, but for three that lost a whole progressive scan, whose blocks libjpeg smooths.
- **Damaged data buys no work.** Blocks are charged by the scan's header, whatever its data does, and
  each byte is looked at a fixed number of times. *Why:* the first version of the recovery read a
  run of 0xFF again at every restart, 800 times what it charged. `tests/meter.rs` times floods of
  bad codes, markers and fill in the gate, and found it.
- **Every step of work is metered (`Limits::max_work`, about a nanosecond a unit).** Each step is
  charged before it is taken:
  - bytes walked;
  - Huffman tables built;
  - blocks visited by each scan, by kind and scale;
  - inverse DCTs;
  - output samples.

  `decode_metered` reports the work even when the decode fails.
  - *Why:* two independent reviews found JPEGs that cost far more than their size. Examples:
    thousands of tiny progressive scans each revisiting every block, floods of Huffman table
    segments, and a decode that fails only after all its work.
  - A per-scan visit meter catches the first two. Reporting work on failure catches the third.
- **Fallible allocation, everywhere.** Every buffer is reserved with `try_reserve`
  (`Error::OutOfMemory`): planes, coefficients, output, metadata, Huffman tables. The limits
  checked before allocating are the bound. *Why:* an abort in a codec takes its process down.
  Until 2026-12-21 the output and the ICC profile were not, and a 1.8 KB file aborted a process
  under a memory cap. `docs/panic-sites.txt` now lists every place a failed allocation could
  abort, and `tests/memory.rs` decodes under every cap from too little to enough. The exception is
  the few small records std makes for each thread, with `threads` only: room for them is tried
  before any thread is started.
- **libjpeg's reading of markers that disagree.**
  - A sequential scan has all 64 coefficients, whatever its header says of them (0..0 in a file of pdf.js's tests), and
    the picture is whole.
  - A component keeps the quantisation table in force when its first scan began, whatever a later
    segment puts in that slot.
  - Three components are YCbCr if there is a JFIF segment (of 14 bytes or more), whatever Adobe's
    flag says. Four are YCCK for any Adobe flag but 0.

  *Why:* sample-for-sample equality has to hold for valid but unusual files too, and `cjpeg` alone
  never writes them. The conformance test alters its files to make each case.
- **Threads only when the caller asks.** The `threads` feature is off by default and is used
  through `decode_metered_threads`.
  - It uses `std::thread::scope` only, in `src/parallel.rs`; clippy refuses it anywhere else.
  - The work split is upsampling and colour conversion in bands of rows, plus a progressive
    image's inverse DCTs.
  - A sequential image's output buffer is cleared beside its entropy decoding (24 MP at full
    scale: 147 ms, against 173 with it cleared afterwards). A progressive one's is cleared after
    its coefficients are freed, so that peak memory does not rise.
  - Entropy decoding stays on the caller's thread. Sequential IDCTs stay serial: deferring them
    measured slower.
  - If there is no room for the threads, or the system refuses one, the work runs on the
    caller's thread instead.
  - `tests/threads.rs` requires output and reported work equal to the single-threaded decode.

  *Why:* the owner's rule (docs/plan.md §3). A sandbox justifies "never unless asked", not
  "never". Mainsheet's render helper may create no threads and refuses the feature in its
  structure check.
- **Speed without `unsafe`.** These come from the C1 tuning (docs/speed.txt):
  - Huffman lookahead tables;
  - progressive AC refinement tuned;
  - AC scans skipped where every component decodes 1×1.

  The comparison is against jpeg-decoder's scalar build (`platform_independent`). Ours takes
  0.24–0.82× its instructions on every fixture and scale. *Why:* jpeg-decoder's default build
  owes its speed to `unsafe` SIMD, and the owner chose not to trade safety for that. Like is
  compared with like. The gate fails if any row gets more than 1% slower.
