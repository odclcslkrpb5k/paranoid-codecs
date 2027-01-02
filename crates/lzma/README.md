# paranoid-lzma

Unpacks XZ (`.xz`) and LZMA alone (`.lzma`): all of a file, held to its sizes and checksums.

```rust
let limits = paranoid_lzma::Limits { max_output: 1 << 30, max_work: 20_000_000_000 };
let out = paranoid_lzma::unpack_xz(&input, limits); // out.data, out.problem
// of .lzma: paranoid_lzma::unpack_lzma
```

## Decisions

- **Written from the public descriptions**: Igor Pavlov's of LZMA, and that of the XZ format, 1.2.1. What the first leaves out of
  LZMA2 (the bytes that a chunk begins with) was checked with files of liblzma.
- **All checksums of XZ are compared**: CRC-32, CRC-64 and SHA-256. One with another number is refused, and not passed over: the
  content would look as if it had been checked.
- **The index is compared with the blocks**, as the format asks for.
- **Filters for the code of processors** are adapted from the LZMA SDK, which is in the public domain: the description of XZ does not
  say how they work. All eight are read, and BCJ2 of 7z besides.
- **Memory**: what is unpacked is its own window, so a file that asks for a window of 4 GB gets none. Chances take 28 KB in XZ, and up
  to 6 MB in LZMA alone.
- **What was unpacked before a problem is kept**, and the problem told, as in `paranoid-gzip`.
- **LZMA alone has no checksum.** Damage is found where it makes nonsense, and at the end, where the last number must be 0.
