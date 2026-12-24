# paranoid-codecs-bench

The speed comparison's harness: one decode of one file by one decoder, run by `tools/speed`
under valgrind's callgrind. It also writes the synthetic fixtures. It is never shipped and never
a dependency of a codec crate.

```text
paranoid-codecs-bench decode <ours|jdec> <1|2|4|8> FILE   a JPEG at a DCT scale
paranoid-codecs-bench png <ours|crate> FILE               a PNG, expanded as Cartouche asks
paranoid-codecs-bench gif <ours|crate> FILE               every GIF frame, as RGBA
paranoid-codecs-bench avif ours FILE                      an AVIF picture to show
paranoid-codecs-bench synthetic W H SEED                  a photo-like PPM
paranoid-codecs-bench png-fixture KIND W H SEED           a PNG (rgb, rgba, grey, grey16, palette,
                                                          screenshot, screenshot-palette,
                                                          screenshot-palette4)
paranoid-codecs-bench gif-fixture KIND W H SEED           a GIF (photo, screenshot, animation)
paranoid-codecs-bench png-from-pnm FILE                   a PNG of an 8-bit PPM or PGM
```

## Decisions

- **Compare with what the consumer uses, as it uses it.** For JPEG the comparison is
  jpeg-decoder 0.3.2. For PNG and GIF it is png 0.18.1 (`EXPAND | STRIP_16`) and gif 0.14.2
  (RGBA): Cartouche's pins and calls. *Why:* the question is whether Cartouche should switch. A
  comparison against anything else answers a different question.
- **jpeg-decoder in its scalar build (`platform_independent`).** *Why:* its default build runs
  hand-written `unsafe` SIMD. The owner decided (2026-12-20) not to trade safety for speed, so
  ours is compared like with like: both safe.
- **Instructions, counted by callgrind, one decode per process.** *Why:* instruction counts are
  exact and repeatable in a container with no perf access, so a gate can fail on a 1% regression.
  Wall time varies with the machine; Cartouche measures that on its own.
- **Fixtures are made, not downloaded.** The photo-like images are seeded plasma plus noise, as
  Cartouche's M0b fixtures are. The JPEGs are encoded by `cjpeg` at quality 90, 4:2:0. The PNG
  and GIF fixtures are written by the png and gif crates' own encoders (png's default `Balanced`
  compression and adaptive filters). The screenshots are flat panels with text-like strokes.
  *Why:* fixtures made deterministically from a seed need no download and no licence, and they
  cover the shapes that matter: photographic noise, long runs, and palettes.
  - Cartouche's own fixtures are written by Pillow (zlib, mostly Paeth), and there our PNG ratio
    was worse.
  - The exception is one real photograph: `photo-bacon-rgb` and `photo-bacon-grey` are the
    owner's bacon photo (already a JPEG fixture), decoded by `djpeg` and written by the png
    crate's encoder (`png-from-pnm`). *Why:* on a real photo an encoder's adaptive filters choose
    mostly Paeth, and the synthetic photos do not. A slow Paeth went unseen until Cartouche's
    photographs showed it (2026-12-21); these rows keep it in the gate.
- **Lint exceptions are wider than in the codecs.** It may index, do arithmetic and use `as` in
  fixture generation, under one `#[expect]` with a reason. *Why:* a mistake here makes a wrong
  fixture, not a hazard. The harness never sees untrusted input.
