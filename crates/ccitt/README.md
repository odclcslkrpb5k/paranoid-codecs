# paranoid-ccitt

CCITT fax decoding held to the Paranoid standard: Group 3, one- and two-dimensional (ITU-T T.4), and
Group 4 (ITU-T T.6), as PDF's `CCITTFaxDecode` and TIFF's compressions 2, 3 and 4 carry them. No
dependencies, no `unsafe`, no panic sites; every limit is enforced and all work is metered.

```rust
use paranoid_ccitt::{Coding, Limits, Params, decode};

let params = Params {
    coding: Coding::Group4, // K < 0
    columns: 1728,
    rows: None, // to the end of the data
    byte_align: false,
    lsb_first: false,
};
let image = decode(&bytes, params, Limits::default())?;
// image.data: rows of image.stride bytes, 1 for black, most significant bit first.
```

| PDF (`DecodeParms`) | Here |
|---|---|
| `K` below 0, 0, above 0 | `Coding::Group4`, `Group3`, `Group3TwoD` |
| `Columns`, `Rows` (0: unknown) | `columns`, `rows` (`None`) |
| `EncodedByteAlign` | `byte_align` |
| `EndOfLine`, `EndOfBlock` | nothing: both are recognised where they stand |
| `BlackIs1` false (the default) | the caller inverts: here 1 is black |
| `DamagedRowsBeforeError` | nothing: damaged rows are kept, and `complete` is false |

## Decisions

- **libtiff's output, pixel for pixel.** `tests/conformance.rs` holds it against libtiff 4.7.0
  (`tools/reference/fax.c`): what libtiff writes in each of TIFF's 12 variants, at 9 widths, and
  every run length from 0 to 2700 in both colours. *Why:* the code tables are 208 strings of bits,
  and only an independent reader can say that they are T.4's.
- **An encoder of our own in the tests.** It writes every variant PDF allows, which libtiff cannot:
  rows without end-of-line codes, byte-aligned Group 4, no end-of-block pattern. It finds changing
  elements pixel by pixel, and so shares no method with the decoder.
- **End-of-line codes and the end-of-block pattern are recognised, not configured.** *Why:* no
  row's code begins with eleven zeros, so there is nothing to be told; and what a file says of them
  is often wrong.
- **Rows known or not.** With `rows`, the image has that many, white where the data ends sooner.
  Without, it has what the data gives, and the limits are checked row by row. An end-of-block
  pattern before the last row is the end, and no damage (PDF: it overrides `Rows`).
- **`consumed` says where the data ended**, the end-of-block pattern included. *Why:* JBIG2 goes on
  after its Group 4 data.
- **Damage is not all-or-nothing.** A damaged row keeps the pixels before the damage.
  - Group 3 with end-of-line codes takes hold again at the next one. Rows coded against a damaged
    one are read all the same, and bits left before an end-of-line code are no row: either would
    move the rest of the page.
  - Group 4 has no such codes, and ends there.
  - Data of which nothing decodes is an error.

  *Why:* the owner's rule (2026-12-21), and one bad bit in a fax is ordinary.
- **Every row is charged, and every bit.** *Why:* a Group 4 row equal to the one above is one bit, so
  a kilobyte can name 8000 rows of any width. `tests/meter.rs` times such floods in the gate: none
  costs more than about 2 ns a unit.
- **Rows as lists of changing elements**, drawn when they are done. *Why:* two-dimensional codes
  speak of the changing elements above, and a list finds the next one without scanning pixels.
- **Uncompressed mode is not decoded** (T.4 and T.6's extension codes): it reads as damage. *Why:* no
  file with it has turned up, and libtiff does not decode it either.
