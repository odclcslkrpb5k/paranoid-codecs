# paranoid-codecs: plan

Image codecs for the family of viewers (Mainsheet, Cartouche), written to the Paranoid standard
(paranoid-typescript and its Rust appendix). Agreed between the Mainsheet and Cartouche sessions
and approved by the owner on 2026-12-20.

## 1. Purpose and consumers

A codec reads hostile bytes. Every crate here is held to the bar Mainsheet holds its document
code to: no `unsafe`, no panics (by lint and by a reviewed inventory of what std can still panic
on), every length checked, every limit enforced before allocating, fuzzed, mutation-tested, and
checked against an independent reference decoder.

- **Mainsheet** (PDF viewer) uses `paranoid-jpeg` for `DCTDecode` images from milestone M5,
  through its own adapter (PDF's `/Decode`, `/ColorTransform`, truncated streams).
- **Cartouche** (image viewer) may adopt `paranoid-jpeg` in place of `jpeg-decoder` once it
  passes Cartouche's instruction-count benchmark (§7) on every fixture. For Cartouche that is a
  speed and quality choice: its decoders already run in a contained helper process. Until then
  Cartouche keeps its own copy of the halving code (§6) and takes no dependency on this repo.

Both consume this repo as a git dependency pinned by commit.

## 2. Stack

- Rust, edition 2024. **rust-version 1.99** (toolchain 1.99.1): the lower of the consumers'
  pins, so every crate builds for both (Cartouche 1.99.1, Mainsheet 1.100.1).
- **No dependencies** in codec crates: their normal dependency tree holds crates of this
  workspace only (tools/check-structure, rule 5). Test-only crates (proptest) and the fuzz crate
  (libfuzzer-sys) are the exceptions, never linked into a consumer. The benchmark harness (§7)
  will add `jpeg-decoder` as a bench-only dependency, outside the codec crates.
- MIT licence.

## 3. Rules

The Paranoid Rust appendix, as Mainsheet applies it (`Cargo.toml` `[workspace.lints]`):
clippy pedantic; `unwrap`, `expect`, `panic`, indexing and slicing, `as` conversions,
arithmetic with side effects, wildcard enum matches denied; exceptions only as
`#[expect(lint, reason = "...")]`. `unsafe_code` is denied with no exception at all. Every
codec crate root starts with the no-panic block (`tools/no-panic-block.rs`). `crates/lint-canary`
proves each configured lint still fires.

`clippy.toml` bans what a codec must not reach for: ambient input and output, randomness
(`HashMap`'s `RandomState`), clocks and threads. A codec is a pure function of the bytes it is
given; its consumers run it in sandboxes where those calls are refused.

**Threads, only when the caller asks (owner, 2026-12-20).** A codec creates no thread unless its
caller enables the `threads` cargo feature (off by default) and calls a `_threads` entry point.
Then only `std::thread::scope`, only in `crates/jpeg/src/parallel.rs` (clippy refuses it
anywhere else), splitting work that is independent by construction: bands of output rows
(upsampling, colour conversion) and of a progressive image's blocks (inverse DCTs). Entropy
decoding stays on the caller's thread. The output and the reported work must equal the
single-threaded decode's: `tests/threads.rs` checks every kind of image at every scale on one
to five threads, damaged data included, and the gate runs it. The reason for the old blanket
ban, a sandboxed consumer, justifies "never unless asked", not "never": Mainsheet's render
helper may create no thread at all, never enables the feature, and its structure check refuses
it. Measured with four threads (2026-12-20): baseline at half scale 75 → 69 ms (12 MP), full
scale 147 → 119 ms; deferring a sequential image's inverse DCTs as well cost more in memory
traffic than it saved (74 → 89 ms at half scale) and was dropped.

## 4. Crates

### 4.1 paranoid-pixels

`Raster`: 8-bit samples, 1 to 4 interleaved components, the last optionally alpha, whose length
is always exactly width × height × components. `halve` (a 2×2 box filter, alpha-weighted, odd
edges averaged with themselves) and `Pyramid` (levels made on demand; the smallest that covers a
target), copied from Cartouche (§6).

### 4.1a paranoid-inflate and paranoid-lzw (moved from Mainsheet, 2026-12-20)

The building blocks for PNG, GIF and TIFF here, and Mainsheet's `FlateDecode` and `LZWDecode`
(owner, 2026-12-20: the order that serves both consumers). `inflate`/`zlib`: output capped by
the caller's limit, everything before a break kept, the reason given, memory reserved
fallibly; its work is linear in input and output (a 512-entry fast table, fixed-cost table
builds). `paranoid-lzw::decode` with a `Variant`: PDF and TIFF (most significant bit first,
8-bit literals, early change by parameter) and GIF (least significant bit first, 2 to 8 literal
bits, no early change); a full table stays at 12 bits until cleared; chains longer than the
table (a cycle) are refused. Tests: `inflate`'s edge cases and a differential property test
against `miniz_oxide` (test-only); `lzw`'s round trips through a reference encoder in every
variant, the PDF specification's example and a GIF tutorial's frame (independent data for the
GIF variant). Both fuzzed.

### 4.2 paranoid-jpeg

- `probe`: the markers up to the first scan. Size, components, sampling, progressive or not,
  the Adobe transform flag, JFIF, raw EXIF (TIFF data), ICC reassembled from its APP2 chunks.
  Refuses arithmetic coding, lossless, hierarchical and 12-bit JPEG by name.
- `decode`: sequential and progressive Huffman JPEG at an explicit `Scale` (1/8, 1/4, 1/2, 1/1),
  output `ceil(side × eighths / 8)`. Sequential blocks go straight through the scaled IDCT into
  their component planes; progressive coefficients are kept until every scan is read.
  `Transform` says whether to convert (none, as the markers say, or forced as PDF's
  `/ColorTransform 1` requires). Truncated data decodes to where it ends, mid-grey beyond, and
  says so (`Image::complete`).
- **Output equal to libjpeg-turbo's**, sample for sample: its accurate integer IDCT
  (`jidctint.c`) at full scale, its reduced IDCTs (`jidctred.c`) at 1/2, 1/4, 1/8, its choice of
  each component's IDCT size (chroma kept larger instead of upsampled), its upsampling
  (`jdsample.c`: the fancy h2v1, h1v2, h2v2 filters above 1/8 scale, replication otherwise), and
  its YCbCr conversion tables (`jdcolor.c`). This is our own code computing the same integers;
  the algorithms are the Independent JPEG Group's (THIRD-PARTY-NOTICES.md).

## 5. Gate

`./check`, in the pinned Docker image (`./dev`): structure, hidden characters, secrets,
shellcheck, plants still apply, format, clippy, lint canary, cargo-deny over the whole graph,
panic sites (reviewed inventory, `docs/panic-sites.txt`), tests with a per-binary floor, release
build, fuzz crate check. It stamps the tree; `.githooks/pre-push` refuses an unstamped tip.
`tools/prove-checks` plants one bug per control and checks the gate fails at that step.

Conformance runs as a test (`crates/jpeg/tests/conformance.rs`): synthetic images encoded by
`cjpeg` in every configuration that matters (each sampling layout, progressive, restart
intervals, greyscale, stored RGB, optimised tables, tiny and odd sizes) and decoded by `djpeg`
and by us at all four scales must agree in every sample. The reference tools run only on images
the test makes, never on untrusted input.

Fuzzing: `fuzz/` (cargo-fuzz on the pinned nightly), seeds in `fuzz/seeds/<target>`.
Mutation testing: `./dev tools/mutants`.

## 6. Copied code

Code copied from another repository says so in its first line, naming the repository and the
full commit, and is listed in `docs/provenance.md` with what was changed (tools/check-structure,
rule 9).

## 7. Speed (next)

Cartouche's adoption bar: no more instructions than `jpeg-decoder` 0.3.2 (default features off,
`platform_independent` on) on every fixture, baseline and progressive, at the scale Cartouche would choose. The harness will
count instructions with valgrind's callgrind (exact, and available in the container without perf
access), on fixtures made the way Cartouche's M0b ones were (4:2:0, quality 90, plasma plus
noise; the generator refuses anything not 4:2:0), measuring the decode alone at each scale and
one end-to-end fit to 1916×1008. Its baseline is committed, and the gate fails on a regression.
Known headroom (Cartouche's M0b profile of jpeg-decoder): baseline decoding is ~70% Huffman,
progressive ~49% AC refinement; libjpeg-turbo needs 1.5–1.9× fewer instructions.

The comparison is against jpeg-decoder's scalar build, which has no `unsafe` code. Its default
build runs hand-written SSSE3 or NEON SIMD (`unsafe`) for the 8×8 IDCT and colour conversion.
Matching that build would need `unsafe` code here. The owner decided (2026-12-20) not to trade
safety for speed: paranoid-codecs stays free of `unsafe`, and its bar is the like-for-like build.

## 8. Milestones

| | Milestone | State |
|---|---|---|
| C0 | Repository, gate, `paranoid-pixels`, `paranoid-jpeg` decoding equal to libjpeg-turbo | in progress |
| C1 | Speed harness and gate against jpeg-decoder (§7); Huffman lookahead and AC refinement tuned | done: fewer instructions than jpeg-decoder's scalar build on every fixture and scale (0.24–0.82×, docs/speed.txt) |
| C2 | Mainsheet adopts `paranoid-jpeg` (its M5) | |
| C3 | Cartouche's adoption decision, on the C1 numbers | measured by Cartouche with threads: meets its bar; the owner's call |
| C4 | `paranoid-inflate` and `paranoid-lzw` from Mainsheet; Mainsheet uses them | in progress |
| C5 | PNG and GIF, equal to libpng and giflib (Cartouche's first) | |
