# Dependencies

Every dependency is a review finding until it is justified here (TC-7). Codec crates have none
(docs/plan.md §2; tools/check-structure rule 5).

## Test-only crates

These are never linked into a consumer.

| Crate | Version | Used by | Why | Alternatives rejected |
|---|---|---|---|---|
| `proptest` | =1.12.0 | every crate's tests | Property tests for every parser (TS-16), as in Mainsheet and Cartouche. `default-features = false`, `std` only. | quickcheck: less control over shrinking |
| `jpeg-decoder` | =0.3.2 | `crates/bench` only (the speed comparison) | The decoder Cartouche uses today, at Cartouche's pin, default features off, in its scalar build (`platform_independent`: no `unsafe` SIMD, like ours); its instruction counts are the bar for Cartouche adopting ours (docs/plan.md §7). Never a codec crate's dependency (tools/check-structure rule 5). MIT/Apache-2.0. | Cartouche's recorded figures: counted another way (perf), on other builds |
| `tiff` | =0.11.3 | `crates/bench` only (the speed comparison) | The TIFF decoder Cartouche used before paranoid-tiff, at its pin, with `deflate` and `lzw` only; its encoder writes the TIFF fixtures. It brings `half`, `zerocopy` and `quick-error`; none reaches a codec crate (tools/check-structure rule 5). MIT. | Cartouche's recorded figures: as for `jpeg-decoder` |
| `libfuzzer-sys` | =0.4.13 | `fuzz/` (own workspace and lockfile) | cargo-fuzz's libFuzzer binding (TS-16); builds libFuzzer (C++) at build time, NCSA licence, a reviewed exception in deny.toml. Never shipped. | honggfuzz, afl.rs: the family standardised on cargo-fuzz |

## Tools in the dev image (`Dockerfile`)

The build image also holds HarfBuzz's `hb-shape`, which tests compare paranoid-font's shaping with.

Pinned as Mainsheet's are (base image by digest, apt snapshot, rustup and prebuilt tools by
sha256), plus `libjpeg-turbo-progs` (`cjpeg`, `djpeg`, `jpegtran`: the conformance reference and
the fixture encoder), `valgrind` (instruction counts for the speed gate), and `libpng-dev`,
`libgif-dev`, `libtiff-dev` and `libexpat1-dev`: libpng 1.6.57, giflib 5.2.2, libtiff 4.7.0 and expat 2.7.4, which the XML, PNG, GIF,
CCITT and TIFF conformance tests compile `tools/reference/*.c` against, the reference decoders run only on images the tests write and on
committed fixtures.
