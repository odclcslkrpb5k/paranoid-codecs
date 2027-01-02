# paranoid-ppmd

Unpacks `PPMd`, variant H, as 7z and RAR archives have it: each byte is predicted by up to 64 bytes before it.

```rust
let limits = paranoid_ppmd::Limits { max_output: 1 << 30, max_memory: 1 << 28, max_work: 100_000_000_000 };
let out = paranoid_ppmd::unpack(&input, settings, size, limits); // out.data, out.problem
```

## Decisions

- **Written after the LZMA SDK's `Ppmd7.c` and `Ppmd7Dec.c`**, by Igor Pavlov after Dmitry Shkarin's program of 2001, both in the public
  domain. There is no other description: what is predicted depends on every step, also on how memory is given out.
- **The model is in one piece of bytes**, as it is there, with places in it as numbers. A wrong place reads zeros, and can do nothing else.
- **No more memory than can be filled is taken**: an archive may say 4 GB for a file of one byte. What is unpacked is the same.
- **It is slow, as it is everywhere**: every byte is looked up in a model that is not in the processor's cache. 100 to 800
  nanoseconds a byte were measured.
- **Sizes come from outside**, and the packed data has to end where they say.
- **For RAR 3 there is `RarModel`**: the same model, and another way to read its data, one byte at a time, as orders stand between the
  bytes. Written after libarchive's `archive_ppmd7.c`, which is in the public domain too.
- **Variant I**, of zip's method 98, is another and is not here.
