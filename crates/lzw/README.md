# paranoid-lzw

LZW for PDF, TIFF and GIF, for untrusted data, held to the Paranoid standard. The crate has no
dependencies, no `unsafe` code and no panic sites. It is used by paranoid-gif and by Mainsheet's
`LZWDecode`. It moved here from Mainsheet on 2026-12-20 and was generalised
(docs/provenance.md).

```rust
use paranoid_lzw::{Variant, decode};

let pdf = decode(&input, Variant::pdf(true), limit);           // EarlyChange 1
let gif = decode(&input, Variant::gif(min_code_size)?, limit);
```

## Decisions

- **One decoder, three variants (`Variant`).** The variants differ in three ways:
  - **bit order:** most significant bit first for PDF and TIFF, least significant first for GIF;
  - **literal width:** 8 bits, or GIF's 2 to 8;
  - **early change:** whether codes widen one code early (PDF's `EarlyChange`, and TIFF).

  *Why:* the variants share the algorithm. One decoder means one set of tests, fuzzing and
  mutants, not three copies drifting apart.
- **A full table stays full.** At 4096 entries the table stops growing and codes stay 12 bits
  wide until a clear code. *Why:* GIF encoders rely on this "deferred clear", and giflib follows
  it. The GIF conformance test covers tables left full.
- **Output is capped by the caller's `limit`, and partial results are kept.** *Why:* as for
  inflate. GIF passes the image's pixel count, and data past it is ignored.
- **A string is a place in the output, not a chain of codes.** Every string but a literal was
  written once before its code can be used, so an entry keeps where, how long, and its first 8
  bytes. A string of up to 8 bytes is one store; a longer one is copied. *Why:* walking a chain a
  byte at a time took 1.5 to 3 times the instructions (docs/speed.txt), and there is no chain left that
  could loop.
- **Work is linear in input and output.** Each code writes one string of at most 4096 bytes.
  *Why:* paranoid-gif can then charge an image's LZW work from its data length and pixel count,
  before decoding it.
- **Tests:**
  - round trips through a reference encoder in every variant;
  - the PDF specification's example;
  - a GIF tutorial's frame, which is independent data for the GIF variant;
  - early change deciding when codes widen;
  - a model of whole strings and single bits (`tests/model.rs`), which the decoder must equal on
    chosen and on arbitrary codes, errors and limits included. The decoder before this one did too.

  `Variant::gif` refuses code sizes outside 2 to 8. *Why:* round trips alone could not see a
  flipped bit order or early-change flag (encoder and decoder would agree). The planted bugs
  `lzw_early_change_flipped` and `lzw_bit_order_flipped` prove the external data catches them.
