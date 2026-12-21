# paranoid-inflate

Inflate (RFC 1951) and the zlib wrapper (RFC 1950) for untrusted data, held to the Paranoid
standard. The crate has no dependencies, no `unsafe` code and no panic sites. It is used by
paranoid-png, and by Mainsheet's `FlateDecode` and pdf-syntax. It moved here from Mainsheet on
2026-12-20 (docs/provenance.md).

```rust
let out = paranoid_inflate::zlib(&input, limit);       // out.data, out.problem
let mut work = 0;
let out = paranoid_inflate::zlib_metered(&input, limit, allowance, &mut work);
let options = paranoid_inflate::Options { limit, max_work: allowance, reserve: limit, verify: false };
let out = paranoid_inflate::zlib_with(&input, options, &mut work);
```

## Decisions

- **Output is capped by the caller's `limit`.** A stream that would exceed it stops there with
  `OutputLimit`. *Why:* a few kilobytes of deflate can describe gigabytes (a ratio of up to
  1032:1). The caller knows how much it can hold.
- **A broken stream keeps what it decoded.** `Decoded::problem` says why decoding stopped.
  *Why:* PDF streams and PNG data are often truncated or carry a wrong checksum, and readers show
  what decodes. Each caller decides what an incomplete result means.
- **A non-zlib header is inflated as raw deflate.** If that fails too, the problem is
  `BadZlibHeader`. *Why:* other PDF readers accept raw deflate in `FlateDecode`, and real files
  rely on it.
- **Every block is charged before it is read (`inflate_metered`, `zlib_metered`).** A dynamic
  block costs `DYNAMIC_BLOCK_WORK`; a stored or fixed block costs `BLOCK_WORK`. Past the
  caller's allowance, decoding stops with `WorkLimit`. The output itself is the caller's to pay
  for.
  - *Why:* an empty dynamic-Huffman block is about 11 bytes, but it builds three tables.
  - paranoid-png's release timing test found a stream of nothing else costing about 50 times an
    ordinary stream per input byte. A meter charging by bytes alone undercharged it by that
    factor.
  - `inflate` and `zlib` are the metered forms with no allowance.
- **Callers that know more can say so (`zlib_with`, `Options`).** A caller that knows the exact
  output size reserves it up front. A caller for which a wrong Adler-32 on whole data is no
  damage skips computing it. *Why:* both are pure cost for PNG. Its size comes from its header,
  and the png crate and browsers ignore the checksum. Growing the output copies it repeatedly,
  and the checksum was 18% of a zlib-written screenshot. Callers that don't know keep the
  defaults (`zlib`, `zlib_metered`: verify, reserve as needed).
- **Adler-32 sixteen lanes at a time, in safe code.** Each lane keeps its byte sum and the sum of
  its running sums. An exact identity folds them back into `a` and `b` per block of 5536 bytes,
  short enough that no lane overflows. *Why:* the serial `b += a` chain is a dependency the CPU
  cannot overlap; independent lanes vectorise. A property test checks it against the
  byte-at-a-time sum on random and all-0xFF data of every length, block edges included.
- **Table builds allocate nothing.** Symbols and code lengths live in fixed arrays, and a table
  is a fixed-size value. *Why:* a block's cost is then fixed and small, whatever lengths it
  declares. An allocation per block was most of an empty block's cost.
- **One 10-bit fast table, then a canonical walk.** Codes of up to 10 bits decode in one lookup.
  Longer codes are walked a bit at a time from the per-length counts (as in zlib's `puff`).
  *Why:* widths of 9 to 12 bits measured within 1% of each other on photos and screenshots
  (2026-12-20), and 10 bits builds quickly and fits in L1 cache. A two-level table would add
  code without a measured gain.
- **The output is a buffer grown ahead of a write position (`Output`).** A literal is one
  bounds-checked store; nothing is pushed. The buffer's memory is reserved once (exactly, when
  the caller knows the size), and its zeroed length runs 64 KiB ahead of the writing. *Why:*
  `Vec::push` paid for its length and capacity on every byte. Zeroing the whole output first
  wrote it twice, the first time out of cache.
- **Up to three literals per refill, and a match's codes inline.** A refill leaves at least 48
  bits, enough for three literal codes, or for a length code, its extra bits, a distance code
  and most of its extra bits. So the loop takes those straight from the fast tables. Anything
  else (a long code, the end of the input) takes the general path, which checks every read.
  *Why:* the refill check and the bit state's trips to memory were most of a literal's cost.
  `tests/inflate.rs` cuts a stream at every byte and requires each result to be a prefix of the
  true output, so no path can read the padding past the end as data.
- **Tried and measured slower (2026-12-20).** These are kept out, so they are not tried again
  blind:
  - fast-table entries holding two literals (fdeflate's): photographs' literal codes are too
    long to pair, and the wider 32-bit entries and their pairing pass cost more than screenshots
    gained;
  - keeping the block loop out of line;
  - fast tables of 9, 11 or 12 bits (and 12 bits again on wall time, 2026-12-21: no change).
- **Speed in safe Rust.** Measured with `tools/speed` against the png crate's fdeflate
  (docs/plan.md §7a):
  - the bit reader refills eight bytes at once;
  - the block loop reads the fast table inline and takes the output and the bit reader as
    separate arguments;
  - a short back-reference (at most 32 bytes, at a distance of 8 or more) is copied a 64-bit
    word at a time. The last word runs past the end into the zeroed room ahead, which later
    output overwrites. A word's source is all written output, since the distance is a word or
    more. This took 7–12% off photographs' wall time; 16-byte words were no faster;
  - longer back-references are copied whole periods at a time. An overlapping copy repeats with the
    reference's period, so a source a whole number of periods back holds the same bytes.

  *Why:* no `unsafe` code, by the owner's rule (docs/plan.md §7). The copy alone fixed an 8.5×
  gap on screenshots, whose runs had been copied byte by byte.
- **Tested against an independent implementation.** A differential property test compares random
  data at every compression level with `miniz_oxide` (test-only). Hand-made edge cases cover
  stored blocks, references before the start, empty and over-subscribed codes, and the limits.
  Mutants left alive are speed-only paths (a fast path removed falls back to the slow one with
  the same output), and the speed gate covers those. *Why:* a decoder is only as trustworthy as
  the tests that can fail.
