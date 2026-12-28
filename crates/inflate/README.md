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
  rely on it. `Options::accept_raw` turns it off for formats whose readers refuse it (PNG).
- **`inflate_used` says how many bytes the stream had,** for containers that allow nothing behind it, such as zip. Data hidden there is a known
  trick. It is a function of its own, as most callers have no use for it.
- **`crc32` is here** and not in each crate that needs it: gzip, zip and PNG have the same.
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
- **A fast loop, and a checked step for everything else (2026-12-21).** The design is
  fdeflate's (the png crate's decompressor), written again in safe Rust:
  - fast-table entries are 32 bits and say what the code means: a literal and its byte, a
    length or distance with its base and extra bits, or the block's end. A length or distance
    needs no second lookup;
  - the loop runs while a whole 8-byte refill is left in the input and room for the longest
    match (258 bytes) plus 16 is left in the output, grown ahead first. Its only per-symbol
    checks are what the input itself decides;
  - it refills on every pass with no branch on the bits left (`count | 56`). The next code's
    entry is looked up from the bits already buffered, before the refill, so the refill's load
    runs beside the lookup instead of ahead of it (fdeflate's arrangement; about 3% on noisy
    photographs). That needs a fast code's bits left after every step: a match refills first
    unless 48 bits (its most, 38, and a code's 10) are buffered;
  - it takes up to four literals per refill;
  - it decodes a length and its distance in full before consuming anything. So a code it
    cannot take (longer than the fast tables, the block's end, a bad code, a distance before
    the start) leaves the bit reader untouched for the checked step, which reports it;
  - it copies matches in 16- or 8-byte chunks. The last chunk runs into the room kept, and
    later output overwrites it. A distance under 8 is copied a byte at a time until a whole
    number of periods, 8 bytes or more, lies behind, then 8 bytes at a time from that far back.

  *Why:* the earlier loop paid a `Result`, a length check and a bounds check on every byte.
  On the owner's 9 MP photo the decode went from 108 to 89 ms (the png crate 91); 8-bit grey
  went from 48 to 37 (41); a 4K screenshot from 18 to 15.5 (14.5).

  The checks it drops are made unnecessary, not skipped:
  - `tests/inflate.rs` cuts a stream at every byte and requires each result to be a prefix of
    the true output, so neither path can read past the input as data;
  - references before the start are tested with input left for the fast loop;
  - planted bugs in the distance check and the short-period copy are caught
    (`tools/plants.sh`);
  - fuzzing against `miniz_oxide` found one bug the same day: the room kept for a pass left out
    the literals before its match, so near the end of the grown output a match's last chunk
    was skipped. The room now covers the whole pass. Each match also checks its own room
    before anything is consumed, so a wrong room can no longer cost output. The input is a fuzz
    seed, which `tests/inflate.rs` decodes against `miniz_oxide`, and a plant
    (`inflate_fast_room_short`) proves the seed catches it. A 20-minute inflate run after the
    fix (about 5.8 million inputs) found nothing, nor did a 20-minute PNG run beside the first.
- **A stream may come in parts (`zlib_parts`), read in order as if joined (2026-12-21).** A
  PNG's image data is split across chunks, often of 64 KiB (Pillow's); joining them copied all
  the compressed data and faulted its memory in a second time (about 8,000 more page faults on
  a 24 MP photo, Cartouche measured). Only the byte-at-a-time refill crosses into the next part.
  The 8-byte refill and the fast loop work within one part, and the checked step carries them
  across each boundary. Stored blocks and the zlib trailer read their header bytes through the
  bit reader, not by rewinding the input. A stored block's data is copied straight from the
  parts, after the bit reader's read-ahead bits are dropped. *Why tested so:* a property test
  cuts streams at random points (empty parts, single bytes, inside stored blocks, the header
  and the checksum) and requires the same output and problem as the whole stream, also when
  cut short, damaged or limited. The fuzz target checks the same. Plants prove both new steps
  are caught (`inflate_parts_not_followed`, `inflate_stored_read_ahead_kept`).
- **Tried and measured slower (2026-12-20).** These are kept out, so they are not tried again
  blind:
  - fast-table entries holding two literals (fdeflate's): photographs' literal codes are too
    long to pair, and the wider 32-bit entries and their pairing pass cost more than screenshots
    gained;
  - keeping the block loop out of line;
  - fast tables of 9, 11 or 12 bits (and 12 bits again on wall time, 2026-12-21: no change;
    11 and 12 again with the fast loop, the same day: within noise, 12 a little slower);
  - five literals per refill instead of four (5 × 10 bits still fit in 56): no faster.
- **Speed in safe Rust.** Measured with `tools/speed` against the png crate's fdeflate
  (docs/plan.md §7a):
  - the bit reader refills eight bytes at once;
  - the block loop takes the output and the bit reader as separate arguments;
  - in the checked step, a short back-reference (at most 32 bytes, at a distance of 8 or more)
    is copied a 64-bit word at a time. The last word runs past the end into the zeroed room
    ahead, which later output overwrites. A word's source is all written output, since the
    distance is a word or more;
  - in the checked step, longer back-references are copied whole periods at a time. An overlapping copy repeats with the
    reference's period, so a source a whole number of periods back holds the same bytes.

  *Why:* no `unsafe` code, by the owner's rule (docs/plan.md §7). The copy alone fixed an 8.5×
  gap on screenshots, whose runs had been copied byte by byte.
- **Tested against an independent implementation.** A differential property test compares random
  data at every compression level with `miniz_oxide` (test-only). Hand-made edge cases cover
  stored blocks, references before the start, empty and over-subscribed codes, and the limits.
  Mutants left alive are speed-only paths (a fast path removed falls back to the slow one with
  the same output), and the speed gate covers those. *Why:* a decoder is only as trustworthy as
  the tests that can fail.
