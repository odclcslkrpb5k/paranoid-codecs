# paranoid-zstd

Unpacks Zstandard (RFC 8878): all frames of a file, each held to its size and its checksum.

```rust
let limits = paranoid_zstd::Limits { max_output: 1 << 30, max_work: 20_000_000_000 };
let out = paranoid_zstd::unpack(&input, limits); // out.data, out.problem
```

## Decisions

- **Written from RFC 8878**, not from another program.
- **Frames behind each other are one file**, and frames that are to be passed over are (`skipped`), as the standard has it.
- **What was unpacked before a problem is kept**, and the problem told, as in `paranoid-gzip`.
- **A frame that needs a dictionary is told and not read.** Its number would say which, and nobody has asked for it yet.
- **Memory**: what is unpacked is its own window, so a file that asks for a large one gets none.
