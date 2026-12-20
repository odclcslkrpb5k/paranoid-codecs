# Dependencies

Every dependency is a review finding until it is justified here (TC-7). Codec crates have none
(docs/plan.md §2; tools/check-structure rule 5).

## Test-only crates

These are never linked into a consumer.

| Crate | Version | Used by | Why | Alternatives rejected |
|---|---|---|---|---|
| `proptest` | =1.12.0 | every crate's tests | Property tests for every parser (TS-16), as in Mainsheet and Cartouche. `default-features = false`, `std` only. | quickcheck: less control over shrinking |
| `libfuzzer-sys` | =0.4.13 | `fuzz/` (own workspace and lockfile) | cargo-fuzz's libFuzzer binding (TS-16); builds libFuzzer (C++) at build time, NCSA licence, a reviewed exception in deny.toml. Never shipped. | honggfuzz, afl.rs: the family standardised on cargo-fuzz |

## Tools in the dev image (`Dockerfile`)

Pinned as Mainsheet's are (base image by digest, apt snapshot, rustup and prebuilt tools by
sha256), plus `libjpeg-turbo-progs` (`cjpeg`, `djpeg`, `jpegtran`: the conformance reference and
the fixture encoder) and `valgrind` (instruction counts for the speed gate).
