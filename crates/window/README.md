# paranoid-window

What was unpacked, and copies within it: the part that Zstandard and LZMA have in common. It has no dependencies.

## Decisions

- **One place for it**, as it is where unpackers of other projects wrote behind their buffers, and where most of the time goes.
- **Room is made for a block before it is written**, and filled with zeros once. Writing then asks only whether the block, or the
  caller's limit, ends.
- **What is copied may reach into itself** (`abcabcabc` from `abc`): twice as much is copied with each turn, so that a run of one
  byte costs no more than others.
- **Short copies take 16 bytes at once** where that many are there before and behind; what was written too much is written over.
- **Frames do not see each other**: a copy cannot reach before the beginning of its own.
