# paranoid-gzip

Unpacks gzip (RFC 1952): all members of a file, each held to its checksum and its size.

```rust
let limits = paranoid_gzip::Limits { max_output: 1 << 30, max_work: 10_000_000_000 };
let out = paranoid_gzip::unpack(&input, limits); // out.data, out.problem, out.behind
```

## Decisions

- **Members behind each other are one file**, as the standard has it. Programs that stop after the first show another content.
- **What was unpacked before a problem is kept**, and the problem told, as in `paranoid-inflate`. The caller decides what an
  incomplete file is worth; whoever wants all or nothing looks at `problem` first.
- **Bytes behind the last member are told** (`behind`) and not unpacked; zeros are not counted, as they fill up tapes.
- **Flags that the standard keeps for later are refused**: what they would change is not known.
- **The name in the head is not given.** It is often another than the file's, and nobody should make a file by it.
- **Work is charged for each member**, as a file can be made of a great many with nothing in them.
