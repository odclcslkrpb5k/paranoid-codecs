# paranoid-unicode

What Unicode says of characters, as far as setting text needs it, held to the Paranoid standard: no
dependencies, no `unsafe`, no panic sites of its own, memory reserved fallibly.

```rust
let levels = Levels::new(&text, None)?;      // the bidirectional algorithm: how deep each character is
let seen = levels.order()?;                  // the order they are shown in
let one = compose('e', '\u{301}');           // Some('é'); and decompose, joining, script, mirrored …
```

## Decisions

- **The tables are made, not written,** by `tools/unicode-tables` from what Perl carries in the build image
  (Unicode 15.0). A test runs it again and compares.
- **Every rule goes along the text once.** *Why:* the plain reading of the standard goes back over all of it for
  brackets and isolates, which a hostile text makes minutes of.
- **The whole algorithm, one paragraph at a time,** with explicit marks, isolates and brackets. *Why:* half of it
  puts text in an order no browser does.
- **`sort` is here,** a heap in place. *Why:* the standard library's sorts reserve memory they cannot be refused,
  or panic when an order contradicts itself.
- **Tests:** Unicode's own 91 000 cases (`BidiCharacterTest.txt`, pinned in the build image); Perl's
  normalization of every character; texts of 200 000 characters of each kind that could be slow.
