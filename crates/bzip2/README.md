# paranoid-bzip2

Unpacks bzip2: all streams of a file, each block held to its checksum.

```rust
let limits = paranoid_bzip2::Limits { max_output: 1 << 30, max_work: 20_000_000_000 };
let out = paranoid_bzip2::unpack(&input, limits); // out.data, out.problem
```

## Decisions

- **Written from the description by Joe Tsai** (2016), not from another program.
- **Streams behind each other are one file**, as the programs that pack with many processors write them.
- **What was unpacked before a problem is kept**, and the problem told, as in `paranoid-gzip`.
- **Blocks that were mixed** ("randomized") are told and not read: only bzip2 before 0.9.5 (1999) wrote such, and the description
  leaves out how.
- **Codes that leave some bits without a meaning are let through**, as some programs wrote them; the bits are an error where they
  come. Codes of which one begins as another are refused.
- **Memory**: four bytes for each of a block, at most 3.6 MB, besides what is unpacked. It is the same for all blocks.
- **A byte of what was packed can become 45 000**: what limits it is `max_output`, and room is made as it is filled.
