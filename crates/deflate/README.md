# paranoid-deflate

Makes bytes smaller with deflate (RFC 1951), which PNG, zip and gzip are made of, alone or in the wrapper of zlib (RFC 1950). The other way round is
[`paranoid-inflate`](../inflate/README.md). No dependencies, no `unsafe` code.

```rust
use paranoid_deflate::{Effort, Zlib, zlib};

let all = zlib(&data, Effort::Normal)?;      // All at once,

let mut writer = Zlib::new(Effort::Small)?;  // or in pieces, with the same result.
writer.push(&piece, &mut to)?;
writer.finish(&mut to)?;
```

## Decisions

- **A crate of its own.** *Why:* a program that only reads files should have nothing in it that writes them.
- **Three efforts, and no numbers from 1 to 9.** They look at 6, 48 and 1024 places where the next bytes may have been before, and the latter two also try whether waiting for
  one byte gives something longer. *Why:* that is what somebody has to choose, and between them there is little to gain.
- **No input takes much longer than others.** How many places are looked at for a byte is limited, and comparing 32 bytes counts as one more place. *Why:* else long runs that are
  almost the same take hundreds of times as long as what is usual.
- **Memory is the same for any input:** some 330 KiB. All of it is asked for at the beginning, and only what is put into `to` comes later.
- **A block is 16,384 steps** (a byte, or a repeat), and is written in whichever of the three ways takes the fewest bits, which are counted exactly. What cannot be made smaller
  grows by 5 bytes for each block, and by 11 in all.
- **Codes that would be longer than allowed** are shortened by making others longer, as many programs do. *Why:* the best codes of limited length take more work, and are hardly
  ever shorter by a byte.
- **There is always a second code,** even if only one distance is there. *Why:* some readers refuse a set of codes that leaves something out.
- **Not in it:** the smallest stream that is possible (as `zopfli` and `libdeflate`'s highest levels look for it), a dictionary that is known before, and threads.
- **Tests:** random data in random pieces, read again by `paranoid-inflate` and by `miniz_oxide`, and the sizes against what the latter makes. Fuzzed in the same way.

Against zlib 1.3 (levels 1, 6 and 9), on this project's own source text and on a photograph as PNG filters it, on one processor of a desktop that was also doing other
work, so take the speeds as rough:

| | text, 884 KB | photograph, 8.4 MB |
|---|---|---|
| `Fast` | 247,840 bytes, 71 MB/s | 2,723,647 bytes, 56 MB/s |
| zlib 1 | 289,664 bytes, 82 MB/s | 3,098,826 bytes, 64 MB/s |
| `Normal` | 231,424 bytes, 33 MB/s | 2,568,397 bytes, 15 MB/s |
| zlib 6 | 231,261 bytes, 28 MB/s | 2,615,842 bytes, 11 MB/s |
| `Small` | 229,434 bytes, 14 MB/s | 2,471,671 bytes, 3.4 MB/s |
| zlib 9 | 229,329 bytes, 10 MB/s | 2,467,848 bytes, 1.7 MB/s |
